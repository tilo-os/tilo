//! What another of the person's devices has in front, offered here to continue: the bar's chip,
//! what pressing it opens on this device, and what putting it away says in the record of the
//! person's devices.
//!
//! The same record carries what each of their devices has in front ([`ContinuityOffer`]): a device
//! writes its own as the window in front moves, and each device reads the newest offer of another
//! of theirs that it has neither taken nor put away. The reading here is that one offer, drawn as
//! `session:continuity`; taking it is one of the resource's own verbs, which answers the record and
//! asks the loop to open the app at the resource it showed, as any other open here is, and putting
//! it away answers the record alone.
//!
//! An offer made to this device alone is a window the person showed or moved here from another of
//! their devices: it draws no chip, and is opened on the pass that reads it, in the workspace and
//! on the screen it names, and answered with whether it opened and why not.

mod page;

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use serde_json::{Map, Value};
use tilo_actions::{ActionAddress, Actor, ApiError, MemberId, ResourceSpec};
use tilo_network_actor::fabric::MediaHandoffFailure;
use tilo_service::{Asked, Question, Service, Started, decode, offer, reading};
use tilo_user_identity::DeviceCert;
use tilo_workspace_service::workspaces::person_workspace::devices::{
    ContinuityOffer, Devices, KeyKind,
};

use crate::followed_resource::{FollowedResource, Sending};
use crate::hosted::MediaOffer;
use crate::i18n::{t, t_args};
use crate::platform::fabric::{
    Continuity, DeviceId, MediaSourceLocator, PersonalFabricAction, PersonalFabricActionEnvelope,
    SharedLink,
};
use crate::platform::notice::Notice;

pub use tilo_device_surfaces::continuity::{ContinuityAction, ContinuityView};

/// The resource another device's offer is published as.
pub const RESOURCE: &str = "session:continuity";

/// How long an offer stands from the front window it names, ms: each change of what is in front
/// renews it, and one a person keeps in front for longer is renewed again before it runs out.
const HOLD_MS: i64 = 60 * 60 * 1_000;

/// How long after it was written an unchanged front window's offer is written again, ms: the
/// device that keeps the app in front goes on offering it, without the record moving as it types.
const RENEW_MS: i64 = 30 * 60 * 1_000;

/// The question's kind, as the person at a locked device is asked whether to continue the session
/// another of their devices handed this one ([`crate::program_asks`]).
pub(crate) const MEDIA_KIND: &str = "devices.continue-media";

/// What that question shows: what another device played, the app that played it, and the device.
#[derive(Debug, serde::Serialize, serde::Deserialize)]
pub(crate) struct ContinueQuestion {
    pub(crate) title: String,
    pub(crate) app: String,
    pub(crate) device: String,
}

/// The prefix the reading names a handed-over session by, as the chip's verbs take or dismiss it.
const MEDIA_PREFIX: &str = "media:";

/// The offer resource's own row, as the session declares it.
#[derive(tilo_resource::Row)]
#[row(kind = "session.continuity", label = "Continuity")]
pub(crate) struct Offer;

/// What another device's offer is published as: its reading and the two verbs that answer it.
#[must_use]
pub fn resource() -> ResourceSpec {
    offer::<ContinuityAction>(
        tilo_resource::LiveRow::typed::<Offer>(RESOURCE, crate::i18n::t("session-continuity"))
            .into_resource(),
    )
}

/// The parts of the front window that may change without the person switching tabs.
/// A page's resource is local to the window. Its address changes independently of it.
#[derive(PartialEq, Eq)]
struct Focus {
    tab: u64,
    app: String,
    resource: String,
    view: String,
    page: Option<String>,
    workspace: String,
}

/// The record of the person's devices, and this device in it, while the person lets apps continue.
#[derive(Clone)]
struct Attached {
    devices: FollowedResource<Devices>,
    /// The person's root key.
    person: [u8; 32],
    /// This device's own key.
    local: [u8; 32],
    continuity: Continuity,
    fabric: Option<SharedLink>,
}

impl Attached {
    fn page_link(&self) -> Option<&SharedLink> {
        self.fabric
            .as_ref()
            .filter(|fabric| fabric.personal_link_ready())
    }

    /// A page needs its source online. Unlike a saved resource it cannot be resolved
    /// from an old copy of the record when that device is gone.
    fn can_continue(&self, offer: &ContinuityOffer) -> bool {
        if offer.tab.is_empty() {
            // An older page app might have offered its local resource as an ordinary
            // app. Opening that would show an unrelated page here.
            return !tilo_desktop_model::window_share::page_window(&offer.app_id);
        }
        let (Some(link), Ok(peer)) = (self.page_link(), DeviceId::new(&offer.from)) else {
            return false;
        };
        offer.resource.is_empty()
            && offer.view.is_empty()
            && (link.online_device_ids().contains(&peer)
                || link.nearby_device_ids().contains(&peer))
    }

    /// Both ends of an offer must still be devices of this person. An old offer does
    /// not survive revocation, and an agent or a script key cannot present a window.
    fn certified_devices(&self, record: &Devices) -> BTreeMap<String, String> {
        record
            .listed_certified_at(&self.person, tilo_clock::unix_now_ns())
            .into_iter()
            .filter(|listed| KeyKind::of(&listed.cert) == KeyKind::Device)
            .map(|listed| (listed.key, listed.device.called(&listed.cert)))
            .collect()
    }
}

/// This device's side of the offers their devices make each other.
#[derive(Default)]
pub(crate) struct Across {
    record: Option<Attached>,
    /// What this device offered last: the front, and when it was written.
    offered: Option<ContinuityOffer>,
    /// Finish a write before sending another, so a quick close or change of profile
    /// cannot be overtaken by the page it is withdrawing.
    writing: Option<Sending>,
    /// The last reading checked for a page a previous session left behind.
    checked: Option<u64>,
    retry_after: i64,
    /// A new page gets a new offer even if its tab is unchanged.
    last_shown_ms: i64,
    /// A page address is requested only on an explicit take. Nothing on the wire
    /// can open a window here without this outstanding request.
    pending: Option<page::Pending>,
    /// The front window this device last looked at.
    looked: Option<Focus>,
    /// The apps the person took here since the loop last opened them.
    asked: Vec<ContinuityOffer>,
    /// A window that could not open leaves the offer available for another try.
    retry: Option<String>,
    /// The windows other devices showed here that this device opened, by the device and the
    /// moment: each is opened once, before the record carries its answer back.
    opened: BTreeSet<(String, i64)>,
    /// The session another of the person's devices handed this one, until they continue or leave
    /// it: what plays there and where, which the lock card and the bar's chip both offer.
    media: Option<Handed>,
    /// The handed-over session the person took here, and the one they left there, for the loop.
    taken_media: Option<MediaOffer>,
    left_media: Option<MediaOffer>,
}

/// A session another of the person's devices handed this one: what it played, where it stopped,
/// and the question a locked device asks about it.
struct Handed {
    offer: MediaOffer,
    /// When it was handed here, ms: the newest offer is the one the chip draws.
    shown_ms: i64,
    /// The question this device's person is asked while the screen is locked, until they answer.
    asking: Option<Asked>,
}

impl Across {
    /// Keep what this device offers in the record of the person's devices followed as `devices`,
    /// as the device `cert` names, while the person's `continuity` lets apps continue.
    pub(crate) fn attach(
        &mut self,
        devices: FollowedResource<Devices>,
        cert: &DeviceCert,
        continuity: Continuity,
        fabric: Option<SharedLink>,
    ) {
        self.record = Some(Attached {
            devices,
            person: cert.user_public_key,
            local: cert.device_public_key,
            continuity,
            fabric,
        });
    }

    /// The record and this device in it, while the person lets apps continue.
    fn attached(&self) -> Option<&Attached> {
        self.record
            .as_ref()
            .filter(|attached| attached.continuity.apps_permitted())
    }

    /// The apps the person took here since this was last taken, for the loop to open.
    fn take_asked(&mut self) -> Vec<ContinuityOffer> {
        std::mem::take(&mut self.asked)
    }

    /// A failed write is tried again from what is in front now. After a restart the
    /// first reading may still carry this device's old page, even with no window open.
    fn ready_to_offer(&mut self, now: i64) -> bool {
        let Some(record) = &self.record else {
            return false;
        };
        if now < self.retry_after {
            return false;
        }
        if let Some(writing) = &self.writing {
            let Some(went) = writing.went() else {
                return false;
            };
            self.writing = None;
            if let Err(error) = went.result() {
                tracing::warn!(%error, "could not update what this device has in front");
                self.checked = None;
                self.offered = None;
                self.looked = None;
                self.retry_after = now.saturating_add(1_000);
                return false;
            }
        }
        let revision = record.devices.revision();
        if self.checked != Some(revision) {
            self.checked = Some(revision);
            let id = tilo_resource::Id::from_raw(hex::encode(record.local));
            if let Some(kept) = record.devices.get().continuity.get(&id)
                && !kept.tab.is_empty()
                && self
                    .offered
                    .as_ref()
                    .is_none_or(|ours| ours.shown_ms < kept.shown_ms)
            {
                self.offered = Some(kept.clone());
                self.looked = None;
            }
        }
        true
    }

    /// Offer what the person has in front. A change of focus between windows showing
    /// the very same resource is no new offer.
    fn offer(&mut self, mut offer: ContinuityOffer, now_ms: i64) {
        let Some(attached) = self.attached().cloned() else {
            return;
        };
        offer.from = hex::encode(attached.local);
        if let Some(earlier) = &self.offered {
            offer.shown_ms = earlier.shown_ms;
            offer.until_ms = earlier.until_ms;
            if offer.tab.is_empty()
                && earlier == &offer
                && now_ms.saturating_sub(earlier.shown_ms) < RENEW_MS
            {
                return;
            }
        }
        offer.shown_ms = now_ms.max(offer.shown_ms.max(self.last_shown_ms).saturating_add(1));
        self.last_shown_ms = offer.shown_ms;
        offer.until_ms = offer.shown_ms.saturating_add(HOLD_MS);
        self.writing = Some(
            attached
                .devices
                .send(&[Devices::offering_continuity(&offer)]),
        );
        self.offered = Some(offer);
    }

    /// A page no longer in front — closed, made private, or replaced by a placeholder —
    /// must not remain available, even when the person turns continuity off.
    fn withdraw_page(&mut self) {
        if let Some(offer) = self.offered.take_if(|offer| !offer.tab.is_empty())
            && let Some(record) = &self.record
        {
            self.writing = Some(
                record
                    .devices
                    .send(&[Devices::withdrawing_page(&offer.from, offer.shown_ms)]),
            );
        }
    }

    /// The newest offer another of the person's devices makes that this device has neither taken
    /// nor put away, and when it stops standing: what the bar's chip draws, and `None` while there
    /// is nothing to continue. A session handed over is one of those offers, carrying
    /// `now_playing`'s state; the newest of them is the one the chip shows.
    fn showing(&self, now_ms: i64) -> (ContinuityView, Option<i64>) {
        match (self.record_showing(now_ms), self.media_showing(now_ms)) {
            (Some((record, until, shown)), Some((media, media_until, media_shown))) => {
                if media_shown > shown {
                    (media, Some(media_until))
                } else {
                    (record, Some(until))
                }
            }
            (Some((record, until, _)), None) => (record, Some(until)),
            (None, Some((media, until, _))) => (media, Some(until)),
            (None, None) => (ContinuityView::default(), None),
        }
    }

    /// The newest app offer in the record another device made, while the person lets apps continue.
    fn record_showing(&self, now_ms: i64) -> Option<(ContinuityView, i64, i64)> {
        let attached = self.attached()?;
        let local = hex::encode(attached.local);
        let record = attached.devices.get();
        let labels = attached.certified_devices(&record);
        if !labels.contains_key(&local) {
            return None;
        }
        let mut best: Option<(&str, &ContinuityOffer)> = None;
        for (id, kept) in record.continuity.iter() {
            let from = id.as_str();
            // An offer made to one device is a window shown there, never a chip.
            if from == local
                || kept.from != from
                || !kept.to.is_empty()
                || !labels.contains_key(from)
                || !attached.can_continue(kept)
                || !kept.shown_at(now_ms)
            {
                continue;
            }
            if kept.answer_of(&local).is_some() {
                continue;
            }
            if best.is_none_or(|(_, offer)| kept.shown_ms > offer.shown_ms) {
                best = Some((from, kept));
            }
        }
        let (from, kept) = best?;
        Some((
            ContinuityView {
                offer: offer_id(from, kept.shown_ms),
                app: kept.app_name.clone(),
                app_id: kept.app_id.clone(),
                device: labels.get(from).cloned().unwrap_or_default(),
                resource: kept.resource.clone(),
                view: kept.view.clone(),
                tab: kept.tab.clone(),
                workspace: kept.workspace.clone(),
                source: if kept.tab.is_empty() {
                    String::new()
                } else {
                    from.to_owned()
                },
            },
            kept.until_ms,
            kept.shown_ms,
        ))
    }

    /// The session another device handed this one, while the person lets what plays continue.
    fn media_showing(&self, now_ms: i64) -> Option<(ContinuityView, i64, i64)> {
        let attached = self.record.as_ref()?;
        if !attached.continuity.media_permitted() {
            return None;
        }
        let handed = self.media.as_ref()?;
        let until = handed.shown_ms.saturating_add(HOLD_MS);
        (now_ms < until).then(|| {
            (
                ContinuityView {
                    offer: format!("{MEDIA_PREFIX}{}", handed.offer.request_id),
                    app: handed.offer.title.clone(),
                    app_id: handed.offer.package_id.clone(),
                    device: handed.offer.source_label.clone(),
                    ..ContinuityView::default()
                },
                until,
                handed.shown_ms,
            )
        })
    }

    /// The windows another device of the person's showed on this one that it has not opened yet,
    /// each once. Shown whether or not the person lets apps continue: they asked for each.
    fn shown_here(&mut self, now_ms: i64) -> Vec<ContinuityOffer> {
        let Some(attached) = self.record.as_ref() else {
            return Vec::new();
        };
        let local = hex::encode(attached.local);
        // The record keeps only offers its own devices made.
        attached
            .devices
            .get()
            .continuity
            .iter()
            // A call handed here is asked about first ([`crate::call_move`]), never opened.
            .filter(|(_, kept)| {
                kept.to == local
                    && kept.tab.is_empty()
                    && !kept.call.is_call()
                    && kept.shown_at(now_ms)
                    && kept.answer_of(&local).is_none()
            })
            .map(|(_, kept)| kept.clone())
            .filter(|kept| self.opened.insert((kept.from.clone(), kept.shown_ms)))
            .collect()
    }

    /// Say in the record that this device took the offer `from` made at `at_ms`, or did not, and
    /// why not where it could not open it.
    fn answer(&self, from: &str, at_ms: i64, taken: bool, reason: Option<&str>) {
        let Some(attached) = self.record.as_ref() else {
            return;
        };
        let answering = Devices::answering_continuity(from, at_ms, &attached.local, taken, reason);
        attached.devices.invoke_unwaited(&answering, |made| {
            if let Err(error) = made {
                tracing::warn!(%error, "an answer to an offer was not kept in the record");
            }
        });
    }

    /// The offer `id` names, as the record says it: the device that made it and the offer itself,
    /// while it is one this device may take or put away.
    fn offered_as(&self, id: &str, now_ms: i64) -> Option<(String, ContinuityOffer)> {
        let attached = self.attached()?;
        let local = hex::encode(attached.local);
        let (from, at_ms) = split_id(id)?;
        let record = attached.devices.get();
        let known = attached.certified_devices(&record);
        let kept = record
            .continuity
            .get(&tilo_resource::Id::from_raw(from.clone()))?;
        if from == local
            || kept.from != from
            || !kept.to.is_empty()
            || !known.contains_key(&local)
            || !known.contains_key(&from)
            || !attached.can_continue(kept)
            || kept.shown_ms != at_ms
            || !kept.shown_at(now_ms)
            || kept.answer_of(&local).is_some()
        {
            return None;
        }
        Some((from, kept.clone()))
    }

    /// Take in the session `envelope` hands this device: it becomes the offer the bar's chip and
    /// the lock card show, and one no app here opens is refused to the sending device and said. A
    /// hand-over only asks its person when they are not at this device: with the screen locked the
    /// question is raised as an asked record, so a device nobody is looking at opens nothing on its
    /// own.
    pub(crate) fn receive_media(
        &mut self,
        shared: &crate::Shared,
        fabric: &SharedLink,
        envelope: &PersonalFabricActionEnvelope,
        locked: bool,
    ) {
        let PersonalFabricAction::ResumeMedia {
            session_id,
            app_id,
            workspace_id,
            title,
            locator,
            position_ms,
            resume_playing,
            ..
        } = &envelope.action
        else {
            return;
        };
        let peer = envelope.source.as_str().to_owned();
        // What continues on this device follows the same switch as what leaves it.
        if fabric.require_media().is_err() {
            refuse(
                fabric,
                &peer,
                envelope.request_id,
                session_id,
                MediaHandoffFailure::DestinationUnavailable,
            );
            return;
        }
        let device = label(fabric, &envelope.source);
        // A hand-over carries a source this device opens itself: a stream, or a file a workspace of
        // the person's holds. What the sending app keeps as its own resource is the app's to
        // resolve here, which a source that names a playhead is not.
        let Some(source) = openable_source(locator) else {
            refuse(
                fabric,
                &peer,
                envelope.request_id,
                session_id,
                MediaHandoffFailure::OpenFailed,
            );
            notice(shared, title, &device);
            return;
        };
        let offer = MediaOffer {
            request_id: hex::encode(envelope.request_id),
            package_id: app_id.clone(),
            workspace: workspace_id.clone(),
            session: session_id.clone(),
            peer: peer.clone(),
            title: title.clone(),
            source_label: device.clone(),
            source,
            position_ms: u64_to_f64(*position_ms),
            playing: *resume_playing,
        };
        // The app that played it is what plays it here too: a hand-over no app of this device opens
        // is refused before it is offered.
        if !can_play(&shared.lists.latest(), &offer) {
            refuse(
                fabric,
                &peer,
                envelope.request_id,
                session_id,
                MediaHandoffFailure::OpenFailed,
            );
            notice(shared, title, &device);
            return;
        }
        *shared.handoff.borrow_mut() = Some(offer.clone());
        // Nobody is at a locked device to press the chip: its person is asked, and answers when
        // they are back.
        let asking = locked.then(|| {
            shared.asker.ask(Question {
                handle: format!("{MEDIA_KIND}:{}", offer.request_id),
                kind: MEDIA_KIND.to_owned(),
                app_id: None,
                label: offer.title.clone(),
                details: serde_json::to_value(ContinueQuestion {
                    title: offer.title.clone(),
                    app: offer.package_id.clone(),
                    device: offer.source_label.clone(),
                })
                .unwrap_or_default(),
            })
        });
        self.media = Some(Handed {
            offer,
            shown_ms: now_ms(),
            asking,
        });
    }

    /// Follow the question a locked device asked: a yes hands the session to the loop to continue
    /// here, a no hands it over to leave there. An offer the chip already answered takes its
    /// question with it.
    pub(crate) fn pump_media(&mut self) {
        let Some(handed) = self.media.as_mut() else {
            return;
        };
        let Some(asked) = handed.asking.as_mut() else {
            return;
        };
        let mut context = std::task::Context::from_waker(std::task::Waker::noop());
        let answered = match std::pin::Pin::new(asked).poll(&mut context) {
            std::task::Poll::Ready(answer) => Some(answer.is_some()),
            std::task::Poll::Pending => None,
        };
        let Some(yes) = answered else {
            return;
        };
        if let Some(handed) = self.media.take() {
            if yes {
                self.taken_media = Some(handed.offer);
            } else {
                self.left_media = Some(handed.offer);
            }
        }
    }

    /// The person took the handed-over session `id` names here: what the loop continues.
    fn take_media(&mut self, id: &str) -> bool {
        if !self.names_media(id) {
            return false;
        }
        if let Some(handed) = self.media.take() {
            self.taken_media = Some(handed.offer);
        }
        true
    }

    /// The person left the handed-over session `id` names there: what the loop refuses.
    fn leave_media(&mut self, id: &str) -> bool {
        if !self.names_media(id) {
            return false;
        }
        if let Some(handed) = self.media.take() {
            self.left_media = Some(handed.offer);
        }
        true
    }

    /// Whether `id` names the handed-over session this device holds now.
    fn names_media(&self, id: &str) -> bool {
        self.media
            .as_ref()
            .is_some_and(|handed| id == format!("{MEDIA_PREFIX}{}", handed.offer.request_id))
    }

    /// The handed-over session the person took here, for the loop.
    pub(crate) fn take_taken_media(&mut self) -> Option<MediaOffer> {
        self.taken_media.take()
    }

    /// The handed-over session the person left there, for the loop.
    pub(crate) fn take_left_media(&mut self) -> Option<MediaOffer> {
        self.left_media.take()
    }
}

/// Now, in ms since the epoch, as the record of the person's devices keeps times.
fn now_ms() -> i64 {
    i64::try_from(tilo_clock::unix_now_ms()).unwrap_or(i64::MAX)
}

/// The id an offer is named by: the device that made it, and the moment its front changed.
fn offer_id(from: &str, at_ms: i64) -> String {
    format!("{from}:{at_ms}")
}

/// The device and moment an offer's id names.
fn split_id(id: &str) -> Option<(String, i64)> {
    let (from, at) = id.rsplit_once(':')?;
    Some((from.to_owned(), at.parse().ok()?))
}

/// The session reaching the record of the person's devices: what this device has in front, offered
/// there, and what their other devices offer here.
pub(crate) type Shared = Rc<RefCell<Across>>;

/// The offer as the session publishes it: read from the record each time it moves, and answered
/// through the resource's own verbs.
pub(crate) struct Served {
    across: Shared,
    /// The reading as last published.
    published: ContinuityView,
    /// The record's revision the reading was read at.
    read: Option<(u64, Option<u64>)>,
    /// When the published offer stops standing, ms; `None` while it shows nothing.
    until_ms: Option<i64>,
    /// The offer the person answered here since it was published: the chip goes at once, before
    /// the record carries the answer back.
    answered: Option<String>,
}

impl Served {
    pub(crate) fn new(across: Shared) -> Self {
        Self {
            across,
            published: ContinuityView::default(),
            read: None,
            until_ms: None,
            answered: None,
        }
    }

    /// The offer the person takes or puts away, as the reading names it.
    fn answering(&self, id: &str) -> Result<(String, ContinuityOffer), ApiError> {
        let across = self.across.borrow();
        across
            .offered_as(id, now_ms())
            .filter(|_| self.answered.as_deref() != Some(id))
            .ok_or_else(|| ApiError::Unavailable {
                code: "no-offer".to_owned(),
                reason: "that device offers nothing to continue now".to_owned(),
            })
    }

    /// Say in the record that the person took the offer `from` made here, or put it away here.
    fn answer(&self, from: &str, at_ms: i64, taken: bool) -> Result<(), ApiError> {
        let across = self.across.borrow();
        if across.attached().is_none() {
            return Err(ApiError::Unavailable {
                code: "no-record".to_owned(),
                reason: "this device reaches none of your other devices".to_owned(),
            });
        }
        across.answer(from, at_ms, taken, None);
        Ok(())
    }
}

impl Service for Served {
    fn resources(&self) -> Vec<ResourceSpec> {
        vec![resource()]
    }

    fn read(&self, resource: &str) -> Option<Value> {
        (resource == RESOURCE).then(|| reading(&self.published))
    }

    fn invoke(
        &mut self,
        resource: &str,
        action: &str,
        arguments: &Map<String, Value>,
    ) -> Result<Started, ApiError> {
        let address = ActionAddress::new(resource, action);
        if resource != RESOURCE {
            return Err(ApiError::Unknown(address));
        }
        match decode::<ContinuityAction>(&self.resources(), resource, action, arguments)? {
            ContinuityAction::Take { offer } => {
                // A session another device handed this one is continued by the loop, as the app
                // offers in the record are opened by it; the chip goes at once either way.
                if !self.across.borrow_mut().take_media(&offer) {
                    let (from, kept) = self.answering(&offer)?;
                    if kept.tab.is_empty() {
                        self.answer(&from, kept.shown_ms, true)?;
                    }
                    self.across.borrow_mut().asked.push(kept);
                }
                self.answered = Some(offer);
                self.read = None;
            }
            ContinuityAction::Dismiss { offer } => {
                if !self.across.borrow_mut().leave_media(&offer) {
                    let (from, kept) = self.answering(&offer)?;
                    self.answer(&from, kept.shown_ms, false)?;
                }
                self.answered = Some(offer);
                self.read = None;
            }
        }
        Ok(Started::Done(tilo_actions::ActionOutput::default()))
    }

    fn wakes_in(&self) -> Option<std::time::Duration> {
        let across = self.across.borrow();
        let now = now_ms();
        let until = |at: i64| {
            std::time::Duration::from_millis(
                u64::try_from(at.saturating_sub(now)).unwrap_or_default(),
            )
        };
        [
            across.pending.as_ref().map(page::Pending::remaining),
            self.until_ms.map(until),
            (across.retry_after > now).then(|| until(across.retry_after)),
            across
                .offered
                .as_ref()
                .filter(|offer| !offer.tab.is_empty())
                .map(|offer| offer.shown_ms.saturating_add(RENEW_MS))
                .filter(|renew| *renew > now)
                .map(until),
        ]
        .into_iter()
        .flatten()
        .min()
    }

    fn poll(&mut self) -> bool {
        let now = now_ms();
        let expired = self.until_ms.is_some_and(|until| now >= until);
        if let Some(offer) = self.across.borrow_mut().retry.take()
            && self.answered.as_ref() == Some(&offer)
        {
            self.answered = None;
            self.read = None;
        }
        let across = self.across.borrow();
        let revision = across.attached().map(|attached| {
            (
                attached.devices.revision(),
                attached.page_link().map(|link| link.revision()),
            )
        });
        if self.read == revision && !expired {
            return false;
        }
        self.read = revision;
        let (mut showing, until) = across.showing(now);
        // What the person answered here goes at once: the record carries the answer a pass or two
        // later, and the chip is never put to them twice.
        if !showing.offer.is_empty() && Some(showing.offer.as_str()) == self.answered.as_deref() {
            showing = ContinuityView::default();
        } else {
            self.answered = None;
        }
        self.until_ms = until;
        if self.published == showing {
            return false;
        }
        self.published = showing;
        true
    }
}

impl crate::Shared {
    /// Offer what this device has in front to the person's other devices, through the record of
    /// them, when the front window or the resource it shows moved: the app, the resource and the
    /// view it shows it through.
    pub(crate) fn offer_front(&self) {
        // The record holds one offer of this device's: while it hands a call to another device,
        // the front window does not replace it.
        if self.call_move.borrow().moving().is_some() {
            return;
        }
        let mut across = self.continuity.borrow_mut();
        let now = now_ms();
        if !across.ready_to_offer(now) {
            return;
        }
        let Some(focus) = across.attached().and_then(|attached| {
            let mut focus = self.continuable_front()?;
            if attached.page_link().is_none() {
                focus.page = None;
            }
            Some(focus)
        }) else {
            across.looked = None;
            across.withdraw_page();
            return;
        };
        if across.looked.as_ref() == Some(&focus)
            && across
                .offered
                .as_ref()
                .is_none_or(|offer| now.saturating_sub(offer.shown_ms) < RENEW_MS)
        {
            return;
        }
        let offer = self.front_offer(&focus);
        across.looked = Some(focus);
        if let Some(offer) = offer {
            across.offer(offer, now);
        } else {
            across.withdraw_page();
        }
    }

    /// The keyboard can be on another device's tab. Never send a placeholder or a live
    /// mirror back as this device's own activity.
    fn continuable_front(&self) -> Option<Focus> {
        use tilo_desktop_model::TileContent;
        let tab = self.tab_in_front()?;
        self.handle.read(|tree| {
            let (workspace, window) = tree.workspaces.iter().find_map(|workspace| {
                workspace
                    .tabs()
                    .find(|window| window.id == tab)
                    .map(|window| (workspace, window))
            })?;
            let app_id = match &window.tile {
                TileContent::HostedWindow { host, app_id, .. } => {
                    let here = self.handle.this_device();
                    if here.is_empty() || !host.eq_ignore_ascii_case(&here) {
                        return None;
                    }
                    app_id
                }
                TileContent::Foreign { app_id, .. } | TileContent::LocalApp { app_id, .. } => {
                    app_id
                }
                TileContent::AppPlaceholder { .. } | TileContent::Stub { .. } => return None,
            };
            if app_id.is_empty() || self.handle.withholds_share(tab, app_id) {
                return None;
            }
            // An app can publish its first address before the shell maps its window.
            // Once mapped it becomes a new focus, even when the tab did not change.
            let page = match window.tile {
                TileContent::Foreign { .. } if !workspace.policy.workspace.is_empty() => {
                    self.handle.bar_offer(tab).and_then(|offer| offer.page)
                }
                _ => None,
            };
            Some(Focus {
                tab,
                app: tilo_desktop_model::apps::canonical_app_id(&window.tile)?.into(),
                resource: self.handle.window_resource(tab).unwrap_or_default(),
                view: window.view.clone(),
                page,
                workspace: workspace.id().to_string(),
            })
        })
    }

    /// Only a mapped window declared by an installed page application can offer a web
    /// address. Its resource, view and window title are never handed over.
    fn front_offer(&self, focus: &Focus) -> Option<ContinuityOffer> {
        let mut offer = ContinuityOffer {
            app_name: crate::app_names::app_name(&focus.app),
            app_id: focus.app.clone(),
            ..ContinuityOffer::default()
        };
        let mut shares = self.window_shares.borrow_mut();
        if shares.page_window(&offer.app_id) {
            if !shares.declares_page(&offer.app_id) {
                return None;
            }
            // Only the tab is written. The exact address stays in the local window until
            // the other device asks for this offer on the person's authenticated link.
            tilo_net::page_to_continue(focus.page.as_deref()?)?;
            offer.tab = focus.tab.to_string();
            offer.workspace.clone_from(&focus.workspace);
        } else {
            offer.resource.clone_from(&focus.resource);
            if !offer.resource.is_empty() {
                offer.view.clone_from(&focus.view);
            }
        }
        Some(offer)
    }

    /// The window in front: the one the keyboard is in, when a window holds it. A shell that
    /// draws its windows itself (the tilolang shell) holds the keyboard, and the window in front
    /// there is the one the layout's own record says the person brought forward
    /// ([`tilo_session_core::layout::Layout::tab_in_front`]).
    fn tab_in_front(&self) -> Option<u64> {
        self.desktop
            .with_policy(|policy| policy.focused_tab())
            .or_else(|| self.layout.borrow().tab_in_front())
    }

    /// The app this device has in front, as a remote use names it: the app, the workspace its
    /// window is in, the window, and the app's name.
    pub(crate) fn remote_front(&self) -> Option<crate::remote_use::Front> {
        let key = self.tab_in_front()?.to_string();
        let reading = self.layout.borrow().reading();
        let place = reading.places.into_iter().find(|place| place.key == key)?;
        let workspace = reading
            .strips
            .into_iter()
            .find(|strip| strip.key == place.strip)?
            .workspace;
        (!place.shows.is_empty()).then(|| crate::remote_use::Front {
            name: crate::app_names::app_name(&place.shows),
            app: place.shows,
            workspace,
            session: place.key,
        })
    }

    /// Open here what the person took from another of their devices: the app at the resource it
    /// showed there, through the view it showed it through, or the app alone when it showed none.
    /// A window another device showed here opens without asking, and the record hears whether it
    /// opened, and why not.
    pub(crate) fn carry_out_continuity(&self) {
        // A question a locked screen asked about a session another device handed here, and what the
        // person answered at the chip: continued here, or left there.
        let (continued, left) = {
            let mut across = self.continuity.borrow_mut();
            across.pump_media();
            (across.take_taken_media(), across.take_left_media())
        };
        if let Some(offer) = continued
            && let Err(error) = self.continue_media(&offer)
        {
            let words = media_failed(&offer, &error);
            self.refuse_media(&offer, MediaHandoffFailure::OpenFailed, Some(words));
        }
        if let Some(offer) = left {
            self.refuse_media(&offer, MediaHandoffFailure::Cancelled, None);
        }
        self.expire_page_request();
        let takes = self.continuity.borrow_mut().take_asked();
        let shown = self.continuity.borrow_mut().shown_here(now_ms());
        for take in takes.into_iter().chain(shown) {
            if !take.tab.is_empty() {
                self.request_page(take);
                continue;
            }
            if !take.to.is_empty() {
                if self.window_shares.borrow_mut().page_window(&take.app_id) {
                    self.continuity.borrow().answer(
                        &take.from,
                        take.shown_ms,
                        false,
                        Some(&t("window-move-reason-page")),
                    );
                    continue;
                }
                self.go_to(&take);
            }
            let (address, arguments) = if take.resource.is_empty() {
                let mut arguments = Map::new();
                arguments.insert("app".into(), take.app_id.clone().into());
                (
                    ActionAddress::new(
                        tilo_session_core::desktop::verbs::CHROME_RESOURCE,
                        "open-app",
                    ),
                    arguments,
                )
            } else {
                let mut arguments = Map::new();
                arguments.insert("resource".into(), take.resource.into());
                if !take.view.is_empty() {
                    arguments.insert("view".into(), take.view.into());
                }
                (
                    ActionAddress::new(tilo_session_core::layout::RESOURCE, "open"),
                    arguments,
                )
            };
            let actor = Actor::from(MemberId::person(self.person.clone()));
            let opened = self.published.invoke_as(
                &actor,
                &address,
                &arguments,
                &mut tilo_session_core::surfaces::Look::none(),
            );
            if let Err(error) = &opened {
                tracing::warn!(%error, %take.app_id, "taking an offer opened nothing");
            }
            if !take.to.is_empty() {
                let why = opened.is_err().then(|| self.not_opened(&take.app_id));
                self.continuity.borrow().answer(
                    &take.from,
                    take.shown_ms,
                    why.is_none(),
                    why.as_deref(),
                );
            }
        }
    }

    /// Bring forward where a window shown here from another device opens: the workspace it was in
    /// when this device holds it, and the screen of this device it names.
    fn go_to(&self, offer: &ContinuityOffer) {
        if let Some(workspace) = tilo_desktop_model::WorkspaceId::parse(&offer.workspace)
            && self
                .handle
                .read(|tree| tree.workspaces.iter().any(|held| held.id() == workspace))
        {
            let _ = self
                .handle
                .dispatch(tilo_session_core::desktop::navigation::Verb::Chrome(
                    tilo_session_core::desktop::navigation::ChromeEffect::SwitchWorkspace {
                        workspace: Some(workspace.to_string()),
                        delta: None,
                    },
                ));
        }
        let Some(devices) = self.owner_devices.as_ref() else {
            return;
        };
        let record = devices.devices();
        let screen = record
            .devices
            .get(&tilo_resource::Id::from_raw(devices.who().1))
            .and_then(|device| device.facts.get(crate::shared_displays::DISPLAYS))
            .and_then(|value| crate::shared_displays::decoded(value))
            .and_then(|shown| shown.into_iter().find(|screen| screen.id == offer.output));
        if let Some(display) = screen.and_then(|screen| {
            self.handle
                .display_at_origin(f64::from(screen.x), f64::from(screen.y))
        }) {
            self.handle.focus_display(display);
        }
    }

    /// Why the app `app` shown here from another device did not open: it is not installed here,
    /// or it did not start.
    fn not_opened(&self, app: &str) -> String {
        if app_catalogue::apps::read_one_from_env(app)
            .ok()
            .flatten()
            .is_some()
        {
            return crate::i18n::t("window-move-reason-no-start");
        }
        let device = self
            .owner_devices
            .as_ref()
            .map(|devices| devices.cert().device_label.clone())
            .unwrap_or_default();
        crate::i18n::t_args(
            "window-move-reason-not-installed",
            &[
                ("app", crate::app_names::app_name(app).into()),
                ("device", device.into()),
            ],
        )
    }

    /// Continue `offer`, the session another of the person's devices handed this one: open the app
    /// that played it on the source it played, ask the audio service to drive its player to the
    /// playhead, and tell the sending device it continued.
    fn continue_media(&self, offer: &MediaOffer) -> Result<(), String> {
        let open = match &offer.source {
            media::handoff::HandoffSource::RemoteStream { url } => {
                tilo_app_launch::Open::Uri(url.clone())
            }
            media::handoff::HandoffSource::LocalFile { path } => {
                tilo_app_launch::Open::File(path.clone())
            }
            // A workspace path is a file of the workspace on this device.
            media::handoff::HandoffSource::Workspace { path } => {
                tilo_app_launch::Open::File(media::Source::workspace_root().join(path))
            }
            media::handoff::HandoffSource::AppResource { .. } => {
                return Err(t("session-media-gone"));
            }
        };
        let mut arguments = Map::new();
        arguments.insert("request".into(), offer.request_id.clone().into());
        arguments.insert("app".into(), offer.package_id.clone().into());
        arguments.insert("position_ms".into(), u64_of(offer.position_ms).into());
        arguments.insert("playing".into(), offer.playing.into());
        match &offer.source {
            media::handoff::HandoffSource::RemoteStream { url } => {
                arguments.insert("url".into(), url.clone().into());
            }
            media::handoff::HandoffSource::LocalFile { path } => {
                arguments.insert("path".into(), path.to_string_lossy().into_owned().into());
            }
            media::handoff::HandoffSource::Workspace { path } => {
                arguments.insert(
                    "path".into(),
                    media::Source::workspace_root()
                        .join(path)
                        .to_string_lossy()
                        .into_owned()
                        .into(),
                );
            }
            media::handoff::HandoffSource::AppResource { .. } => {
                return Err(t("session-media-gone"));
            }
        }
        // The app starts on the source first, so the player the audio service drives is there; a
        // device that holds no way to start apps still resumes an app that is already running.
        if let Some(apps) = &self.launch {
            let launch = tilo_app_launch::Launch::Package {
                app: offer.package_id.clone(),
                open: Some(open),
            };
            if let Err(error) = apps.start(&launch, &apps.workspace_named(&offer.workspace)) {
                tracing::warn!(%error, app = %offer.package_id, "the app a hand-over named did not start");
            }
        }
        match self
            .services
            .borrow_mut()
            .invoke(crate::MEDIA, "resume", &arguments)
        {
            Some(Ok(_)) => {}
            Some(Err(error)) => return Err(format!("{error}")),
            None => return Err(t("session-media-no-player")),
        }
        *self.handoff.borrow_mut() = None;
        if let Some(fabric) = &self.fabric
            && let Ok(peer) = DeviceId::new(offer.peer.clone())
        {
            let _ = tilo_failure::ignored!(
                "the sending device's own reading is what its press answers; a session continued here plays whether or not it heard",
                fabric.try_send_personal_fabric_action(
                    &peer,
                    PersonalFabricAction::MediaAccepted {
                        request_id: request_of(offer),
                        session_id: offer.session.clone(),
                    },
                )
            );
        }
        Ok(())
    }

    /// Refuse `offer` to the sending device, saying `words` when the person should know why.
    fn refuse_media(
        &self,
        offer: &MediaOffer,
        failure: MediaHandoffFailure,
        words: Option<(String, String)>,
    ) {
        *self.handoff.borrow_mut() = None;
        if let Some(fabric) = &self.fabric {
            refuse(
                fabric,
                &offer.peer,
                request_of(offer),
                &offer.session,
                failure,
            );
        }
        if let Some((title, body)) = words {
            tell(self, title, body);
        }
    }
}

/// What the person is told when no app here opens what another device played.
fn notice(shared: &crate::Shared, media: &str, device: &str) {
    tell(
        shared,
        t("session-media-no-app-title"),
        t_args(
            "session-media-no-app-body",
            &[
                ("media", media.to_owned().into()),
                ("device", device.to_owned().into()),
            ],
        ),
    );
}

/// What the person is told when a hand-over could not continue here.
fn media_failed(offer: &MediaOffer, error: &str) -> (String, String) {
    (
        t_args(
            "session-media-failed-title",
            &[("media", offer.title.clone().into())],
        ),
        t_args(
            "session-media-failed-body",
            &[
                ("app", offer.package_id.clone().into()),
                ("error", error.to_owned().into()),
            ],
        ),
    )
}

/// Tell the person something their devices did, from the Devices section's own name.
fn tell(shared: &crate::Shared, title: String, body: String) {
    shared
        .notifications
        .borrow()
        .tell(&Notice::new(t("session-devices"), 1, title, body));
}

/// Whether `app` opens a source of this kind as its own: a link of its scheme, or a file of its
/// extension, which the device's lists say it declared.
fn can_play(lists: &crate::lists::AppLists, offer: &MediaOffer) -> bool {
    let kind = match &offer.source {
        media::handoff::HandoffSource::RemoteStream { url } => {
            let Some((scheme, _)) = url.split_once(':') else {
                return false;
            };
            desktop_policy::ResourceKind::scheme(scheme).ok()
        }
        media::handoff::HandoffSource::LocalFile { path }
        | media::handoff::HandoffSource::Workspace { path } => path
            .extension()
            .and_then(std::ffi::OsStr::to_str)
            .and_then(|extension| desktop_policy::ResourceKind::extension(extension).ok()),
        media::handoff::HandoffSource::AppResource { .. } => None,
    };
    let Some(kind) = kind else {
        return false;
    };
    lists.candidates.iter().any(|candidate| {
        candidate.package_id == offer.package_id && candidate.resources.contains(&kind)
    })
}

/// The source `locator` names here, when this device opens it as it is.
fn openable_source(locator: &MediaSourceLocator) -> Option<media::handoff::HandoffSource> {
    match locator {
        MediaSourceLocator::RemoteStream { url } => {
            Some(media::handoff::HandoffSource::RemoteStream { url: url.clone() })
        }
        MediaSourceLocator::Workspace { path } => Some(media::handoff::HandoffSource::Workspace {
            path: std::path::PathBuf::from(path.as_str()),
        }),
        MediaSourceLocator::RetiredPersonalTransfer { .. }
        | MediaSourceLocator::AppResource { .. } => None,
    }
}

/// What the person calls `device`, as the Devices section lists it.
fn label(fabric: &SharedLink, device: &DeviceId) -> String {
    fabric.known().devices().get(device).map_or_else(
        || device.as_str().to_owned(),
        |known| known.about.label.clone(),
    )
}

/// The 16 bytes `offer` names its hand-over by: what this session put there when it offered it.
fn request_of(offer: &MediaOffer) -> [u8; 16] {
    let bytes = tilo_failure::ignored!(
        "the request id is 32 hex digits this session wrote",
        hex::decode(&offer.request_id).ok()
    );
    bytes
        .and_then(|bytes| <[u8; 16]>::try_from(bytes).ok())
        .unwrap_or_default()
}

/// Refuse `request` to `peer`: why the sending device's press did nothing.
fn refuse(
    fabric: &SharedLink,
    peer: &str,
    request: [u8; 16],
    session_id: &str,
    failure: MediaHandoffFailure,
) {
    let Ok(peer) = DeviceId::new(peer.to_owned()) else {
        return;
    };
    let _ = tilo_failure::ignored!(
        "the sending device's own reading is what its press answers",
        fabric.try_send_personal_fabric_action(
            &peer,
            PersonalFabricAction::MediaRejected {
                request_id: request,
                session_id: session_id.to_owned(),
                failure,
            },
        )
    );
}

/// `value` as the offer holds a playhead.
#[allow(
    clippy::cast_precision_loss,
    reason = "a playhead in milliseconds needs no more than f64's 52-bit mantissa"
)]
fn u64_to_f64(value: u64) -> f64 {
    value as f64
}

/// `value`, an offer's playhead, as whole milliseconds the audio service resumes at.
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a playhead the audio service handed over is never negative nor past u64"
)]
fn u64_of(value: f64) -> u64 {
    value.max(0.0) as u64
}
