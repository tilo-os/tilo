//! The questions programs outside Tilo ask the person here (the Linux portal's dialogs, polkit's
//! authentication, `NetworkManager`'s secrets, a Bluetooth pairing, and the session's own asks
//! that come on the same [`AskReceiver`]), raised as asked records the person answers like every
//! other: on the asking view, by the record's `resolve`.
//!
//! The session raises each question on the program's behalf: it calls its own
//! [`PROVIDER`]`/<handle>#`[`ANSWER`] through the device's dispatch, which this provider refuses
//! for want of the person's yes ([`ActionCallError::ConfirmationRequired`]), so the dispatch keeps
//! the call as its asked record. On approve the dispatch sends the same call back with the
//! person's answer ([`InvokeRequest::approval`]), and the provider hands it to the program that
//! waits. What the person typed travels on that call alone, on this device, and reaches the
//! program and nothing else: never the record, its history or a log.
//!
//! A declined question ends the call, and the program is told no. A dispatch that is still coming
//! up, or that does not offer the asked record yet, is no answer: the question waits there and is
//! put again, so a program is never told an answer the person did not give. A program that stops
//! asking (polkit cancelled, the app closed its request, the process went away) takes its question
//! back, and the session cancels its own waiting call, which ends the record.
//!
//! What asks nothing (a code to type on another device) is a notice instead, which stops the
//! program; and an allowance the person gave beyond this session is told in a notice that takes
//! it back ([`ProgramNotices`]).

mod kinds;
mod notices;
#[cfg(test)]
mod tests;

pub(crate) use notices::{ProgramNotices, TAG as NOTICE_TAG};

/// Where the session's programs ask, and its side of it: the ones its caller or its desktop
/// supplied, or one of its own when neither did (a headless session), where its own asks (an
/// enrolment, a machine asking to join) come too.
pub(crate) fn for_session(
    supplied: Option<(AskSender, AskReceiver)>,
    desktop: Option<&(AskSender, AskReceiver)>,
) -> (AskSender, AskReceiver) {
    supplied
        .or_else(|| desktop.cloned())
        .unwrap_or_else(tilo_service::asks::channel)
}

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, OnceLock};

use tilo_actions::remote::asked::AskedFacts;
use tilo_actions::remote::{
    ActionCallError, ActionProvider, Caller, CataloguePage, CatalogueQuery, InvocationReceipt,
    InvocationState, InvokeArgument, InvokeRequest, Pending, RemoteActionTarget,
};
use tilo_actions::{ActionAddress, ActionOutput, InvocationId, InvocationUpdate};
use tilo_lock::MutexRecover as _;
use tilo_service::{AskReceiver, AskSender, Question};

use kinds::{Answered, Grant, Put, Reply, Retry, Shown};

/// The provider a program's question is raised on.
pub(crate) const PROVIDER: &str = "session.asks";
/// The action that answers a question, on the question's handle.
pub(crate) const ANSWER: &str = "answer";

/// The longest a question waits on the dispatch's signal before it is put once more: the bound a
/// session-state wait may hold ([`ActionProvider::session_state_changed`]), so the question is put
/// again where the signal cannot say, never on a clock of its own.
const WAIT_ON_MOVED: std::time::Duration = tilo_actions::remote::MAX_REMOTE_WAIT;

/// What the dispatch is reached through, as the session calls it: the device's one dispatch, and
/// who the session calls it as.
#[derive(Clone)]
pub(crate) struct Dispatch {
    pub actions: Arc<dyn ActionProvider + Send + Sync>,
    pub caller: Caller,
}

/// One question raised: the call it waits in, what it shows, and what an answer means.
struct Raised {
    invocation: InvocationId,
    /// Who the session raised it as: in the workspace it was raised in.
    caller: Caller,
    question: Question,
    facts: AskedFacts,
    reply: Reply,
    grant: Option<Grant>,
}

type Wake = Arc<dyn Fn() + Send + Sync>;

/// A question that asks the person for a file, as the pass filling the folder its card shows
/// reads it: the asked record it waits under, the workspace it is asked in, and the folder it
/// opens in (the workspace's folder when the question names none).
pub(crate) struct FileQuestion {
    /// The asked record's address, `<workspace>/<record>`: what the card answering it names.
    pub key: String,
    /// The workspace the question is asked in.
    pub workspace: String,
    /// The folder the question opens in.
    pub folder: String,
}

#[derive(Default)]
struct Inner {
    following: Mutex<Following>,
    raised: Mutex<BTreeMap<String, Raised>>,
    /// What asks nothing, by its question's handle: told in a notice.
    shown: Mutex<BTreeMap<String, (Question, Shown)>>,
    /// The allowances the person gave beyond this session, not yet told.
    granted: Mutex<Vec<Grant>>,
    dispatch: OnceLock<Dispatch>,
    /// What [`PROVIDER`] offers on the dispatch: the answer of each question raised.
    listing: OnceLock<runtime_collab::Provided>,
    /// Wakes the session's loop, where the notices are shown.
    wake: OnceLock<Wake>,
    /// The workspace the person has in front, as the session's pass last saw it: where a
    /// question of a program no workspace runs is raised.
    in_front: Mutex<Option<String>>,
}

/// A withdrawal, foreground change or answer can arrive during a pass,
/// including synchronously from a question the pass itself declined.
#[derive(Default)]
enum Following {
    #[default]
    Idle,
    Running,
    Again,
}

/// The programs' questions as asked records.
#[derive(Clone)]
pub(crate) struct ProgramAsks {
    questions: AskReceiver,
    inner: Arc<Inner>,
    runtime: tokio::runtime::Handle,
}

impl ProgramAsks {
    /// Raise every question `questions` receives, as it arrives, once the dispatch is reached
    /// ([`Self::serve_on`]); `wake` wakes the session's loop when a notice is due. A question is
    /// raised in the workspace of the program that asks it, and one of a program no workspace
    /// runs (polkit, a program outside Tilo) in the workspace in front ([`Self::in_front`]).
    pub(crate) fn over(
        questions: &AskReceiver,
        runtime: tokio::runtime::Handle,
        wake: impl Fn() + Send + Sync + 'static,
    ) -> Self {
        let asks = Self {
            questions: questions.clone(),
            inner: Arc::default(),
            runtime,
        };
        let _ = asks.inner.wake.set(Arc::new(wake));
        let following = asks.clone();
        questions.on_change(move || following.follow());
        asks
    }

    /// Serve [`PROVIDER`] on the device's dispatch over the shell's link `link`, and raise the
    /// questions through that dispatch from then on. Without a link nobody here can be asked, and
    /// the questions wait unraised.
    pub(crate) fn serve_on(&self, link: &tilo_app_host::services::DeviceDaemon) {
        let shell = match link {
            Ok(shell) => shell.clone(),
            Err(reason) => {
                tracing::warn!(%reason, "a program's question reaches nobody here");
                return;
            }
        };
        let asks = self.clone();
        self.runtime.spawn(async move {
            let served = shell
                .provide(
                    PROVIDER,
                    &CataloguePage::default(),
                    Arc::new(asks.clone()) as Arc<dyn ActionProvider + Send + Sync>,
                )
                .await;
            let listing = match served {
                Ok(listing) => listing,
                Err(error) => {
                    tracing::warn!(%error, "a program's question reaches nobody here");
                    return;
                }
            };
            let _ = asks.inner.listing.set(listing);
            asks.reach(Dispatch {
                actions: Arc::new(shell.dispatch()),
                caller: Caller::local_system(),
            });
        });
    }

    /// The person has `workspace` in front now: a question of a program no workspace runs is
    /// raised there from now on, and one that waited for a workspace to be in front is raised.
    pub(crate) fn in_front(&self, workspace: Option<String>) {
        let mut in_front = self.inner.in_front.lock_recover();
        if *in_front == workspace {
            return;
        }
        *in_front = workspace;
        drop(in_front);
        self.follow();
    }

    /// Raise the questions through `dispatch`, from now on.
    fn reach(&self, dispatch: Dispatch) {
        if self.inner.dispatch.set(dispatch).is_ok() {
            self.follow();
        }
    }

    /// The questions waiting on programs here: raise what is new or changed, and take back what
    /// its program no longer asks.
    fn follow(&self) {
        let Some(dispatch) = self.inner.dispatch.get() else {
            return;
        };
        let mut following = self.inner.following.lock_recover();
        if !matches!(*following, Following::Idle) {
            *following = Following::Again;
            drop(following);
            return;
        }
        loop {
            *following = Following::Running;
            drop(following);
            self.follow_pending(dispatch);
            following = self.inner.following.lock_recover();
            if !matches!(*following, Following::Again) {
                *following = Following::Idle;
                drop(following);
                return;
            }
        }
    }

    /// Only one pass applies a snapshot at a time. No lock protecting the
    /// pass is held while asking, withdrawing, waking or calling the dispatch.
    fn follow_pending(&self, dispatch: &Dispatch) {
        let pending = self.questions.pending();
        let (raise, gone) = {
            let raised = self.inner.raised.lock_recover();
            let shown = self.inner.shown.lock_recover();
            let stands = |question: &Question| {
                raised
                    .get(&question.handle)
                    .is_some_and(|was| was.question == *question)
                    || shown
                        .get(&question.handle)
                        .is_some_and(|(was, _)| was == question)
            };
            let raise: Vec<Question> = pending
                .iter()
                .filter(|question| !stands(question))
                .cloned()
                .collect();
            let gone: Vec<String> = raised
                .keys()
                .chain(shown.keys())
                .filter(|handle| !pending.iter().any(|question| &question.handle == *handle))
                .cloned()
                .collect();
            drop(raised);
            drop(shown);
            (raise, gone)
        };
        for handle in gone {
            self.withdraw(dispatch, &handle);
        }
        for question in raise {
            self.raise(dispatch, question, None);
        }
    }

    /// Put `question` to the person, `retry` saying why their last answer to it reached nothing.
    /// What was put under its handle before is taken back first: it showed what no longer stands.
    #[expect(
        clippy::too_many_lines,
        reason = "one question's raise: its record, its call, and its wait on the dispatch"
    )]
    fn raise(&self, dispatch: &Dispatch, question: Question, retry: Option<Retry>) {
        let handle = question.handle.clone();
        if self.questions.question(&handle).as_ref() != Some(&question) {
            return;
        }
        self.withdraw(dispatch, &handle);
        // The call is the person's in the question's workspace: an asked record is kept by a
        // workspace, and the device answers no call that names none. A question about files
        // opens in that workspace's folder.
        let Some(workspace) = self
            .questions
            .workspace_of(&handle)
            .or_else(|| self.inner.in_front.lock_recover().clone())
        else {
            // It waits unraised until a workspace is in front ([`Self::in_front`]).
            tracing::debug!(
                kind = question.kind,
                "a program's question waits for a workspace"
            );
            return;
        };
        let raised = match kinds::put(&question, retry, Some(&workspace)) {
            Some(Put::Ask(raised)) => raised,
            Some(Put::Shown(shown)) => {
                self.inner
                    .shown
                    .lock_recover()
                    .insert(handle, (question, shown));
                self.wake();
                return;
            }
            None => {
                tracing::warn!(
                    kind = question.kind,
                    "nobody can be asked this kind of question"
                );
                self.questions.decline(&handle);
                return;
            }
        };
        let dispatch = Dispatch {
            actions: Arc::clone(&dispatch.actions),
            caller: dispatch.caller.clone().in_workspace(workspace),
        };
        let kinds::Raised {
            facts,
            reply,
            grant,
        } = *raised;
        let invocation = InvocationId::new();
        self.inner.raised.lock_recover().insert(
            handle.clone(),
            Raised {
                invocation,
                caller: dispatch.caller.clone(),
                question,
                facts,
                reply,
                grant,
            },
        );
        let request = InvokeRequest {
            asks: false,
            invocation,
            target: RemoteActionTarget {
                provider: PROVIDER.to_owned(),
                address: ActionAddress::new(handle.clone(), ANSWER),
            },
            argument: InvokeArgument::Json(serde_json::Map::new()),
            context: None,
            confirmation: None,
            revision: None,
            on_behalf_of: None,
            wait_ms: None,
            appearance: None,
            signed: None,
        };
        let asks = self.clone();
        self.runtime.spawn(async move {
            // Its answer is offered before it is called: the dispatch admits a call of what its
            // provider offers, the person's approve of it included.
            if let Some(listing) = asks.inner.listing.get()
                && let Err(error) = listing.publish(&asks.offered()).await
            {
                tracing::warn!(%error, "a program's question is offered to nobody");
            }
            if !asks.still_waiting(&handle, invocation) {
                return;
            }
            // Subscribed before the call is made: a dispatch that moves while the call is on its
            // way wakes this at once, and one that moved before it was asked has already taken
            // the call.
            let moved = dispatch
                .actions
                .session_state_changed(&dispatch.caller);
            let admitted = dispatch.actions.invoke(&dispatch.caller, request).await;
            match &admitted {
                // The dispatch took the call: it answered already, or kept it as the person's
                // asked record, whose answer is the record's own.
                Some(Ok(_) | Err(ActionCallError::ConfirmationRequired(_))) => {}
                // The dispatch could not be asked: its own dispatch is still coming up, or its
                // provider list does not offer the asked record yet. That is no answer the person
                // gave, so the question waits on the dispatch's next move and is put once more
                // after it; a program told no here would be told an answer nobody gave.
                Some(Err(error)) => {
                    tracing::info!(%error, "a program's question waits for the dispatch to move");
                    asks.put_again_when_moved(&handle, invocation, moved);
                    return;
                }
                None => {
                    tracing::info!(
                        "the dispatch did not answer a program's question, which waits for it to move"
                    );
                    asks.put_again_when_moved(&handle, invocation, moved);
                    return;
                }
            }
            // Taken back while it was being put (answered where it was asked, or its program
            // stopped asking): the withdrawal found no call to end yet, so the one just kept ends
            // here, and no question is left waiting for an answer nothing hands on.
            if !asks.still_waiting(&handle, invocation) {
                let _ = tilo_failure::ignored!(
                    "a question answered while it was being put may have ended already",
                    dispatch.actions.cancel(&dispatch.caller, &invocation).await
                );
                return;
            }
            asks.follow_call(
                &dispatch,
                &handle,
                invocation,
                matches!(
                    &admitted,
                    Some(Err(ActionCallError::ConfirmationRequired(_)))
                ),
            )
            .await;
        });
    }

    /// Put the question `handle` raised in `invocation` once more when the dispatch moves: the
    /// dispatch could not take it, which is no answer the person gave. The move is the dispatch
    /// serving calls again or a provider it serves being offered; where a dispatch cannot tell,
    /// the question is put once more at the bound a session-state wait may hold. It waits in
    /// between: nothing is asked on a clock, and a program is never told no for want of an answer
    /// nobody gave.
    fn put_again_when_moved(
        &self,
        handle: &str,
        invocation: InvocationId,
        moved: Option<Pending<()>>,
    ) {
        let asks = self.clone();
        let handle = handle.to_owned();
        self.runtime.spawn(async move {
            if let Some(moved) = moved {
                let _ = tilo_failure::ignored!(
                    "the dispatch's signal outlasts the bound, and the question is put again then",
                    tokio::time::timeout(WAIT_ON_MOVED, moved).await
                );
            } else {
                tracing::info!(
                    "the dispatch cannot tell when it moves; the question is put again after the bound"
                );
                tokio::time::sleep(WAIT_ON_MOVED).await;
            }
            if asks.take_raised(&handle, invocation).is_some() {
                asks.follow();
            }
        });
    }

    /// Follow the call question `handle` waits in until it ends: an approve answered the program
    /// already; anything else declines its question. `kept_as_asked` says the dispatch kept the
    /// call as the person's asked record: where it cannot tell when that call is answered, the
    /// question is still theirs to answer and is not taken back.
    async fn follow_call(
        &self,
        dispatch: &Dispatch,
        handle: &str,
        invocation: InvocationId,
        kept_as_asked: bool,
    ) {
        loop {
            let ended = match dispatch.actions.observe(&dispatch.caller, &invocation) {
                Some(state) => match state.update {
                    InvocationUpdate::Succeeded { .. }
                    | InvocationUpdate::Failed { .. }
                    | InvocationUpdate::Cancelled { .. } => true,
                    InvocationUpdate::Accepted { .. }
                    | InvocationUpdate::Progress { .. }
                    | InvocationUpdate::Item { .. } => false,
                },
                None if kept_as_asked => return,
                None => true,
            };
            if ended {
                self.ended(handle, invocation);
                return;
            }
            let Some(change) = dispatch.actions.next_change(&dispatch.caller, &invocation) else {
                tracing::warn!("the dispatch cannot tell when a question is answered");
                if !kept_as_asked {
                    self.ended(handle, invocation);
                }
                return;
            };
            if change.await.is_none() {
                tracing::warn!("the dispatch stopped telling when a question is answered");
                if !kept_as_asked {
                    self.ended(handle, invocation);
                }
                return;
            }
        }
    }

    fn still_waiting(&self, handle: &str, invocation: InvocationId) -> bool {
        self.inner
            .raised
            .lock_recover()
            .get(handle)
            .is_some_and(|was| was.invocation == invocation)
    }

    /// A late answer or dispatch retry owns only the call it was waiting for.
    /// Another call may already be using the same question handle.
    fn take_raised(&self, handle: &str, invocation: InvocationId) -> Option<Raised> {
        let mut raised = self.inner.raised.lock_recover();
        if raised.get(handle)?.invocation != invocation {
            return None;
        }
        raised.remove(handle)
    }

    /// The call question `handle` waited in under `invocation` ended. Unless an approve answered
    /// it, or it was raised again since, its program is told no.
    fn ended(&self, handle: &str, invocation: InvocationId) {
        if let Some(was) = self.take_raised(handle, invocation)
            && self.questions.question(handle).as_ref() == Some(&was.question)
        {
            self.questions.decline(handle);
        }
    }

    /// Take what was put to the person under `handle` back: its program no longer asks it.
    fn withdraw(&self, dispatch: &Dispatch, handle: &str) {
        if self.inner.shown.lock_recover().remove(handle).is_some() {
            self.wake();
        }
        let Some(was) = self.inner.raised.lock_recover().remove(handle) else {
            return;
        };
        let actions = Arc::clone(&dispatch.actions);
        self.runtime.spawn(async move {
            let _ = tilo_failure::ignored!(
                "a question its program took back that ended already has nothing left to end",
                actions.cancel(&was.caller, &was.invocation).await
            );
        });
    }

    /// The person stopped the program that shows what `handle` is: it is told no.
    fn stop(&self, handle: &str) {
        if self.inner.shown.lock_recover().remove(handle).is_some() {
            self.questions.decline(handle);
        }
    }

    /// The person approved question `handle`, which waited in `invocation`: hand the program
    /// their answer.
    fn answer(
        &self,
        handle: &str,
        invocation: InvocationId,
        answered: Answered,
    ) -> Result<(), ActionCallError> {
        let gone = || ActionCallError::Refused {
            reason: crate::i18n::t("program-asks-gone"),
        };
        let was = self.take_raised(handle, invocation).ok_or_else(gone)?;
        if self.questions.question(handle).as_ref() != Some(&was.question) {
            return Err(gone());
        }
        match was.reply.answer(answered) {
            Ok(answer) => {
                let grant = was
                    .grant
                    .filter(|_| answer.choice.is_some_and(Grant::kept_by));
                if !self.questions.answer(handle, answer) {
                    return Err(gone());
                }
                if let Some(grant) = grant {
                    self.inner.granted.lock_recover().push(grant);
                    self.wake();
                }
                Ok(())
            }
            // The answer can't be taken as it is: the person is asked again, told why.
            Err(retry) => {
                if let Some(dispatch) = self.inner.dispatch.get().cloned() {
                    self.raise(&dispatch, was.question, Some(retry.clone()));
                }
                Err(ActionCallError::Refused { reason: retry })
            }
        }
    }

    /// Wake the session's loop: a notice is due.
    fn wake(&self) {
        if let Some(wake) = self.inner.wake.get() {
            wake();
        }
    }

    /// What question `handle` shows, while it waits under `invocation`.
    fn facts(&self, handle: &str, invocation: InvocationId) -> Option<AskedFacts> {
        self.inner
            .raised
            .lock_recover()
            .get(handle)
            .filter(|was| was.invocation == invocation)
            .map(|was| was.facts.clone())
    }

    /// The questions that ask the person for files, while they wait, oldest first by the record
    /// they wait under: their cards show the folder each opened in.
    pub(crate) fn file_questions(&self) -> Vec<FileQuestion> {
        let mut asked: Vec<FileQuestion> = self
            .inner
            .raised
            .lock_recover()
            .values()
            .filter_map(|was| {
                let files = was.facts.files.as_ref()?;
                let workspace = was.caller.workspace()?.to_owned();
                Some(FileQuestion {
                    key: format!("{workspace}/{}", was.invocation.0),
                    folder: files.folder.clone().unwrap_or_default(),
                    workspace,
                })
            })
            .collect();
        asked.sort_by(|one, two| one.key.cmp(&two.key));
        asked
    }

    /// What shows now with nothing to answer, by handle.
    fn shown(&self) -> BTreeMap<String, Shown> {
        self.inner
            .shown
            .lock_recover()
            .iter()
            .map(|(handle, (_, shown))| (handle.clone(), shown.clone()))
            .collect()
    }

    /// The allowances given since the last look.
    fn take_granted(&self) -> Vec<Grant> {
        std::mem::take(&mut *self.inner.granted.lock_recover())
    }
}

/// The row describing the answer of question `handle`, asked by `who`.
fn answer_row(handle: &str, who: &str) -> tilo_actions::remote::CatalogueRow {
    tilo_actions::remote::CatalogueRow::for_action(
        PROVIDER,
        PROVIDER,
        tilo_actions::ActionDescriptor {
            did: None,
            state: tilo_actions::ActionState::default(),
            semantic_identity: None,
            address: ActionAddress::new(handle, ANSWER),
            resource_kind: PROVIDER.into(),
            resource_label: who.into(),
            action_label: ANSWER.into(),
            keywords: Vec::new(),
            icon: None,
            description: None,
            locus: tilo_actions::ExecutionLocus::ClientLocal,
            kind: tilo_actions::OperationKind::Document,
            contract: tilo_actions::ActionContract::default(),
            input: tilo_actions::InputSpec::None,
            params: Vec::new(),
            view: None,
        },
    )
}

impl ProgramAsks {
    /// What [`PROVIDER`] offers now: the answer of each question raised.
    fn offered(&self) -> CataloguePage {
        let raised = self.inner.raised.lock_recover();
        CataloguePage {
            // Each question raised is a call of its own: what is offered moved with them.
            revision: raised
                .values()
                .map(|was| was.invocation.0.to_string())
                .collect::<Vec<_>>()
                .join(","),
            rows: raised
                .iter()
                .map(|(handle, was)| answer_row(handle, &was.question.label))
                .collect(),
            exhausted: true,
            ..CataloguePage::default()
        }
    }
}

impl ActionProvider for ProgramAsks {
    fn serves(&self, provider: &str) -> bool {
        provider == PROVIDER
    }

    /// The answer of each question raised: a question is raised by the session alone.
    fn query(
        &self,
        _caller: &Caller,
        query: CatalogueQuery,
    ) -> Pending<Result<CataloguePage, ActionCallError>> {
        let offered = self.offered();
        Pending::ready(Ok(CataloguePage::from_rows(
            offered.revision,
            offered.rows,
            &query,
        )))
    }

    fn invoke(
        &self,
        _caller: &Caller,
        request: InvokeRequest,
    ) -> Pending<Result<InvocationReceipt, ActionCallError>> {
        if request.target.provider != PROVIDER || request.target.address.action != ANSWER {
            return Pending::ready(Err(ActionCallError::UnknownAction));
        }
        let handle = request.target.address.resource.as_str();
        let invocation = request.invocation;
        let Some(approval) = request.approval() else {
            // Nobody has said yes yet: the dispatch keeps the call as its asked record.
            return Pending::ready(match self.facts(handle, invocation) {
                Some(facts) => Err(ActionCallError::ConfirmationRequired(Box::new(facts))),
                None => Err(ActionCallError::Refused {
                    reason: crate::i18n::t("program-asks-gone"),
                }),
            });
        };
        let answered = Answered {
            choice: approval.choice,
            chosen: approval.chosen.clone(),
            files: approval.files.clone(),
            typed: approval.typed.clone(),
        };
        Pending::ready(self.answer(handle, invocation, answered).map(|()| {
            InvocationState::new(
                invocation,
                InvocationUpdate::Succeeded {
                    invocation,
                    output: ActionOutput::default(),
                },
            )
            .receipt()
        }))
    }

    /// A question's call ends as it is answered: its state is the dispatch's to keep.
    fn observe(&self, _caller: &Caller, _id: &InvocationId) -> Option<InvocationState> {
        None
    }

    fn cancel(&self, _caller: &Caller, _id: &InvocationId) -> Pending<Result<(), ActionCallError>> {
        Pending::ready(Ok(()))
    }
}
