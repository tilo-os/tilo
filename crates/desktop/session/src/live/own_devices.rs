//! What one of the person's devices sends another of theirs alone, over the live link: their
//! keyboard and pointer, driving it, and what a camera, microphone, scanner or game controller of
//! one is used for on the other ([`Lane`]).
//!
//! Each device's daemon relays a scope of its own in the person's own workspace
//! ([`collab_types::scope::Scope::device`]). This session holds no key, so it opens a link on its
//! daemon's socket toward that scope ([`Toward::Device`]) and the daemon joins it as the device:
//! the scope of the device driven at that device's relay, dialled straight from this device's
//! daemon, or this device's own on the relay its daemon runs. No third device stands between
//! them, and the person's own workspace needs no device serving it. What crosses is sealed by the
//! daemons under that workspace's keys, which only the person's devices hold; each relay admits
//! only the devices whose certificates the person's root signed and which they have not taken
//! back, and lets only the device driven read it. What a message says is its sender's affair:
//! this carries bytes.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tilo_live::link::Toward;
use tilo_live::link_call::Call;
use tilo_live::live::Track;
use tilo_lock::MutexRecover as _;

use super::Shared;

/// The way to the person's other devices, and from them to this one.
#[derive(Clone)]
pub(crate) struct OwnDevices {
    shared: Arc<Shared>,
    state: Arc<Mutex<State>>,
}

impl std::fmt::Debug for OwnDevices {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OwnDevices").finish_non_exhaustive()
    }
}

/// What a message is for: each lane is heard apart from the others.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Lane {
    /// The keyboard and pointer of a device driving another.
    Input,
    /// A remote use of a camera, microphone, scanner or game controller
    /// ([`crate::remote_use`]).
    RemoteUse,
}

impl Lane {
    const fn tag(self) -> u8 {
        match self {
            Self::Input => 0,
            Self::RemoteUse => 1,
        }
    }

    const fn of(tag: u8) -> Option<Self> {
        match tag {
            0 => Some(Self::Input),
            1 => Some(Self::RemoteUse),
            _ => None,
        }
    }
}

/// What was heard on one lane, each with its sender.
type Heard = VecDeque<([u8; 32], Vec<u8>)>;

/// The most messages a lane keeps for the pass that reads it: a lane nobody reads drops the
/// oldest rather than grow.
const KEPT_PER_LANE: usize = 4_096;

#[derive(Default)]
struct State {
    /// The links this device publishes to each device it sends to, by that device.
    to: BTreeMap<[u8; 32], Sending>,
    /// The link into this device's own scope: what the devices driving it send.
    here: Receiving,
    /// The devices this device's own scope is read for on each lane, as last told.
    heard_from: BTreeMap<Lane, BTreeSet<[u8; 32]>>,
    /// What was heard on each lane and not yet read, with its sender.
    inbox: BTreeMap<Lane, Heard>,
    /// Both lanes share the input track's counter. A gap can include
    /// a missing key release, even while the other device stays nearby.
    last: BTreeMap<[u8; 32], u32>,
    lost_input: BTreeSet<[u8; 32]>,
}

enum Sending {
    /// The link toward the other device's scope is opening: what was sent meanwhile goes as it
    /// opens.
    Opening(Opening),
    Open(Arc<Call>),
}

/// Do not play a gesture against a later frame after a long connection
/// attempt. The clock is local to the sending device.
const INPUT_WAIT: Duration = Duration::from_secs(2);
const OPENING_LIMIT: usize = 256;

struct Opening {
    since: Instant,
    waiting: VecDeque<Vec<u8>>,
}

impl Opening {
    fn withdraw_input(&mut self) {
        self.waiting
            .retain(|body| body.first() != Some(&Lane::Input.tag()));
    }

    fn queue(&mut self, lane: Lane, body: Vec<u8>) -> bool {
        if self.waiting.len() >= OPENING_LIMIT
            || (lane == Lane::Input && self.since.elapsed() >= INPUT_WAIT)
        {
            if lane == Lane::Input {
                self.withdraw_input();
            }
            return false;
        }
        self.waiting.push_back(body);
        true
    }
}

impl State {
    fn interrupted(&mut self, sender: [u8; 32]) {
        self.last.remove(&sender);
        let input = self.inbox.entry(Lane::Input).or_default();
        input.retain(|(device, _)| device != &sender);
        self.lost_input.insert(sender);
    }

    fn collect(&mut self, heard: tilo_live::live_session::Heard) {
        if heard.track != Track::Input {
            return;
        }
        let from = heard.sender;
        let mut body = heard.body;
        if body.is_empty() {
            self.interrupted(from);
            return;
        }
        if self
            .last
            .get(&from)
            .is_some_and(|last| last.checked_add(1) != Some(heard.sequence))
        {
            self.interrupted(from);
        }
        self.last.insert(from, heard.sequence);
        let Some(lane) = Lane::of(body.remove(0)) else {
            return;
        };
        let kept = self.inbox.entry(lane).or_default();
        if kept.len() >= KEPT_PER_LANE {
            let dropped = kept.pop_front();
            if lane == Lane::Input
                && let Some((sender, _)) = dropped
            {
                self.interrupted(sender);
            }
        }
        self.inbox.entry(lane).or_default().push_back((from, body));
    }

    fn take(&mut self, lane: Lane, from: &BTreeSet<[u8; 32]>) -> Vec<([u8; 32], Vec<u8>)> {
        let mut kept = self.inbox.remove(&lane).unwrap_or_default();
        if lane == Lane::Input {
            for from in std::mem::take(&mut self.lost_input) {
                // Empty is a local withdrawal. Encoded input is never empty.
                kept.push_front((from, Vec::new()));
            }
        }
        kept.into_iter()
            .filter(|(sender, _)| from.contains(sender))
            .collect()
    }
}

/// How long this device's own scope waits, after it was not joined, before a pass joins it
/// again while the devices it hears are the same.
const JOIN_AGAIN: Duration = Duration::from_secs(30);

#[derive(Default)]
enum Receiving {
    #[default]
    Closed,
    Opening,
    Open(Arc<Call>),
    /// It was not joined at `since`: joined again once other devices are to be heard, or
    /// [`JOIN_AGAIN`] later.
    Missed {
        since: Instant,
    },
}

impl OwnDevices {
    pub(super) fn new(shared: Arc<Shared>) -> Self {
        Self {
            shared,
            state: Arc::default(),
        }
    }

    pub(crate) fn carries_input(&self, to: &[u8; 32]) -> bool {
        match self.state.lock_recover().to.get(to) {
            Some(Sending::Opening(opening)) => opening.since.elapsed() < INPUT_WAIT,
            Some(Sending::Open(call)) => !call.ended(),
            None => false,
        }
    }

    /// A handback must never open a fresh stream just to cancel an old one.
    pub(crate) fn end_input(&self, to: &[u8; 32], cancellation: &[u8]) {
        let mut state = self.state.lock_recover();
        match state.to.get_mut(to) {
            Some(Sending::Opening(opening)) => opening.withdraw_input(),
            Some(Sending::Open(call)) if !call.ended() => {
                let mut body = vec![Lane::Input.tag()];
                body.extend_from_slice(cancellation);
                if let Err(error) = call.publish(Track::Input, 0, &body) {
                    tracing::warn!(%error, "the input link ended before handback");
                }
            }
            _ => {}
        }
    }

    /// Send `body` on `lane` to the person's device `to`, after what was sent to it before:
    /// `false` when it cannot go, because this session has no link to its daemon yet or the link
    /// toward the other device ended. The first message to a device opens the link, and goes
    /// once it opens.
    pub(crate) fn send(&self, to: [u8; 32], lane: Lane, body: Vec<u8>) -> bool {
        if to == self.shared.device {
            return false;
        }
        let mut tagged = Vec::with_capacity(body.len().saturating_add(1));
        tagged.push(lane.tag());
        tagged.extend(body);
        let body = tagged;
        let mut state = self.state.lock_recover();
        match state.to.get_mut(&to) {
            Some(Sending::Opening(opening)) => return opening.queue(lane, body),
            Some(Sending::Open(call)) if !call.ended() => {
                if call.publish(Track::Input, 0, &body).is_ok() {
                    return true;
                }
                if lane == Lane::Input {
                    // An ambiguous key or click must never be sent a
                    // second time when the device reconnects.
                    state.to.remove(&to);
                    return false;
                }
                tracing::debug!(to = %hex::encode(to),
                    "the link to the person's other device ended: it is opened again");
            }
            Some(Sending::Open(_)) | None => {}
        }
        let Some(runtime) = self.shared.runtime.get().cloned() else {
            state.to.remove(&to);
            return false;
        };
        state.to.insert(
            to,
            Sending::Opening(Opening {
                since: Instant::now(),
                waiting: VecDeque::from([body]),
            }),
        );
        drop(state);
        let (shared, sent) = (Arc::clone(&self.shared), Arc::clone(&self.state));
        runtime.spawn(async move {
            let opened = open(&shared, to).await;
            let mut state = sent.lock_recover();
            let Some(Sending::Opening(mut opening)) = state.to.remove(&to) else {
                return;
            };
            if opening.since.elapsed() >= INPUT_WAIT {
                opening.withdraw_input();
            }
            let waiting = opening.waiting;
            let Some(call) = opened else {
                tracing::info!(to = %hex::encode(to),
                    dropped = waiting.len(),
                    "the person's other device was not reached: what was sent to it is dropped");
                return;
            };
            for body in &waiting {
                if call.publish(Track::Input, 0, body).is_err() {
                    return;
                }
            }
            state.to.insert(to, Sending::Open(call));
        });
        true
    }

    /// What the person's devices `from` sent this one on `lane` since it was last asked, in the
    /// order each sent it, with the device that sealed it. This device's own scope is joined on
    /// the first ask; its daemon hears every device of the person there, and what a device not in
    /// `from` sent is left out here.
    pub(crate) fn heard(&self, lane: Lane, from: &BTreeSet<[u8; 32]>) -> Vec<([u8; 32], Vec<u8>)> {
        let mut state = self.state.lock_recover();
        let heard_moved = state.heard_from.get(&lane) != Some(from);
        if heard_moved {
            state.heard_from.insert(lane, from.clone());
        }
        let call = match &state.here {
            Receiving::Open(call) if !call.ended() => Arc::clone(call),
            Receiving::Opening => return Vec::new(),
            Receiving::Missed { since } if !heard_moved && since.elapsed() < JOIN_AGAIN => {
                return Vec::new();
            }
            Receiving::Open(_) | Receiving::Closed | Receiving::Missed { .. } => {
                let last = std::mem::take(&mut state.last);
                for source in last.into_keys() {
                    state.interrupted(source);
                }
                let interrupted = state.take(lane, from);
                let Some(runtime) = self.shared.runtime.get().cloned() else {
                    return interrupted;
                };
                state.here = Receiving::Opening;
                let (shared, heard) = (Arc::clone(&self.shared), Arc::clone(&self.state));
                let own = self.shared.device;
                runtime.spawn(async move {
                    let opened = open(&shared, own).await;
                    let mut state = heard.lock_recover();
                    let Some(call) = opened else {
                        // Nothing came to hear: the session's pass is not woken for it, or each
                        // pass would join again at once and wake the next.
                        state.here = Receiving::Missed {
                            since: Instant::now(),
                        };
                        return;
                    };
                    // What the devices send wakes the session's pass the moment it is here.
                    call.set_wake(Arc::clone(&shared.wake));
                    state.here = Receiving::Open(call);
                    drop(state);
                    (shared.wake)();
                });
                return interrupted;
            }
        };
        for heard in std::iter::from_fn(|| call.try_recv()) {
            state.collect(heard);
        }
        state.take(lane, from)
    }
}

/// Open the link toward the scope of the person's device `device`, which this device's daemon
/// joins as this device. `None` when it could not be opened now: no link to the daemon yet, or
/// the daemon could not join the scope (the person's own workspace's keys are not there yet, or
/// the other device was not reached or turned this one away).
async fn open(shared: &Shared, device: [u8; 32]) -> Option<Arc<Call>> {
    let links = Arc::clone(shared.links.get()?);
    match Call::open_toward(move || links(), Toward::Device { device }, shared.device).await {
        Ok(call) => Some(call),
        Err(error) => {
            tracing::warn!(device = %hex::encode(device), %error,
                "the scope of the person's device was not joined");
            None
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "in a test this is the assertion")]

    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    #[test]
    fn a_slow_open_drops_the_whole_input_gesture_without_dropping_another_lane() {
        let mut opening = Opening {
            since: Instant::now(),
            waiting: VecDeque::new(),
        };
        assert!(opening.queue(Lane::Input, vec![Lane::Input.tag(), 1]));
        let separate = vec![Lane::RemoteUse.tag(), 2];
        assert!(opening.queue(Lane::RemoteUse, separate.clone()));
        opening.since -= INPUT_WAIT;
        assert!(!opening.queue(Lane::Input, vec![Lane::Input.tag(), 3]));
        assert_eq!(opening.waiting, [separate]);
    }

    #[test]
    fn a_gap_cancels_only_the_missing_devices_gesture_across_both_lanes() {
        let (phone, tablet) = ([3; 32], [7; 32]);
        let both = BTreeSet::from([phone, tablet]);
        let event = |sender, sequence, lane: Lane| tilo_live::live_session::Heard {
            sender,
            track: Track::Input,
            sequence,
            body: vec![lane.tag(), 1],
        };
        let mut state = State::default();
        state.collect(event(phone, 0, Lane::Input));
        state.collect(event(phone, 1, Lane::RemoteUse));
        state.collect(event(tablet, 0, Lane::Input));
        state.collect(event(phone, 2, Lane::Input));
        assert_eq!(
            state.take(Lane::Input, &both),
            [(phone, vec![1]), (tablet, vec![1]), (phone, vec![1])]
        );
        state.collect(event(tablet, 1, Lane::Input));
        state.collect(event(phone, 4, Lane::Input));
        assert_eq!(
            state.take(Lane::Input, &both),
            [(phone, vec![]), (tablet, vec![1]), (phone, vec![1])]
        );
        state.collect(tilo_live::live_session::Heard {
            sender: phone,
            track: Track::Input,
            sequence: 0,
            body: Vec::new(),
        });
        assert_eq!(state.take(Lane::Input, &both), [(phone, vec![])]);
        assert_eq!(state.take(Lane::RemoteUse, &both), [(phone, vec![1])]);
    }

    /// A scope that does not join wakes no pass, and is not joined again by the passes after it
    /// while the devices it hears stay the same: a session that cannot join its own scope
    /// would otherwise wake itself to join again, round after round.
    #[test]
    fn a_scope_that_did_not_join_is_not_joined_again_by_every_pass() {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let wakes = Arc::new(AtomicUsize::new(0));
        let woken = Arc::clone(&wakes);
        let live = super::super::Live::new(
            [9; 32],
            Arc::new(move || {
                woken.fetch_add(1, Ordering::SeqCst);
            }),
        );
        live.shared.runtime.set(runtime.handle().clone()).unwrap();
        let own = live.own_devices();
        let missed = || matches!(own.state.lock_recover().here, Receiving::Missed { .. });
        let one = BTreeSet::from([[1_u8; 32]]);
        assert!(own.heard(Lane::Input, &one).is_empty());
        let deadline = Instant::now() + Duration::from_secs(10);
        while !missed() {
            assert!(Instant::now() < deadline, "the join never ended");
            std::thread::yield_now();
        }
        for _ in 0..100 {
            assert!(own.heard(Lane::Input, &one).is_empty());
            assert!(missed(), "a pass joined the scope again");
        }
        assert_eq!(
            wakes.load(Ordering::SeqCst),
            0,
            "a join that failed woke the session"
        );
        // Another device to hear joins it again.
        assert!(
            own.heard(Lane::Input, &BTreeSet::from([[1_u8; 32], [2_u8; 32]]))
                .is_empty()
        );
        assert!(!missed(), "another device to hear did not join again");
    }
}
