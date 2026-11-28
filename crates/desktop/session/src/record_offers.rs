//! Records offered to a workspace by someone who may not write them there.
//!
//! A person who moves or copies a window's record into a workspace they may only read is offered
//! to ask its owner instead ([`crate::window_move`]): the record goes, as it stands, into the
//! workspace's record of what its members asked it to take in
//! ([`tilo_workspace_service::workspaces::record_offers`]). This is both ends of that ask, on
//! every device of every member.
//!
//! Whoever may answer it is asked with the system's own question, Accept or Decline. Accept takes
//! the record in through the store, as their own write there, with its history and undo; Decline
//! says so in the ask. The one who asked takes each answered ask out again, which is when a move
//! that was taken in leaves the workspace it came from, and is told how it was answered.
//!
//! Nothing here waits on the device's daemon on the session's own thread.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tilo_desktop_model::Layout;
use tilo_service::{Asked, Question};
use tilo_workspace_service::workspaces::record_offers::{
    self, ACCEPTED, APP, Answered, DECLINED, RecordOffer, RecordOffers,
};

use crate::followed_resource::FollowedResource;
use crate::i18n::{t, t_args};
use crate::platform::notice::{Notice, Notices};
use crate::window_transfer::{self, Fault};

/// The question's kind, as whoever may take an offered record in is asked it
/// ([`crate::program_asks`]).
pub(crate) const KIND: &str = "workspace.take-offered";

/// How long the one who asked waits between tries to take an answered ask out: a move taken in
/// leaves where it came from only once the record reached this device.
const SETTLE_AGAIN: Duration = Duration::from_secs(5);

/// How many times they try before a later pass tries again.
const SETTLE_TRIES: u32 = 24;

/// What the question shows: who offers what, from where, into which workspace, and whether it
/// stays where it is.
#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct TakeQuestion {
    pub(crate) who: String,
    pub(crate) title: String,
    pub(crate) from: String,
    pub(crate) workspace: String,
    pub(crate) keep: bool,
}

/// An ask, by its workspace and its id.
type Key = (String, String);

/// What taking a record in or an ask out came to, off the loop.
type Step = Receiver<Result<(), Fault>>;

/// The asks of every workspace this person is in, as this device takes them further.
pub(crate) struct Offers {
    /// Where the person is told how an ask went.
    notices: Rc<dyn Notices>,
    wake: tilo_service::Wake,
    /// Each workspace's record of asks, followed here.
    open: RefCell<BTreeMap<String, FollowedResource<RecordOffers>>>,
    /// The asks this device asked its person about, once each.
    seen: RefCell<BTreeSet<Key>>,
    /// The asks the person is asked about now, until they answer or the ask was answered
    /// elsewhere.
    asking: RefCell<BTreeMap<Key, Asked>>,
    /// The records the person said to take in, while the store takes them in.
    taking: RefCell<Vec<(Key, String, Step)>>,
    /// The person's own answered asks, while they are taken out.
    settling: RefCell<BTreeMap<Key, (RecordOffer, Step)>>,
}

impl Offers {
    /// Asks followed for `notices`, whose sheets tell the person how one went; `wake` wakes the
    /// session's loop when a record of asks or a step on one moved.
    pub(crate) fn new(notices: Rc<dyn Notices>, wake: tilo_service::Wake) -> Self {
        Self {
            notices,
            wake,
            open: RefCell::default(),
            seen: RefCell::default(),
            asking: RefCell::default(),
            taking: RefCell::default(),
            settling: RefCell::default(),
        }
    }

    /// Take every ask of every workspace on the shell a step further.
    pub(crate) fn follow(&self, shared: &crate::Shared) {
        let workspaces: Vec<String> = shared.handle.read(|tree| {
            tree.workspaces
                .iter()
                .map(|held| held.id().to_string())
                .collect()
        });
        self.open
            .borrow_mut()
            .retain(|workspace, _| workspaces.contains(workspace));
        for workspace in &workspaces {
            let followed = self.followed(shared, workspace);
            if followed.held() != Some(true) {
                continue;
            }
            let asks = followed.get();
            self.ask_new(shared, workspace, &followed, &asks);
            self.settle_answered(shared, workspace, &followed, &asks);
        }
        self.answered(shared);
        self.took(shared);
        self.settled(shared);
    }

    /// `workspace`'s record of asks, followed here from now on.
    fn followed(&self, shared: &crate::Shared, workspace: &str) -> FollowedResource<RecordOffers> {
        self.open
            .borrow_mut()
            .entry(workspace.to_owned())
            .or_insert_with(|| {
                FollowedResource::follow(
                    &shared.daemon,
                    (workspace, APP, &record_offers::record()),
                    &shared.person,
                    Arc::clone(&self.wake),
                )
            })
            .clone()
    }

    /// Ask the person about each ask of `workspace` they may answer and were not asked about yet;
    /// a question about one answered meanwhile goes.
    fn ask_new(
        &self,
        shared: &crate::Shared,
        workspace: &str,
        followed: &FollowedResource<RecordOffers>,
        asks: &RecordOffers,
    ) {
        self.asking.borrow_mut().retain(|(at, id), _| {
            at != workspace || asks.offers.get(id).is_some_and(RecordOffer::waits)
        });
        if !followed.may(tilo_action_policy::roles::ANSWER_OFFER_VERB) {
            return;
        }
        let me = followed.me();
        for (id, offer) in asks.offers.iter() {
            if !offer.waits() || &offer.from == me {
                continue;
            }
            let key = (workspace.to_owned(), id.clone());
            if !self.seen.borrow_mut().insert(key.clone()) {
                continue;
            }
            let (who, named) = shared.handle.read(|tree| {
                (
                    member_name(tree, workspace, &offer.from),
                    workspace_name(tree, workspace),
                )
            });
            let asked = shared.asker.ask(Question {
                handle: format!("{KIND}:{workspace}:{id}"),
                kind: KIND.to_owned(),
                app_id: Some(offer.app.0.clone()),
                label: offer.title.0.clone(),
                details: serde_json::to_value(TakeQuestion {
                    who,
                    title: offer.title.0.clone(),
                    from: offer.from_name.0.clone(),
                    workspace: named,
                    keep: offer.keep,
                })
                .unwrap_or_default(),
            });
            self.asking.borrow_mut().insert(key, asked);
        }
    }

    /// Take the person's own answered asks of `workspace` out, each once at a time.
    fn settle_answered(
        &self,
        shared: &crate::Shared,
        workspace: &str,
        followed: &FollowedResource<RecordOffers>,
        asks: &RecordOffers,
    ) {
        let me = followed.me();
        for (id, offer) in asks.offers.iter() {
            let key = (workspace.to_owned(), id.clone());
            if offer.waits() || &offer.from != me || self.settling.borrow().contains_key(&key) {
                continue;
            }
            let (daemon, wake) = (shared.daemon.clone(), Arc::clone(&self.wake));
            let (at, ask) = key.clone();
            let Some(step) = window_transfer::off_loop(move || {
                let mut tries = 0_u32;
                let went = loop {
                    let went = window_transfer::on_asks(
                        &daemon,
                        &at,
                        tilo_resource_store::SETTLE_OFFER_ACTION,
                        arguments(&ask),
                    );
                    tries = tries.saturating_add(1);
                    if went.is_ok() || tries >= SETTLE_TRIES {
                        break went;
                    }
                    std::thread::sleep(SETTLE_AGAIN);
                };
                wake();
                went
            }) else {
                continue;
            };
            self.settling
                .borrow_mut()
                .insert(key, (offer.clone(), step));
        }
    }

    /// Take in the person's answers: a yes takes the record in through the store, as their own
    /// write; a no says so in the ask.
    fn answered(&self, shared: &crate::Shared) {
        let mut context = std::task::Context::from_waker(std::task::Waker::noop());
        let mut answers = Vec::new();
        self.asking.borrow_mut().retain(|key, asked| {
            match std::pin::Pin::new(asked).poll(&mut context) {
                std::task::Poll::Ready(answer) => {
                    answers.push((key.clone(), answer.is_some()));
                    false
                }
                std::task::Poll::Pending => true,
            }
        });
        for ((workspace, id), yes) in answers {
            let Some(followed) = self.open.borrow().get(&workspace).cloned() else {
                continue;
            };
            let title = followed
                .get()
                .offers
                .get(&id)
                .map(|offer| offer.title.0.clone())
                .unwrap_or_default();
            if !yes {
                let declined = RecordOffers::ANSWER_OFFER.with(Answered {
                    id,
                    accepted: false,
                    founded: String::new(),
                    reason: String::new(),
                });
                followed.invoke_unwaited(&declined, |went| {
                    if let Err(error) = went {
                        tracing::warn!(%error, "a declined offer was not answered");
                    }
                });
                continue;
            }
            let (daemon, wake) = (shared.daemon.clone(), Arc::clone(&self.wake));
            let (at, ask) = (workspace.clone(), id.clone());
            let Some(step) = window_transfer::off_loop(move || {
                let went = window_transfer::on_asks(
                    &daemon,
                    &at,
                    tilo_resource_store::ACCEPT_OFFER_ACTION,
                    arguments(&ask),
                );
                wake();
                went
            }) else {
                self.untaken(&title, &t("record-offer-reason-storage"));
                continue;
            };
            self.taking
                .borrow_mut()
                .push(((workspace, id), title, step));
        }
    }

    /// What taking in the records the person accepted came to.
    fn took(&self, shared: &crate::Shared) {
        let taking = std::mem::take(&mut *self.taking.borrow_mut());
        for ((workspace, id), title, step) in taking {
            match step.try_recv() {
                Err(TryRecvError::Empty) => {
                    self.taking
                        .borrow_mut()
                        .push(((workspace, id), title, step));
                }
                Ok(Ok(())) => {
                    let named = shared.handle.read(|tree| workspace_name(tree, &workspace));
                    self.notices.show(&Notice::new(
                        t("record-offer-app"),
                        1,
                        t_args("record-offer-taken-title", &[("title", title.into())]),
                        t_args("record-offer-taken-body", &[("workspace", named.into())]),
                    ));
                }
                Ok(Err(Fault::Refused(error) | Fault::Profile(error))) => {
                    tracing::warn!(%error, "an offered record was not taken in");
                    self.untaken(&title, &t("record-offer-reason-refused"));
                }
                Err(TryRecvError::Disconnected) => {
                    self.untaken(&title, &t("record-offer-reason-storage"));
                }
            }
        }
    }

    /// Tell the one who asked how each of their asks taken out was answered.
    fn settled(&self, shared: &crate::Shared) {
        let settling = std::mem::take(&mut *self.settling.borrow_mut());
        for (key, (offer, step)) in settling {
            match step.try_recv() {
                Err(TryRecvError::Empty) => {
                    self.settling.borrow_mut().insert(key, (offer, step));
                }
                Ok(Ok(())) => self.tell_answer(shared, &key.0, &offer),
                // Taken out by another device of theirs, or not yet: a later pass reads the
                // record again and tries what is still there.
                Ok(Err(Fault::Refused(error) | Fault::Profile(error))) => {
                    tracing::warn!(%error, "an answered ask was not taken out yet");
                }
                Err(TryRecvError::Disconnected) => {}
            }
        }
    }

    /// Say how the ask `offer` of `workspace` was answered, now that it is taken out.
    fn tell_answer(&self, shared: &crate::Shared, workspace: &str, offer: &RecordOffer) {
        let (who, named) = shared.handle.read(|tree| {
            let who = offer.answered_by.as_ref().map_or_else(
                || t("record-offer-someone"),
                |by| member_name(tree, workspace, by),
            );
            (who, workspace_name(tree, workspace))
        });
        let title = offer.title.0.clone();
        let (heading, body) = match offer.state.0.as_str() {
            ACCEPTED => (
                t_args(
                    "record-offer-accepted-title",
                    &[("who", who.into()), ("title", title.into())],
                ),
                t_args(
                    if offer.keep {
                        "record-offer-accepted-copy"
                    } else {
                        "record-offer-accepted-move"
                    },
                    &[("workspace", named.into())],
                ),
            ),
            DECLINED => (
                t_args(
                    "record-offer-declined-title",
                    &[("who", who.into()), ("title", title.into())],
                ),
                if offer.reason.0.is_empty() {
                    t_args(
                        "record-offer-declined-body",
                        &[("workspace", offer.from_name.0.clone().into())],
                    )
                } else {
                    offer.reason.0.clone()
                },
            ),
            // One the person took back themselves says nothing.
            _ => return,
        };
        self.notices
            .show(&Notice::new(t("record-offer-app"), 1, heading, body));
    }

    /// Say the record `title` was not taken in, and why.
    fn untaken(&self, title: &str, why: &str) {
        self.notices.show(&Notice::new(
            t("record-offer-app"),
            1,
            t_args(
                "record-offer-untaken-title",
                &[("title", title.to_owned().into())],
            ),
            why.to_owned(),
        ));
    }
}

/// The arguments of a step on the ask `offer`, as the store's own steps name it.
fn arguments(offer: &str) -> serde_json::Map<String, serde_json::Value> {
    let mut arguments = serde_json::Map::new();
    arguments.insert("offer".to_owned(), offer.into());
    arguments
}

/// What `workspace` is called on this shell.
fn workspace_name(tree: &Layout, workspace: &str) -> String {
    tree.workspaces
        .iter()
        .find(|held| held.id().to_string() == workspace)
        .map(|held| held.name.clone())
        .unwrap_or_default()
}

/// What the member `id` of `workspace` is called, or "Someone" when nobody named them.
fn member_name(tree: &Layout, workspace: &str, id: &tilo_resource::MemberId) -> String {
    tree.workspaces
        .iter()
        .find(|held| held.id().to_string() == workspace)
        .and_then(|held| held.person_name(id.person_id()?))
        .map_or_else(|| t("record-offer-someone"), str::to_owned)
}

impl crate::Session {
    /// Take the asks to take records in a step further: the person's questions, their answers,
    /// and their own asks once answered.
    pub(crate) fn follow_record_offers(&self) {
        self.shared.record_offers.follow(&self.shared);
    }
}
