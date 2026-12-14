//! Reply receipts, active reply document-share state, silent-turn policies, and receipt polling.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::Value;
use tilo_actions::remote::{InvocationReceipt, InvocationState, ReceiptStatus};
use tilo_actions::{InvocationId, InvocationUpdate};
use tilo_lock::MutexRecover as _;

use super::worked::{self, SharedDocument, Turns};
use super::{Ask, WRITE_WAIT, later};

/// How a reply should be finalized at the end of a turn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReplyMode {
    Normal,
    SilentIfEmpty,
}

/// Summary of how a reply was delivered or suppressed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReplyReceipt {
    pub silent: bool,
    pub chars_written: usize,
    pub shared_documents: Vec<SharedDocument>,
}

struct ActiveReplyState {
    ask: Ask,
    turned: Turns,
    shared: Vec<SharedDocument>,
    workspace: String,
}

/// Shared mutable state for an active turn reply: tracks views, shared documents, and worked items.
#[derive(Clone)]
pub struct ActiveReply(Arc<Mutex<ActiveReplyState>>);

impl ActiveReply {
    #[must_use]
    pub fn new(workspace: String, ask: Ask, initial_shared: Vec<SharedDocument>) -> Self {
        Self(Arc::new(Mutex::new(ActiveReplyState {
            ask,
            turned: Turns::default(),
            shared: initial_shared,
            workspace,
        })))
    }

    pub fn advance(&self, ask: Ask, fresh_shared: &[SharedDocument]) {
        let mut s = self.0.lock_recover();
        s.ask = ask;
        if !fresh_shared.is_empty() {
            let older = std::mem::take(&mut s.shared);
            s.shared = worked::merge_shared_lists(fresh_shared, &older);
        }
    }

    #[must_use]
    pub fn ask(&self) -> Ask {
        self.0.lock_recover().ask.clone()
    }

    #[must_use]
    pub fn workspace(&self) -> String {
        self.0.lock_recover().workspace.clone()
    }

    #[must_use]
    pub fn turned(&self) -> Turns {
        self.0.lock_recover().turned.clone()
    }

    pub fn set_shared(&self, shared: Vec<SharedDocument>) {
        self.0.lock_recover().shared = shared;
    }

    pub fn merge_shared(&self, newer: &[SharedDocument]) {
        let mut s = self.0.lock_recover();
        let existing = std::mem::take(&mut s.shared);
        s.shared = worked::merge_shared_lists(newer, &existing);
    }

    #[must_use]
    pub fn shared_snapshot(&self) -> Vec<SharedDocument> {
        self.0.lock_recover().shared.clone()
    }

    pub fn note_shown(&self, app: &str, document: &str, title: &str, message: &str) {
        let mut s = self.0.lock_recover();
        let title = worked::sanitize_title(title);
        let doc = SharedDocument {
            app: app.to_owned(),
            record: document.to_owned(),
            title,
            path: Some(format!("{app}/{document}")),
        };
        worked::keep_shown(&mut s.shared, doc.clone());
        s.turned.note_document(message, doc);
    }

    pub fn note_view(&self, _message: String, _source: &str, _reads: Vec<String>) {}
}

/// Poll an [`InvocationReceipt`] until it settles or times out using exponential backoff up to 50 ms.
pub fn wait_receipt(
    receipt: InvocationReceipt,
    noun: &str,
    initial_poll_ms: u64,
    mut observe: impl FnMut(&InvocationId) -> Option<InvocationState>,
) -> Result<Value, String> {
    let invocation = receipt.invocation;
    match receipt.status {
        ReceiptStatus::Completed { output } => {
            Ok(serde_json::to_value(output).unwrap_or(Value::Null))
        }
        ReceiptStatus::Accepted => {
            let deadline = later(WRITE_WAIT);
            let mut poll_ms = initial_poll_ms.max(1);
            loop {
                if let Some(state) = observe(&invocation) {
                    match state.update {
                        InvocationUpdate::Succeeded { output, .. } => {
                            return Ok(serde_json::to_value(output).unwrap_or(Value::Null));
                        }
                        InvocationUpdate::Failed { error, .. } => return Err(error.message),
                        InvocationUpdate::Cancelled { .. } => {
                            return Err(format!("the {noun} was cancelled"));
                        }
                        _ => {}
                    }
                }
                if tilo_clock::now() > deadline {
                    return Err(format!("the {noun} did not finish in time"));
                }
                std::thread::sleep(Duration::from_millis(poll_ms));
                poll_ms = poll_ms.saturating_mul(2).min(50);
            }
        }
        ReceiptStatus::Failed { error } => Err(error.message),
        ReceiptStatus::Rejected { error } => Err(error.to_string()),
        ReceiptStatus::Cancelled { .. } => Err(format!("the {noun} was cancelled")),
    }
}

#[cfg(test)]
mod tests {
    use tilo_actions::ActionOutput;

    use super::*;

    #[test]
    fn active_reply_tracks_shown_documents_and_receipts() {
        let ask = Ask::Triggered(tilo_workspace_service::work::Where {
            app: "so.tilo.chat".into(),
            kind: "chat.message".into(),
            record: "c1".into(),
            item: "m1".into(),
            change: "ch1".into(),
            assignment_generation: None,
        });
        let active = ActiveReply::new("ws-1".into(), ask, Vec::new());
        active.note_shown("so.tilo.notes", "n1", "Project Plan\nLine 2", "msg-1");
        let snap = active.shared_snapshot();
        assert_eq!(snap.len(), 1);
        assert_eq!(snap[0].title, "Project Plan Line 2");
        assert_eq!(snap[0].path.as_deref(), Some("so.tilo.notes/n1"));

        let receipt = InvocationReceipt {
            invocation: InvocationId::new(),
            status: ReceiptStatus::Completed {
                output: ActionOutput {
                    value: Some(serde_json::json!({"ok": true})),
                    resources: Vec::new(),
                },
            },
        };
        let val = wait_receipt(receipt, "write", 5, |_| None).unwrap();
        assert_eq!(val["value"]["ok"], serde_json::json!(true));
    }
}
