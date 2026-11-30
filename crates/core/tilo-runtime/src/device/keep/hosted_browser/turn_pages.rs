//! A page action of a workspace's Browser window, for a turn this server carries out itself.
//!
//! An agent a person keeps on this server works with every device of theirs off, so its turn
//! arrives on no connection, and [`HostedBrowsers::route`] serves callers on a connection. What
//! such a turn does at its workspace's window is handed over here instead
//! ([`HostedBrowsers::page_for_turn`]): the window is handed the Browser's own page action by
//! this server's own device, for the person the turn works for, and answers this server, the
//! device that asked it. That answer is taken here ([`HostedBrowsers::page_answered`]): nobody
//! on a connection waits for it.
//!
//! Which page actions a turn has carried, where it may send a window, and what its person is
//! asked first is decided by whoever carries out the turn, before anything reaches this.
//! Nothing here asks a person, and nothing here answers for one.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use tilo_actions::remote::{
    ActionCallError, Caller, InvokeRequest, ReceiptStatus, RemoteActionMessage, pending,
};
use tilo_actions::{InvocationId, InvocationUpdate};
use tilo_lock::MutexRecover as _;

use super::HostedBrowsers;
use super::turn_rpc::{ANSWER_HOLD_MS, PAGE_RPC, STARTING, Said, WaitingGuard, ended};
use tilo_server_protocol::WorkspaceId;

/// What stands for a window's answer that it no longer knows the action.
const FORGOTTEN: &str = "the Browser window no longer knows the action";

/// A page action handed to a window for a turn, while the window has not said how it ended.
pub(super) struct Waiting {
    workspace_id: WorkspaceId,
    /// The device the action was handed to: only its answer is taken.
    window: [u8; 32],
    /// What the window says of it, for whoever waits for its end.
    said: Arc<Said>,
}

/// The page actions this server handed to windows for its turns, by the action's id.
#[derive(Default)]
pub(super) struct TurnPages(Mutex<HashMap<InvocationId, Waiting>>);

#[allow(
    clippy::significant_drop_tightening,
    reason = "each lock is held for one look at what waits"
)]
impl HostedBrowsers {
    /// Hand `request`, a page action of `workspace_id`'s Browser window, to that window for a
    /// turn this server carries out for `person`, and answer how it ended, as the window said
    /// it. The window hears this server's own device asking for that person. An action the
    /// window carried out is counted like any page action.
    ///
    /// Whoever calls this decided that the turn may have this action carried, and under what:
    /// nothing is asked here.
    ///
    /// Whatever the window itself says, a refusal of its own included, is the end this
    /// answers: other people's content, which whoever asked words for the turn.
    ///
    /// # Errors
    ///
    /// This server's own refusals, in its own words: no window is up in the workspace,
    /// `request` is no page action of that window, this server cannot hand it anything yet,
    /// the workspace's account may not use Browser, too many actions wait, or the window
    /// never said how it ended.
    pub async fn page_for_turn(
        &self,
        workspace_id: WorkspaceId,
        person: [u8; 32],
        request: InvokeRequest,
    ) -> Result<InvocationUpdate, ActionCallError> {
        let Some((window, page)) = self.window_and_page(workspace_id) else {
            return Err(ActionCallError::Refused {
                reason: PAGE_RPC.no_window.to_owned(),
            });
        };
        // A turn reaches the window of the workspace it works in, and its page: anything else
        // names nothing here.
        if !page.names(&request.target) {
            return Err(ActionCallError::UnknownAction);
        }
        let (Some(hand), Some(own)) = (self.hand(), self.this_device()) else {
            return Err(ActionCallError::Unavailable {
                reason: STARTING.to_owned(),
            });
        };
        self.meter
            .admit(&self.account)
            .map_err(|refusal| ActionCallError::Refused {
                reason: refusal.to_reason(),
            })?;
        let invocation = request.invocation;
        let said = Arc::new(Said::default());
        let guard = WaitingGuard::register(
            &self.turn_pages.0,
            invocation,
            Waiting {
                workspace_id,
                window: window.device,
                said: Arc::clone(&said),
            },
            PAGE_RPC.too_many,
        )?;
        // This server's own device asks, for the person the turn works for.
        let from = (own, person);
        hand.hand(
            workspace_id,
            from,
            window.device,
            RemoteActionMessage::Invoke(request),
        );
        let ask_again = || {
            hand.hand(
                workspace_id,
                from,
                window.device,
                RemoteActionMessage::Observe {
                    correlation: 0,
                    invocation,
                    wait_ms: Some(ANSWER_HOLD_MS),
                    seen: None,
                },
            );
        };
        let outcome = tokio::time::timeout(PAGE_RPC.wait, ended(&said, ask_again))
            .await
            .ok();
        drop(guard);
        self.settle_turn_rpc(workspace_id, invocation, outcome, &PAGE_RPC)
    }

    #[cfg(test)]
    pub(super) fn register_turn_page_for_test(
        &self,
        workspace_id: WorkspaceId,
        invocation: InvocationId,
        window: [u8; 32],
        said: Arc<Said>,
    ) -> Result<WaitingGuard<'_, Waiting>, ActionCallError> {
        WaitingGuard::register(
            &self.turn_pages.0,
            invocation,
            Waiting {
                workspace_id,
                window,
                said,
            },
            PAGE_RPC.too_many,
        )
    }

    /// This server's own device, as the transport names it: whom a window answers when this
    /// server asked it.
    fn this_device(&self) -> Option<[u8; 32]> {
        let authority = self.authority.lock_recover();
        Some(*authority.as_ref()?.server.id.as_bytes())
    }

    /// What `workspace_id`'s window says of a page action this server handed it for a turn:
    /// taken here, since nobody on a connection asked. `None` for any other message, which is
    /// served as it always was.
    pub(super) fn page_answered(
        &self,
        workspace_id: WorkspaceId,
        caller: &Caller,
        message: &RemoteActionMessage,
    ) -> Option<tilo_workspace_service::app_serving::Routing> {
        let (invocation, status) = match message {
            RemoteActionMessage::Receipt(receipt) => (receipt.invocation, receipt.status.clone()),
            RemoteActionMessage::Update {
                invocation, state, ..
            } => (
                *invocation,
                state.as_ref().map_or_else(
                    || ReceiptStatus::Rejected {
                        error: ActionCallError::Unavailable {
                            reason: FORGOTTEN.to_owned(),
                        },
                    },
                    |state| state.receipt().status,
                ),
            ),
            _ => return None,
        };
        let device = *caller.device_public_key()?;
        {
            let waiting = self.turn_pages.0.lock_recover();
            let waits = waiting.get(&invocation)?;
            // Only the window the action was handed to says how it ended.
            if waits.workspace_id != workspace_id || waits.window != device {
                return None;
            }
            // Whoever waited for it may have stopped waiting: then nobody hears.
            waits.said.say(status);
        }
        // An answer needs no answer: one that is given up writes nothing to the window.
        let (unanswered, answer) = pending();
        drop(unanswered);
        Some(tilo_workspace_service::app_serving::Routing::Answer(answer))
    }
}
