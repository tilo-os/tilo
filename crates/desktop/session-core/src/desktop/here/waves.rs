//! Waves: "hello", from one person here to another, through the workspace's
//! live presence. The installed desktop and a browser tab both wave this
//! way, with this code: [`WaveOut`] puts a wave on the waver's presence,
//! [`WaveEar`] picks out the new ones at the person listening.
//!
//! A wave rides the waving device's presence frame as `{seq, target}`, the
//! target being the waved-at device's live publisher (its device key, hex).
//! Restating the frame restates the same wave, so a receiver shows it once
//! per new `seq`, and only the person it is for (any of their devices)
//! shows it. The first frame seen from someone sets where their count
//! stands without showing anything: a wave that was already there when
//! this device arrived, or reloaded, is not news.
use std::collections::HashMap;

use super::{HereState, LiveMember};

/// How long a wave at someone stays the last one: the panel shows it sent,
/// and waving at them again waits.
pub const WAVE_AGAIN_MS: u64 = 60_000;

/// How long the bar shows a wave it hears: the window in which a wave is news, counted from when
/// its sender waved, however late the frame that first carries it arrives.
pub const WAVE_SHOWN_MS: u64 = 6_000;

/// A wave as a member's presence carries it.
pub use collab_types::presence::ShownWave as Wave;

/// Someone waved at this person: who, as everyone here sees them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WaveFrom {
    /// Their live publisher, as their face and row are keyed.
    pub id: String,
    /// Their name here.
    pub name: String,
}

/// The waves a device heard: each publisher heard from, with the count of the wave its presence
/// last carried.
#[derive(Debug, Default)]
pub struct WaveEar {
    seen: HashMap<String, Option<u32>>,
}

impl WaveEar {
    /// Whether `publisher` 's presence, carrying `wave` , brings a new wave at the person listening
    /// (`for_me` says whether a publisher is one of their devices). Called with every presence
    /// heard, wave or not: a wave whose time is within the window the bar shows one is news the
    /// first time its count is heard, however late the frame that carries it; one from a build
    /// before the wave carried its time is news only where its count moved since it was heard.
    pub fn hear(
        &mut self,
        publisher: &str,
        wave: Option<&Wave>,
        now_ms: u64,
        for_me: impl Fn(&str) -> bool,
    ) -> bool {
        let seq = wave.map(|wave| wave.seq);
        let previous = self.seen.insert(publisher.to_owned(), seq);
        wave.is_some_and(|wave| {
            // A wave is news while it is one: waved within the window the bar shows one, however
            // late the frame that first carries it arrives. A greeting from a build before the
            // wave carried its time has none, and is news only where its count moved here.
            let news = if wave.sent_ms == 0 {
                previous.is_some_and(|previous| previous != seq)
            } else {
                previous != Some(seq) && now_ms.saturating_sub(wave.sent_ms) <= WAVE_SHOWN_MS
            };
            news && for_me(&wave.target)
        })
    }
}

/// The waves a device sent: its latest, which its presence carries, and when it last waved at whom.
#[derive(Debug, Default)]
pub struct WaveOut {
    sent: Option<Wave>,
    /// When this device last waved at whom (Unix milliseconds).
    waved_at: HashMap<String, u64>,
}

impl WaveOut {
    /// Wave at `target` (a live publisher) at `now_ms` ; the wave to put on this device's presence,
    /// or `None` when they were waved at within [`WAVE_AGAIN_MS`].
    pub fn wave_at(&mut self, target: &str, now_ms: u64) -> Option<Wave> {
        if target.is_empty() || self.waved_recently(target, now_ms) {
            return None;
        }
        let seq = self
            .sent
            .as_ref()
            .map_or(1, |wave| wave.seq.wrapping_add(1));
        let wave = Wave {
            seq,
            target: target.to_owned(),
            sent_ms: now_ms,
        };
        self.sent = Some(wave.clone());
        self.waved_at.insert(target.to_owned(), now_ms);
        Some(wave)
    }

    /// Whether this device waved at `target` within [`WAVE_AGAIN_MS`].
    #[must_use]
    pub fn waved_recently(&self, target: &str, now_ms: u64) -> bool {
        self.waved_at
            .get(target)
            .is_some_and(|at| now_ms.saturating_sub(*at) < WAVE_AGAIN_MS)
    }

    /// Everyone this device waved at within [`WAVE_AGAIN_MS`].
    #[must_use]
    pub fn waved(&self, now_ms: u64) -> Vec<String> {
        self.waved_at
            .keys()
            .filter(|target| self.waved_recently(target, now_ms))
            .cloned()
            .collect()
    }

    /// This device's latest wave, for its presence.
    #[must_use]
    pub fn sent(&self) -> Option<&Wave> {
        self.sent.as_ref()
    }
}

/// The waves this page sent and heard.
#[derive(Debug, Default)]
pub(super) struct Waves {
    ear: WaveEar,
    out: WaveOut,
    /// Waves at this person not taken yet.
    heard: Vec<WaveFrom>,
}

impl HereState {
    /// Note the waves `members` carry, keeping the ones at this person.
    pub(super) fn hear_waves(&mut self, members: &[LiveMember]) {
        let mut heard = Vec::new();
        let mut ear = std::mem::take(&mut self.waves.ear);
        let now_ms = tilo_clock::unix_now_ms();
        for member in members {
            let new = ear.hear(&member.publisher, member.wave.as_ref(), now_ms, |target| {
                self.is_own_person(target)
            });
            if !new || member.kind == "agent" {
                continue;
            }
            heard.push(WaveFrom {
                id: member.publisher.clone(),
                name: self
                    .person(&member.publisher)
                    .map_or_else(|| member.label.trim().to_owned(), |(name, _)| name),
            });
        }
        self.waves.ear = ear;
        self.waves.heard.extend(heard);
    }

    /// Wave at `target` (a member's live publisher) at `now_ms` : this page's presence carries it
    /// next. `false` when they were waved at within [`WAVE_AGAIN_MS`], or are this person.
    pub fn wave_at(&mut self, target: &str, now_ms: u64) -> bool {
        if self.is_own_person(target) || self.waves.out.wave_at(target, now_ms).is_none() {
            return false;
        }
        self.revision = self.revision.wrapping_add(1);
        true
    }

    /// Whether this page waved at `target` within [`WAVE_AGAIN_MS`].
    pub fn waved_recently(&self, target: &str, now_ms: u64) -> bool {
        self.waves.out.waved_recently(target, now_ms)
    }

    /// Everyone this page waved at within [`WAVE_AGAIN_MS`].
    pub fn waved(&self, now_ms: u64) -> Vec<String> {
        self.waves.out.waved(now_ms)
    }

    /// This page's latest wave, for its presence.
    pub fn sent_wave(&self) -> Option<&Wave> {
        self.waves.out.sent()
    }

    /// The waves at this person heard since the last call.
    pub fn take_waves(&mut self) -> Vec<WaveFrom> {
        std::mem::take(&mut self.waves.heard)
    }
}

#[cfg(test)]
mod tests {
    use super::super::LiveMember;
    use super::*;

    /// A member carrying a wave waved just now.
    fn member(publisher: &str, label: &str, wave: Option<(u32, &str)>) -> LiveMember {
        match wave {
            Some((seq, target)) => waved(publisher, label, seq, target, tilo_clock::unix_now_ms()),
            None => LiveMember {
                publisher: publisher.into(),
                kind: "person".into(),
                label: label.into(),
                ..LiveMember::default()
            },
        }
    }

    fn waved(publisher: &str, label: &str, seq: u32, target: &str, sent_ms: u64) -> LiveMember {
        LiveMember {
            publisher: publisher.into(),
            kind: "person".into(),
            label: label.into(),
            wave: Some(Wave {
                seq,
                target: target.into(),
                sent_ms,
            }),
            ..LiveMember::default()
        }
    }

    /// A wave waved `ago_ms` ago, and carried in the frame that reaches this page now.
    fn waved_ago(publisher: &str, label: &str, seq: u32, target: &str, ago_ms: u64) -> LiveMember {
        let now = tilo_clock::unix_now_ms();
        waved(publisher, label, seq, target, now.saturating_sub(ago_ms))
    }

    fn here() -> HereState {
        let mut here = HereState::default();
        here.set_members(
            Some(member("me", "Kim", None)),
            Some(vec![member("ada", "Ada", Some((4, "ben")))]),
        );
        here
    }

    tilo_test_env::scenario! {
        fn a_wave_reaches_this_person_once;

        phase a_new_wave_at_this_person_shows_once;
        // A wave already there when the page arrived is not news; a new one at this person shows once,
        // however often the frame is restated, and a wave at someone else shows nothing here.
        {
            let mut here = HereState::default();
            here.set_members(
                Some(member("me", "Kim", None)),
                Some(vec![waved_ago(
                    "ada",
                    "Ada",
                    4,
                    "me",
                    WAVE_SHOWN_MS + 5_000,
                )]),
            );
            assert!(here.take_waves().is_empty(), "waved long ago on arrival");
            here.set_members(
                Some(member("me", "Kim", None)),
                Some(vec![member("ada", "Ada", Some((5, "me")))]),
            );
            assert_eq!(
                here.take_waves(),
                [WaveFrom {
                    id: "ada".into(),
                    name: "Ada".into()
                }]
            );
            let mut restated = member("ada", "Ada", Some((5, "me")));
            restated.place = Some("2".into());
            here.set_members(Some(member("me", "Kim", None)), Some(vec![restated]));
            assert!(here.take_waves().is_empty(), "the same wave, restated");
            here.set_members(
                Some(member("me", "Kim", None)),
                Some(vec![member("ada", "Ada", Some((6, "ben")))]),
            );
            assert!(here.take_waves().is_empty(), "for someone else");
        }

        phase a_first_wave_from_someone_already_here_shows;
        // Someone here who never waved before: their first wave is news.
        {
            let mut here = HereState::default();
            here.set_members(
                Some(member("me", "Kim", None)),
                Some(vec![member("ada", "Ada", None)]),
            );
            here.set_members(
                Some(member("me", "Kim", None)),
                Some(vec![member("ada", "Ada", Some((1, "me")))]),
            );
            assert_eq!(here.take_waves().len(), 1);
        }

        phase a_late_arrival_with_an_old_wave_hears_nothing;
        // Joining after a wave was waved: the frame carries it, and it is no longer news.
        {
            let mut here = HereState::default();
            here.set_members(
                Some(member("me", "Kim", None)),
                Some(vec![waved_ago("ada", "Ada", 7, "me", WAVE_SHOWN_MS + 1)]),
            );
            assert!(here.take_waves().is_empty(), "an old wave on arrival");
            // Waving again, now, is news all the same.
            here.set_members(
                Some(member("me", "Kim", None)),
                Some(vec![member("ada", "Ada", Some((8, "me")))]),
            );
            assert_eq!(here.take_waves().len(), 1);
        }

        phase a_late_arrival_waving_now_hears_it;
        // Joining while the wave is still within the window the bar shows one: it shows.
        {
            let mut here = HereState::default();
            here.set_members(
                Some(member("me", "Kim", None)),
                Some(vec![waved_ago("ada", "Ada", 3, "me", WAVE_SHOWN_MS - 1_000)]),
            );
            assert_eq!(here.take_waves().len(), 1);
        }

        phase a_wave_at_another_device_of_this_person_reaches_them;
        {
            let mut here = HereState::default();
            let mut own = member("me", "Kim", None);
            own.user = Some("kim-root".into());
            let mut phone = member("me-phone", "Kim", None);
            phone.user = Some("kim-root".into());
            here.set_members(
                Some(own.clone()),
                Some(vec![phone.clone(), member("ada", "Ada", Some((1, "x")))]),
            );
            here.set_members(
                Some(own),
                Some(vec![phone, member("ada", "Ada", Some((2, "me-phone")))]),
            );
            assert_eq!(here.take_waves().len(), 1);
        }

        phase waving_counts_up_and_waits_before_the_same_person_again;
        // Waving puts a new wave on this page's presence, and the same person is waved at again only
        // after a while.
        {
            let mut here = here();
            assert!(here.wave_at("ada", 1_000));
            assert_eq!(
                here.sent_wave(),
                Some(&Wave {
                    seq: 1,
                    target: "ada".into(),
                    sent_ms: 1_000,
                })
            );
            assert!(!here.wave_at("ada", 2_000), "not again so soon");
            assert_eq!(here.waved(2_000), ["ada".to_owned()]);
            assert!(here.wave_at("ada", 1_000 + WAVE_AGAIN_MS));
            assert_eq!(here.sent_wave().map(|wave| wave.seq), Some(2));
            assert!(!here.wave_at("me", 0), "nobody waves at themselves");
        }
    }
}
