//! What an application-reported update must satisfy before it advances a
//! pending invocation, checked against the contract the invocation was
//! published under.

use crate::BrokerError;

/// `update`, as the contract the invocation was published under lets the app report it: a
/// failure an at-most-once action offers as retryable is reported as one that may not be
/// repeated. It says the first call may have completed, so no caller may run it again; the app's
/// reason for the failure is still the caller's, never dropped for the bit beside it.
pub(super) fn conform_to_contract(
    pending: &super::PendingInvocation,
    update: tilo_actions::InvocationUpdate,
) -> tilo_actions::InvocationUpdate {
    match update {
        tilo_actions::InvocationUpdate::Failed {
            invocation,
            mut error,
        } if error.retryable && !pending.retryable_on_disconnect => {
            error.retryable = false;
            tilo_actions::InvocationUpdate::Failed { invocation, error }
        }
        update => update,
    }
}

/// Checks one application-reported update against its pending invocation's
/// published contract, returning the sequence it advances to.
pub(super) fn validate_invocation_update(
    pending: &super::PendingInvocation,
    update: &tilo_actions::InvocationUpdate,
) -> Result<u64, BrokerError> {
    if update.invocation() != pending.update.invocation() {
        return Err(BrokerError::failed(
            "invocation update identity mismatch".into(),
        ));
    }
    let mut next_sequence = pending.last_sequence;
    if matches!(update, tilo_actions::InvocationUpdate::Accepted { .. }) {
        return Err(BrokerError::failed(
            "invocation acceptance is owned by the broker".into(),
        ));
    }
    if let tilo_actions::InvocationUpdate::Progress {
        sequence,
        phase,
        completed,
        total,
        ..
    } = update
    {
        // An immediate action may still wait on its person's yes, and says where; it reports
        // no other progress.
        let asked = tilo_actions::remote::asked::RecordRef::waited_in(update).is_some();
        if matches!(pending.execution, tilo_actions::ExecutionMode::Immediate) && !asked {
            return Err(BrokerError::failed(
                "immediate action reported background progress".into(),
            ));
        }
        if *sequence <= pending.last_sequence {
            return Err(BrokerError::failed(
                "invocation progress must be monotonic".into(),
            ));
        }
        if phase.trim().is_empty() {
            return Err(BrokerError::failed(
                "invocation progress phase must be non-empty".into(),
            ));
        }
        if completed
            .zip(*total)
            .is_some_and(|(completed, total)| completed > total)
        {
            return Err(BrokerError::failed(
                "invocation progress cannot exceed its total".into(),
            ));
        }
        next_sequence = *sequence;
    }
    if let tilo_actions::InvocationUpdate::Item {
        sequence, value, ..
    } = update
    {
        let Some(item_schema) = pending.execution.item_schema() else {
            return Err(BrokerError::failed(
                "non-streaming action reported a streamed item".into(),
            ));
        };
        if *sequence <= pending.last_sequence {
            return Err(BrokerError::failed(
                "invocation stream sequence must be monotonic".into(),
            ));
        }
        tilo_actions::validate_json_schema(value, item_schema).map_err(|error| {
            BrokerError::failed(format!(
                "streamed item violated its published contract: {error}"
            ))
        })?;
        next_sequence = *sequence;
    }
    if let tilo_actions::InvocationUpdate::Succeeded { output, .. } = update {
        pending.result.validate(output).map_err(|error| {
            BrokerError::failed(format!(
                "invocation result violated its published contract: {error}"
            ))
        })?;
    }
    if let tilo_actions::InvocationUpdate::Failed { error, .. } = update
        && (error.code.trim().is_empty() || error.message.trim().is_empty())
    {
        return Err(BrokerError::failed(
            "invocation failure requires a code and message".into(),
        ));
    }
    if matches!(update, tilo_actions::InvocationUpdate::Cancelled { .. }) && !pending.cancellable {
        return Err(BrokerError::failed(
            "non-cancellable action reported cancellation".into(),
        ));
    }
    Ok(next_sequence)
}
