//! Each press of the person's at the window is a call of its own: it has an invocation id, is
//! told to the dispatch as the app's call of its own action before the action runs, where it is
//! admitted as the person whose press it was and kept as its `tilo.invocations` record, and runs
//! here at once, in-process, under that id. What it writes is stamped with it, and the calls it
//! makes continue it.
//!
//! The dispatch hands the press back to this instance, which already ran it: the instance answers
//! it with how it came out rather than running it again. A call the press made waits until then,
//! so the dispatch knows the press it continues, whichever way it goes out (the window's own
//! connection, or the daemon's line for a call by address); the press itself never waits on the
//! dispatch.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use collaboration::CollabRequest;
use tilo_actions::remote::{
    InvokeArgument, InvokeRequest, RemoteActionMessage, RemoteActionTarget,
};
use tilo_actions::{ActionAddress, InvocationId, InvocationUpdate};
use tilolang_tilo::instance::PressCalls;
use tilolang_tilo::resources::ResourceStore;

use super::{SERVING, Serving};

/// The presses the dispatch has not handed back, or that have not ended, by their invocation.
#[derive(Default)]
pub(super) struct Presses {
    open: HashMap<InvocationId, Press>,
    /// The window's presses no press of the person's proved, each asked of them by the call it
    /// sent, by that call: the window's press waits for their answer, and the delivery their yes
    /// sends finishes it as a pressed call finishes.
    asked: HashMap<InvocationId, AskedPress>,
    /// The presses the dispatch refused, with why, while their runs go on: a call one makes
    /// from then on continues nothing, and is answered with that refusal rather than sent.
    refused: HashMap<InvocationId, String>,
}

/// A press of the window's the person is asked about.
pub(super) struct AskedPress {
    /// The window's press it was.
    pub fired: u64,
    /// Whether what it makes opens as a page of its own, as a primary action's does.
    pub opens_what_it_made: bool,
}

/// One press on its way through the dispatch.
#[derive(Default)]
struct Press {
    /// The id the dispatch handed it back under, once it did.
    delivered: Option<u64>,
    /// How it ended, while the dispatch has not handed it back.
    ended: Option<InvocationUpdate>,
    /// The calls it made before the dispatch handed it back, in order.
    held: Vec<Held>,
    /// The serial of the input it began with, which the dispatch is told it is the press of:
    /// the one it began under, whatever this thread handles by the time it is told.
    serial: Option<u32>,
}

/// A call a press made, which goes out once the dispatch has the press.
pub(super) enum Held {
    /// One of the window's own connection.
    Window(InvokeRequest),
    /// One by address, on the daemon's line: the run that made it waits for its answer.
    Line(InvokeRequest),
}

impl Held {
    /// The call, whichever way it goes out.
    pub(super) const fn request(&self) -> &InvokeRequest {
        match self {
            Self::Window(request) | Self::Line(request) => request,
        }
    }

    /// The call, to send it the way it goes.
    pub(super) fn into_request(self) -> InvokeRequest {
        match self {
            Self::Window(request) | Self::Line(request) => request,
        }
    }
}

/// What becomes of a child call a press makes ([`Presses::hold`]).
pub(super) enum Holding {
    /// It goes now: what it continues is no press, or one the dispatch has.
    Send(Box<Held>),
    /// It waits for the dispatch to hand the press back.
    Kept,
    /// The dispatch refused the press, for this reason: the call continues nothing and never
    /// goes.
    Refused(String),
}

/// What the dispatch handing a press back comes to.
pub(super) struct HandedBack {
    /// How the press ended, when it already did: its answer.
    pub ended: Option<InvocationUpdate>,
    /// The calls it made meanwhile, to send now.
    pub held: Vec<Held>,
}

impl Presses {
    /// The press `press` began.
    fn open(&mut self, press: InvocationId, serial: Option<u32>) {
        self.open.insert(
            press,
            Press {
                serial,
                ..Press::default()
            },
        );
    }

    /// The window's press `press` is asked of the person by the call `call`.
    pub(super) fn ask(&mut self, call: InvocationId, press: AskedPress) {
        self.asked.insert(call, press);
    }

    /// The person answered `call`: the window's press it asked about, when it did.
    pub(super) fn asked_ended(&mut self, call: InvocationId) -> Option<AskedPress> {
        self.asked.remove(&call)
    }

    /// Whether the window's press asked by `call` waits for the person's answer.
    pub(super) fn is_asked(&self, call: InvocationId) -> bool {
        self.asked.contains_key(&call)
    }

    /// The serial of the input `press` began with, while it is on its way.
    pub(super) fn serial(&self, press: InvocationId) -> Option<u32> {
        self.open.get(&press).and_then(|open| open.serial)
    }

    /// The child call `call`, made while `served` runs: given back to send now, unless `served`
    /// is a press the dispatch has not handed back, which keeps it until it does, or one it
    /// refused, whose calls never go.
    pub(super) fn hold(&mut self, served: InvocationId, call: Held) -> Holding {
        if let Some(refusal) = self.refused.get(&served) {
            return Holding::Refused(refusal.clone());
        }
        match self.open.get_mut(&served) {
            Some(press) if press.delivered.is_none() => {
                press.held.push(call);
                Holding::Kept
            }
            _ => Holding::Send(Box::new(call)),
        }
    }

    /// The dispatch handed `press` back under `id`. `None` when it is no press of this
    /// instance's: an invocation to run.
    pub(super) fn handed_back(&mut self, press: InvocationId, id: u64) -> Option<HandedBack> {
        let open = self.open.get_mut(&press)?;
        let handed = HandedBack {
            ended: open.ended.take(),
            held: std::mem::take(&mut open.held),
        };
        if handed.ended.is_some() {
            self.open.remove(&press);
        } else {
            open.delivered = Some(id);
        }
        Some(handed)
    }

    /// `press` ended as `update`: the id to answer it under now, when the dispatch handed it
    /// back already; else it is answered when it does.
    pub(super) fn ended(
        &mut self,
        press: InvocationId,
        update: InvocationUpdate,
    ) -> Option<(u64, InvocationUpdate)> {
        self.refused.remove(&press);
        let open = self.open.get_mut(&press)?;
        if let Some(id) = open.delivered {
            self.open.remove(&press);
            return Some((id, update));
        }
        open.ended = Some(update);
        None
    }

    /// The dispatch refused `press`, saying `refusal`: the calls it made, which nothing
    /// continues. A call its run makes from now on is answered with the refusal
    /// ([`Self::hold`]) until the run ends; a run that already ended makes none, so nothing is
    /// kept for it. `None` when it is no press waiting for the dispatch.
    pub(super) fn refused(&mut self, press: InvocationId, refusal: String) -> Option<Vec<Held>> {
        let open = self.open.get(&press)?;
        if open.delivered.is_some() {
            return None;
        }
        if open.ended.is_none() {
            self.refused.insert(press, refusal);
        }
        self.open.remove(&press).map(|open| open.held)
    }

    /// The id the dispatch handed `press` back under, once it did.
    pub(super) fn delivered(&self, press: InvocationId) -> Option<u64> {
        self.open.get(&press).and_then(|open| open.delivered)
    }

    /// Whether a press is still on its way: running, or not yet answered by the dispatch.
    pub(super) fn any_open(&self) -> bool {
        !self.open.is_empty()
    }

    /// The press the dispatch handed back under `id`, if one was.
    pub(super) fn delivered_as(&self, id: u64) -> Option<InvocationId> {
        self.open
            .iter()
            .find(|(_, press)| press.delivered == Some(id))
            .map(|(press, _)| *press)
    }
}

/// What makes each of the person's presses in a window a call: its id, the writes it stamps and
/// the calls it continues, while it runs ([`PressCalls`]).
pub(super) struct PressLine {
    pub store: ResourceStore,
    pub presses: Rc<RefCell<Presses>>,
    /// The connection the press is announced on: the app's own, as the app's own call.
    pub manager: Rc<RefCell<collaboration::CollaborationManager>>,
    /// The app whose action the press runs.
    pub app: String,
    /// The person at the window, whose press it is.
    pub person: String,
    /// Whether the instance has a dispatch to record a press with: a document on this device
    /// alone has none, and its presses run as no call.
    pub recorded: bool,
}

impl PressLine {
    /// Tell the dispatch the press `invocation` of the app's action at `address`, with
    /// `argument`, is running: it is admitted as the person whose press it was and kept as its
    /// invocation record. A press announces itself before the action it makes runs, so the call
    /// exists at the device before what the action starts there names it.
    pub(super) fn tell(
        &self,
        invocation: InvocationId,
        address: &ActionAddress,
        argument: InvokeArgument,
    ) {
        // The act the person's device signed for the press, when it signed one: the dispatch
        // keeps it with the press where it signs the call the press makes, and each call the
        // press makes carries it there as the proof that the person pressed.
        let act = self
            .store
            .serving_signed()
            .filter(|_| self.signed_by_the_person())
            .filter(|act| act.signed.statement().invocation == invocation);
        let request = InvokeRequest {
            asks: false,
            invocation,
            target: RemoteActionTarget {
                provider: tilo_actions::remote::OWN_PROVIDER.to_owned(),
                address: address.clone(),
            },
            argument,
            context: act.as_ref().map(|act| tilo_actions::ActionContext {
                signed: Some(act.clone()),
                ..tilo_actions::ActionContext::default()
            }),
            // A press says nothing of a yes: where its action asks, the dispatch keeps it as its
            // asked record, which only the person's answer on the system's confirm view approves.
            confirmation: None,
            revision: None,
            on_behalf_of: None,
            wait_ms: None,
            appearance: None,
            signed: act.map(|act| Box::new(act.signed)),
        };
        let message = RemoteActionMessage::Invoke(request);
        let press = self.presses.borrow().serial(invocation);
        tracing::debug!(
            app = %self.app,
            press = ?press,
            %address.resource,
            %address.action,
            "announcing the person's press"
        );
        if let Err(error) = self
            .manager
            .borrow_mut()
            .try_send(CollabRequest::RemoteAction { message, press })
        {
            tracing::warn!(app = %self.app, %error, "a press did not reach the dispatch");
        }
    }
}

impl PressCalls for PressLine {
    fn announce(&self, press: InvocationId, address: &ActionAddress, argument: &InvokeArgument) {
        self.tell(press, address, argument.clone());
    }

    fn begin(&self, address: &ActionAddress, serial: Option<u32>) -> Option<InvocationId> {
        if !self.recorded {
            return None;
        }
        let press = match self.store.serving() {
            // A press the window's own person signed (each of theirs at a window their session
            // shows, or on a page their browser signs) is the call they signed: it goes through
            // the dispatch under that call's id, and what it writes keeps the call. The device
            // that keeps the record for the workspace admits the change as one made for them,
            // and a device that is not theirs must carry their signature to write it.
            Some(signed) if self.signed_by_the_person() => signed.parse().ok()?,
            // What the window does while it serves a call someone else signed (a visitor's page)
            // is that call's already.
            Some(_) => return None,
            // A press of the person at this device is a call of its own.
            None => {
                let press = InvocationId::new();
                self.store.serve(Some(press.0.to_string()));
                press
            }
        };
        self.presses.borrow_mut().open(press, serial);
        SERVING.with(|slot| {
            *slot.borrow_mut() = Some(Serving {
                invocation: press,
                person: Some(self.person.clone()),
                action: address.action.clone(),
            });
        });
        Some(press)
    }

    fn end(&self) {
        SERVING.with(|slot| *slot.borrow_mut() = None);
        // The call a person signed is served until the window ends it.
        if self.store.serving_signer().is_none() {
            self.store.serve(None);
        }
    }
}

impl PressLine {
    /// Whether the call the store serves now was signed by the person at the window.
    fn signed_by_the_person(&self) -> bool {
        self.store
            .serving_signer()
            .and_then(
                |signer| match serde_json::from_str::<tilo_actions::Actor>(&signer) {
                    Ok(signer) => Some(signer),
                    Err(error) => {
                        tracing::warn!(%error, "the served call's signer is no actor: not the person's");
                        None
                    }
                },
            )
            .and_then(|signer| match signer.member_id()? {
                tilo_actions::MemberId::Person(person) => Some(person.to_string()),
                _ => None,
            })
            .is_some_and(|signer| signer.eq_ignore_ascii_case(&self.person))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A press whose run ended before the dispatch refused it leaves nothing behind: no call of
    /// its run can come any more, so no refusal waits for one.
    #[test]
    fn a_press_refused_after_its_run_ended_is_forgotten() {
        let mut presses = Presses::default();
        let press = InvocationId::new();
        presses.open(press, None);
        let ended = presses.ended(press, InvocationUpdate::Accepted { invocation: press });
        assert!(
            ended.is_none(),
            "the dispatch has not handed the press back"
        );
        let held = presses.refused(press, "refused: not here".to_owned());
        assert!(
            held.is_some_and(|held| held.is_empty()),
            "the press made no calls"
        );
        assert!(
            presses.open.is_empty(),
            "the refused press is no longer open"
        );
        assert!(
            presses.refused.is_empty(),
            "no refusal is kept for a run that ended: {:?}",
            presses.refused
        );
    }
}
