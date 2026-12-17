//! The vault's release on an app process's own connection
//! ([`tilo_person_services::vault_release`]), and the logins a window of the
//! app's own asks for its page ([`tilo_person_services::page_logins`]).
//!
//! The daemon started the process and knows it by its pid ([`crate::apps::ProcessOf`]): whether
//! it is a sandboxed launch of the app's own package, and whether that launch is the app's held
//! connection. A release frame on the
//! connection is answered here, on that connection alone, with what the workspace hands that
//! process: the line it is answered on is written nowhere else.

use std::sync::{Arc, Weak};
use tilo_person_services::PersonServices;

#[cfg(target_os = "linux")]
use tilo_action_services::environment_device::ItemUse;
#[cfg(target_os = "linux")]
use tilo_action_services::environment_window::ItemLent;
#[cfg(target_os = "linux")]
use tilo_action_services::vault::ItemRef;
#[cfg(target_os = "linux")]
use tilo_actions::remote::InvokeArgument;
use tilo_actions::remote::{
    ActionCallError, ActionProvider, Caller, CataloguePage, CatalogueQuery, InvocationReceipt,
    InvocationState, InvokeRequest, Pending, ReceiptStatus, pending,
};
use tilo_actions::{ActionOutput, InvocationId};
use tilo_person_services::vault_release::AppProcess;
use tilo_workspace_records::vault as workspace_vault;

use super::services::Daemon;
#[cfg(target_os = "linux")]
use super::vm_environment::HostAsks;
use crate::apps::ProcessOf;

/// Serve the page engine in a window the shell started. This socket comes
/// from the launcher itself, before the window enters its sandbox. The
/// signed app runs its logic in another process and never holds this line.
pub(crate) fn serve_page_window(
    daemon: &Arc<Daemon>,
    ticket: u64,
    launch: &tilo_app_host::shell::AdmittedLaunch,
    stream: tilo_socket::Stream,
) -> std::io::Result<()> {
    use std::io;
    use tilo_app_id::apps::BROWSER;

    stream.set_nonblocking(false)?;
    let held = daemon.connections().hold(&stream);
    let refuse = |why| super::local::Frames::refusing(why);
    #[cfg(target_os = "linux")]
    if daemon.placing_host().is_some() || daemon.host_asks().is_some() {
        return crate::daemon::serve_as_app(
            stream,
            refuse("Saved logins are unavailable in a hosted browser window."),
            None,
            held,
        );
    }
    let peer = tilo_socket::peer::Pinned::of(&stream)?;
    let workspace = launch.workspace.clone();
    if launch.app != BROWSER
        || !daemon
            .apps()
            .has_browser_window(ticket, &workspace, peer.pid())
        || !daemon.apps().window_is_interpreted(BROWSER)
        || !daemon.apps().declares(BROWSER, "webview")
    {
        return crate::daemon::serve_as_app(
            stream,
            refuse(tilo_person_services::page_logins::NOT_A_WINDOW),
            None,
            held,
        );
    }
    let mut own = OwnProcess::new(daemon, peer.pid(), BROWSER, &workspace);
    own.window = Some((ticket, peer));
    let provider = Arc::new(own);
    let frames = super::local::Frames::new(move |named| {
        if named.is_some_and(|named| named != workspace) {
            return Err(io::Error::other("Browser was opened in another workspace."));
        }
        Ok((
            provider.clone(),
            Caller::launched(BROWSER).in_workspace(&workspace),
        ))
    });
    crate::daemon::serve_as_app(stream, frames, None, held)
}

/// `answered` as the value the call is answered with.
fn answer_of<T: serde::Serialize>(
    answered: Result<T, ActionCallError>,
) -> Result<serde_json::Value, ActionCallError> {
    answered.and_then(|value| {
        serde_json::to_value(value).map_err(|_| ActionCallError::Unavailable {
            reason: "the vault's answer could not be written".into(),
        })
    })
}

/// The provider a release frame from process `pid`, the app `app` in `workspace`, is answered
/// by.
#[derive(Clone)]
pub(crate) struct OwnProcess {
    daemon: Weak<Daemon>,
    pid: u32,
    app: String,
    workspace: String,
    /// Only the launcher's own peer, while the shell's exact window still runs.
    window: Option<(u64, tilo_socket::peer::Pinned)>,
    /// The process's own records ([`super::store_lane`]), kept for the connection's life: a
    /// change sent in parts is gathered there.
    store: Arc<super::store_lane::StoreLane>,
}

impl OwnProcess {
    pub(crate) fn new(daemon: &Arc<Daemon>, pid: u32, app: &str, workspace: &str) -> Self {
        Self {
            daemon: Arc::downgrade(daemon),
            pid,
            app: app.to_owned(),
            workspace: workspace.to_owned(),
            window: None,
            store: Arc::new(super::store_lane::StoreLane::new(daemon, app, workspace)),
        }
    }

    /// What process of the app `pid` is now, as the daemon's launch records say.
    fn process(&self, daemon: &Daemon) -> Result<AppProcess, ActionCallError> {
        let gone = || {
            ActionCallError::refused(format!(
                "This connection's process is no longer the one this computer started for {}, \
                 so it is released nothing.",
                self.app
            ))
        };
        if let Some((ticket, peer)) = &self.window
            && (!peer.alive()
                || !daemon
                    .apps()
                    .has_browser_window(*ticket, &self.workspace, self.pid))
        {
            return Err(gone());
        }
        match daemon.apps().process_of(self.pid).ok_or_else(gone)? {
            ProcessOf::Started {
                app,
                workspace,
                own,
            } if self.window.is_none() && app == self.app && workspace == self.workspace => {
                Ok(if own {
                    AppProcess::OwnTilolang
                } else {
                    AppProcess::Tilolang
                })
            }
            ProcessOf::Launched {
                app,
                workspace,
                connection,
            } if app == self.app && workspace == self.workspace => Ok(if connection {
                AppProcess::connection(&app)
            } else {
                AppProcess::Unplaced
            }),
            _ => Err(gone()),
        }
    }

    /// A login asks from the page window, while the call itself comes
    /// from the app's interpreter. If they arrive out of order, the
    /// broker's delivery is what wakes this request. Recheck both the
    /// window and the caller after waiting, including any cancellation.
    async fn login_caller(
        &self,
        daemon: &Daemon,
        running: InvocationId,
    ) -> Result<Caller, ActionCallError> {
        let unconfirmed = || {
            ActionCallError::refused("This page could not confirm the sign-in request. Try again.")
        };
        let broker = daemon.app_broker().ok_or_else(unconfirmed)?;
        tokio::time::timeout(
            std::time::Duration::from_secs(2),
            broker.state().wait_for_invocation(running),
        )
        .await
        .map_err(|_| unconfirmed())?;
        self.process(daemon)?;
        broker
            .running_caller(&self.app, &self.workspace, running)
            .map_err(|_| unconfirmed())
    }
}

impl ActionProvider for OwnProcess {
    fn query(
        &self,
        _: &Caller,
        _: CatalogueQuery,
    ) -> Pending<Result<CataloguePage, ActionCallError>> {
        Pending::ready(Err(ActionCallError::refused(
            "this connection's process lists its actions through the workspace",
        )))
    }

    fn invoke(
        &self,
        _: &Caller,
        request: InvokeRequest,
    ) -> Pending<Result<InvocationReceipt, ActionCallError>> {
        let Some(daemon) = self.daemon.upgrade() else {
            return Pending::ready(Err(ActionCallError::Unavailable {
                reason: "this computer's daemon is stopping".into(),
            }));
        };
        let process = match self.process(&daemon) {
            Ok(process) => process,
            Err(refused) => return Pending::ready(Err(refused)),
        };
        let workspaces = daemon.workspaces().clone();
        let (app, workspace) = (self.app.clone(), self.workspace.clone());
        let asked = workspace_vault::asked_by_app(&request.target);
        if self.window.is_some()
            && !asked.is_some_and(|action| workspace_vault::PAGE_LOGIN_ACTIONS.contains(&action))
        {
            return Pending::ready(Err(ActionCallError::refused(
                "This connection only serves the page’s sign-ins.",
            )));
        }
        // Whoever made the running call of the app's action a page's login step continues: the
        // fill is decided as them as well as the app.
        let from_window = self.window.is_some()
            && matches!(
                asked,
                Some(
                    workspace_vault::PAGE_LOGINS
                        | workspace_vault::KEEP_PAGE_LOGIN
                        | workspace_vault::FORGET_PAGE_LOGIN
                        | workspace_vault::PAGE_FILL
                )
            );
        let window_call = if from_window {
            let Some(running) = request.on_behalf_of else {
                return Pending::ready(Err(ActionCallError::refused(
                    tilo_person_services::page_logins::ASKED_BY_NOBODY,
                )));
            };
            Some((self.clone(), running))
        } else {
            None
        };
        let asked_by = request.on_behalf_of.filter(|_| !from_window).and_then(|running| {
            daemon
                .app_broker()?
                .running_caller(&self.app, &self.workspace, running)
                .inspect_err(|why| tracing::info!(app = %self.app, %why, "a page login step continues no running call"))
                .ok()
        });
        // A fill an agent asked for, on a turn the host that placed this workspace VM carries
        // out or with its own key, is lent by that host, which decides it as the agent; the
        // person's own fill is decided by the vault here. Only a Linux machine is placed by a
        // host.
        #[cfg(target_os = "linux")]
        if asked == Some(workspace_vault::PAGE_FILL)
            && let Some(host) = daemon.host_asks()
            && lent_by_host(asked_by.as_ref(), daemon.placing_host())
        {
            return from_the_host(host, &self.workspace, &request);
        }
        let (completer, answer) = pending();
        tilo_rt::part().spawn(async move {
            let asked_by = if let Some((window, running)) = window_call {
                match window.login_caller(&daemon, running).await {
                    Ok(caller) => Some(caller),
                    Err(refused) => {
                        completer.complete(Err(refused));
                        return;
                    }
                }
            } else {
                asked_by
            };
            let invocation = request.invocation;
            let at = (app.as_str(), workspace.as_str());
            let services = PersonServices::of(&workspaces);
            let answered = match asked {
                Some(action) if workspace_vault::PAGE_LOGIN_ACTIONS.contains(&action) => {
                    services
                        .page_login(at, &process, &request, asked_by.as_ref())
                        .await
                }
                Some(workspace_vault::FIND) => {
                    answer_of(services.find_tagged(at, &process, &request).await)
                }
                Some(workspace_vault::WEB_CALL) => {
                    services.web_call_to(at, &process, &request).await
                }
                Some(workspace_vault::DEVICE_KEY) => {
                    answer_of(services.device_key_for(at, &process, &request).await)
                }
                Some(workspace_vault::KEEP) => {
                    answer_of(services.keep_for(at, &process, &request).await)
                }
                _ => answer_of(services.release_to(at, &process, &request).await),
            };
            completer.complete(answered.map(|value| InvocationReceipt {
                invocation,
                status: ReceiptStatus::Completed {
                    output: ActionOutput {
                        value: Some(value),
                        resources: Vec::new(),
                    },
                },
            }));
        });
        answer
    }

    fn observe(&self, _: &Caller, _: &InvocationId) -> Option<InvocationState> {
        None
    }

    fn cancel(&self, _: &Caller, _: &InvocationId) -> Pending<Result<(), ActionCallError>> {
        Pending::ready(Ok(()))
    }

    /// Only while the connection's process is still the one the daemon started for the app.
    fn store_commands(&self) -> Option<Arc<dyn tilo_actions::remote::StoreCommands>> {
        if self.window.is_some() {
            return None;
        }
        let daemon = self.daemon.upgrade()?;
        Some(match self.process(&daemon) {
            Ok(_) => Arc::clone(&self.store) as Arc<dyn tilo_actions::remote::StoreCommands>,
            Err(gone) => Arc::new(super::store_lane::Refused(gone)),
        })
    }
}

/// A page fill (`request`) a workspace VM's Browser asks for in `workspace`, asked of the host
/// that placed the VM ([`HostAsks::lend`]): for the running call it continues, the item it names
/// and the site its engine says the page is at. The host decides whether it hands the text; this
/// machine only opens what the host sealed to it for that one fill and site.
#[cfg(target_os = "linux")]
fn from_the_host(
    host: &HostAsks,
    workspace: &str,
    request: &InvokeRequest,
) -> Pending<Result<InvocationReceipt, ActionCallError>> {
    let Some(running) = request.on_behalf_of else {
        return Pending::ready(Err(ActionCallError::refused(
            tilo_person_services::page_logins::ASKED_BY_NOBODY,
        )));
    };
    let Some(item) = ItemRef::addressed(&request.target, workspace_vault::PAGE_FILL) else {
        return Pending::ready(Err(ActionCallError::refused(
            "That is no login of the vault's",
        )));
    };
    let site = match &request.argument {
        InvokeArgument::Json(arguments) => arguments
            .get("site")
            .and_then(serde_json::Value::as_str)
            .map(str::to_owned),
        _ => None,
    };
    let Some(origin) = site else {
        return Pending::ready(Err(ActionCallError::InvalidRequest {
            reason: "a page's fill names the site its page is at".to_owned(),
        }));
    };
    let invocation = request.invocation;
    let used = ItemUse {
        invocation: running,
        item: item.to_string(),
        origin,
    };
    host.lend(workspace, used).map(move |lent| match lent {
        ItemLent::Text { text, .. } => Ok(InvocationReceipt {
            invocation,
            status: ReceiptStatus::Completed {
                output: ActionOutput {
                    value: Some(serde_json::json!({"username": "", "secret": text})),
                    resources: Vec::new(),
                },
            },
        }),
        ItemLent::Asked { words } => Err(ActionCallError::refused(words)),
        ItemLent::Refused { reason } => Err(ActionCallError::refused(reason)),
    })
}

/// Whether a page fill asked for the running call whose caller is `asked_by` is lent by the host
/// that placed this machine (`placing`): a call that host made itself, for a turn it carries out,
/// or an agent's. The person's own call is not, and no call is on a machine no host placed.
#[cfg(target_os = "linux")]
fn lent_by_host(asked_by: Option<&Caller>, placing: Option<[u8; 32]>) -> bool {
    let (Some(asked_by), Some(host)) = (asked_by, placing) else {
        return false;
    };
    asked_by.device_public_key() == Some(&host) || asked_by.acting().is_agent()
}

/// Whether `frame` is a release, a find, a web call, a keep or a device key this connection's own
/// process asks for, the ways an app's held connection reaches its vault items, one of the page
/// login actions a window of the app's own asks for its page
/// ([`workspace_vault::PAGE_LOGIN_ACTIONS`]), or a command to its app's records
/// ([`super::store_lane`]).
pub(crate) fn is_answered_for_this_process(
    frame: &tilo_actions::remote::RemoteActionFrame,
) -> bool {
    matches!(
        &frame.message,
        tilo_actions::remote::RemoteActionMessage::StoreRequest { .. }
    ) || matches!(
        &frame.message,
        tilo_actions::remote::RemoteActionMessage::Invoke(request)
            if workspace_vault::asked_by_app(&request.target).is_some()
    )
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    /// Only a call the placing host made itself, or an agent's, is lent by that host: the
    /// person's own call on their device is decided by the vault on this machine, and a machine
    /// no host placed asks no host.
    #[test]
    fn a_fill_is_lent_by_the_host_only_for_a_call_the_host_or_an_agent_made() {
        let (host, persons_device, person, agents_key) = ([1; 32], [2; 32], [3; 32], [4; 32]);
        let by_host = Caller::authenticated(person, host);
        let by_person = Caller::authenticated(person, persons_device);
        let by_agent = Caller::agent_key("scout", person, agents_key);
        assert!(lent_by_host(Some(&by_host), Some(host)));
        assert!(lent_by_host(Some(&by_agent), Some(host)));
        assert!(!lent_by_host(Some(&by_person), Some(host)));
        assert!(!lent_by_host(Some(&by_host), None));
        assert!(!lent_by_host(None, Some(host)));
    }
}
