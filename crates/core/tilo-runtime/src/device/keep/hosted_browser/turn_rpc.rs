//! Shared turn-RPC waiting, settlement, and cancel-safe registration for
//! server-initiated page actions ([`super::turn_pages`]) and vault page-fills
//! ([`super::turn_fills`]) handed to a workspace's hosted Browser window.

use std::collections::{HashMap, VecDeque};
use std::sync::Mutex;
use std::time::Duration;

use tilo_actions::remote::{ActionCallError, ReceiptStatus};
use tilo_actions::{InvocationId, InvocationUpdate};
use tilo_lock::MutexRecover as _;
use tilo_server_protocol::WorkspaceId;

use super::{HostedBrowsers, update_of_error};

/// How long a window is asked to hold an answer back for a turn RPC to end, in milliseconds.
pub(super) const ANSWER_HOLD_MS: u32 = 20_000;
/// How long this server waits before asking a window again how a turn RPC ended.
const ASK_AGAIN: Duration = Duration::from_millis(250);
/// The most turn RPCs of each kind that wait on windows at a time.
pub(super) const MAX_WAITING: usize = 256;
/// What a turn is told while this server cannot hand a window anything yet.
pub(super) const STARTING: &str = "Browser is still starting. Try again in a minute.";

/// Per-kind timeout, error wording, and rejection settlement for a turn RPC.
pub(super) struct TurnRpcSpec {
    pub(super) wait: Duration,
    pub(super) no_window: &'static str,
    pub(super) too_many: &'static str,
    pub(super) not_said: &'static str,
    pub(super) reject_as_update: bool,
}

pub(super) const PAGE_RPC: TurnRpcSpec = TurnRpcSpec {
    wait: Duration::from_secs(90),
    no_window: "No Browser window is open in this workspace. Open Browser first.",
    too_many: "Too many page actions wait on Browser windows. Try again in a minute.",
    not_said: "The Browser window did not say how that ended: take it as not done.",
    reject_as_update: true,
};

pub(super) const FILL_RPC: TurnRpcSpec = TurnRpcSpec {
    wait: Duration::from_secs(60),
    no_window: "No Browser window is open in this workspace, so there is no page to fill",
    too_many: "too many page fills are waiting for their window; ask again shortly",
    not_said: "The Browser window did not say how the fill ended: take the field as not filled.",
    reject_as_update: false,
};

/// What a window said of one turn RPC, in the order it said it, for whoever waits for its end.
#[derive(Default)]
pub(super) struct Said {
    statuses: Mutex<VecDeque<ReceiptStatus>>,
    told: tokio::sync::Notify,
}

impl Said {
    /// Record that the window answered `status`.
    pub(super) fn say(&self, status: ReceiptStatus) {
        self.statuses.lock_recover().push_back(status);
        self.told.notify_one();
    }

    /// Wait for the next status the window reports.
    pub(super) async fn next(&self) -> ReceiptStatus {
        loop {
            let next = self.statuses.lock_recover().pop_front();
            if let Some(status) = next {
                return status;
            }
            self.told.notified().await;
        }
    }
}

/// Cancel-safe RAII registration for a pending turn RPC in a bounded map.
/// Dropping the guard (including on future cancellation or timeout) removes the entry.
pub(super) struct WaitingGuard<'a, V> {
    entries: &'a Mutex<HashMap<InvocationId, V>>,
    invocation: InvocationId,
}

impl<'a, V> WaitingGuard<'a, V> {
    pub(super) fn register(
        entries: &'a Mutex<HashMap<InvocationId, V>>,
        invocation: InvocationId,
        value: V,
        too_many: &str,
    ) -> Result<Self, ActionCallError> {
        let inserted = {
            let mut map = entries.lock_recover();
            if map.len() >= MAX_WAITING {
                false
            } else {
                map.insert(invocation, value);
                true
            }
        };
        if inserted {
            Ok(Self {
                entries,
                invocation,
            })
        } else {
            Err(ActionCallError::Unavailable {
                reason: too_many.to_owned(),
            })
        }
    }
}

impl<V> Drop for WaitingGuard<'_, V> {
    fn drop(&mut self) {
        self.entries.lock_recover().remove(&self.invocation);
    }
}

/// Wait for the first terminal status reported into `said`, re-observing via `ask_again`
/// whenever the window reports `Accepted`.
pub(super) async fn ended(said: &Said, ask_again: impl Fn()) -> ReceiptStatus {
    loop {
        match said.next().await {
            ReceiptStatus::Accepted => {
                tokio::time::sleep(ASK_AGAIN).await;
                ask_again();
            }
            status => return status,
        }
    }
}

impl HostedBrowsers {
    /// Whether this host currently holds an open Browser window for `workspace_id`,
    /// or has authority configured to place one.
    #[must_use]
    pub fn has_browser_for(&self, workspace_id: WorkspaceId) -> bool {
        self.open.lock_recover().contains_key(&workspace_id)
            || self.authority.lock_recover().is_some()
    }

    /// Translate the terminal (or timed-out) turn-RPC receipt into an [`InvocationUpdate`]
    /// or host refusal, metering completed runs against the workspace account.
    pub(super) fn settle_turn_rpc(
        &self,
        workspace_id: WorkspaceId,
        invocation: InvocationId,
        outcome: Option<ReceiptStatus>,
        spec: &TurnRpcSpec,
    ) -> Result<InvocationUpdate, ActionCallError> {
        match outcome {
            Some(ReceiptStatus::Completed { output }) => {
                let workspace = self
                    .open
                    .lock_recover()
                    .get(&workspace_id)
                    .map(|up| up.workspace.clone());
                if let Some(workspace) = workspace {
                    self.counted(&workspace);
                }
                Ok(InvocationUpdate::Succeeded { invocation, output })
            }
            Some(ReceiptStatus::Failed { error }) => {
                Ok(InvocationUpdate::Failed { invocation, error })
            }
            Some(ReceiptStatus::Cancelled { message }) => Ok(InvocationUpdate::Cancelled {
                invocation,
                message,
            }),
            Some(ReceiptStatus::Rejected { error }) => {
                if spec.reject_as_update {
                    Ok(update_of_error(invocation, &error))
                } else {
                    Err(error)
                }
            }
            Some(ReceiptStatus::Accepted) | None => Err(ActionCallError::Unavailable {
                reason: spec.not_said.to_owned(),
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use tilo_action_services::environment_device::{ItemUse, ItemUsed};
    use tilo_action_services::server_account::Refusal;
    use tilo_actions::remote::{Caller, InvokeArgument, RemoteActionMessage};
    use tilo_app_host::agents::windows::{PageWindow, TurnFill};
    use tilo_user_identity::{DeviceCapabilities, DeviceCert};

    use super::*;
    use crate::device::keep::hosted_browser::{
        BrowserMeter, BrowserSessions, FILL_PAGE_SECRET, Material, Open, Started, Window,
    };

    const WS: WorkspaceId = WorkspaceId::from_u128(0x1111_1111_1111_4111_8111_1111_1111_1111);
    const OTHER_WS: WorkspaceId = WorkspaceId::from_u128(0x2222_2222_2222_4222_8222_2222_2222_2222);

    struct NoSessions;
    impl BrowserSessions for NoSessions {
        fn start(&self, _: &Material) -> Result<Started, String> {
            Err("no sessions".into())
        }
        fn stop(&self, _: &str) {}
    }

    struct Unmetered;
    impl BrowserMeter for Unmetered {
        fn admit(&self, _: &str) -> Result<(), Refusal> {
            Ok(())
        }
        fn record(&self, _: &str, _: &str) {}
    }

    fn browsers() -> HostedBrowsers {
        HostedBrowsers::new(
            Arc::new(NoSessions),
            Box::new(Unmetered),
            "acct-test".into(),
        )
    }

    #[tokio::test(start_paused = true)]
    async fn said_queue_ended_poll_and_waiting_guard() {
        let said = Arc::new(Said::default());
        let cancel = |m: &str| ReceiptStatus::Cancelled {
            message: Some(m.into()),
        };
        said.say(ReceiptStatus::Accepted);
        said.say(cancel("first"));
        assert_eq!(
            (said.next().await, said.next().await),
            (ReceiptStatus::Accepted, cancel("first"))
        );

        let w = Arc::clone(&said);
        let task = tokio::spawn(async move { w.next().await });
        tokio::task::yield_now().await;
        said.say(cancel("woken"));
        assert_eq!(task.await.unwrap(), cancel("woken"));

        let asks = Arc::new(AtomicUsize::new(0));
        said.say(ReceiptStatus::Accepted);
        let (a_cb, s_cb) = (Arc::clone(&asks), Arc::clone(&said));
        let terminal = ended(&said, move || {
            s_cb.say(if a_cb.fetch_add(1, Ordering::SeqCst) == 0 {
                ReceiptStatus::Accepted
            } else {
                cancel("done")
            });
        })
        .await;
        assert_eq!((asks.load(Ordering::SeqCst), terminal), (2, cancel("done")));

        // Cancel-safe WaitingGuard removes its entry on drop, and page_answered checks workspace + device.
        let browsers = browsers();
        let (inv, dev, q) = (InvocationId::new(), [5; 32], Arc::new(Said::default()));
        let guard = browsers
            .register_turn_page_for_test(WS, inv, dev, Arc::clone(&q))
            .unwrap();
        let msg = RemoteActionMessage::Update {
            invocation: inv,
            state: None,
            correlation: None,
        };
        let wrong = Caller::authenticated([1; 32], [9; 32]);
        let right = Caller::authenticated([1; 32], dev);
        assert!(browsers.page_answered(WS, &wrong, &msg).is_none());
        assert!(browsers.page_answered(OTHER_WS, &right, &msg).is_none());
        assert!(browsers.page_answered(WS, &right, &msg).is_some());
        assert_eq!(
            q.next().await,
            ReceiptStatus::Rejected {
                error: ActionCallError::Unavailable {
                    reason: "the Browser window no longer knows the action".into(),
                }
            }
        );
        drop(guard);
        assert!(browsers.page_answered(WS, &right, &msg).is_none());
    }

    #[test]
    #[allow(
        clippy::too_many_lines,
        reason = "consolidated hosted browser fill crypto and settlement test"
    )]
    fn fill_request_sealed_crypto_has_browser_and_settlement() {
        let page = PageWindow::new("browser@9", "browser");
        let inv = InvocationId::new();
        let req = crate::device::keep::hosted_browser::turn_fills::fill_request(
            &page,
            &TurnFill {
                invocation: inv,
                element: "d1e5".into(),
                item: "vault.item:abc".into(),
            },
        );
        assert_eq!(
            (
                req.invocation,
                req.target.provider.as_str(),
                req.target.address.action.as_str(),
                req.wait_ms
            ),
            (inv, "browser@9", FILL_PAGE_SECRET, Some(ANSWER_HOLD_MS))
        );
        let InvokeArgument::Json(args) = req.argument else {
            panic!("expected json");
        };
        assert_eq!(
            (args.get("element"), args.get("item")),
            (
                Some(&serde_json::json!("d1e5")),
                Some(&serde_json::json!("vault.item:abc"))
            )
        );

        let key = ed25519_dalek::SigningKey::from_bytes(&[7; 32]);
        let asked = ItemUse {
            invocation: inv,
            item: "vault.item:1".into(),
            origin: "https://sign-in.example.test".into(),
        };
        let ReceiptStatus::Completed { output } =
            crate::device::keep::hosted_browser::turn_fills::sealed(
                "ws-1",
                key.verifying_key().to_bytes(),
                &asked,
                "secret-value",
                "password",
            )
        else {
            panic!("expected completed sealed answer");
        };
        let ItemUsed::Released {
            sealed: hex_s,
            into,
        } = serde_json::from_value(output.value.unwrap()).unwrap()
        else {
            panic!("expected released item");
        };
        assert_eq!(into, "password");
        let bound = key_group::ReleasedFor {
            workspace: "ws-1",
            invocation: *inv.0.as_bytes(),
            origin: "https://sign-in.example.test",
        };
        assert_eq!(
            key_group::open_released_text(&key, &bound, &hex::decode(hex_s).unwrap())
                .unwrap()
                .as_str(),
            "secret-value"
        );

        let browsers = browsers();
        assert!(!browsers.has_browser_for(WS));
        browsers.open.lock_recover().insert(
            WS,
            Open {
                workspace: "ws-1".into(),
                window: Window {
                    device: [3; 32],
                    provider: "browser@1".into(),
                    record: "rec-1".into(),
                },
                device: DeviceCert {
                    user_public_key: [1; 32],
                    device_public_key: [3; 32],
                    device_label: "Browser".into(),
                    capabilities: DeviceCapabilities::member(),
                    issued_at_ns: 0,
                    expires_at_ns: None,
                    signature: [0; 64],
                    issuer: None,
                },
                callers: std::collections::HashSet::new(),
            },
        );
        assert!(browsers.has_browser_for(WS) && !browsers.has_browser_for(OTHER_WS));

        let rej = Some(ReceiptStatus::Rejected {
            error: ActionCallError::Refused {
                reason: "window words".into(),
            },
        });
        assert!(matches!(
            browsers.settle_turn_rpc(WS, inv, rej.clone(), &PAGE_RPC),
            Ok(InvocationUpdate::Failed { invocation: id, .. }) if id == inv
        ));
        assert_eq!(
            browsers.settle_turn_rpc(WS, inv, rej, &FILL_RPC),
            Err(ActionCallError::Refused {
                reason: "window words".into(),
            })
        );
    }
}
