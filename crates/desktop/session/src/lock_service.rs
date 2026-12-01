//! The lock screen's state, published as the session's own resource: the clock, what the device
//! says about itself, what plays, and the answer to the last password.
//! The session keeps the state and publishes it as [`LOCK`]; the lock screen's view reads it and
//! asks its actions, as a tool or an agent here does. What is typed goes to the session as it is
//! typed ([`LockEffect::TypePassword`]) and is kept zeroizing; [`LockEffect::Unlock`] checks it off
//! the loop, and the reading says what came of it.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use serde_json::{Map, Value};
use tilo_actions::{ActionAddress, ActionOutput, ApiError, ResourceSpec};
use tilo_device_surfaces::lock::{Lock as Shown, LockEffect, Media, UnlockRefusal};
use tilo_resource::LiveRow;
use tilo_service::{Service, Started, decode, offer, reading};
use zeroize::{Zeroize, Zeroizing};

use crate::MEDIA;

/// The resource the lock screen reads and asks.
pub const LOCK: &str = "lock";

/// The lock screen's state as the session publishes it: its declared type, the kind a reader
/// with no words of its own knows it by, offering the screen's effects.
#[derive(tilo_resource::Row)]
#[row(kind = "lock.screen", label = "Lock screen", effects = LockEffect)]
pub(crate) struct LockScreen;

/// How long the screen is given to leave once the password unlocked it: leaving is an animation,
/// and an animation never holds a session locked.
const DISSOLVE_LIMIT: Duration = Duration::from_secs(1);

/// What the lock screen shows and what it asked for. The session's loop says what the device reads;
/// the service hands that to the app and takes what it asks.
#[derive(Clone, Default)]
pub struct Lock {
    shown: Rc<RefCell<Shown>>,
    /// What the screen typed, until it submits it.
    typed: Rc<RefCell<Zeroizing<String>>>,
    /// The passwords submitted since the session last checked, oldest first;
    /// each zeroes itself when dropped.
    attempts: Rc<RefCell<Vec<Zeroizing<String>>>>,
    /// What the screen asked beyond unlocking, oldest first.
    asked: Rc<RefCell<Vec<LockEffect>>>,
    /// The password was accepted, and when the screen started leaving.
    dissolving: Rc<Cell<Option<tilo_process_services::time::Instant>>>,
    /// The screen has finished leaving.
    gone: Rc<Cell<bool>>,
}

impl Lock {
    /// Show `shown` , when it is not what shows already.
    pub fn show(&self, shown: Shown) {
        if *self.shown.borrow() == shown {
            return;
        }
        *self.shown.borrow_mut() = shown;
    }

    /// What the lock screen shows now.
    #[must_use]
    pub fn shown(&self) -> Shown {
        self.shown.borrow().clone()
    }

    /// A password is being checked.
    pub(crate) fn checking(&self) {
        self.show(Shown {
            error: None,
            checking: true,
            ..self.shown()
        });
    }

    /// The password did not unlock: say `why` and let the person try again.
    pub fn refuse(&self, why: UnlockRefusal) {
        self.show(Shown {
            error: Some(why),
            checking: false,
            ..self.shown()
        });
    }

    /// The lock is lifted: forget what was typed and what was said.
    pub fn lifted(&self) {
        if let Ok(mut typed) = self.typed.try_borrow_mut() {
            typed.zeroize();
        }
        self.dissolving.set(None);
        self.gone.set(false);
        self.show(Shown {
            error: None,
            checking: false,
            unlocking: false,
            ..self.shown()
        });
    }

    /// The password was accepted: the screen leaves, and says when it is gone with
    /// [`Lock::left`].
    pub fn unlocked(&self) {
        self.gone.set(false);
        self.dissolving
            .set(Some(tilo_process_services::time::now()));
        self.show(Shown {
            error: None,
            checking: false,
            unlocking: true,
            ..self.shown()
        });
    }

    /// The screen has finished leaving.
    pub(crate) fn left(&self) {
        if self.dissolving.get().is_some() {
            self.gone.set(true);
        }
    }

    /// Whether the lock may be lifted now: the screen finished leaving, or it was given long enough
    /// to leave.
    #[must_use]
    pub fn dissolve_finished(&self) -> bool {
        let Some(since) = self.dissolving.get() else {
            return false;
        };
        self.gone.get()
            || tilo_process_services::time::now()
                .checked_duration_since(since)
                .is_some_and(|leaving| leaving >= DISSOLVE_LIMIT)
    }

    /// The passwords given to unlock since the session last asked, oldest first; each zeroes itself
    /// when dropped.
    pub fn take_attempts(&self) -> Vec<Zeroizing<String>> {
        std::mem::take(&mut *self.attempts.borrow_mut())
    }

    /// What the screen asked of the session beyond unlocking — the next keyboard layout, a power
    /// action, the transport — oldest first.
    pub fn take_asked(&self) -> Vec<LockEffect> {
        std::mem::take(&mut *self.asked.borrow_mut())
    }

    /// Take in what the screen asked: the password it typed, or the attempt to unlock with what is
    /// in its field. The lock screen's view and a tool here both ask through the resource, so both land
    /// here and are checked the same way.
    pub(crate) fn take_in(&self, effect: &LockEffect) {
        match effect {
            LockEffect::TypePassword { password } => {
                if let Ok(mut typed) = self.typed.try_borrow_mut() {
                    typed.zeroize();
                    typed.push_str(password);
                }
            }
            LockEffect::Unlock => {
                let typed = std::mem::take(&mut *self.typed.borrow_mut());
                if typed.is_empty() {
                    self.refuse(no_password());
                    return;
                }
                self.attempts.borrow_mut().push(typed);
                self.show(Shown {
                    error: None,
                    checking: true,
                    ..self.shown()
                });
            }
            _ => {}
        }
        self.asked.borrow_mut().push(effect.clone());
    }
}

/// The lock screen's state, as the session's services publish it.
pub struct LockService {
    state: Lock,
    /// What the screen was last shown, so a change of it is one revision.
    shown: Option<Shown>,
}

impl LockService {
    /// The service publishing `state` .
    #[must_use]
    pub fn new(state: Lock) -> Self {
        let shown = Some(state.shown());
        Self { state, shown }
    }
}

/// The lock screen's resource, offering what the screen asks.
pub(crate) fn resource() -> ResourceSpec {
    offer::<LockEffect>(
        LiveRow::typed::<LockScreen>(LOCK, crate::i18n::t("session-lock-screen")).into_resource(),
    )
}

/// Why the screen refused the last password: an empty field has nothing to hand over.
pub(crate) fn no_password() -> UnlockRefusal {
    UnlockRefusal::NoPassword
}

/// Why the screen refused the last password: it did not unlock.
pub fn wrong_password() -> UnlockRefusal {
    UnlockRefusal::WrongPassword
}

/// Why the screen refused the last password: it could not be checked.
pub(crate) fn unavailable() -> UnlockRefusal {
    UnlockRefusal::Unavailable
}

impl Service for LockService {
    fn resources(&self) -> Vec<ResourceSpec> {
        vec![resource()]
    }

    fn read(&self, resource: &str) -> Option<Value> {
        (resource == LOCK).then(|| reading(&*self.state.shown.borrow()))
    }

    fn invoke(
        &mut self,
        resource: &str,
        action: &str,
        arguments: &Map<String, Value>,
    ) -> Result<Started, ApiError> {
        if resource != LOCK {
            return Err(ApiError::Unknown(ActionAddress::new(resource, action)));
        }
        let published = self.resources();
        let effect = decode::<LockEffect>(&published, resource, action, arguments)?;
        self.state.take_in(&effect);
        Ok(Started::Done(ActionOutput::default()))
    }

    fn poll(&mut self) -> bool {
        let shown = self.state.shown();
        if self.shown.as_ref() == Some(&shown) {
            return false;
        }
        self.shown = Some(shown);
        true
    }
}

/// What plays, as the lock screen shows it: what the services read of the players here, else what
/// another of the person's devices offers to continue here. Only what a locked screen may do to it
/// — no queue, no scrubber, no choice of player.
#[must_use]
pub fn media(
    readings: &crate::status::Shared,
    offered: Option<&crate::hosted::MediaOffer>,
) -> Option<Media> {
    let playing = readings
        .borrow()
        .playing()
        .or_else(|| offered.map(tilo_session_core::desktop::now_playing::NowPlaying::offered))?;
    let artwork = lock_artwork(&playing);
    // Where the song is and how long it runs, so the screen can show a rail.
    #[allow(
        clippy::cast_possible_truncation,
        reason = "a song's place in whole seconds, bounded by its length"
    )]
    let position = (playing.position_ms.max(0.0) / 1000.0) as i64;
    #[allow(
        clippy::cast_possible_truncation,
        reason = "a song's length in whole seconds, bounded by any track"
    )]
    let length = (playing.duration_ms.max(0.0) / 1000.0) as i64;
    Some(Media {
        title: playing.title,
        subtitle: playing.subtitle,
        playing: playing.playing,
        can_toggle: playing.can_toggle,
        can_previous: playing.can_previous,
        can_next: playing.can_next,
        artwork,
        position,
        length,
    })
}

/// The cover the lock card shows: the player's, cut down into the picture address the screen's own
/// process reads. Cut once per song: the screen asks on every frame it is up, and encoding a
/// picture is not a per-frame cost.
fn lock_artwork(playing: &tilo_session_core::desktop::now_playing::NowPlaying) -> String {
    thread_local! {
        static CUT: RefCell<Option<(String, String)>> = const { RefCell::new(None) };
    }
    let key = format!("{}|{}", playing.player, playing.title);
    CUT.with(|cut| {
        let mut cut = cut.borrow_mut();
        if let Some((made_for, artwork)) = cut.as_ref()
            && *made_for == key
        {
            return artwork.clone();
        }
        let artwork = tilo_session_core::desktop::now_playing::artwork_address(&playing.art);
        if artwork.is_empty() {
            // Nothing to remember: a player that sends its cover later cuts it then.
            cut.take();
        } else {
            *cut = Some((key, artwork.clone()));
        }
        artwork
    })
}

/// Carry out what the screen's transport asked: play, pause, or the song before or after this one.
/// `false` when `asked` was not the transport's, so the caller knows nothing was done.
/// A locked session withholds every published action but the screen's own, so this cannot go
/// through the API a media key uses: it is the session asking the service that plays, straight.
/// With nothing playing the screen shows no transport, and nothing is asked of a player.
pub fn transport(
    asked: &LockEffect,
    readings: &crate::status::Shared,
    live: &tilo_workspace_service::live::LiveRows,
    services: &Rc<RefCell<tilo_service::Services>>,
) -> bool {
    let action = match asked {
        LockEffect::PlayPause => "play-pause",
        LockEffect::NextTrack => "next",
        LockEffect::PreviousTrack => "previous",
        _ => return false,
    };
    if let Some(outcome) = crate::live_list::invoke_media(live, action, &mut services.borrow_mut())
    {
        if let Err(error) = outcome {
            tracing::warn!(%error, "the lock screen's transport on what is live");
        }
        return true;
    }
    if readings.borrow().playing().is_none() {
        return true;
    }
    let asked = services
        .borrow_mut()
        .invoke(MEDIA, action, &serde_json::Map::new());
    match asked {
        Some(Ok(_)) => {}
        Some(Err(error)) => tracing::warn!(%error, "the lock screen's transport"),
        None => tracing::debug!("nothing publishes the player"),
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The lock screen's resource is its declared type: the session's services describe what
    /// search and an agent find it by, never a tree built by hand.
    #[test]
    fn the_lock_screen_resource_is_its_declared_type() {
        let published = LockService::new(Lock::default()).resources();
        let lock = published
            .iter()
            .find(|resource| resource.id.as_str() == LOCK)
            .expect("the lock screen is published");
        assert_eq!(
            lock.kind,
            <LockScreen as tilo_resource::words::RowType>::KIND
        );
        let words = lock.resource_type.as_ref().expect("a declared type");
        assert!(
            !words.noun.one.trim().is_empty(),
            "the type says what it is: {words:?}"
        );
    }

    /// A locked screen shows what plays here; with nothing playing it shows only what another of
    /// the person's devices offers to continue, and that card leaves the transport alone.
    #[test]
    fn a_locked_screen_shows_what_plays_else_what_is_offered() {
        let readings: crate::status::Shared = Rc::default();
        assert!(media(&readings, None).is_none(), "nothing plays here");

        let offer = crate::hosted::MediaOffer {
            request_id: "0123456789abcdef0123456789abcdef".to_owned(),
            package_id: "so.tilo.music".to_owned(),
            workspace: String::new(),
            session: "so.tilo.music:mpris:0123456789abcdef".to_owned(),
            peer: String::new(),
            title: "Tea".to_owned(),
            source_label: "Laptop".to_owned(),
            source: media::handoff::HandoffSource::RemoteStream {
                url: "https://music.example/tea".to_owned(),
            },
            position_ms: 0.0,
            playing: true,
        };
        let shown = media(&readings, Some(&offer)).expect("the offer");
        assert_eq!(shown.title, "Tea");
        assert_eq!(shown.subtitle, "Laptop");
        assert!(shown.playing);
        assert!(
            !shown.can_toggle,
            "continuing it here is the card's, not the transport's"
        );
    }
}
