//! The person's presses, as the compositor that saw the input attested them, and the answer a
//! call an app makes gets about one.
//!
//! The compositor is the only party that sees a person's input reach a window, so it is the one
//! that issues the serial travelling with that press and tells the daemon here
//! ([`runtime_collab::wire::shell::ShellCall::Press`]). An app cannot mint one: a call names a
//! serial, and it runs as the person only when that serial was issued to the window the app's
//! connection is, within [`MAX_PRESS_AGE`], and has not proved another call.
//!
//! The press is the person's whose shell link attested it: only their shell's link can send one,
//! and the app connections the broker admits are that same desktop's. The attestation and the
//! call it proves travel the shell's and the app's own connections, so a call may arrive first:
//! [`Presses::take`] waits for the serial it names, with no time limit, until the attestation
//! arrives or the window it was made in goes away. A device with no compositor's link open (a
//! phone's own) has no press to wait for: a call naming one of its serials is the app's own call
//! at once. The compositor's serials are ordered, so once it has attested a later serial in that
//! window, a serial the call named that was never attested will never come: the call is refused
//! rather than held open.
//!
//! Those serials are ordered only within one compositor's run, and a window outlives it: the
//! session's window ids are its tabs', which a restarted session shows again, while its new
//! compositor counts its serials from the start. So a serial is kept by the shell link that
//! attested it ([`PressLink`]), the order is read within one link, and what a link attested is
//! forgotten once it ends.
//!
//! A press also says where in its window it was ([`Presses::find`]): a question the call it
//! made raises stands there, whether or not the press proved the call.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::{Arc, Mutex};
use tilo_clock::time::{Duration, Instant};
use tilo_lock::MutexRecover as _;

use tilo_actions::remote::asked::PressPoint;
use tokio::sync::Notify;

/// How long a press proves a call: mainstream launch latency fits inside it, and an old serial
/// stops being a standing permission to act as the person.
pub const MAX_PRESS_AGE: Duration = Duration::from_secs(10);

/// How many presses are kept: enough for every window the person can press within
/// [`MAX_PRESS_AGE`].
const KEPT: usize = 64;

/// The link a press a member signed on a page came on: no shell link attested it, so its entry
/// in [`Presses::links`] stands for the page's host, whose own presses are signed and arrive
/// after the call they prove.
const SIGNED_LINK: u64 = u64::MAX;

/// The shell link a press was attested on: the compositor run that issued its serial, whose
/// serials are ordered among themselves and no other's. `None` for a press a member signed on a
/// page, which no shell link attested.
pub(crate) type PressLink = Option<u64>;

/// A press of the person's in `window`, issued serial `serial` at `at` by the compositor on
/// `link`, where in the window it was `point`.
#[derive(Clone, Debug)]
struct Press {
    link: PressLink,
    window: u64,
    serial: u32,
    point: Option<PressPoint>,
    at: Instant,
    /// The certificate of the device the member pressed on, where the press was a signed act on
    /// a page of theirs: what the call it proves is decided as. `None` for a press the person
    /// made at this device's own screen.
    signer: Option<Arc<tilo_user_identity::DeviceCert>>,
    /// The one call a signed press is for, as [`tilo_actions::remote::press_call`] hashes it: the
    /// action and arguments the member's browser signed with the act. `None` for a press at this
    /// device's own screen.
    call: Option<String>,
    /// The act the member signed, as their browser sent it: what the call it proves carries
    /// ([`tilo_actions::remote::Caller::pressed_with`]), so a change of their own view it makes
    /// keeps it. `None` for a press at this device's own screen.
    proof: Option<Arc<tilo_actions::remote::SignedCall>>,
    /// It proved a call already, and proves no other.
    used: bool,
}

/// Who made a press that proved a call ([`super::AppBrokerState::person_pressed`]).
#[derive(Clone, Debug)]
pub(super) enum Pressed {
    /// The person at this device's own screen, as its compositor attested.
    Here,
    /// The member who signed the press on a page, on the device this certificate names, and
    /// the act they signed.
    Signed(
        Arc<tilo_user_identity::DeviceCert>,
        Option<Arc<tilo_actions::remote::SignedCall>>,
    ),
    /// The call names a press that proves no call of its, and is refused for the reason given:
    /// one another call used, one a member signed for another call, or one the compositor
    /// pressed past in that window, whose attestation will never come.
    Refused(&'static str),
}

/// What [`Presses::look`] found in its window: no press of that serial at all, or the answer
/// `answer` made of the one there.
enum Looked<T> {
    /// The compositor attested no such press in that window.
    NotThere,
    /// The press is there, and `answer` answered this of it.
    Answered(Option<T>),
    /// The compositor attested a later press in that window: this one will never come.
    PressedPast,
}

/// The person's presses the compositor attested, each proving one call.
#[derive(Debug, Default)]
pub(super) struct Presses {
    seen: Mutex<VecDeque<Press>>,
    /// Wakes the calls waiting for their press's attestation.
    attested: Notify,
    /// The windows that went away: no call waiting on a press in one waits any more.
    gone: Mutex<BTreeSet<u64>>,
    /// Wakes the calls waiting on a press in a window that went away.
    departed: Notify,
    /// The serials the compositor attested too late to prove anything, by window and serial, and
    /// the link that attested each: a call waiting on one waits no more.
    stale: Mutex<BTreeMap<(u64, u32), PressLink>>,
    /// The newest press serial the compositor attested in each window, and the link it came on.
    /// Its serials are ordered on that link, so a call naming an older serial there that was
    /// never attested is refused: the press it says made it will never come.
    newest: Mutex<BTreeMap<u64, (PressLink, u32)>>,
    /// The person's latest press a compositor attested, the window it landed in and where in it:
    /// a question a call with no press of its own asks in that window stands there, until the
    /// person presses again, there or elsewhere, or the window goes. It places; it proves nothing.
    latest: Mutex<Option<(PressLink, u64, Option<PressPoint>)>>,
    /// The person's own calls a press on the shell's own surfaces proved, by invocation and the
    /// person, and when: what the app the call is delivered to runs as their act.
    proved: Mutex<VecDeque<(tilo_actions::InvocationId, String, Instant)>>,
    /// The calls their devices signed for the presses attested here, by the press: what each
    /// call a press makes carries as its proof that the person pressed
    /// ([`tilo_actions::remote::Caller::pressed_with`]), while the press is fresh.
    signed: Mutex<
        std::collections::HashMap<
            tilo_actions::InvocationId,
            Arc<tilo_actions::remote::SignedCall>,
        >,
    >,
    /// The shell links open on this device, whose compositors can attest a press here: a call
    /// naming a serial while none is open names a press nothing will ever attest, so it is the
    /// app's own call at once rather than a wait with nothing to end it. A device without a
    /// session's shell (a phone's own) has none.
    links: Mutex<BTreeSet<u64>>,
}

impl Presses {
    /// A shell link opened at `link`: its compositor's presses are attested here from now on,
    /// so a call naming one of their serials waits for its attestation.
    pub(super) fn link_opened(&self, link: u64) {
        self.links.lock_recover().insert(link);
    }

    /// Keep `act`, the call the person's device signed for the press `press` makes, which the
    /// compositor attested: the calls the press makes carry it ([`Self::signed_for`]). The act
    /// proves the press only where it signs that very call: the press's invocation, made in the
    /// app, for the call its control makes as the person saw it, filled with the texts its
    /// fields showed ([`tilo_actions::remote::SignedCall::pressed`]). Any other is kept for
    /// nothing, and what the press makes is the app's.
    pub(super) fn keep_signed(
        &self,
        press: &tilo_actions::remote::InvokeRequest,
        act: tilo_actions::remote::SignedCall,
    ) {
        let makes = act.pressed().is_some_and(|(call, texts)| {
            call.makes(&texts, &press.target.address, &press.argument)
        });
        if act.signed.statement().invocation != press.invocation
            || act.signed.pressed_in().is_none()
            || !makes
        {
            tracing::warn!(
                press = %press.invocation.0,
                "the act signed for a press is for another call: the press proves nothing"
            );
            return;
        }
        let now = tilo_clock::unix_now_ns();
        let mut signed = self.signed.lock_recover();
        // A press past its freshness proves nothing to whoever decides its calls.
        signed.retain(|_, act| act.signed.statement().fresh_at(now));
        signed.insert(press.invocation, Arc::new(act));
    }

    /// The call the person's device signed for the press `press` attested here, while it is kept.
    pub(super) fn signed_for(
        &self,
        press: tilo_actions::InvocationId,
    ) -> Option<Arc<tilo_actions::remote::SignedCall>> {
        self.signed.lock_recover().get(&press).cloned()
    }

    /// The person pressed in `window` at `point` in it, delivered with the input serial
    /// `serial`, as the compositor on the shell link `link` attested.
    pub(super) fn note(
        &self,
        link: u64,
        (window, serial): (u64, u32),
        point: Option<PressPoint>,
        at: Instant,
    ) {
        self.noted(Press {
            link: Some(link),
            window,
            serial,
            point,
            at,
            signer: None,
            call: None,
            proof: None,
            used: false,
        });
    }

    /// `press`, attested now: kept until it proves one call or grows too old.
    fn noted(&self, press: Press) {
        // A press here is one the shell link it names can attest, now or a moment later: a call
        // naming its serial waits for it. A press a member signed on a page names no link, and
        // its host's presses are all signed, so its entry stands for that host.
        self.links
            .lock_recover()
            .insert(press.link.unwrap_or(SIGNED_LINK));
        let now = tilo_clock::now();
        let (link, window, serial) = (press.link, press.window, press.serial);
        if link.is_some() {
            *self.latest.lock_recover() = Some((link, window, press.point));
        }
        // A press the compositor issued too long ago proves no call: the app's call naming it is
        // answered no rather than waited on forever.
        let stale = now.saturating_duration_since(press.at) > MAX_PRESS_AGE;
        if let Ok(mut seen) = self.seen.lock() {
            seen.retain(|press| now.saturating_duration_since(press.at) <= MAX_PRESS_AGE);
            if !stale {
                seen.push_back(press);
                while seen.len() > KEPT {
                    let _ = seen.pop_front();
                }
            }
        }
        if let Ok(mut marked) = self.stale.lock() {
            if stale {
                marked.insert((window, serial), link);
            } else {
                marked.remove(&(window, serial));
            }
        }
        // The compositor issues its serials in order, so the newest press it attested in a window
        // is what every older serial there has to come before: one that did not is refused. A
        // press another link attested there is a later compositor's, counting from its start:
        // its serial is the window's newest, whatever the one before it reached.
        if let Ok(mut newest) = self.newest.lock() {
            let newest = newest.entry(window).or_insert((link, serial));
            // One link per seat (`SeatLink::take`) ends the old link, forgetting what it
            // attested, before the new one's first press: two links never alternate here.
            if newest.0 != link || serial > newest.1 {
                *newest = (link, serial);
            }
        }
        // A window id is the session's to issue: a press in one that came back is a press in a
        // window that is there, so a call waiting on it is no longer waiting on one that went.
        if let Ok(mut gone) = self.gone.lock() {
            gone.remove(&window);
        }
        self.attested.notify_waiters();
    }

    /// The shell link `link` ended, and the compositor that attested presses on it with it: its
    /// serials order nothing any more, and a press it attested proves no call, so a later
    /// compositor's serials in the same windows are read as its own.
    pub(super) fn link_ended(&self, link: u64) {
        self.links.lock_recover().remove(&link);
        let link = Some(link);
        self.seen.lock_recover().retain(|press| press.link != link);
        self.stale.lock_recover().retain(|_, by| *by != link);
        self.newest.lock_recover().retain(|_, (by, _)| *by != link);
        self.latest.lock_recover().take_if(|(by, ..)| *by == link);
    }

    /// The window `window` went away: a call waiting for the person's press in it waits no more.
    pub(super) fn window_gone(&self, window: u64) {
        if let Ok(mut gone) = self.gone.lock() {
            gone.insert(window);
        }
        self.latest
            .lock_recover()
            .take_if(|(_, on, _)| *on == window);
        self.departed.notify_waiters();
    }

    /// Whether the person's press in `window`, issued serial `serial`, is behind a call now:
    /// attested within [`MAX_PRESS_AGE`], and not used for another call, which this uses it up.
    /// A serial the compositor issued to another window, or to nobody, proves nothing; neither
    /// does one older than the window or already taken. A serial not attested yet is waited for
    /// until it is, so a call the app makes before the shell link carries the press it names is
    /// not decided against it; a window that goes away ends the wait, and one the compositor
    /// pressed past in that window is refused at once ([`Pressed::Refused`]).
    pub(super) async fn take(&self, window: Option<u64>, serial: Option<u32>) -> bool {
        matches!(self.taken(window, serial, None).await, Some(Pressed::Here))
    }

    /// [`Self::take`] for the call that hashes to `call` ([`tilo_actions::remote::press_call`]),
    /// answering who pressed. A press a member signed on a page is for the one call they signed
    /// it for: named by any other, it is spent. A press another call used, or a serial the
    /// compositor pressed past, is refused too ([`Pressed::Refused`]). `None` where it proves
    /// nothing.
    async fn taken(
        &self,
        window: Option<u64>,
        serial: Option<u32>,
        call: Option<&str>,
    ) -> Option<Pressed> {
        match self
            .wait_for(window, serial, |press| {
                if press.used {
                    return Some(Pressed::Refused("the press already ran another action"));
                }
                press.used = true;
                Some(match &press.signer {
                    None => Pressed::Here,
                    Some(signer) if press.call.as_deref() == call && call.is_some() => {
                        Pressed::Signed(Arc::clone(signer), press.proof.clone())
                    }
                    Some(_) => Pressed::Refused("the press was for another action"),
                })
            })
            .await
        {
            Looked::Answered(found) => found,
            Looked::PressedPast => Some(Pressed::Refused("the press never reached this window")),
            Looked::NotThere => None,
        }
    }

    /// Where in `window` the person's press issued serial `serial` was, while it is kept,
    /// whether or not it proved a call: `Some(None)` for a press at no point (a key), `None`
    /// where the compositor attested no such press in that window. A press not attested yet is
    /// no press here: this places a question, and never decides a call.
    #[expect(
        clippy::option_option,
        reason = "three states: no press of that serial in the window, a key's press at no point, and a press at a point"
    )]
    pub(super) fn find(
        &self,
        window: Option<u64>,
        serial: Option<u32>,
    ) -> Option<Option<PressPoint>> {
        let (window, serial) = (window?, serial?);
        match self.look(
            window,
            serial,
            tilo_clock::now(),
            &mut |press: &mut Press| Some(press.point),
        ) {
            Looked::Answered(found) => found,
            Looked::NotThere | Looked::PressedPast => None,
        }
    }

    /// Where in `window` the person's latest press was, while it is their latest and the window
    /// is there: where a question a call with no press asks there stands. `None` once they
    /// pressed elsewhere since.
    #[expect(
        clippy::option_option,
        reason = "three states, as in `find`: not the window's, a key's press, a press at a point"
    )]
    fn latest_in(&self, window: u64) -> Option<Option<PressPoint>> {
        let latest = *self.latest.lock_recover();
        latest.filter(|(_, on, _)| *on == window).map(|(.., at)| at)
    }

    /// What `answer` makes of the press in `window` issued `serial`, once the compositor attests
    /// it: [`Looked::NotThere`] for a window that went away first, and [`Looked::PressedPast`]
    /// once the compositor attests a later press there, after which this one will never come.
    async fn wait_for<T>(
        &self,
        window: Option<u64>,
        serial: Option<u32>,
        mut answer: impl FnMut(&mut Press) -> Option<T>,
    ) -> Looked<T> {
        let (Some(window), Some(serial)) = (window, serial) else {
            return Looked::NotThere;
        };
        // No compositor is open on this device to attest a press: the serial proves nothing, now
        // or ever, and a call naming it is decided as what it is rather than waited for.
        if self.links.lock_recover().is_empty() {
            return Looked::NotThere;
        }
        loop {
            // The wakes are registered before the look, so an attestation that lands between
            // the two is not missed.
            let attested = self.attested.notified();
            let departed = self.departed.notified();
            if self.gone.lock().is_ok_and(|gone| gone.contains(&window)) {
                return Looked::NotThere;
            }
            // The compositor attested the serial, but too late to prove the call.
            if self
                .stale
                .lock()
                .is_ok_and(|stale| stale.contains_key(&(window, serial)))
            {
                return Looked::NotThere;
            }
            // The serial was issued to another window: it proves nothing here, now or later.
            if self.issued_elsewhere(window, serial) {
                return Looked::NotThere;
            }
            if let Looked::Answered(found) =
                self.look(window, serial, tilo_clock::now(), &mut answer)
            {
                return Looked::Answered(found);
            }
            let newest = self
                .newest
                .lock()
                .ok()
                .and_then(|newest| newest.get(&window).map(|(_, serial)| *serial));
            // The compositor attested a later press in this window: its serials are ordered, so
            // this one will never come.
            if newest.is_some_and(|newest| newest > serial) {
                return Looked::PressedPast;
            }
            // The compositor attested this very press, and it has grown too old since: it proves
            // nothing now, and waiting would hold the call open until the next press.
            if newest == Some(serial) {
                return Looked::NotThere;
            }
            tokio::select! {
                () = attested => {}
                () = departed => {}
            }
        }
    }

    /// The press of `serial` on the shell's own surfaces proved `person`'s call `invocation`, when
    /// the compositor attested it there, fresh and unused, which this uses up.
    async fn prove_shell_call(
        &self,
        (invocation, person): (tilo_actions::InvocationId, String),
        serial: Option<u32>,
    ) {
        if !self
            .take(Some(runtime_collab::wire::shell::SHELL_SURFACES), serial)
            .await
        {
            return;
        }
        let Ok(mut proved) = self.proved.lock() else {
            return;
        };
        let now = tilo_clock::now();
        proved.retain(|(_, _, at)| now.saturating_duration_since(*at) <= MAX_PRESS_AGE);
        proved.push_back((invocation, person, now));
        while proved.len() > KEPT {
            let _ = proved.pop_front();
        }
    }

    /// Whether `person`'s press on the shell's own surfaces proved their call `invocation`,
    /// within [`MAX_PRESS_AGE`].
    fn proved(&self, invocation: tilo_actions::InvocationId, person: &str) -> bool {
        let Ok(proved) = self.proved.lock() else {
            return false;
        };
        let now = tilo_clock::now();
        proved.iter().any(|(proved, by, at)| {
            *proved == invocation
                && by == person
                && now.saturating_duration_since(*at) <= MAX_PRESS_AGE
        })
    }

    /// Whether the compositor issued `serial` to a window other than `window`: it names no press
    /// here, and a call naming it is refused rather than waited on.
    fn issued_elsewhere(&self, window: u64, serial: u32) -> bool {
        self.seen.lock().is_ok_and(|seen| {
            seen.iter()
                .any(|press| press.serial == serial && press.window != window)
        })
    }

    /// `answer` of the press, if it is there, without waiting: [`Looked::NotThere`] where it is
    /// not.
    fn look<T>(
        &self,
        window: u64,
        serial: u32,
        now: Instant,
        answer: &mut impl FnMut(&mut Press) -> Option<T>,
    ) -> Looked<T> {
        let Ok(mut seen) = self.seen.lock() else {
            return Looked::Answered(None);
        };
        seen.retain(|press| now.saturating_duration_since(press.at) <= MAX_PRESS_AGE);
        match seen
            .iter_mut()
            .find(|press| press.window == window && press.serial == serial)
        {
            Some(press) => Looked::Answered(answer(press)),
            None => Looked::NotThere,
        }
    }
}

impl super::AppBrokerState {
    /// The person pressed in `window` on their desktop at `point` in it, as the compositor that
    /// saw the input attested it over the shell link `link`: `serial` is the input serial it
    /// issued to that window with the press.
    pub(crate) fn note_press(
        &self,
        link: u64,
        (window, serial): (u64, u32),
        point: Option<PressPoint>,
    ) {
        self.presses
            .note(link, (window, serial), point, tilo_clock::now());
    }

    /// A shell link opened at `link`: its compositor's presses are attested here from now on
    /// ([`Presses::link_opened`]), so a call naming one waits for its attestation.
    pub(crate) fn shell_link_opened(&self, link: u64) {
        self.presses.link_opened(link);
    }

    /// The shell link `link` ended: the presses its compositor attested prove nothing more
    /// ([`Presses::link_ended`]).
    pub(crate) fn shell_link_ended(&self, link: u64) {
        self.presses.link_ended(link);
    }

    /// The member `signer` certifies pressed in `window`, as the act they signed on a page on
    /// that device says, which the device that shows the page checked and issued `serial` for:
    /// it proves the one call `call` hashes ([`tilo_actions::remote::press_call`]), decided as
    /// them on that device ([`Self::person_pressed`]).
    pub(crate) fn note_signed_press(
        &self,
        window: u64,
        serial: u32,
        (signer, call, proof): (
            tilo_user_identity::DeviceCert,
            String,
            tilo_actions::remote::SignedCall,
        ),
    ) {
        self.presses.noted(Press {
            link: None,
            window,
            serial,
            point: None,
            at: tilo_clock::now(),
            signer: Some(Arc::new(signer)),
            call: Some(call),
            proof: Some(Arc::new(proof)),
            used: false,
        });
    }

    /// A press older than the window it would prove, on [`TEST_LINK`], for a test that makes one.
    #[cfg(test)]
    pub(crate) fn note_stale_press(&self, window: u64, serial: u32) {
        let stale = tilo_clock::now()
            .checked_sub(MAX_PRESS_AGE)
            .and_then(|at| at.checked_sub(Duration::from_millis(1)));
        if let Some(stale) = stale {
            self.presses.note(TEST_LINK, (window, serial), None, stale);
        }
    }

    /// Who pressed, when the request of connection `peer_id` that names `serial`, the call `call`
    /// hashes ([`tilo_actions::remote::press_call`]), is a person's own press: issued to the
    /// window that connection is, within [`MAX_PRESS_AGE`], and not used for another call, which
    /// this uses it up. `None` when the connection names no window, the call names no serial, or
    /// the serial proves nothing.
    pub(super) async fn person_pressed(
        &self,
        peer_id: u64,
        serial: Option<u32>,
        call: &str,
    ) -> Option<Pressed> {
        self.presses
            .taken(self.window_of_peer(peer_id), serial, Some(call))
            .await
    }

    /// The own call `invocation` of the person whose root key is `person`, made on their shell's
    /// link, names `serial`: the compositor's serial of the press on the shell's own surfaces that
    /// made it, when it names one. Proved once that press is attested there, fresh and unused,
    /// the call runs as their act ([`Self::pressed_call`]); otherwise it is their plain call.
    pub(super) async fn shell_pressed(
        &self,
        (invocation, person): (tilo_actions::InvocationId, [u8; 32]),
        serial: Option<u32>,
    ) {
        self.presses
            .prove_shell_call((invocation, super::person_id_for_root(person)), serial)
            .await;
    }

    /// Whether the press of the person `person` (their member id) on the shell's own surfaces
    /// made their call `invocation` ([`Self::shell_pressed`]).
    pub(super) fn pressed_call(
        &self,
        invocation: tilo_actions::InvocationId,
        person: &str,
    ) -> bool {
        self.presses.proved(invocation, person)
    }

    /// The window connection `peer_id` is and where in it the person's press issued `serial`
    /// was, when the compositor attested that press to that window: where a question the call
    /// naming it raises stands. A call naming no serial stands at the person's latest press there
    /// while it is their latest. `None` when the connection names no window, or the press is no
    /// press in that window.
    pub(super) fn pressed_in_window(
        &self,
        peer_id: u64,
        serial: Option<u32>,
    ) -> Option<(u64, Option<PressPoint>)> {
        let window = self.window_of_peer(peer_id)?;
        let point = match serial {
            Some(_) => self.presses.find(Some(window), serial)?,
            None => self.presses.latest_in(window)?,
        };
        Some((window, point))
    }
}

/// The shell link a test's presses are attested on.
#[cfg(test)]
pub(crate) const TEST_LINK: u64 = 1;

#[cfg(test)]
mod tests {
    use super::*;

    fn at(start: Instant, ms: u64) -> Instant {
        start
            .checked_add(Duration::from_millis(ms))
            .expect("a near instant")
    }

    #[tokio::test]
    async fn a_press_proves_one_call_in_its_window_while_it_is_fresh() {
        let presses = Presses::default();
        let start = tilo_clock::now();
        presses.note(TEST_LINK, (7, 11), None, at(start, 0));
        assert!(
            presses.take(Some(7), Some(11)).await,
            "the window it was issued to"
        );
        assert!(
            !presses.take(Some(7), Some(11)).await,
            "one press proves one call"
        );
        assert!(
            !presses.take(Some(7), None).await,
            "a call that names no serial followed no press"
        );
        // Nothing will attest these: the windows they name go away, and the waits end.
        presses.window_gone(8);
        presses.window_gone(7);
        assert!(
            !presses.take(Some(8), Some(11)).await,
            "a press in another window proves nothing"
        );
        assert!(
            !presses.take(Some(7), Some(12)).await,
            "a serial the compositor did not issue to it proves nothing"
        );
    }

    /// A press of the person's at a window proves the calls it makes with the act their device
    /// signed for it only where that act's call, filled with the texts its fields showed, is the
    /// call the press makes: an act for another action, another text, or one that names no call
    /// proves nothing, and what that press makes is the app's own.
    #[test]
    fn a_press_at_a_window_proves_only_the_call_its_act_was_signed_for() {
        use tilo_actions::field_type::FieldType;
        use tilo_actions::remote::press_arguments::{PressArguments, PressSlot};
        use tilo_actions::remote::{InvokeArgument, InvokeRequest, RemoteActionTarget};
        let root = ed25519_dalek::SigningKey::from_bytes(&[3; 32]);
        let key = ed25519_dalek::SigningKey::from_bytes(&[4; 32]);
        let cert = tilo_peer_state::fixture::member_cert_with(&root, &key, "Ada's laptop", 0, None);
        let app = "so.tilo.passwords";
        let add = tilo_actions::ActionAddress::new("tl:so.tilo.passwords", "new item");
        let lock = tilo_actions::ActionAddress::new("tl:so.tilo.passwords", "lock");
        let template = PressArguments {
            address: add.clone(),
            slots: vec![(
                "title".to_owned(),
                PressSlot::Field {
                    key: "form~title".to_owned(),
                    ty: FieldType::Text,
                },
            )],
        };
        let typed = |title: &str| {
            InvokeArgument::Json(serde_json::Map::from_iter([(
                "title".to_owned(),
                serde_json::json!(title),
            )]))
        };
        let act_for = |press: Option<&PressArguments>, title: &str| {
            let mut act = serde_json::Map::from_iter([("form".to_owned(), serde_json::json!(1))]);
            if let Some(press) = press {
                act.insert("press".to_owned(), serde_json::to_value(press).unwrap());
                act.insert("texts".to_owned(), serde_json::json!({"form~title": title}));
            }
            tilo_server_protocol::invocation::sign_act_now(
                ("2b9e1f4c-0000-4000-8000-000000000001", app),
                act,
                &cert,
                &key,
                tilo_clock::unix_now_ns(),
            )
            .expect("the device signs its person's press")
        };
        let press_of = |act: &tilo_actions::remote::SignedCall,
                        address: &tilo_actions::ActionAddress,
                        argument: InvokeArgument| InvokeRequest {
            asks: false,
            invocation: act.signed.statement().invocation,
            target: RemoteActionTarget {
                provider: tilo_actions::remote::OWN_PROVIDER.to_owned(),
                address: address.clone(),
            },
            argument,
            context: None,
            confirmation: None,
            revision: None,
            on_behalf_of: None,
            wait_ms: None,
            appearance: None,
            signed: Some(Box::new(act.signed.clone())),
        };
        let kept = |presses: &Presses, act: &tilo_actions::remote::SignedCall| {
            presses
                .signed_for(act.signed.statement().invocation)
                .is_some_and(|kept| kept.signed.signature() == act.signed.signature())
        };
        let presses = Presses::default();
        let act = act_for(Some(&template), "Branch mail");
        presses.keep_signed(&press_of(&act, &add, typed("Branch mail")), act.clone());
        assert!(
            kept(&presses, &act),
            "the act whose call, filled with what its field showed, is the press's proves it"
        );
        let other_text = act_for(Some(&template), "Branch mail");
        presses.keep_signed(
            &press_of(&other_text, &add, typed("Bank")),
            other_text.clone(),
        );
        assert!(
            !kept(&presses, &other_text),
            "a press that makes the call with words its field never showed proves nothing"
        );
        let elsewhere = act_for(Some(&template), "Branch mail");
        presses.keep_signed(
            &press_of(&elsewhere, &lock, typed("Branch mail")),
            elsewhere.clone(),
        );
        assert!(
            !kept(&presses, &elsewhere),
            "an act signed for another action than the press runs proves nothing"
        );
        let unnamed = act_for(None, "Branch mail");
        presses.keep_signed(
            &press_of(&unnamed, &add, typed("Branch mail")),
            unnamed.clone(),
        );
        assert!(
            !kept(&presses, &unnamed),
            "an act that names no call proves nothing"
        );
    }

    /// A press a member signed on a page proves the one call they signed it for, as theirs on the
    /// device they signed it on: the same serial named again proves nothing, and named first by
    /// another call it is spent on that call's refusal.
    #[tokio::test]
    async fn a_signed_press_proves_only_the_call_it_was_signed_for() {
        let presses = Presses::default();
        let signer = tilo_user_identity::DeviceCert {
            user_public_key: [1; 32],
            device_public_key: [2; 32],
            device_label: "Ada's browser".into(),
            capabilities: tilo_user_identity::DeviceCapabilities::member(),
            issued_at_ns: 0,
            expires_at_ns: None,
            signature: [0; 64],
            issuer: None,
        };
        let review = tilo_actions::remote::press_call(
            &tilo_actions::ActionAddress::new("tl:so.tilo.migrate:run-1", "review"),
            &tilo_actions::remote::InvokeArgument::None,
        );
        let forget = tilo_actions::remote::press_call(
            &tilo_actions::ActionAddress::new("tl:so.tilo.migrate:run-1", "forget"),
            &tilo_actions::remote::InvokeArgument::None,
        );
        let press = |serial| Press {
            link: None,
            window: 7,
            serial,
            point: None,
            at: tilo_clock::now(),
            signer: Some(Arc::new(signer.clone())),
            call: Some(review.clone()),
            proof: None,
            used: false,
        };
        presses.noted(press(3));
        let taken = presses.taken(Some(7), Some(3), Some(&review)).await;
        assert!(
            matches!(&taken, Some(Pressed::Signed(cert, _)) if **cert == signer),
            "its signer's: {taken:?}"
        );
        assert!(
            matches!(
                presses.taken(Some(7), Some(3), Some(&review)).await,
                Some(Pressed::Refused(_))
            ),
            "replayed, it is refused"
        );
        presses.noted(press(4));
        assert!(
            matches!(
                presses.taken(Some(7), Some(4), Some(&forget)).await,
                Some(Pressed::Refused(_))
            ),
            "spent on another action, it is refused"
        );
        assert!(
            matches!(
                presses.taken(Some(7), Some(4), Some(&review)).await,
                Some(Pressed::Refused(_))
            ),
            "and is refused after"
        );
        presses.noted(press(5));
        assert!(
            !presses.take(Some(7), Some(5)).await,
            "no call of this screen's own takes a signed press"
        );
    }

    #[tokio::test]
    async fn a_press_says_where_it_was_after_it_proved_its_call() {
        let presses = Presses::default();
        let point = PressPoint { x: 120, y: 48 };
        presses.note(TEST_LINK, (7, 11), Some(point), tilo_clock::now());
        assert_eq!(presses.find(Some(8), Some(11)), None, "another window's");
        assert!(presses.take(Some(7), Some(11)).await);
        assert_eq!(
            presses.find(Some(7), Some(11)),
            Some(Some(point)),
            "the question its call raises stands where it was"
        );
        assert!(!presses.take(Some(7), Some(11)).await, "still one call");
    }

    /// A device no compositor's link is open on (a phone's own session): a call naming a press
    /// is decided at once as the app's own, never held for a press nothing will attest.
    #[tokio::test]
    async fn a_press_no_link_can_attest_is_no_press_at_once() {
        let presses = Presses::default();
        let decided =
            tokio::time::timeout(Duration::from_secs(4), presses.take(Some(7), Some(11))).await;
        assert!(
            matches!(decided, Ok(false)),
            "no press here never proves a call, and is not waited for: {decided:?}"
        );
    }

    #[tokio::test]
    async fn a_press_the_shell_link_still_carries_is_waited_for() {
        let presses = std::sync::Arc::new(Presses::default());
        // The compositor's link is open, so the press it carries is on its way.
        presses.link_opened(TEST_LINK);
        let behind = std::sync::Arc::clone(&presses);
        let start = tilo_clock::now();
        let noting = tokio::task::spawn_blocking(move || {
            std::thread::sleep(Duration::from_millis(10));
            behind.note(TEST_LINK, (5, 33), None, start);
        });
        assert!(
            presses.take(Some(5), Some(33)).await,
            "the attestation arrived while the call waited"
        );
        noting.await.expect("the note lands");
        assert!(!presses.take(Some(5), Some(33)).await, "used once");
    }

    #[tokio::test]
    async fn a_press_on_the_shells_own_surfaces_proves_one_call_of_its_person() {
        use runtime_collab::wire::shell::SHELL_SURFACES;
        let presses = Presses::default();
        let (pick, again, unpressed) = (
            tilo_actions::InvocationId::new(),
            tilo_actions::InvocationId::new(),
            tilo_actions::InvocationId::new(),
        );
        let ada = || "ada".to_owned();
        presses.note(TEST_LINK, (SHELL_SURFACES, 40), None, tilo_clock::now());
        presses.note(TEST_LINK, (7, 41), None, tilo_clock::now());
        presses.prove_shell_call((pick, ada()), Some(40)).await;
        assert!(presses.proved(pick, "ada"), "the palette's pick is her act");
        assert!(
            !presses.proved(pick, "bo"),
            "it is nobody else's act, whatever call names the invocation"
        );
        presses.prove_shell_call((again, ada()), Some(40)).await;
        assert!(!presses.proved(again, "ada"), "one press proves one call");
        presses.prove_shell_call((unpressed, ada()), None).await;
        // The windows each serial is not issued to go away, and the waits end.
        presses.window_gone(7);
        presses.window_gone(SHELL_SURFACES);
        presses.prove_shell_call((unpressed, ada()), Some(41)).await;
        assert!(
            !presses.proved(unpressed, "ada"),
            "no serial, or one an app's window was issued, proves the shell's call"
        );
        assert!(
            !presses.take(Some(7), Some(40)).await,
            "no app's window takes a press on the shell's surfaces"
        );
    }

    #[tokio::test]
    async fn a_press_older_than_the_window_proves_nothing() {
        let presses = Presses::default();
        let start = tilo_clock::now();
        let stale = start
            .checked_sub(MAX_PRESS_AGE)
            .and_then(|at| at.checked_sub(Duration::from_millis(1)))
            .expect("the test's clock is past its press window");
        presses.note(TEST_LINK, (7, 21), None, stale);
        assert!(!presses.take(Some(7), Some(21)).await);
    }

    /// The session hands the press on its own pass, so a call can name its serial well before the
    /// daemon hears it. The call is decided when the attestation arrives, however late: no clock
    /// decides it for the compositor.
    #[tokio::test]
    async fn an_attestation_that_arrives_late_still_proves_the_call() {
        let presses = std::sync::Arc::new(Presses::default());
        presses.link_opened(TEST_LINK);
        let behind = std::sync::Arc::clone(&presses);
        let start = tilo_clock::now();
        let noting = tokio::task::spawn_blocking(move || {
            std::thread::sleep(Duration::from_millis(250));
            behind.note(TEST_LINK, (5, 33), None, start);
        });
        assert!(
            presses.take(Some(5), Some(33)).await,
            "the attestation arrived after more than a hundred milliseconds and still proved the call"
        );
        noting.await.expect("the note lands");
        assert!(!presses.take(Some(5), Some(33)).await, "used once");
    }

    /// A call waiting on a press in a window that goes away waits no more: nothing will attest it.
    #[tokio::test]
    async fn a_press_in_a_window_that_went_away_ends_the_wait() {
        let presses = std::sync::Arc::new(Presses::default());
        presses.link_opened(TEST_LINK);
        let behind = std::sync::Arc::clone(&presses);
        let departing = tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(20)).await;
            behind.window_gone(5);
        });
        assert!(
            !presses.take(Some(5), Some(33)).await,
            "the window went away and proves nothing"
        );
        departing.await.expect("the window goes");
    }

    /// A call names the window's newest press after it grew too old (a control the person
    /// reached without pressing again, as an accessibility action does): it proves nothing, and
    /// the call is decided at once rather than held until the next press.
    #[tokio::test]
    async fn a_press_that_grew_old_is_not_waited_for() {
        let presses = Presses::default();
        let old = tilo_clock::now()
            .checked_sub(MAX_PRESS_AGE)
            .and_then(|at| at.checked_sub(Duration::from_millis(1)))
            .expect("the test's clock is past its press window");
        presses.note(TEST_LINK, (7, 40), None, tilo_clock::now());
        assert!(
            presses.take(Some(7), Some(40)).await,
            "fresh, it proves its call"
        );
        // The same press, kept past its age, as the clock moves on.
        if let Ok(mut seen) = presses.seen.lock() {
            for press in seen.iter_mut() {
                press.at = old;
            }
        }
        let taken = tokio::time::timeout(
            Duration::from_secs(5),
            presses.taken(Some(7), Some(40), None),
        )
        .await
        .expect("the call is decided at once");
        assert!(taken.is_none(), "an old press proves nothing: {taken:?}");
    }

    /// A call names a serial the compositor never attested. Once the compositor attests a later
    /// press in that window, its serials being ordered say the named one will never come: the
    /// call is refused instead of holding the connection open. A real press attested later still
    /// proves its own call.
    #[tokio::test]
    async fn a_serial_the_compositor_pressed_past_is_refused() {
        let presses = std::sync::Arc::new(Presses::default());
        // The link is open: the press the call names is one its compositor may yet carry.
        presses.link_opened(TEST_LINK);
        let behind = std::sync::Arc::clone(&presses);
        let start = tilo_clock::now();
        let noting = tokio::task::spawn_blocking(move || {
            std::thread::sleep(Duration::from_millis(20));
            behind.note(TEST_LINK, (5, 34), None, start);
        });
        let taken = presses.taken(Some(5), Some(33), None).await;
        assert!(
            matches!(taken, Some(Pressed::Refused(_))),
            "the press the call named can never come: {taken:?}"
        );
        noting.await.expect("the note lands");
        // A press the compositor attested before its call still proves that call.
        presses.note(TEST_LINK, (5, 35), None, tilo_clock::now());
        assert!(
            presses.take(Some(5), Some(35)).await,
            "the later press proves its own call"
        );
    }
}
