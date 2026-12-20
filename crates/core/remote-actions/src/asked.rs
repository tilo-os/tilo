//! The asked records a host keeps, and the one place a person's answer to one is admitted.
//!
//! Each record is the call that waits, as its dispatch handed it over, beside what its person
//! is shown and the dispatch that keeps it. An answer is admitted only from the person the
//! record asks, only while it is asked, and only once: the record leaves asked before the call
//! is handed back, so a second answer, or the same one again, finds nothing to answer.
//!
//! A record that waits is kept in the host's own state as well ([`AskedKeeping`]): the call
//! is suspended in it, and once the host started again it waits in it still, for its person
//! to answer as before. An approve then admits it as a new call under its id, for the caller
//! kept with it.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock, Weak};

use tilo_action_policy::{Answer, Grantee};
use tilo_action_types::ActionKind;
use tilo_lock::MutexRecover as _;
use zeroize::Zeroizing;

use tilo_actions::outcome::InvocationId;
use tilo_actions::remote::asked::{
    Approval, ApprovalsHanded, Asked, AskedBy, AskedDispatch, AskedFacts, AskedGrants,
    AskedKeeping, AskedRecords, DEVICE_ADD_SPAN_MS, DEVICES_KIND, Giving, KeptAsk, KeptParts,
    Offer, RecordRef, Resolve, answering_person, asked_person,
};
use tilo_actions::remote::secret_arguments::{
    SecretParameters, restore, secret_arguments, without_secrets,
};
use tilo_actions::remote::{ActionCallError, Caller, Completer, InvokeRequest, Pending, pending};

/// The most answered records kept beside the asked ones; the oldest go first.
const ANSWERED_KEPT: usize = 1024;

/// The most calls that wait for one person's answer at a time: one more is refused, so no
/// caller buries their questions under its own.
pub const MOST_WAITING: usize = 32;

/// What keeping one call more than [`MOST_WAITING`] for a person is refused with.
pub const TOO_MANY_WAIT: &str = "Too many questions already wait for this person's answer: answer or decline some of them first";

/// What answering from a device that is not the person's own is refused with.
pub const ON_YOUR_DEVICE: &str = "This is answered on a device of your own";

/// What a resolve of a record nobody asks the caller is refused with.
pub const NOT_YOURS: &str = "Only the person this question asks can answer it";
/// What a resolve of a record no longer asked is refused with.
pub const ANSWERED: &str = "This question was answered already";
/// What a resolve naming no record kept here is refused with.
pub const NOTHING_ASKED: &str = "Nothing waits for an answer under that record";
/// What an answer from another device to a question answered only where it was asked (what
/// the person types in secret, the files they pick) is refused with.
pub const ANSWERED_THERE: &str = "This question is answered on the device that asked it";
/// What an approve and grant of a call the answering device signs each time is refused with
/// ([`tilo_actions::remote::asked::AskedDispatch::signed_with_yes`]).
pub const SIGNED_EACH_TIME: &str = "Your device signs this each time you allow it: allow it once";
/// What an approve of a call whose secret this device no longer holds is refused with: it was
/// asked before the device started again, and its record never kept the secret.
pub const SECRET_GONE: &str = "This was asked before the device restarted, so its secret is no \
                               longer here: ask again";

/// What a call kept for a device that keeps the person's root is refused with where it carries
/// an argument its record keeps nothing of: a secret, or any argument of an action described
/// nowhere here.
pub const SEALED_AT_ROOT: &str = "This carries what only this device may hold, and a device of \
                                  yours that keeps your identity could not run it";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Status {
    Asked,
    Running,
    Declined,
    Withdrawn,
}

struct Record {
    at: RecordRef,
    /// A question about a resource that exists on this device alone. Its facts and the call
    /// waiting behind them never enter the workspace's record or a listing on another device.
    local: bool,
    invocation: InvocationId,
    /// The person asked, their root key in hex.
    person: String,
    caller: Caller,
    request: InvokeRequest,
    facts: AskedFacts,
    asked_at_ms: u64,
    status: Status,
    /// Whether the approved call was admitted from a frame once already
    /// ([`ApprovalsHanded::admits_approval`]).
    relayed: bool,
    /// The dispatch that keeps the call, by its name ([`AskedStore::for_dispatch`]).
    dispatch: String,
    /// What it needs to admit the call again ([`AskedDispatch::context`]).
    context: serde_json::Value,
    /// The arguments as its person changed them with their approve, which the call was admitted
    /// again with: kept beside the call as it was asked.
    edited: Option<serde_json::Map<String, serde_json::Value>>,
    /// The window a person's press asked it in ([`AskedDispatch::pressed`]): where its question
    /// stands.
    pressed: Option<tilo_actions::remote::asked::Pressed>,
    /// The arguments the call carried that its record keeps none of, by name
    /// ([`KeptAsk::sealed`]): [`Self::request`] is the call without them.
    sealed: Vec<String>,
    /// Their values, while this device holds them: from the call until it is answered.
    held: Option<Held>,
    /// A digest of them, from the call on ([`digest_of`]).
    digest: Option<[u8; 32]>,
}

/// The values of a call's sealed arguments, held in this device's memory alone while its record
/// waits, and wiped once it is answered.
struct Held {
    /// The arguments, as JSON.
    values: Zeroizing<Vec<u8>>,
}

impl Held {
    /// The sealed arguments `sealed` of a call, held: none where it carried none.
    fn of(sealed: &serde_json::Map<String, serde_json::Value>) -> Option<Self> {
        if sealed.is_empty() {
            return None;
        }
        Some(Self {
            values: encoded(sealed),
        })
    }

    /// The held arguments, as the call carried them.
    fn arguments(&self) -> Option<serde_json::Map<String, serde_json::Value>> {
        serde_json::from_slice(&self.values).ok()
    }
}

/// `sealed` as JSON, wiped once it is dropped.
fn encoded(sealed: &serde_json::Map<String, serde_json::Value>) -> Zeroizing<Vec<u8>> {
    Zeroizing::new(
        serde_json::Value::Object(sealed.clone())
            .to_string()
            .into_bytes(),
    )
}

/// A digest of the sealed arguments `sealed`, to tell a frame that carries the call again that
/// it carries the same ones: none where it carried none.
fn digest_of(sealed: &serde_json::Map<String, serde_json::Value>) -> Option<[u8; 32]> {
    (!sealed.is_empty()).then(|| *blake3::hash(&encoded(sealed)).as_bytes())
}

/// The arguments `answer` changes `record`'s call to, through the form its ask offers
/// ([`AskedFacts::form`]): each edit sets one field the form lets the person change, keeping its
/// type. `None` where it changes none.
fn edited_arguments(
    record: &Record,
    answer: &Resolve,
) -> Result<Option<serde_json::Map<String, serde_json::Value>>, ActionCallError> {
    if answer.edits.is_empty() {
        return Ok(None);
    }
    if answer.resolution == Offer::Decline {
        return Err(refused("A decline changes no arguments"));
    }
    let tilo_actions::remote::InvokeArgument::Json(arguments) = &record.request.argument else {
        return Err(refused("This call takes no arguments to change"));
    };
    let form = tilo_actions::Draft {
        fields: record.facts.form.clone(),
        ..tilo_actions::Draft::default()
    };
    form.apply_edits(arguments, &answer.edits)
        .map(Some)
        .map_err(|why| refused(&why))
}

impl Record {
    /// A program's key, an agent or a forwarded call cannot stand in for someone at a
    /// private page. A question that takes a secret or a file also names its own device.
    fn on_required_device(&self, caller: &Caller) -> bool {
        if self.local
            && (caller.is_from_another_device()
                || caller.is_foreign_device()
                || caller.forwarder().is_some()
                || caller.key().is_some()
                || caller.acting().is_agent()
                || caller.acting().is_automation()
                || caller.acting().is_bot())
        {
            return false;
        }
        self.at.device.as_ref().is_none_or(|device| {
            caller
                .device_public_key()
                .is_none_or(|key| hex::encode(key) == *device)
        })
    }

    /// Only a question that may leave this device can be written to the workspace.
    fn kept(&self) -> Option<KeptAsk> {
        if self.local {
            return None;
        }
        Some(KeptAsk {
            at: self.at.clone(),
            person: self.person.clone(),
            caller: self.caller.kept(),
            request: self.request.clone(),
            facts: self.facts.clone(),
            asked_at_ms: self.asked_at_ms,
            dispatch: self.dispatch.clone(),
            context: self.context.clone(),
            taken: None,
            seen: None,
            outcome: None,
            edited: self.edited.clone(),
            pressed: self.pressed.clone(),
            sealed: self.sealed.clone(),
            written_by: None,
        })
    }
}

#[derive(Default)]
struct Kept {
    records: Vec<Record>,
    changed: Vec<Completer<()>>,
}

impl Kept {
    fn find(&mut self, at: &RecordRef) -> Option<&mut Record> {
        self.records.iter_mut().find(|record| record.at == *at)
    }

    /// Detach the listings waiting for this change and forget the oldest answered records
    /// beyond [`ANSWERED_KEPT`].
    fn moved(&mut self) -> Vec<Completer<()>> {
        let answered = self
            .records
            .iter()
            .filter(|record| record.status != Status::Asked)
            .count();
        let mut excess = answered.saturating_sub(ANSWERED_KEPT);
        self.records.retain(|record| {
            if excess > 0 && record.status != Status::Asked {
                excess = excess.saturating_sub(1);
                false
            } else {
                true
            }
        });
        std::mem::take(&mut self.changed)
    }
}

/// A wake can synchronously register the next watch. Only notify after dropping the store lock.
fn notify_listings(waiting: Vec<Completer<()>>) {
    for waiter in waiting {
        waiter.complete(());
    }
}

/// The asked records of a host's workspaces, kept in memory with the calls that wait in them.
#[derive(Default)]
pub struct AskedStore {
    kept: Mutex<Kept>,
    grants: OnceLock<Arc<dyn AskedGrants>>,
    keeping: OnceLock<Arc<dyn AskedKeeping>>,
    /// Each dispatch that keeps calls here, by its name.
    dispatches: Mutex<HashMap<String, Weak<dyn AskedDispatch>>>,
    /// The device this store asks on, its key in hex: where a question answered only where it
    /// was asked is answered.
    here: OnceLock<String>,
    /// What each call's action declares secret, as the device's dispatch reads it from its
    /// registry of actions ([`Self::keep_no_secrets`]): held here in memory alone, never kept
    /// with a record.
    secrets: OnceLock<SecretParameters>,
}

/// One dispatch's way into an [`AskedStore`]: what it writes is kept as its own, so a person's
/// approve of it comes back to it.
struct DispatchRecords {
    store: Arc<AskedStore>,
    name: String,
    dispatch: Weak<dyn AskedDispatch>,
}

impl AskedStore {
    /// Ask on the device whose key is `device`: a question answered only where it was asked
    /// ([`AskedFacts::answered_where_asked`]) names it, and is answered only from it.
    pub fn asks_on(&self, device: &[u8; 32]) {
        let _ = self.here.set(hex::encode(device));
    }

    /// Keep none of the arguments `secrets` names for a call's action with its record, from now
    /// on: their values are held in this device's memory alone until the call is answered, and
    /// one asked before the device started again is refused, never run without them. Named
    /// once, by the device's dispatch.
    pub fn keep_no_secrets(&self, secrets: SecretParameters) {
        let _ = self.secrets.set(secrets);
    }

    /// The arguments of `request` whose values no record keeps, by name: those its action
    /// declares secret, or every one where no descriptor of it is found. None where nothing
    /// named what is secret ([`Self::keep_no_secrets`]).
    fn secrets_of(&self, request: &InvokeRequest) -> Vec<String> {
        self.secrets.get().map_or_else(Vec::new, |secrets| {
            secret_arguments(request, secrets(&request.target))
        })
    }

    /// The device this store asks on, its key in hex, once it is told ([`Self::asks_on`]).
    #[must_use]
    pub fn here(&self) -> Option<&str> {
        self.here.get().map(String::as_str)
    }

    /// The one store a host keeps the calls that wait in: grants people give with an approve
    /// are written through `grants`, every record that waits is kept through `keeping` as well,
    /// and each of `earlier` — the records kept before the host started — waits here again.
    /// Both `grants` and `keeping` are the host's own, and a host that supplies neither keeps a
    /// store that forgets its records and grants nothing.
    ///
    /// # Errors
    /// A store that keeps its records somewhere already.
    pub fn opened(
        grants: Option<Arc<dyn AskedGrants>>,
        keeping: Option<Arc<dyn AskedKeeping>>,
        earlier: Vec<KeptAsk>,
    ) -> Result<Arc<Self>, String> {
        let store = Arc::new(Self::default());
        if let Some(grants) = grants {
            store.grants_through(grants);
        }
        match keeping {
            Some(keeping) => store.keep_through(keeping, earlier)?,
            None if earlier.is_empty() => {}
            None => {
                return Err("a store handed records to wait for keeps them nowhere".to_owned());
            }
        }
        Ok(store)
    }

    /// Write the grants people give with an approve through `grants`; without, no answer
    /// grants anything.
    pub fn grants_through(&self, grants: Arc<dyn AskedGrants>) {
        let _ = self.grants.set(grants);
    }

    /// Keep every record that waits through `keeping` as well, and wait in this store again
    /// for each of `earlier`, the records it kept before the host started: once.
    ///
    /// # Errors
    /// A store that keeps its records somewhere already.
    pub fn keep_through(
        &self,
        keeping: Arc<dyn AskedKeeping>,
        earlier: Vec<KeptAsk>,
    ) -> Result<(), String> {
        self.keeping
            .set(keeping)
            .map_err(|_| "this store keeps its records already".to_owned())?;
        let mut kept = self.kept.lock_recover();
        for ask in earlier {
            // A call kept for a device that keeps the person's root is taken in where one does
            // ([`Self::take_in`]), by how it stands then.
            if ask.dispatch == tilo_actions::remote::asked::AT_ROOT || kept.find(&ask.at).is_some()
            {
                continue;
            }
            kept.records.push(Record {
                local: false,
                invocation: ask.request.invocation,
                at: ask.at,
                person: ask.person,
                caller: ask.caller.restored(),
                request: ask.request,
                facts: ask.facts,
                asked_at_ms: ask.asked_at_ms,
                status: Status::Asked,
                relayed: false,
                dispatch: ask.dispatch,
                context: ask.context,
                edited: None,
                pressed: ask.pressed,
                sealed: ask.sealed,
                held: None,
                digest: None,
            });
        }
        let waiting = kept.moved();
        drop(kept);
        notify_listings(waiting);
        Ok(())
    }

    /// The records the dispatch `name` writes its waiting calls through: an approve of one is
    /// handed back to it, also one it wrote before the host started again under that name.
    #[must_use]
    pub fn for_dispatch(
        self: &Arc<Self>,
        name: &str,
        dispatch: Weak<dyn AskedDispatch>,
    ) -> Arc<dyn AskedRecords> {
        self.dispatches
            .lock_recover()
            .insert(name.to_owned(), dispatch.clone());
        Arc::new(DispatchRecords {
            store: Arc::clone(self),
            name: name.to_owned(),
            dispatch,
        })
    }

    /// The records calls are written through for the dispatch `name`, which runs elsewhere or
    /// is registered on its own ([`Self::for_dispatch`]): `context` says what is kept beside
    /// each call as it is written ([`AskedDispatch::context`]), and is never handed an answer.
    /// What a host that keeps no person's root writes a call for one that does through.
    #[must_use]
    pub fn writes_for(
        self: &Arc<Self>,
        name: &str,
        context: Weak<dyn AskedDispatch>,
    ) -> Arc<dyn AskedRecords> {
        Arc::new(DispatchRecords {
            store: Arc::clone(self),
            name: name.to_owned(),
            dispatch: context,
        })
    }

    /// The dispatch `name`, while it runs.
    fn dispatch(&self, name: &str) -> Weak<dyn AskedDispatch> {
        self.dispatches
            .lock_recover()
            .get(name)
            .cloned()
            .unwrap_or_else(|| -> Weak<dyn AskedDispatch> { Weak::<Gone>::new() })
    }

    /// Keep `parts` of `record` where the host keeps the records that wait, if it keeps them
    /// anywhere.
    fn keep(&self, record: &KeptAsk, parts: KeptParts) {
        if let Some(keeping) = self.keeping.get() {
            keeping.keep(record, parts);
        }
    }

    /// Forget the record `at` where the host keeps them: it waits no more.
    fn forget(&self, at: &RecordRef) {
        if let Some(keeping) = self.keeping.get() {
            keeping.forget(at);
        }
    }

    /// The record kept here under the address `record`, with the workspace it is in.
    #[must_use]
    pub fn record(&self, record: &str) -> Option<RecordRef> {
        self.kept
            .lock_recover()
            .records
            .iter()
            .find(|kept| kept.at.record == record)
            .map(|kept| kept.at.clone())
    }

    /// Ask about a device-local resource through an already registered dispatch. The person
    /// sees the same facts and answers through the same admission as any other question. This
    /// one waits only in memory, and only the device that owns the resource can answer.
    ///
    /// # Errors
    /// The device or dispatch is absent, or the call cannot be asked of its person.
    pub fn ask_here(
        &self,
        name: &str,
        workspace: &str,
        caller: &Caller,
        request: &InvokeRequest,
        facts: &AskedFacts,
    ) -> Result<RecordRef, String> {
        let dispatch = self.dispatch(name);
        if self.here().is_none()
            || dispatch.upgrade().is_none()
            || name == tilo_actions::remote::asked::AT_ROOT
        {
            return Err("This question needs the device that asked it".to_owned());
        }
        self.write(workspace, caller, request, facts, (name, &dispatch), true)
    }

    fn write(
        &self,
        workspace: &str,
        caller: &Caller,
        request: &InvokeRequest,
        facts: &AskedFacts,
        (name, dispatch): (&str, &Weak<dyn AskedDispatch>),
        local: bool,
    ) -> Result<RecordRef, String> {
        let person = asked_person(caller).ok_or("the call acts for no person to ask")?;
        // The secret a call carries is held here alone, never kept with its record.
        let (request, sealed) = &without_secrets(request, &self.secrets_of(request));
        // A call kept for a device that keeps the person's root runs there, from its record
        // alone: what this device held back would never reach it, and the person's yes would
        // run nothing.
        if name == tilo_actions::remote::asked::AT_ROOT && !sealed.is_empty() {
            return Err(SEALED_AT_ROOT.to_owned());
        }
        let at = RecordRef {
            workspace: workspace.to_owned(),
            // The invocation's own id: what the workspace's invocations publish it under.
            record: request.invocation.0.to_string(),
            device: (local || facts.answered_where_asked())
                .then(|| self.here.get().cloned())
                .flatten(),
        };
        let mut kept = self.kept.lock_recover();
        if let Some(record) = kept.find(&at) {
            // The same call kept again (a retry under its id) is the record already kept.
            return if record.status == Status::Asked
                && tilo_actions::remote::asked::same_call(&record.request, request)
            {
                Ok(at)
            } else {
                Err(ANSWERED.to_owned())
            };
        }
        let waiting = kept
            .records
            .iter()
            .filter(|record| record.status == Status::Asked && record.person == person)
            .count();
        if waiting >= MOST_WAITING {
            return Err(TOO_MANY_WAIT.to_owned());
        }
        let (context, pressed) =
            dispatch
                .upgrade()
                .map_or((serde_json::Value::Null, None), |dispatch| {
                    (
                        dispatch.context(request.invocation),
                        dispatch.pressed(request.invocation),
                    )
                });
        let record = Record {
            at: at.clone(),
            local,
            invocation: request.invocation,
            person,
            caller: caller.clone(),
            request: request.clone(),
            facts: facts.clone(),
            asked_at_ms: tilo_clock::unix_now_ms(),
            status: Status::Asked,
            relayed: false,
            dispatch: name.to_owned(),
            context,
            edited: None,
            pressed,
            sealed: sealed.keys().cloned().collect(),
            held: Held::of(sealed),
            digest: digest_of(sealed),
        };
        if let Some(ask) = record.kept() {
            self.keep(&ask, KeptParts::ASKED);
        }
        kept.records.push(record);
        let waiting = kept.moved();
        drop(kept);
        notify_listings(waiting);
        Ok(at)
    }

    /// Answer the record `at` as `answering` says ([`Resolve`]): admitted only from the person
    /// it asks, only while it is asked, with an answer it offers and a choice among its own.
    /// An approve hands the call back to the dispatch that keeps it, which admits it again for
    /// its original caller; a decline ends it, its caller told so; an approve and grant writes
    /// the grant first. Answered once the call is admitted again or ended, not once it ran.
    pub fn resolve(
        self: &Arc<Self>,
        at: &RecordRef,
        answering: &Caller,
        answer: &Resolve,
    ) -> Pending<Result<(), ActionCallError>> {
        // A call run at a device that keeps the person's root stays in its record until how it
        // ended is written there ([`Self::settle`]): a restart in between resumes it.
        let (at_root, local) = self
            .kept
            .lock_recover()
            .find(at)
            .map(|record| {
                (
                    record.dispatch == tilo_actions::remote::asked::AT_ROOT,
                    record.local,
                )
            })
            .unwrap_or_default();
        let admitted = self.admit(at, answering, answer);
        if admitted.is_ok() && !at_root && !local {
            self.forget(at);
        }
        match admitted {
            Err(error) => Pending::ready(Err(error)),
            Ok(Admitted::Gone(caller, invocation, dispatch)) => {
                if at_root {
                    // The device that asked reads that it ended.
                    self.settle_for(invocation, secret_gone(invocation));
                } else if let Some(dispatch) = self.dispatch(&dispatch).upgrade() {
                    dispatch.withdrawn(&caller, invocation, SECRET_GONE);
                }
                Pending::ready(Err(refused(SECRET_GONE)))
            }
            Ok(Admitted::Declined(caller, invocation, dispatch, refusal)) => {
                let dispatch = self.dispatch(&dispatch);
                let declined = move || match dispatch.upgrade() {
                    Some(dispatch) => dispatch.declined(&caller, invocation),
                    // The call ended with the dispatch that kept it: nothing runs it.
                    None => Ok(()),
                };
                let Some((grant, giving)) = refusal else {
                    return Pending::ready(declined());
                };
                let Some(grants) = self.grants.get() else {
                    self.reopen(at);
                    return Pending::ready(Err(refused("No refusal can be written here")));
                };
                let written = grants.grant(&at.workspace, &giving, grant);
                let (done, answer) = pending();
                let (store, at) = (Arc::clone(self), at.clone());
                written.then(move |written| {
                    done.complete(match written {
                        Some(Ok(())) => declined(),
                        unwritten => {
                            store.reopen(&at);
                            Err(not_written("The refusal was not written", unwritten))
                        }
                    });
                });
                answer
            }
            Ok(Admitted::Approved(caller, request, (dispatch, context))) => Pending::ready(
                readmit(&self.dispatch(&dispatch), &caller, *request, &context),
            ),
            Ok(Admitted::Granting(caller, request, (dispatch, context), grant, giving)) => {
                let dispatch = self.dispatch(&dispatch);
                let Some(grants) = self.grants.get() else {
                    self.reopen(at);
                    return Pending::ready(Err(refused(
                        "No grant can be written here; approve it once instead",
                    )));
                };
                let written = grants.grant(&at.workspace, &giving, grant);
                let (done, answer) = pending();
                let (store, at) = (Arc::clone(self), at.clone());
                written.then(move |written| {
                    let result = match written {
                        Some(Ok(())) => {
                            store.release_held(&at);
                            readmit(&dispatch, &caller, *request, &context)
                        }
                        unwritten => {
                            store.reopen(&at);
                            Err(not_written("The grant was not written", unwritten))
                        }
                    };
                    done.complete(result);
                });
                answer
            }
        }
    }

    /// The grant `resolution`, a person's answer to `record`, writes: an approve and grant's
    /// lasting one. A call whose dispatch runs nothing on the answer is the asker's own to make
    /// again, so their answer is the grant it is decided by then: approve gives it once, and
    /// decline refuses it, where their app permissions show and change it.
    fn grant_answered(
        &self,
        record: &Record,
        resolution: Offer,
    ) -> Result<Option<tilo_action_policy::Grant>, ActionCallError> {
        let runs_nothing = self
            .dispatch(&record.dispatch)
            .upgrade()
            .is_some_and(|dispatch| dispatch.runs_nothing());
        Ok(match resolution {
            Offer::ApproveAndGrant => Some(grant_of(record, Answer::Allow)?),
            Offer::Approve if runs_nothing => Some(
                grant_of(record, Answer::Allow)?.with_lifetime(tilo_action_types::Lifetime::Once),
            ),
            Offer::Decline if runs_nothing => Some(grant_of(record, Answer::Deny)?),
            Offer::Approve | Offer::Decline => None,
        })
    }

    /// Check `answer` to the record `at` from `answering` and take the record out of asked.
    fn admit(
        &self,
        at: &RecordRef,
        answering: &Caller,
        answer: &Resolve,
    ) -> Result<Admitted, ActionCallError> {
        let person = answering_person(answering).ok_or_else(|| refused(NOT_YOURS))?;
        // A person at a device that is not theirs made the call there; only a device of their own
        // answers for them, so the device that asked never approves itself.
        if answering.is_foreign_device() {
            return Err(refused(ON_YOUR_DEVICE));
        }
        let mut kept = self.kept.lock_recover();
        let record = kept.find(at).ok_or_else(|| refused(NOTHING_ASKED))?;
        if record.person != person {
            return Err(refused(NOT_YOURS));
        }
        if record.status != Status::Asked {
            return Err(refused(ANSWERED));
        }
        // A call only the person's root signs is answered where a device keeps it: elsewhere no
        // dispatch runs it, and the record waits on for that device.
        if record.dispatch == tilo_actions::remote::asked::AT_ROOT
            && self.dispatch(&record.dispatch).upgrade().is_none()
        {
            return Err(refused(tilo_actions::remote::asked::ANSWERED_AT_ROOT));
        }
        // What is typed in secret, or picked from the device's files, reaches the asker only on
        // the device that asked: answered by the person there (a caller of no other device's).
        if !record.on_required_device(answering) {
            return Err(refused(ANSWERED_THERE));
        }
        if !Offer::of(&record.facts).contains(&answer.resolution) {
            return Err(refused("This question does not offer that answer"));
        }
        admits_what_it_takes(&record.facts, answer)?;
        let edited = edited_arguments(record, answer)?;
        admits_choice(&record.facts, answer)?;
        let grant = self
            .grant_answered(record, answer.resolution)?
            .map(|grant| {
                let giving = Giving {
                    person: person.to_owned(),
                    answering: answering.clone(),
                    signed: answer.signed.clone(),
                };
                (grant, giving)
            });
        let caller = record.caller.clone();
        let dispatch = record.dispatch.clone();
        let context = record.context.clone();
        let held = record.held.as_ref().and_then(Held::arguments);
        let admitted = if answer.resolution == Offer::Decline {
            record.status = Status::Declined;
            record.held = None;
            Admitted::Declined(caller, record.invocation, dispatch, grant)
        } else if !record.sealed.is_empty() && held.is_none() {
            // Asked before this device started again: what it was asked with is gone, and it
            // never runs without it.
            record.status = Status::Withdrawn;
            Admitted::Gone(caller, record.invocation, dispatch)
        } else {
            let mut request = record.request.clone();
            // The person's arguments, where they changed them: the dispatch admits the call with
            // them as a fresh call with them would be, so the action's contract checks them.
            if let Some(arguments) = &edited {
                request.argument = tilo_actions::remote::InvokeArgument::Json(arguments.clone());
            }
            let carried =
                self.signed_with_yes(record, &mut request, (answering, answer), grant.is_some())?;
            record.status = Status::Running;
            record.edited.clone_from(&edited);
            if let Some(held) = held {
                restore(&mut request, held);
            }
            // Held until the call is handed back, or its grant written.
            if grant.is_none() {
                record.held = None;
            }
            request.confirmation = Some(tilo_actions::remote::Confirmation::Asked(Approval {
                chosen: answer.chosen.clone(),
                typed: answer.typed.iter().cloned().map(Zeroizing::new).collect(),
                files: answer.files.clone(),
                arguments: carried.or(edited).map(Box::new),
                ..Approval::new(at.clone(), answer.choice)
            }));
            match grant {
                Some((grant, giving)) => Admitted::Granting(
                    caller,
                    Box::new(request),
                    (dispatch, context),
                    grant,
                    giving,
                ),
                None => Admitted::Approved(caller, Box::new(request), (dispatch, context)),
            }
        };
        let waiting = kept.moved();
        drop(kept);
        notify_listings(waiting);
        Ok(admitted)
    }

    /// The arguments the call `request`, kept by its record's dispatch, goes on with, carrying
    /// what the device `answering` answers on signed with its person's yes
    /// ([`AskedDispatch::signed_with_yes`]), as `answer` carries it: refused until it has, and
    /// for an approve and grant (`granting`), which would let it go on unsigned. `None` for a
    /// call that needs nothing signed. `request` then carries them, and the record stays asked
    /// until then.
    fn signed_with_yes(
        &self,
        Record { dispatch, .. }: &Record,
        request: &mut InvokeRequest,
        (answering, answer): (&Caller, &Resolve),
        granting: bool,
    ) -> Result<Option<serde_json::Map<String, serde_json::Value>>, ActionCallError> {
        let Some(carried) = self
            .dispatch(dispatch)
            .upgrade()
            .and_then(|dispatch| dispatch.signed_with_yes(request, answering, &answer.signed))
        else {
            return Ok(None);
        };
        if granting {
            return Err(refused(SIGNED_EACH_TIME));
        }
        let arguments = carried?;
        request.argument = tilo_actions::remote::InvokeArgument::Json(arguments.clone());
        Ok(Some(arguments))
    }

    /// Withdraw the record `at` while it is asked, as whoever asked it does when what asked
    /// goes away (the app instance or the page it depended on closed, the program that asked
    /// ended): it waits no more, every card of it reads `message`, and the call ends cancelled
    /// at its dispatch. The one way an ask ends without its person's answer. A record already
    /// answered, or not kept here, is left as it is.
    pub fn withdraw(&self, at: &RecordRef, message: &str) {
        let mut kept = self.kept.lock_recover();
        let Some(record) = kept
            .find(at)
            .filter(|record| record.status == Status::Asked)
        else {
            return;
        };
        record.status = Status::Withdrawn;
        record.held = None;
        let (caller, invocation, dispatch, local) = (
            record.caller.clone(),
            record.invocation,
            record.dispatch.clone(),
            record.local,
        );
        let waiting = kept.moved();
        drop(kept);
        notify_listings(waiting);
        if !local {
            self.forget(at);
        }
        if let Some(dispatch) = self.dispatch(&dispatch).upgrade() {
            dispatch.withdrawn(&caller, invocation, message);
        }
    }

    /// Withdraw the record of `invocation` while it is asked, as `caller`, who made that call,
    /// takes it back ([`Self::withdraw`]): `false` when no record of that call waits here, or it
    /// is another caller's, which only its own caller and its person's answer end.
    pub fn withdraw_call(&self, caller: &Caller, invocation: InvocationId, message: &str) -> bool {
        let at = self
            .kept
            .lock_recover()
            .records
            .iter()
            .find(|record| {
                record.invocation == invocation
                    && record.status == Status::Asked
                    && record.caller == *caller
            })
            .map(|record| record.at.clone());
        let Some(at) = at else {
            return false;
        };
        self.withdraw(&at, message);
        true
    }

    /// The oldest question this dispatch is still asking from this device for
    /// this exact call. Local-only questions never leave their device.
    #[must_use]
    pub fn pending_on_device(
        &self,
        dispatch: &str,
        target: &tilo_actions::remote::RemoteActionTarget,
        person: &[u8; 32],
        device: &[u8; 32],
    ) -> Option<(InvocationId, String)> {
        let person = hex::encode(person);
        self.kept
            .lock_recover()
            .records
            .iter()
            .filter(|record| {
                !record.local
                    && record.at.device.is_none()
                    && record.status == Status::Asked
                    && record.person == person
                    && record.caller.device_public_key() == Some(device)
                    && record.dispatch == dispatch
                    && record.request.target == *target
            })
            .min_by_key(|record| record.asked_at_ms)
            .map(|record| (record.invocation, record.facts.words.clone()))
    }

    /// Every record the dispatch `name` keeps that is asked still, with the target its call
    /// goes to and what the dispatch kept beside it ([`AskedDispatch::context`]): what a
    /// dispatch reads once it started again, to withdraw what asked of something that ended
    /// with it.
    #[must_use]
    pub fn asked_by(
        &self,
        name: &str,
    ) -> Vec<(
        RecordRef,
        tilo_actions::remote::RemoteActionTarget,
        serde_json::Value,
    )> {
        self.kept
            .lock_recover()
            .records
            .iter()
            .filter(|record| record.status == Status::Asked && record.dispatch == name)
            .map(|record| {
                (
                    record.at.clone(),
                    record.request.target.clone(),
                    record.context.clone(),
                )
            })
            .collect()
    }

    /// Take in each of `asks`, a call kept in the workspace to be run at a device that keeps the
    /// person's root ([`tilo_actions::remote::asked::AT_ROOT`]), that this store does not keep yet: one nobody took
    /// waits here for the person's answer, as one written here does; one this device took before
    /// it started again is run again, with the arguments it was asked with. One the record says
    /// ended, or another device took, waits here no more.
    pub fn take_in(&self, asks: Vec<KeptAsk>) {
        let here = self.here.get().cloned();
        let mut resumed = Vec::new();
        // Answered calls whose secret went with this device's memory: they end, never run
        // without it.
        let mut gone = Vec::new();
        let mut kept = self.kept.lock_recover();
        let mut moved = false;
        for ask in asks {
            if ask.dispatch != tilo_actions::remote::asked::AT_ROOT {
                continue;
            }
            let ended_or_elsewhere = ask.outcome.is_some()
                || ask
                    .taken
                    .as_ref()
                    .is_some_and(|taken| Some(taken) != here.as_ref());
            if ended_or_elsewhere {
                // The record says how it went, or that another device of the person's runs it:
                // nothing of it waits here, however this device's earlier reading of the
                // record, one from before its own answer was written there, had it.
                let before = kept.records.len();
                kept.records
                    .retain(|record| record.at != ask.at || record.status != Status::Asked);
                moved |= kept.records.len() != before;
                continue;
            }
            if kept.find(&ask.at).is_some() {
                continue;
            }
            let status = if ask.taken.is_some() {
                Status::Running
            } else {
                Status::Asked
            };
            let caller = ask.caller.restored();
            if status == Status::Running && !ask.sealed.is_empty() {
                gone.push(ask.request.invocation);
            } else if status == Status::Running {
                // With the arguments it was asked with, which the record signs: the arguments its
                // person changed are theirs alone, and a mark beside the record is any member's
                // to write, so what one says of them is never what runs.
                resumed.push((caller.clone(), ask.request.clone(), ask.context.clone()));
            }
            kept.records.push(Record {
                local: false,
                invocation: ask.request.invocation,
                at: ask.at,
                person: ask.person,
                caller,
                request: ask.request,
                facts: ask.facts,
                asked_at_ms: ask.asked_at_ms,
                status,
                relayed: false,
                dispatch: ask.dispatch,
                context: ask.context,
                edited: None,
                pressed: ask.pressed,
                sealed: ask.sealed,
                held: None,
                digest: None,
            });
            moved = true;
        }
        let waiting = if moved { kept.moved() } else { Vec::new() };
        drop(kept);
        notify_listings(waiting);
        for invocation in gone {
            self.settle_for(invocation, secret_gone(invocation));
        }
        let dispatch = self.dispatch(tilo_actions::remote::asked::AT_ROOT);
        for (caller, request, context) in resumed {
            let invocation = request.invocation;
            if let Err(error) = readmit(&dispatch, &caller, request, &context) {
                self.settle_for(
                    invocation,
                    tilo_actions::InvocationUpdate::Failed {
                        invocation,
                        error: tilo_actions::ActionFailure {
                            code: "not_resumed".into(),
                            message: format!(
                                "It was answered, and could not be run again after this device \
                                 started again: {error}"
                            ),
                            details: None,
                            retryable: true,
                        },
                    },
                );
            }
        }
    }

    /// Write into the record of `invocation` that this device took it to run, before it runs.
    pub fn take(&self, invocation: InvocationId) {
        if let Some(mut ask) = self.kept_of(invocation) {
            ask.taken = self.here.get().cloned();
            self.keep(&ask, KeptParts::TAKEN);
        }
    }

    /// Write into the record `at` that this device, which keeps the person's root, took it in and
    /// asks them: the device that asked reads that it reached the root before they answer.
    pub fn seen(&self, at: &RecordRef) {
        if let Some(mut ask) = self.kept_ask(at) {
            ask.seen = self.here.get().cloned();
            self.keep(&ask, KeptParts::SEEN);
        }
    }

    /// Write how the call `invocation` ended where it ran, `outcome`, into its record in the
    /// workspace: what the device that asked it follows ([`KeptAsk::outcome`]). This device keeps
    /// it no longer.
    pub fn settle_for(&self, invocation: InvocationId, outcome: tilo_actions::InvocationUpdate) {
        let Some(mut ask) = self.kept_of(invocation) else {
            return;
        };
        ask.taken = self.here.get().cloned();
        // An action whose answer is a secret ([`tilo_actions::SECRET_ANSWER_TAG`]) keeps only that it
        // was given, here as in the device's record of the call: the workspace's record of this
        // question is one others may read.
        let secret = tilo_action_services::vault::answers_secret(&ask.request);
        ask.outcome = Some(match outcome {
            tilo_actions::InvocationUpdate::Succeeded { invocation, .. } if secret => {
                tilo_actions::InvocationUpdate::Succeeded {
                    invocation,
                    output: tilo_actions::ActionOutput {
                        value: Some(serde_json::json!({ "given": true })),
                        resources: Vec::new(),
                    },
                }
            }
            outcome => outcome,
        });
        self.keep(&ask, KeptParts::ENDED);
        let mut kept = self.kept.lock_recover();
        kept.records.retain(|record| record.at != ask.at);
        let waiting = kept.moved();
        drop(kept);
        notify_listings(waiting);
    }

    /// The record `at` as it is kept here.
    #[must_use]
    pub fn kept_ask(&self, at: &RecordRef) -> Option<KeptAsk> {
        self.kept
            .lock_recover()
            .records
            .iter()
            .find(|record| record.at == *at)
            .and_then(Record::kept)
    }

    /// Every record kept here in `workspace` that still waits for its person's answer.
    #[must_use]
    pub fn kept_in(&self, workspace: &str) -> Vec<KeptAsk> {
        self.kept
            .lock_recover()
            .records
            .iter()
            .filter(|record| record.at.workspace == workspace && record.status == Status::Asked)
            .filter_map(Record::kept)
            .collect()
    }

    /// The record of `invocation` as it is kept.
    fn kept_of(&self, invocation: InvocationId) -> Option<KeptAsk> {
        self.kept
            .lock_recover()
            .records
            .iter()
            .find(|record| record.invocation == invocation)
            .and_then(Record::kept)
    }

    /// Forget the record `at`, whose call ended where it ran: here and in the workspace.
    pub fn settled(&self, at: &RecordRef) {
        let mut kept = self.kept.lock_recover();
        kept.records.retain(|record| record.at != *at);
        let waiting = kept.moved();
        drop(kept);
        notify_listings(waiting);
        self.forget(at);
    }

    /// Wipe the sealed arguments held for the record `at`: its call was handed back with them.
    fn release_held(&self, at: &RecordRef) {
        if let Some(record) = self.kept.lock_recover().find(at) {
            record.held = None;
        }
    }

    /// Put the record `at` back to asked where its answer could not go on (its grant or refusal
    /// was not written, or waits for the answering device to sign it): nothing of it ran.
    fn reopen(&self, at: &RecordRef) {
        let mut kept = self.kept.lock_recover();
        if let Some(record) = kept
            .find(at)
            .filter(|record| matches!(record.status, Status::Running | Status::Declined))
        {
            record.status = Status::Asked;
            record.edited = None;
            let ask = record.kept();
            let waiting = kept.moved();
            drop(kept);
            notify_listings(waiting);
            if let Some(ask) = ask {
                self.keep(&ask, KeptParts::ANSWERED);
            }
        }
    }
}

/// The dispatch that keeps a call, by its name, and what it needs to admit it again.
type KeptBy = (String, serde_json::Value);

enum Admitted {
    /// Declined, with the refusal its person's answer writes, where it writes one.
    Declined(
        Caller,
        InvocationId,
        String,
        Option<(tilo_action_policy::Grant, Giving)>,
    ),
    /// Its sealed arguments are no longer held here ([`SECRET_GONE`]).
    Gone(Caller, InvocationId, String),
    Approved(Caller, Box<InvokeRequest>, KeptBy),
    Granting(
        Caller,
        Box<InvokeRequest>,
        KeptBy,
        tilo_action_policy::Grant,
        Giving,
    ),
}

/// No dispatch: what a call whose dispatch is not running is handed back to.
struct Gone;

impl AskedDispatch for Gone {
    fn context(&self, _: InvocationId) -> serde_json::Value {
        serde_json::Value::Null
    }

    fn readmit(
        &self,
        _: &Caller,
        _: InvokeRequest,
        _: &serde_json::Value,
    ) -> Result<(), ActionCallError> {
        Err(gone())
    }

    fn declined(&self, _: &Caller, _: InvocationId) -> Result<(), ActionCallError> {
        Ok(())
    }
}

/// Check the optional single answer against the choices offered by the question.
fn admits_choice(facts: &AskedFacts, answer: &Resolve) -> Result<(), ActionCallError> {
    let choices = facts.choices.len();
    match (answer.resolution, answer.choice) {
        (Offer::Decline, None) => {}
        (Offer::Decline, Some(_)) => return Err(refused("A decline picks no choice")),
        (_, Some(choice)) if choice >= choices => {
            return Err(refused(&format!(
                "This question offers {choices} choices; there is none at {choice}"
            )));
        }
        (_, None) if choices > 0 && !facts.many => {
            return Err(refused("This question is answered with one of its choices"));
        }
        _ => {}
    }
    Ok(())
}

/// Refused where `answer` carries what `facts` does not ask for: typed entries other than one
/// per take, picked files where none are asked, several choices where one is, or any of them
/// with a decline.
fn admits_what_it_takes(facts: &AskedFacts, answer: &Resolve) -> Result<(), ActionCallError> {
    if answer.resolution == Offer::Decline {
        return if answer.typed.is_empty() && answer.files.is_empty() && answer.chosen.is_empty() {
            Ok(())
        } else {
            Err(refused("A decline carries nothing typed, picked or chosen"))
        };
    }
    if answer.typed.len() != facts.takes.len() {
        return Err(refused(&format!(
            "This question takes {} typed answers; {} came",
            facts.takes.len(),
            answer.typed.len()
        )));
    }
    if !answer.files.is_empty() && facts.files.is_none() {
        return Err(refused("This question asks for no files"));
    }
    if !answer.chosen.is_empty() {
        if !facts.many {
            return Err(refused("This question is answered with one choice"));
        }
        if let Some(beyond) = answer
            .chosen
            .iter()
            .find(|chosen| **chosen >= facts.choices.len())
        {
            return Err(refused(&format!(
                "This question offers {} choices; there is none at {beyond}",
                facts.choices.len()
            )));
        }
    }
    Ok(())
}

/// How a call ends whose secret this device no longer holds ([`SECRET_GONE`]).
fn secret_gone(invocation: InvocationId) -> tilo_actions::InvocationUpdate {
    tilo_actions::InvocationUpdate::Failed {
        invocation,
        error: tilo_actions::ActionFailure {
            code: "not_resumed".into(),
            message: SECRET_GONE.to_owned(),
            details: None,
            retryable: false,
        },
    }
}

/// Why the grant an answer gives was not written, as `what` (the grant, or the refusal) says it:
/// what its device signs it on goes back to that device as it is.
fn not_written(what: &str, unwritten: Option<Result<(), ActionCallError>>) -> ActionCallError {
    match unwritten {
        Some(Err(asked @ ActionCallError::SignatureRequired(_))) => asked,
        Some(Err(why)) => refused(&format!("{what}: {}", why.own_words())),
        _ => refused(what),
    }
}

fn refused(reason: &str) -> ActionCallError {
    ActionCallError::Refused {
        reason: reason.to_owned(),
    }
}

fn gone() -> ActionCallError {
    ActionCallError::Unavailable {
        reason: "what kept this call is no longer running".into(),
    }
}

fn readmit(
    dispatch: &Weak<dyn AskedDispatch>,
    caller: &Caller,
    request: InvokeRequest,
    context: &serde_json::Value,
) -> Result<(), ActionCallError> {
    dispatch
        .upgrade()
        .ok_or_else(gone)
        .and_then(|dispatch| dispatch.readmit(caller, request, context))
}

/// The app a call's target names: an app's own provider, the app whose tilolang record
/// (`tl:<app>:<id>`) the call is on wherever that app's process runs, or the provider, which
/// names the app whose record it calls.
fn app_of(target: &tilo_actions::remote::RemoteActionTarget) -> &str {
    let provider = target.provider.as_str();
    if let Some(app) = target
        .address
        .resource
        .strip_prefix("tl:")
        .map(|rest| rest.split_once(':').map_or(rest, |(app, _)| app))
        .filter(|app| !app.is_empty())
    {
        return app;
    }
    tilo_actions::remote::application_provider(provider).map_or(provider, |(_, app)| app)
}

/// The grant an approve and grant of `record` gives: its asker the asked action on every
/// resource of its type, at the action's own kind, until revoked, given by the person asked,
/// answering `answer`.
fn grant_of(record: &Record, answer: Answer) -> Result<tilo_action_policy::Grant, ActionCallError> {
    asked_grant(
        &record.at.workspace,
        &record.request,
        &record.facts,
        (answer, &record.person),
    )
}

/// The grant a person's answer `answer` to an ask of `request` in `workspace`, showing `facts`,
/// writes for its asker, given by `person`: what an approve and grant writes, and what a refusal
/// of an app's own call writes with [`Answer::Deny`], under the same id.
///
/// # Errors
/// A device's or a program's question, or an action that declares no kind or resource type.
pub fn asked_grant(
    workspace: &str,
    request: &InvokeRequest,
    facts: &AskedFacts,
    (answer, person): (Answer, &str),
) -> Result<tilo_action_policy::Grant, ActionCallError> {
    use tilo_action_policy::agent_answers::{AnswerScope, answer_grant};
    // A device of the person's lets add their devices for a day, and asks again after.
    if let Some(device) = device_adding(request, facts) {
        let until = tilo_clock::unix_now_ms().saturating_add(DEVICE_ADD_SPAN_MS);
        return Ok(answer_grant(
            workspace,
            tilo_action_policy::Grantee::Device(device),
            (&device_add_scope(), ActionKind::Outside),
            answer,
            tilo_action_policy::Grantee::person(person.to_owned()),
        )
        .with_lifetime(tilo_action_types::Lifetime::Until(until)));
    }
    let delegate = match &facts.by {
        AskedBy::Agent(agent) => {
            tilo_action_policy::Grantee::agent(agent.id.clone(), person.to_owned())
        }
        AskedBy::App { app, .. } => tilo_action_policy::Grantee::app(app.clone()),
        AskedBy::Device(_) | AskedBy::Program { .. } => {
            return Err(refused("A device's or a program's question grants nothing"));
        }
    };
    let effect = facts
        .effect
        .ok_or_else(|| refused("This action declares no kind to grant"))?;
    if facts.kind.is_empty() {
        return Err(refused("This action is on no resource type to grant"));
    }
    let (app, kind, action) = (
        app_of(&request.target),
        facts.kind.clone(),
        request.target.address.action.clone(),
    );
    // The resource the call is on, where it names one other than its type's collection: one
    // site's "always" is not every site's.
    let resource = &request.target.address.resource;
    let scope = if resource.is_empty() || *resource == kind {
        AnswerScope::action(app, kind, action)
    } else {
        AnswerScope::resource(app, kind, resource.clone(), action)
    };
    Ok(answer_grant(
        workspace,
        delegate,
        (&scope, effect),
        answer,
        tilo_action_policy::Grantee::person(person.to_owned()),
    ))
}

/// The device a question to add one of the person's devices is asked from, by its key: only
/// for `devices#issue` itself, whatever else its facts say.
#[must_use]
pub fn device_adding(request: &InvokeRequest, facts: &AskedFacts) -> Option<[u8; 32]> {
    let (target, mut key) = (&request.target, [0; 32]);
    let AskedBy::Device(device) = &facts.by else {
        return None;
    };
    let adds = facts.kind == DEVICES_KIND
        && target.provider == "tilo.device"
        && target.address.resource == "devices"
        && target.address.action == "issue";
    (adds && hex::decode_to_slice(&device.id, &mut key).is_ok()).then_some(key)
}

fn device_add_scope() -> tilo_action_policy::agent_answers::AnswerScope {
    tilo_action_policy::agent_answers::AnswerScope::action("tilo.device", DEVICES_KIND, "issue")
}

/// Whether `grants`, those of `workspace`, let `device` add its person's devices unasked now.
#[must_use]
pub fn device_may_add(
    grants: &[tilo_action_policy::Grant],
    workspace: &str,
    device: [u8; 32],
    cx: &tilo_action_policy::Context<'_>,
) -> bool {
    let (node, grantee) = (device_add_scope().node(workspace), Grantee::Device(device));
    grants.iter().any(|grant| {
        grant.grantee == grantee
            && grant.answer == Answer::Allow
            && grant.is_live(cx)
            && grant.kinds.contains(ActionKind::Outside)
            && cx.covers(&grant.node, &node)
    })
}

impl Record {
    /// The record as its person reads it.
    fn row(&self) -> Asked {
        let target = &self.request.target;
        let app = app_of(target).to_owned();
        let facts = named(&self.facts, &target.address.action);
        // A question can have words for "always" without naming a grant. Use the
        // same scope as resolve, including the special grant for adding devices.
        // The workspace still decides whether to accept the signed grant.
        let mut offers = Offer::of(&self.facts);
        offers.retain(|offer| {
            *offer != Offer::ApproveAndGrant || grant_of(self, Answer::Allow).is_ok()
        });
        Asked {
            record: self.at.clone(),
            workspace: self.at.workspace.clone(),
            workspace_name: self.at.workspace.clone(),
            action: format!("{app}#{}", target.address.action),
            app,
            asked_at_ms: self.asked_at_ms,
            pressed: self.pressed.clone(),
            offers,
            facts,
        }
    }
}

/// `facts` with the name its answer reads ([`answer_name`]). The row's facts are flattened into
/// it, so its name is the row's one name on the wire: facts that named no answer would otherwise
/// make the asking card's answer read nothing.
fn named(facts: &AskedFacts, action: &str) -> AskedFacts {
    AskedFacts {
        name: answer_name(facts, action),
        ..facts.clone()
    }
}

/// What the person reads on the answer that runs the call: the action's name, else the verb it
/// declares, else the action's id.
fn answer_name(facts: &AskedFacts, action: &str) -> String {
    if !facts.name.is_empty() {
        facts.name.clone()
    } else if !facts.verb.is_empty() {
        facts.verb.clone()
    } else {
        action.to_owned()
    }
}

/// A call that waits in its asked record, as a reading of its workspace's invocations shows it.
#[derive(Clone, Debug)]
pub struct Waiting {
    pub invocation: InvocationId,
    /// The person asked, the hex of their root key.
    pub person: String,
    /// Who made the call.
    pub caller: Caller,
    pub asked: Asked,
}

impl AskedStore {
    /// Whether a record is asked of its person here: a call kept for a device that keeps their
    /// root ([`tilo_actions::remote::asked::AT_ROOT`]) is asked only there, and is under way everywhere else.
    fn answered_here(&self) -> impl Fn(&Record) -> bool {
        let serves_root = self
            .dispatch(tilo_actions::remote::asked::AT_ROOT)
            .upgrade()
            .is_some();
        move |record| serves_root || record.dispatch != tilo_actions::remote::asked::AT_ROOT
    }

    /// Every call that waits for its person's answer in `workspace`, oldest first: what the
    /// reading of the workspace's invocations shows of each.
    #[must_use]
    pub fn waiting_in(&self, workspace: &str) -> Vec<Waiting> {
        self.waiting_for(workspace, None)
    }

    /// [`Self::waiting_in`], as `reader` (the hex of a person's root) reads it: with what waits
    /// here for their own root, whichever workspace it was asked in. A question a program raised
    /// for them is theirs, so it reaches them in whatever workspace they look at, and is answered
    /// through its own record; nobody else reads it there.
    #[must_use]
    pub fn waiting_for(&self, workspace: &str, reader: Option<&str>) -> Vec<Waiting> {
        self.waiting(workspace, reader, None)
    }

    /// The local person's reading, including questions held only by this device. A call
    /// forwarded from another device cannot read them even if it acts for the same person.
    #[must_use]
    pub fn waiting_for_caller(&self, workspace: &str, caller: &Caller) -> Vec<Waiting> {
        let person = caller
            .user_public_key()
            .map(hex::encode)
            .or_else(|| asked_person(caller));
        self.waiting(workspace, person.as_deref(), Some(caller))
    }

    fn waiting(
        &self,
        workspace: &str,
        reader: Option<&str>,
        caller: Option<&Caller>,
    ) -> Vec<Waiting> {
        let answered_here = self.answered_here();
        let kept = self.kept.lock_recover();
        let theirs = |record: &&Record| {
            // A program's agent follows its own question in this workspace. Its
            // person's root does not make it the reader of other approval cards.
            if let Some(agent) = caller.filter(|caller| caller.acting().is_agent()) {
                return !record.local
                    && record.at.workspace == workspace
                    && agent.workspace() == Some(workspace)
                    && agent.follows_by_identity(&record.caller);
            }
            if record.local {
                return record.at.workspace == workspace
                    && reader == Some(record.person.as_str())
                    && caller.is_some_and(|caller| record.on_required_device(caller));
            }
            record.at.workspace == workspace
                || (record.dispatch == tilo_actions::remote::asked::AT_ROOT
                    && reader == Some(record.person.as_str()))
        };
        let mut rows: Vec<Waiting> = kept
            .records
            .iter()
            .filter(|record| record.status == Status::Asked)
            .filter(theirs)
            .filter(|record| answered_here(record))
            .map(|record| Waiting {
                invocation: record.invocation,
                person: record.person.clone(),
                caller: record.caller.clone(),
                asked: record.row(),
            })
            .collect();
        drop(kept);
        rows.sort_by_key(|row| row.asked.asked_at_ms);
        // Read to be shown to their person: a yes to one signs only what it showed.
        for row in &rows {
            tilo_actions::remote::asked::shown(&row.asked);
        }
        rows
    }
}

impl AskedRecords for AskedStore {
    fn write_asked(
        &self,
        _workspace: &str,
        _caller: &Caller,
        _request: &InvokeRequest,
        _facts: &AskedFacts,
    ) -> Result<RecordRef, String> {
        Err("no dispatch keeps this call to admit it again".to_owned())
    }

    fn asked_of(&self, person: &[u8; 32]) -> Vec<Asked> {
        let person = hex::encode(person);
        let answered_here = self.answered_here();
        let kept = self.kept.lock_recover();
        let mut rows: Vec<Asked> = kept
            .records
            .iter()
            .filter(|record| {
                !record.local && record.status == Status::Asked && record.person == person
            })
            .filter(|record| answered_here(record))
            .map(Record::row)
            .collect();
        drop(kept);
        rows.sort_by_key(|row| row.asked_at_ms);
        rows
    }

    fn changed(&self) -> Pending<()> {
        let (done, answer) = pending();
        self.kept.lock_recover().changed.push(done);
        answer
    }
}

impl AskedRecords for DispatchRecords {
    fn write_asked(
        &self,
        workspace: &str,
        caller: &Caller,
        request: &InvokeRequest,
        facts: &AskedFacts,
    ) -> Result<RecordRef, String> {
        self.store.write(
            workspace,
            caller,
            request,
            facts,
            (&self.name, &self.dispatch),
            false,
        )
    }

    fn asked_of(&self, person: &[u8; 32]) -> Vec<Asked> {
        self.store.asked_of(person)
    }

    fn changed(&self) -> Pending<()> {
        self.store.changed()
    }
}

impl ApprovalsHanded for AskedStore {
    fn admits_approval(&self, request: &InvokeRequest) -> bool {
        let Some(approval) = request.approval() else {
            return true;
        };
        let mut kept = self.kept.lock_recover();
        let Some(record) = kept.find(&approval.record) else {
            return false;
        };
        // The arguments its person changed, if they did, are the ones the approve carries.
        let as_changed = approval.arguments.as_deref() == record.edited.as_ref();
        let (call, sealed) = without_secrets(request, &record.sealed);
        let admitted = record.status == Status::Running
            && !record.relayed
            && record.invocation == request.invocation
            && as_changed
            && digest_of(&sealed) == record.digest
            && tilo_actions::remote::asked::same_call(&record.request, &call);
        if admitted {
            record.relayed = true;
        }
        drop(kept);
        admitted
    }
}

#[cfg(test)]
mod answer_name_tests {
    use super::{AskedFacts, answer_name, named};
    use tilo_actions::remote::asked::{Asked, RecordRef};

    /// A question the session asks with only its yes ("Allow", the network a program may reach):
    /// the row a reader gets names its answer by that word, never by the empty name it was asked
    /// with.
    #[test]
    fn a_row_whose_facts_name_nothing_reads_its_answer_on_the_wire() {
        let facts = named(
            &AskedFacts {
                verb: "Allow".to_owned(),
                ..AskedFacts::default()
            },
            "answer",
        );
        let row = Asked {
            record: RecordRef {
                workspace: "w".to_owned(),
                record: "r".to_owned(),
                device: None,
            },
            workspace: "w".to_owned(),
            workspace_name: "w".to_owned(),
            app: "so.tilo.discord".to_owned(),
            action: "so.tilo.discord#answer".to_owned(),
            asked_at_ms: 0,
            pressed: None,
            offers: Vec::new(),
            facts,
        };
        let wire = serde_json::to_value(&row).expect("a row serializes");
        assert_eq!(wire["name"], "Allow", "{wire}");
    }

    /// A device asking to add one of the person's: its answer is named by the action, while the
    /// verb and its plural stay the words of the grant line ("Always let <asker> add devices for
    /// 24 hours").
    #[test]
    fn a_device_adds_answer_is_named_by_its_action_and_not_its_grant_verb() {
        let facts = AskedFacts {
            name: "Add a device".to_owned(),
            verb: "add devices".to_owned(),
            plural: Some("for 24 hours".to_owned()),
            ..AskedFacts::default()
        };
        assert_eq!(answer_name(&facts, "issue"), "Add a device");
        assert_eq!(facts.verb, "add devices");
        assert_eq!(facts.plural.as_deref(), Some("for 24 hours"));
    }

    /// An answer nothing names falls back to the verb it declares, and then to the action's id.
    #[test]
    fn an_answer_with_no_name_reads_its_verb_and_then_its_id() {
        let verb = AskedFacts {
            verb: "power off".to_owned(),
            ..AskedFacts::default()
        };
        assert_eq!(answer_name(&verb, "power-off"), "power off");
        assert_eq!(answer_name(&AskedFacts::default(), "issue"), "issue");
    }
}

#[cfg(test)]
#[test]
fn a_listing_can_subscribe_again_inside_its_wake() {
    use tilo_actions::remote::ResourceWake;

    let store = Arc::new(AskedStore::default());
    let (wake, woken) = ResourceWake::new();
    store.changed().then(move |_| wake.wake());
    let reader = Arc::clone(&store);
    let (sent, heard) = std::sync::mpsc::channel();
    woken.then(move |answer| {
        // The listing re-registers before reading. Probe its lock without hanging the runner.
        let available = reader.kept.try_lock().is_ok();
        assert!(sent.send((answer.is_some(), available)).is_ok());
    });

    // An empty store, with neither a question nor a backing service.
    store.settled(&RecordRef {
        workspace: "fictional".into(),
        record: "absent".into(),
        device: None,
    });
    assert_eq!(
        heard.try_recv(),
        Ok((true, true)),
        "listing wake and lock availability"
    );
}

#[cfg(test)]
#[test]
fn listing_wakes_belong_to_one_change_and_end_with_the_store() {
    let store = Arc::new(AskedStore::default());
    let at = RecordRef {
        workspace: "fictional".into(),
        record: "absent".into(),
        device: None,
    };
    let (sent, heard) = std::sync::mpsc::channel();
    let listener = sent.clone();
    let reader = Arc::downgrade(&store);
    store.changed().then(move |first| {
        assert!(listener.send((1, first)).is_ok());
        if let Some(reader) = reader.upgrade() {
            assert!(reader.kept.try_lock().is_ok());
            reader.changed().then(move |next| {
                assert!(listener.send((3, next)).is_ok());
            });
        }
    });
    drop(store.changed());
    let listener = sent.clone();
    store.changed().then(move |second| {
        assert!(listener.send((2, second)).is_ok());
    });

    store.settled(&at);
    assert_eq!(
        heard.try_iter().collect::<Vec<_>>(),
        [(1, Some(())), (2, Some(()))]
    );
    store.take_in(Vec::new());
    assert!(heard.try_recv().is_err());
    store.settled(&at);
    assert_eq!(heard.try_iter().collect::<Vec<_>>(), [(3, Some(()))]);

    store.changed().then(move |last| {
        assert!(sent.send((4, last)).is_ok());
    });
    drop(store);
    assert_eq!(heard.try_recv(), Ok((4, None)));
    assert_eq!(
        heard.try_recv(),
        Err(std::sync::mpsc::TryRecvError::Disconnected)
    );
}
