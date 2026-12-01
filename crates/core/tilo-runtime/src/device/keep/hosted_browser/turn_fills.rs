//! A field of a page filled from a vault item, for a turn this server carries out itself.
//!
//! An agent a person keeps on this server works with every device of theirs off, so its turn
//! arrives on no connection, and nothing hands its page actions to the workspace's Browser
//! window ([`HostedBrowsers::route`] serves callers on a connection). This is the one page
//! action such a turn has carried to the window: the fill of a field from an item of its
//! person's vault, by reference.
//!
//! - **Hand** ([`HostedBrowsers::fill_for_turn`]): the window is handed the Browser's own
//!   [`FILL_PAGE_SECRET`] of its page, as this server's own device, and this server keeps what
//!   decides the fill under the page action's id. The window answers over the link it was
//!   handed the fill on, and this server follows that answer itself: nobody on a connection
//!   waits for it.
//! - **Release** ([`HostedBrowsers::item_asked`]): the window's daemon names the site its
//!   engine says the page is at and asks for the item's text
//!   ([`tilo_action_services::environment_device::USE_ITEM`]). Only the device this server
//!   placed for that workspace's Browser is answered, only for a fill this server handed it,
//!   naming that same item, and once. What decides is whoever carries out the turn
//!   ([`Releasing`]): the vault's own rule and the person's leave. A released text is sealed to
//!   the window's device key for that page action and that site
//!   ([`key_group::seal_released_text`]), so nothing between here and the window reads it, and
//!   an answer sent again opens for no other fill.
//!
//! Nothing here keeps a text: it is held for the one sealing and wiped.

use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};

use serde_json::{Map, json};
use tilo_action_services::environment_device::{ItemUse, ItemUsed};
use tilo_actions::remote::asked::AskedFacts;
use tilo_actions::remote::{
    ActionCallError, Caller, InvocationReceipt, InvokeArgument, InvokeRequest, Pending,
    ReceiptStatus, RemoteActionMessage, pending,
};
use tilo_actions::{ActionOutput, InvocationId, InvocationUpdate};
use tilo_app_host::agents::windows::{PageWindow, Release, Releasing, TurnFill, releasing};
use tilo_lock::MutexRecover as _;
use tilo_user_identity::{AgentScope, DeviceCert};
use tilo_workspace_records::vault::FillField;

use super::HostedBrowsers;
use super::turn_rpc::{ANSWER_HOLD_MS, FILL_RPC, MAX_WAITING, STARTING, Said, WaitingGuard, ended};
use tilo_server_protocol::WorkspaceId;

/// The Browser's page action that fills a field from a vault item by reference, with the
/// parameters it declares: `element` and `item`.
pub const FILL_PAGE_SECRET: &str = "fill_page_secret";

/// A fill handed to a window that has not said how it ended.
struct Waiting {
    workspace_id: WorkspaceId,
    /// The device the fill was handed to: only it is answered, and only its answer is taken.
    window: [u8; 32],
    /// The item the fill names, by its reference.
    item: String,
    /// What decides it, until the window asked: a fill is decided once.
    releasing: Option<Releasing>,
}

/// Have what the window answers (`answer`) said into `said` once it comes.
fn follow(said: &Arc<Said>, answer: Pending<Option<RemoteActionMessage>>) {
    let said = Arc::clone(said);
    answer.then(move |reply| said.say(status_of(reply.flatten())));
}

/// The fills this server handed to windows for its turns, by the page action's id.
#[derive(Default)]
pub(super) struct TurnFills(Mutex<HashMap<InvocationId, Waiting>>);

#[allow(
    clippy::significant_drop_tightening,
    reason = "each lock is held for one look at what waits"
)]
impl HostedBrowsers {
    /// Have `workspace_id`'s Browser window fill what `fill` names, for a turn this server
    /// carries out: the window is handed [`FILL_PAGE_SECRET`], asks for the item's text for the
    /// site its page is at, and `releasing` decides that once. Answers how the fill ended, as
    /// the window said it. A fill the window carried out is counted like any page action.
    ///
    /// # Errors
    ///
    /// No window is up in the workspace, this server cannot hand it anything yet, the
    /// workspace's account may not use Browser, too many fills wait, the window refused the
    /// action, or it never said how the fill ended.
    pub async fn fill_for_turn(
        &self,
        workspace_id: WorkspaceId,
        fill: TurnFill,
        releasing: Releasing,
    ) -> Result<InvocationUpdate, ActionCallError> {
        let Some((window, page)) = self.window_and_page(workspace_id) else {
            return Err(ActionCallError::Refused {
                reason: FILL_RPC.no_window.to_owned(),
            });
        };
        let (Some(hand), Some(own)) = (self.hand(), self.own_device()) else {
            return Err(ActionCallError::Unavailable {
                reason: STARTING.to_owned(),
            });
        };
        self.meter
            .admit(&self.account)
            .map_err(|refusal| ActionCallError::Refused {
                reason: refusal.to_reason(),
            })?;
        let invocation = fill.invocation;
        let said = Arc::new(Said::default());
        let guard = WaitingGuard::register(
            &self.turn_fills.0,
            invocation,
            Waiting {
                workspace_id,
                window: window.device,
                item: fill.item.clone(),
                releasing: Some(releasing),
            },
            FILL_RPC.too_many,
        )?;
        follow(
            &said,
            hand.frame(
                workspace_id,
                own,
                window.device,
                RemoteActionMessage::Invoke(fill_request(&page, &fill)),
            ),
        );
        let ask_again = || {
            follow(
                &said,
                hand.frame(
                    workspace_id,
                    own,
                    window.device,
                    RemoteActionMessage::Observe {
                        correlation: 0,
                        invocation,
                        wait_ms: Some(ANSWER_HOLD_MS),
                        seen: None,
                    },
                ),
            );
        };
        let outcome = tokio::time::timeout(FILL_RPC.wait, ended(&said, ask_again))
            .await
            .ok();
        drop(guard);
        self.settle_turn_rpc(workspace_id, invocation, outcome, &FILL_RPC)
    }

    /// This server's own device and its person, as the transport names them: whom a window
    /// answers when this server asked it.
    fn own_device(&self) -> Option<([u8; 32], [u8; 32])> {
        let authority = self.authority.lock_recover();
        let authority = authority.as_ref()?;
        Some((*authority.server.id.as_bytes(), authority.user_public_key))
    }

    /// Keep what decides the fill `request` the agent `agent` asked of `workspace_id`'s window
    /// (`window`) over its own connection: the workspace's one decision on an agent's use of its
    /// vault, as that agent ([`tilo_app_host::agents::windows::releasing`]), once the window says
    /// the site its page is at. Where the person is asked first, the call waits for them as the
    /// window's held page actions do, and their approve hands it again.
    ///
    /// # Errors
    ///
    /// The fill names no field and item, this host holds no workspaces, or too many fills wait.
    pub(super) fn lend_to_agent(
        &self,
        (workspace_id, window): (WorkspaceId, [u8; 32]),
        agent: Caller,
        request: &InvokeRequest,
    ) -> Result<(), ActionCallError> {
        let wanted = match &request.argument {
            InvokeArgument::Json(arguments) => tilo_failure::ignored!(
                "arguments that name no field are refused below, saying what a fill needs",
                serde_json::from_value::<FillField>(serde_json::Value::Object(arguments.clone()))
                    .ok()
            ),
            _ => None,
        };
        let Some(wanted) = wanted else {
            return Err(ActionCallError::InvalidRequest {
                reason: "a field to fill names its element in the page's outline and the vault \
                         item to fill it from"
                    .to_owned(),
            });
        };
        let workspaces = self
            .authority
            .lock_recover()
            .as_ref()
            .and_then(|authority| authority.workspaces.as_ref()?.upgrade())
            .ok_or_else(|| ActionCallError::Unavailable {
                reason: "Browser is still starting. Try again in a minute.".to_owned(),
            })?;
        let item = wanted.item.to_string();
        let asks: Arc<Mutex<Option<AskedFacts>>> = Arc::default();
        let decide = releasing(
            workspaces,
            (agent, request.clone()),
            wanted,
            Arc::clone(&asks),
        );
        let this = self
            .me()
            .as_ref()
            .map_or_else(std::sync::Weak::new, Arc::downgrade);
        let invocation = request.invocation;
        let releasing: Releasing = Box::new(move |origin: String| {
            let decided: Pin<Box<dyn Future<Output = Release> + Send>> = Box::pin(async move {
                let release = decide(origin).await;
                if matches!(release, Release::Asked(_))
                    && let Some(facts) = asks.lock_recover().take()
                    && let Some(this) = this.upgrade()
                {
                    drop(this.keep_asked(invocation, &facts));
                }
                release
            });
            decided
        });
        let mut fills = self.turn_fills.0.lock_recover();
        if fills.len() >= MAX_WAITING {
            return Err(ActionCallError::Unavailable {
                reason: FILL_RPC.too_many.into(),
            });
        }
        fills.insert(
            invocation,
            Waiting {
                workspace_id,
                window,
                item,
                releasing: Some(releasing),
            },
        );
        Ok(())
    }

    /// Forget the fill `invocation` once its window said how it ended.
    pub(super) fn fill_ended(&self, invocation: InvocationId) {
        self.turn_fills.0.lock_recover().remove(&invocation);
    }

    /// `caller` asks for the text of the item a fill names
    /// ([`tilo_action_services::environment_device::USE_ITEM`]): answered for the device this
    /// server placed for `workspace_id`'s Browser and nobody else, for a fill this server
    /// handed that device, naming that item, and once.
    pub(super) fn item_asked(
        &self,
        workspace_id: WorkspaceId,
        caller: &Caller,
        request: &InvokeRequest,
    ) -> Option<tilo_workspace_service::app_serving::Routing> {
        let message = RemoteActionMessage::Invoke(request.clone());
        let refused = |error: ActionCallError| super::answered_with(&message, error);
        let Some(device) = caller.device_public_key().copied() else {
            return refused(ActionCallError::NotPermitted);
        };
        let placed = self
            .open
            .lock_recover()
            .get(&workspace_id)
            .filter(|up| up.window.device == device && up.device.device_public_key == device)
            .map(|up| up.workspace.clone());
        let Some(workspace) = placed else {
            return refused(ActionCallError::NotPermitted);
        };
        let asked = match &request.argument {
            InvokeArgument::Json(arguments) => {
                serde_json::from_value::<ItemUse>(serde_json::Value::Object(arguments.clone())).ok()
            }
            _ => None,
        };
        let Some(asked) = asked else {
            return refused(ActionCallError::InvalidRequest {
                reason: "an item to use names the page action that fills, the item and the \
                         site the page is at"
                    .to_owned(),
            });
        };
        let releasing = self
            .turn_fills
            .0
            .lock_recover()
            .get_mut(&asked.invocation)
            .filter(|waiting| {
                waiting.workspace_id == workspace_id
                    && waiting.window == device
                    && waiting.item == asked.item
            })
            .and_then(|waiting| waiting.releasing.take());
        let Some(releasing) = releasing else {
            return refused(ActionCallError::Refused {
                reason: "No fill this server handed this window waits for that item".to_owned(),
            });
        };
        // Asked on whatever thread its caller answers on, which may drive no runtime.
        let runtime = match tilo_rt::asked_runtime() {
            Ok(runtime) => runtime,
            Err(error) => {
                return refused(ActionCallError::Unavailable {
                    reason: error.to_string(),
                });
            }
        };
        let invocation = request.invocation;
        let (answer, answered) = pending();
        runtime.spawn(async move {
            let status = match releasing(asked.origin.clone()).await {
                Release::Text { text, into } => sealed(&workspace, device, &asked, &text, into),
                Release::Asked(words) => completed(&ItemUsed::Asked { words }),
                Release::Refused(reason) => ReceiptStatus::Rejected {
                    error: ActionCallError::Refused { reason },
                },
            };
            answer.complete(RemoteActionMessage::Receipt(InvocationReceipt {
                invocation,
                status,
            }));
        });
        Some(tilo_workspace_service::app_serving::Routing::Answer(
            answered,
        ))
    }
}

/// The page action `page`'s window is handed for `fill`, answered at once where the fill ends
/// quickly.
pub(super) fn fill_request(page: &PageWindow, fill: &TurnFill) -> InvokeRequest {
    let mut arguments = Map::new();
    arguments.insert("element".into(), json!(fill.element));
    arguments.insert("item".into(), json!(fill.item));
    InvokeRequest {
        asks: false,
        invocation: fill.invocation,
        target: page.target(FILL_PAGE_SECRET),
        argument: InvokeArgument::Json(arguments),
        context: None,
        confirmation: None,
        revision: None,
        on_behalf_of: None,
        wait_ms: Some(ANSWER_HOLD_MS),
        appearance: None,
        signed: None,
    }
}

/// What the window answered (`reply`) says of the fill: none, it never answered.
fn status_of(reply: Option<RemoteActionMessage>) -> ReceiptStatus {
    let unknown = |reason: &str| ReceiptStatus::Rejected {
        error: ActionCallError::Unavailable {
            reason: reason.to_owned(),
        },
    };
    match reply {
        Some(RemoteActionMessage::Receipt(receipt)) => receipt.status,
        Some(RemoteActionMessage::Update {
            state: Some(state), ..
        }) => state.receipt().status,
        Some(RemoteActionMessage::Update { state: None, .. }) => {
            unknown("the Browser window no longer knows the fill")
        }
        Some(_) => unknown("the Browser window answered something that is no fill's end"),
        None => unknown("the Browser window did not answer"),
    }
}

/// `text` sealed to `device` for the fill `asked` names in `workspace`, as the ask answers it.
pub(super) fn sealed(
    workspace: &str,
    device: [u8; 32],
    asked: &ItemUse,
    text: &str,
    into: &str,
) -> ReceiptStatus {
    let bound = key_group::ReleasedFor {
        workspace,
        invocation: *asked.invocation.0.as_bytes(),
        origin: &asked.origin,
    };
    match key_group::seal_released_text(device, &bound, text) {
        Ok(sealed) => completed(&ItemUsed::Released {
            sealed: hex::encode(sealed),
            into: into.to_owned(),
        }),
        Err(error) => ReceiptStatus::Rejected {
            error: ActionCallError::Unavailable {
                reason: format!("the text could not be sealed to the window: {error}"),
            },
        },
    }
}

/// `answer` as what the ask completed with.
fn completed(answer: &ItemUsed) -> ReceiptStatus {
    match serde_json::to_value(answer) {
        Ok(value) => ReceiptStatus::Completed {
            output: ActionOutput {
                value: Some(value),
                resources: Vec::new(),
            },
        },
        Err(error) => ReceiptStatus::Rejected {
            error: ActionCallError::Unavailable {
                reason: error.to_string(),
            },
        },
    }
}

/// The agent whose own key `certificate` is, as the caller its fill is decided as: where its
/// person's root certified it as one of their agents for `workspace`, it is the key `caller`
/// calls with, and it verifies now. `None` for any other key.
pub(super) fn agent_key(
    certificate: &DeviceCert,
    caller: &Caller,
    workspace: &str,
) -> Option<Caller> {
    let scope = certificate.capabilities.agent.as_ref()?;
    let AgentScope::Agent(grant) = scope else {
        return None;
    };
    let verified =
        tilo_user_identity::verify_device_cert_at(certificate, tilo_clock::unix_now_ns());
    (scope.reaches(workspace)
        && caller.device_public_key() == Some(&certificate.device_public_key)
        && caller.user_public_key() == Some(&certificate.user_public_key)
        && verified.is_ok())
    .then(|| {
        Caller::agent_key(
            grant.agent.clone(),
            certificate.user_public_key,
            certificate.device_public_key,
        )
        .in_workspace(workspace)
    })
}

/// Adapter exposing [`HostedBrowsers`] through [`tilo_person_services::hosted_browser_port::HostedBrowserPort`].
struct PersonHostedBrowserPort(Arc<HostedBrowsers>);

impl tilo_person_services::hosted_browser_port::HostedBrowserPort for PersonHostedBrowserPort {
    fn has_browser_for(&self, workspace: WorkspaceId) -> bool {
        self.0.window_and_page(workspace).is_some()
    }

    fn fill_page_for_turn(
        &self,
        workspace: WorkspaceId,
        request: tilo_person_services::hosted_browser_port::PageFillRequest,
        release: tilo_person_services::hosted_browser_port::PageFillCallback,
    ) -> Pin<Box<dyn Future<Output = Result<InvocationUpdate, ActionCallError>> + Send>> {
        let browsers = Arc::clone(&self.0);
        Box::pin(async move {
            let fill = TurnFill {
                invocation: request.invocation,
                element: request.element,
                item: request.item,
            };
            let releasing: Releasing = Box::new(move |origin| {
                Box::pin(async move {
                    match release(origin).await {
                        tilo_person_services::hosted_browser_port::PageFillRelease::Text {
                            text,
                            into,
                        } => Release::Text { text, into },
                        tilo_person_services::hosted_browser_port::PageFillRelease::Asked(ask) => {
                            Release::Asked(ask)
                        }
                        tilo_person_services::hosted_browser_port::PageFillRelease::Refused(r) => {
                            Release::Refused(r)
                        }
                    }
                })
            });
            browsers.fill_for_turn(workspace, fill, releasing).await
        })
    }
}

impl HostedBrowsers {
    pub(crate) fn person_port(
        self: &Arc<Self>,
    ) -> Arc<dyn tilo_person_services::hosted_browser_port::HostedBrowserPort> {
        Arc::new(PersonHostedBrowserPort(Arc::clone(self)))
    }
}
