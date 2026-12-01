//! Host-local invocation ownership. No wire caller can manufacture these checks.

#[cfg(feature = "broker-transport")]
pub use ::collaboration::invocation_scope::ExternalModerationReply;
pub use ::collaboration::invocation_scope::{
    InvokerScope, current_invoker, current_presence, delivered_approval, delivered_context,
    delivered_invocation,
};

thread_local! {
    static VIEWERS: std::cell::RefCell<Vec<tilo_actions::PresenceId>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

/// The presence a published tree is being built for while it lives: what a surface offers bound to
/// where someone is (their caret, their Find hits) is that presence's, not the window's.
pub struct ViewerScope(());
impl ViewerScope {
    pub fn enter(presence: tilo_actions::PresenceId) -> Self {
        VIEWERS.with_borrow_mut(|viewers| viewers.push(presence));
        Self(())
    }
}
impl Drop for ViewerScope {
    fn drop(&mut self) {
        VIEWERS.with_borrow_mut(|viewers| {
            viewers.pop();
        });
    }
}

/// Whose view what is being built or resolved now is: the presence of the delivered invocation, else
/// the presence a tree is published for.
pub fn current_viewer() -> Option<tilo_actions::PresenceId> {
    current_presence().or_else(|| VIEWERS.with_borrow(|viewers| viewers.last().cloned()))
}

/// Who an effect invocation runs for, kept while it runs: what its handler and completion submit is
/// applied for the same invoker, in the same context, and only as far as the invoker was admitted.
#[derive(Clone, Debug)]
pub struct Continuation {
    pub invoker: tilo_actions::ActionInvoker,
    pub context: Option<tilo_actions::ActionContext>,
    /// What the invoker was admitted for: the effect's own kind, which the admitting host checked the
    /// invoker may perform.
    pub admitted: tilo_actions::ActionKind,
    /// Why an edit the effect submitted was refused: the effect then fails.
    pub refused: Option<tilo_actions::ActionFailure>,
    /// The edits it submitted that the host is still admitting, by request.
    pub outstanding: std::collections::HashSet<u64>,
    /// The effect's answer, held until those edits are admitted or refused: the wire id to send it
    /// under, and the answer.
    pub deferred: Option<(u64, tilo_actions::InvocationUpdate)>,
}

impl Continuation {
    /// Enter the invoker's scope for one edit the effect submitted.
    pub fn enter(&self) -> (InvokerScope, ContinuationScope) {
        (
            InvokerScope::enter(self.invoker.clone()),
            ContinuationScope::enter(self.admitted),
        )
    }

    /// Why the effect fails when the edit it submitted was refused with `error`: a refusal keeps its
    /// own code.
    pub fn failure(error: &tilo_actions::ApiError) -> tilo_actions::ActionFailure {
        let (code, message) = match error {
            tilo_actions::ApiError::Unavailable { code, reason } => (code.clone(), reason.clone()),
            error => (error.code().to_owned(), error.to_string()),
        };
        tilo_actions::ActionFailure {
            code,
            message,
            details: error.failure_details(),
            retryable: false,
        }
    }

    /// The effect's terminal `update`, failed when an edit it submitted was refused.
    pub fn settle(&self, update: tilo_actions::InvocationUpdate) -> tilo_actions::InvocationUpdate {
        match (update, &self.refused) {
            (tilo_actions::InvocationUpdate::Succeeded { invocation, .. }, Some(error)) => {
                tilo_actions::InvocationUpdate::Failed {
                    invocation,
                    error: error.clone(),
                }
            }
            (update, _) => update,
        }
    }
}

thread_local! {
    static CONTINUATION_BOUNDS: std::cell::RefCell<Vec<tilo_actions::ActionKind>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

/// An edit an effect submitted on its invoker's behalf is being applied on this thread: it may need no
/// more than the invoker was admitted for.
#[must_use = "the bound applies only while the guard is alive"]
pub struct ContinuationScope(());
impl ContinuationScope {
    pub(crate) fn enter(admitted: tilo_actions::ActionKind) -> Self {
        CONTINUATION_BOUNDS.with_borrow_mut(|bounds| bounds.push(admitted));
        Self(())
    }
}
impl Drop for ContinuationScope {
    fn drop(&mut self) {
        CONTINUATION_BOUNDS.with_borrow_mut(|bounds| {
            bounds.pop();
        });
    }
}

/// Refuse an edit of kind `needed` while applying an effect's edit for an invoker admitted for less (a
/// read never lends a change, a change never an outside effect): an effect never lends its invoker more
/// than they hold.
pub fn check_continuation(
    spec: &tilo_actions::ActionSpec,
    needed: tilo_actions::ActionKind,
) -> Result<(), tilo_actions::ApiError> {
    let admitted = CONTINUATION_BOUNDS.with_borrow(|bounds| bounds.last().copied());
    match admitted {
        Some(admitted) if admitted < needed => Err(tilo_actions::ApiError::Unavailable {
            code: "permission_denied".into(),
            reason: format!("the invoker may not {} here", spec.label.to_lowercase()),
        }),
        _ => Ok(()),
    }
}

/// Whether `actor` may invoke the View operation `contract` here. The local person always may.
pub fn view_operation_permitted(
    actor: &tilo_actions::Actor,
    local_author: &tilo_actions::MemberId,
    contract: &tilo_actions::ActionContract,
) -> bool {
    actor.member_id() == Some(local_author)
        || contract.reads_resource()
        || (contract.is_presence_view()
            && current_invoker()
                .is_some_and(|invoker| invoker.acting.by == *actor && invoker.presence.is_some()))
}

/// Refuse `spec` on `resource` for `actor` when only the person at this
/// device invokes it and `actor` is someone else: a view of their window
/// ([`view_operation_permitted`]), an effect that only changes this screen
/// ([`tilo_actions::ActionContract::only_shows`]), or anything on a
/// control the window draws ([`tilo_actions::kind_is_a_drawn_control`]): a
/// press, drag or focus stands in for this person's pointer and keyboard.
/// An agent or another member never moves this person's screen. An effect
/// that shows a row is answered against the caller's own view
/// ([`tilo_actions::SCREEN_PLACE_TAG`]).
pub fn check_shown_here(
    actor: &tilo_actions::Actor,
    local_author: &tilo_actions::MemberId,
    resource: &tilo_actions::ResourceSpec,
    spec: &tilo_actions::ActionSpec,
) -> Result<(), tilo_actions::ApiError> {
    let someone_else = actor.member_id() != Some(local_author);
    let private = match spec.kind {
        _ if tilo_actions::kind_is_a_drawn_control(&resource.kind) => someone_else,
        tilo_actions::OperationKind::View => {
            !view_operation_permitted(actor, local_author, &spec.contract)
        }
        tilo_actions::OperationKind::Effect => spec.contract.only_shows() && someone_else,
        tilo_actions::OperationKind::Document => false,
    };
    if private {
        return Err(tilo_actions::ApiError::Unavailable {
            code: tilo_actions::Availability::PRIVATE_VIEW.into(),
            reason: format!("{} {}", spec.label, tilo_actions::Availability::SHOWN_HERE),
        });
    }
    Ok(())
}

use ::collaboration::RouteSpec;
use automerge::AutoCommit;

/// Lend the app's mounted primary document to `callback`.
pub fn with_mounted_document<R>(
    _route: Option<RouteSpec>,
    document: &mut AutoCommit,
    callback: impl FnOnce(&mut AutoCommit) -> R,
) -> R {
    callback(document)
}
