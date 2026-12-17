//! Action results shared by the daemon and the shell's Unix client.

use tilo_actions::ActionFailure;
use tilo_actions::remote::{ActionCallError, ReceiptStatus};

/// What a receipt that ended at once comes to: its output, or its failure as the action
/// answered it, code and words, never flattened to the words alone.
///
/// # Errors
/// The action was refused, failed, was cancelled or did not finish.
#[allow(
    clippy::result_large_err,
    reason = "ActionFailure is the typed wire refusal returned at invocation boundaries"
)]
pub fn settled(status: ReceiptStatus) -> Result<tilo_actions::ActionOutput, ActionFailure> {
    match status {
        ReceiptStatus::Completed { output } => Ok(output),
        ReceiptStatus::Rejected { error } => Err(refused(&error)),
        ReceiptStatus::Failed { error } => Err(error),
        ReceiptStatus::Cancelled { message } => Err(cancelled(message)),
        ReceiptStatus::Accepted => Err(unfinished()),
    }
}

/// What a call that ended comes to, as [`settled`] reads a receipt.
///
/// # Errors
/// The action failed, was cancelled or did not finish.
#[allow(
    clippy::result_large_err,
    reason = "ActionFailure is the typed wire refusal returned at invocation boundaries"
)]
pub fn finished(
    update: tilo_actions::InvocationUpdate,
) -> Result<tilo_actions::ActionOutput, ActionFailure> {
    use tilo_actions::InvocationUpdate;
    match update {
        InvocationUpdate::Succeeded { output, .. } => Ok(output),
        InvocationUpdate::Failed { error, .. } => Err(error),
        InvocationUpdate::Cancelled { message, .. } => Err(cancelled(message)),
        InvocationUpdate::Accepted { .. }
        | InvocationUpdate::Progress { .. }
        | InvocationUpdate::Item { .. } => Err(unfinished()),
    }
}

/// A call the dispatch refused, or could not carry, as the failure its caller reads: the
/// refusal's own code and words.
#[must_use]
pub fn refused(error: &ActionCallError) -> ActionFailure {
    worded(error, error.to_string())
}

/// `error`'s code, said in `message`.
pub(crate) fn worded(error: &ActionCallError, message: impl Into<String>) -> ActionFailure {
    ActionFailure {
        code: error.code().to_owned(),
        message: message.into(),
        details: None,
        retryable: false,
    }
}

/// A call that was cancelled, saying why when it was told.
fn cancelled(message: Option<String>) -> ActionFailure {
    ActionFailure {
        code: "cancelled".to_owned(),
        message: message.unwrap_or_else(|| "the action was cancelled".to_owned()),
        details: None,
        retryable: false,
    }
}

/// A call that ended without finishing.
fn unfinished() -> ActionFailure {
    ActionFailure {
        code: "unfinished".to_owned(),
        message: "the action did not finish".to_owned(),
        details: None,
        retryable: true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tilo_actions::{InvocationId, InvocationUpdate};

    #[test]
    fn a_denial_keeps_its_code_when_followed_to_completion() {
        let denial = settled(ReceiptStatus::Rejected {
            error: ActionCallError::NotPermitted,
        })
        .unwrap_err();
        assert_eq!(denial.code, "not_permitted");
        let followed = finished(InvocationUpdate::Failed {
            invocation: InvocationId::new(),
            error: denial.clone(),
        })
        .unwrap_err();
        assert_eq!(followed, denial);
    }
}
