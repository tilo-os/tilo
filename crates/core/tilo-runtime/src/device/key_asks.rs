//! The person's yes before a program Tilo cannot vouch for ([`crate::seats::Seated::proven`])
//! opens or saves their passwords or signs as this computer. On a daemon that runs as the person
//! every process of their account reaches it, so a terminal, a script or the `tilo` CLI is asked
//! about on the person's devices, and each use is recorded under the program's name.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

use serde_json::Value;
use tilo_actions::remote::asked::{AskedBy, AskedDispatch, AskedFacts, AskedRecords, RecordRef};
use tilo_actions::remote::{
    ActionCallError, ActionProvider, Caller, Completer, InvocationState, InvokeArgument,
    InvokeRequest, Pending, RemoteActionTarget, pending,
};
use tilo_actions::{ActionOutput, InvocationId, InvocationUpdate};
use tilo_device_identity::login::{OPEN_VAULT, SEAL_VAULT, SIGN};
use tilo_invocations::Invocations;
use tilo_lock::MutexRecover as _;
use tilo_remote_actions::asked::AskedStore;
use tilo_server_protocol::agent_requests::{DISPATCH, let_in};

use super::ticket::failed_as;
use crate::i18n::{t, t_args};

/// How long a connection asking to work as the person's agent waits for their answer before it
/// is told they are still asked: within the time a connection's session is made in.
const LET_IN_WITHIN: Duration = Duration::from_secs(25);

/// A question put to the person: where it is kept, its answer, and the call kept.
type Asking = (RecordRef, Answered, InvokeRequest);

/// A program process, by its pid and the kernel's start time for it.
type Process = (u32, u64);

/// The person's answer a question waits for: the choice an approve picked, `None` when they
/// declined, or the words that ended it unanswered.
type Answered = Pending<Asked>;

const ANSWERED_WITHIN: Duration = Duration::from_secs(300);

/// The words asking for `action`.
pub(crate) fn asked_for(action: &str) -> Option<&'static str> {
    match action {
        OPEN_VAULT => Some("asked-program-vault"),
        SEAL_VAULT => Some("asked-program-vault-seal"),
        SIGN => Some("asked-program-sign"),
        _ => None,
    }
}

/// A person's answer to a question of the device's: the choice they approved, `None` when they
/// declined, or the words that ended it unanswered.
pub(crate) type Asked = Result<Option<usize>, String>;

pub(crate) struct KeyAsks {
    store: Arc<AskedStore>,
    records: Arc<dyn AskedRecords>,
    /// The questions waiting: the choice an approve picked, `None` for a decline, or the words
    /// that end it unanswered.
    answers: Mutex<HashMap<InvocationId, Completer<Asked>>>,
    /// The program processes asking to work as the person's agent, by pid and the kernel's start
    /// time for it (another process that reuses the pid is another): the answer each waits for.
    letting_in: Mutex<HashMap<Process, (RecordRef, Answered)>>,
    /// The person, and this device as it asks them.
    asking: Caller,
    workspace: String,
    computer: String,
    invocations: Arc<Invocations>,
    route: Arc<dyn ActionProvider + Send + Sync>,
}

impl KeyAsks {
    pub(crate) fn new(
        workspaces: &super::workspaces::ServiceWorkspaces,
        store: Arc<AskedStore>,
        (invocations, route): (Arc<Invocations>, Arc<dyn ActionProvider + Send + Sync>),
    ) -> Arc<Self> {
        let cert = workspaces.device_cert();
        let _entered = tilo_rt::part().handle().enter();
        // A question asked before the daemon started again has nobody waiting for its answer.
        for (at, _, _) in store.asked_by(DISPATCH) {
            store.withdraw(&at, &t("asked-program-unanswered"));
        }
        Arc::new_cyclic(|me: &Weak<Self>| Self {
            records: tilo_person_services::PersonServices::of(workspaces.copies())
                .told(store.for_dispatch(DISPATCH, me.clone())),
            store,
            answers: Mutex::default(),
            letting_in: Mutex::default(),
            asking: Caller::authenticated(cert.user_public_key, cert.device_public_key),
            workspace: tilo_server_protocol::servers::person_workspace_id(&cert.user_public_key),
            computer: cert.device_label,
            invocations,
            route,
        })
    }

    /// Answer `request` of program process `pid` with `run` once the person allows it; `follow`
    /// hears where it stands as it is asked, then how it ended. Errs where the person could not be
    /// asked.
    pub(crate) fn answer(
        self: &Arc<Self>,
        request: &InvokeRequest,
        pid: Option<u32>,
        run: impl FnOnce() -> InvocationUpdate + Send + 'static,
        follow: impl Fn(InvocationUpdate) + Send + 'static,
    ) -> Result<InvocationUpdate, String> {
        let (invocation, action) = (request.invocation, &request.target.address.action);
        let words = asked_for(action).ok_or("no question asks for this")?;
        let program = super::local::program_of(pid);
        let (at, answered, kept) = self.ask_program(request.target.clone(), pid, words)?;
        let (me, waiting) = (Arc::downgrade(self), at.waiting(invocation));
        follow(waiting.clone());
        answered.then(move |answer| {
            let update = match answer.unwrap_or_else(|| Err(t("asked-program-unanswered"))) {
                Ok(Some(_)) => run(),
                Ok(None) => failed_as(invocation, "declined", &t("program-key-declined")),
                Err(words) => failed_as(invocation, "declined", &words),
            };
            if let Some(me) = me.upgrade() {
                me.record(&program, &kept, &update);
            }
            follow(update);
        });
        Ok(waiting)
    }

    /// Wait a while for the person's answer about program process `pid`, which asks to work as
    /// their agent: `Ok` once they let it in, the words that refuse it otherwise, or that they
    /// are still asked. A process is asked once while they decide, however often it connects
    /// again, and each yes lets one connection in.
    pub(crate) fn let_in(&self, pid: Option<u32>) -> Result<(), String> {
        self.let_in_within(pid, LET_IN_WITHIN)
    }

    fn let_in_within(&self, pid: Option<u32>, within: Duration) -> Result<(), String> {
        // A connection may wait for its own answer. Only a process we can
        // recognise again may collect an answer on another connection.
        let process = pid.and_then(|pid| tilo_process::start_time(pid).map(|start| (pid, start)));
        let mut pending = self.letting_in.lock_recover();
        let gone: Vec<_> = pending
            .extract_if(|&(pid, start), _| tilo_process::start_time(pid) != Some(start))
            .map(|(_, (at, _))| at)
            .collect();
        let asked = process.and_then(|key| pending.remove(&key));
        drop(pending);
        for at in gone {
            self.store.withdraw(&at, &t("asked-program-unanswered"));
        }
        let (at, answered) = if let Some(asked) = asked {
            asked
        } else {
            let target = let_in();
            let (at, answered, _) = self.ask_program(target, pid, "asked-program-agent")?;
            (at, answered)
        };
        match answered.wait_timeout(within) {
            Ok(answer) => match answer.unwrap_or_else(|| Err(t("asked-program-unanswered"))) {
                Ok(Some(_)) => Ok(()),
                Ok(None) => Err(t("program-key-declined")),
                Err(words) => Err(words),
            },
            Err(answered) => {
                if let Some((pid, start)) = process
                    && tilo_process::start_time(pid) == Some(start)
                    && let std::collections::hash_map::Entry::Vacant(slot) =
                        self.letting_in.lock_recover().entry((pid, start))
                {
                    slot.insert((at, answered));
                    return Err(t("asked-agent-waiting"));
                }
                let message = t("asked-program-unanswered");
                self.store.withdraw(&at, &message);
                Err(message)
            }
        }
    }

    /// Put to the person, in the words `words` names, that program process `pid` asks for the call
    /// at `target`: where it is kept, its answer, and the call kept, which names nothing of what
    /// the program sent.
    fn ask_program(
        &self,
        target: RemoteActionTarget,
        pid: Option<u32>,
        words: &str,
    ) -> Result<Asking, String> {
        let image = pid.and_then(super::local::image_of).map(|(path, _)| path);
        let program = super::local::program_of(pid);
        // Records keep what the call does, never what it carries, under an id of the device's:
        // the program's own is only what it follows, and names no other call or question.
        let kept = kept(target);
        let file = image.as_deref().and_then(|path| path.rsplit('/').next());
        let file = file.map(|f| f.trim_end_matches(" (deleted)").to_owned());
        let mut said = file.unwrap_or_else(|| t("asked-program-unnamed"));
        if pid.is_some_and(over_ssh) {
            let host = ("host", self.computer.clone().into());
            said = t_args("asked-program-over-ssh", &[("program", said.into()), host]);
        }
        let facts = AskedFacts {
            by: AskedBy::Program {
                name: program,
                app_id: None,
            },
            words: t_args(words, &[("program", said.into())]),
            choices: vec![t("asked-program-once")],
            decline: Some(t("asked-program-decline")),
            ..AskedFacts::default()
        };
        let (at, answered) = self.ask(&kept, &facts)?;
        Ok((at, answered, kept))
    }

    /// Ask the person `facts` about `kept`, a call of this device's own, on their devices: its
    /// record, and their answer once they give it or nobody did in time.
    pub(crate) fn ask(
        &self,
        kept: &InvokeRequest,
        facts: &AskedFacts,
    ) -> Result<(RecordRef, Pending<Asked>), String> {
        // Asked from a thread of its own too: the person is told on the daemon's runtime.
        let _entered = tilo_rt::part().handle().enter();
        let (answer, answered) = pending();
        self.answers.lock_recover().insert(kept.invocation, answer);
        let at = (self.records)
            .write_asked(&self.workspace, &self.asking, kept, facts)
            .inspect_err(|_| drop(self.answers.lock_recover().remove(&kept.invocation)))?;
        let (store, unanswered) = (Arc::clone(&self.store), at.clone());
        tilo_rt::part().handle().spawn(async move {
            tokio::time::sleep(ANSWERED_WITHIN).await;
            store.withdraw(&unanswered, &t("asked-program-unanswered"));
        });
        Ok((at, answered))
    }

    /// Record that `program` asked for `kept`: whether it was given, never what.
    fn record(&self, program: &str, kept: &InvokeRequest, ended: &InvocationUpdate) {
        let (caller, invocation) = (self.asking.clone().from_program(program), kept.invocation);
        let route = (Arc::clone(&self.route), caller.clone());
        (self.invocations).record(&caller, &caller, kept, Some(&self.workspace), route);
        let ended = match ended {
            InvocationUpdate::Succeeded { .. } => {
                let output = ActionOutput::default();
                InvocationUpdate::Succeeded { invocation, output }
            }
            other => other.clone(),
        };
        (self.invocations).answered(InvocationState::new(invocation, ended));
    }

    fn answered(&self, invocation: InvocationId, answer: Asked) {
        let waiting = self.answers.lock_recover().remove(&invocation);
        if let Some(waiting) = waiting {
            waiting.complete(answer);
        }
    }
}

impl Drop for KeyAsks {
    /// A question still waiting as the person's part ends is answered unanswered: its program
    /// hears so, rather than follow it forever.
    fn drop(&mut self) {
        let waiting: Vec<_> = self.answers.lock_recover().drain().collect();
        for (_, answer) in waiting {
            answer.complete(Err(t("asked-program-unanswered")));
        }
    }
}

impl AskedDispatch for KeyAsks {
    fn context(&self, _: InvocationId) -> Value {
        Value::Null
    }

    fn readmit(
        &self,
        _: &Caller,
        request: InvokeRequest,
        _: &Value,
    ) -> Result<(), ActionCallError> {
        let choice = request.approval().and_then(|approval| approval.choice);
        self.answered(request.invocation, Ok(Some(choice.unwrap_or(0))));
        Ok(())
    }

    fn declined(&self, _: &Caller, invocation: InvocationId) -> Result<(), ActionCallError> {
        self.answered(invocation, Ok(None));
        Ok(())
    }

    fn withdrawn(&self, _: &Caller, invocation: InvocationId, message: &str) {
        self.answered(invocation, Err(message.to_owned()));
    }
}

/// A call at `target` as a question's record keeps it: what it does, never what it carries, under
/// an id of the device's.
pub(crate) fn kept(target: RemoteActionTarget) -> InvokeRequest {
    InvokeRequest {
        argument: InvokeArgument::None,
        invocation: InvocationId::new(),
        context: None,
        confirmation: None,
        on_behalf_of: None,
        appearance: None,
        signed: None,
        revision: None,
        wait_ms: None,
        asks: false,
        target,
    }
}

/// Whether process `pid` came in over SSH: words on the card, never what decides.
fn over_ssh(pid: u32) -> bool {
    let environ = std::fs::read(format!("/proc/{pid}/environ")).unwrap_or_default();
    (environ.split(|byte| *byte == 0)).any(|set| set.starts_with(b"SSH_CONNECTION="))
}

#[cfg(test)]
#[path = "key_asks_tests.rs"]
pub(crate) mod tests;
