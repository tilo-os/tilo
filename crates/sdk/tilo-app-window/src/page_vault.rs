//! The workspace's vault, as a window asks it for its page's logins
//! ([`tilo_page_engine::LoginVault`]).
//!
//! The launcher connected this process to the device's daemon before its sandbox started
//! (`tilo_action_line::handed`), so the daemon knows the connection as the process it launched
//! for the app, and answers the vault's page login actions for that process alone
//! (`tilo_action_services::vault::VAULT_PAGE_LOGINS`). A password goes between this window's
//! engine and the vault over that connection, and nowhere else.

use std::sync::Arc;

use serde_json::{Value, json};
use tilo_action_line::LineClient;
use tilo_action_services::vault::{
    ItemRef, VAULT_FORGET_PAGE_LOGIN, VAULT_FORGET_WEBSITE_ACCOUNT, VAULT_KEEP_PAGE_LOGIN,
    VAULT_PAGE_FILL, VAULT_PAGE_LOGINS, VAULT_WEBSITE_ACCOUNT, VAULT_WEBSITE_ACCOUNTS,
    VAULT_WEBSITE_SIGN_INS, vault_target,
};
use tilo_actions::InvocationId;
use tilo_actions::remote::{
    ActionCallError, ActionProvider as _, Caller, InvokeRequest, ReceiptStatus, RemoteActionTarget,
};
use tilo_page_engine::{Answered, LoginInvocation, LoginVault, VaultLogin};
use tilo_webview::ReleasedText;

/// What a window the daemon did not start, or whose connection is gone, is told.
pub(crate) const NO_DAEMON: &str = "This window has no connection to your computer's daemon, so it cannot \
                         reach your workspace's vault";
/// What a call the daemon left unanswered is told.
const UNANSWERED: &str = "Your computer's daemon did not answer";

/// This process's connection to the daemon, the one the launcher handed it: `None` where it
/// handed none.
fn line() -> Option<(Arc<LineClient>, String)> {
    let handed = tilo_action_line::handed::connection()?;
    #[cfg(target_os = "linux")]
    if let Some((_, line)) = &*RENEWED
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
    {
        return Some((Arc::clone(line), handed.workspace));
    }
    Some((handed.line, handed.workspace))
}

/// A process is bound to one app and workspace for life. The same launcher
/// may supply a new connection after its daemon ends. It cannot grant one
/// to a process that started without one, or change the launch's workspace.
#[cfg(target_os = "linux")]
static RENEWED: std::sync::Mutex<Option<(u64, Arc<LineClient>)>> = std::sync::Mutex::new(None);

#[cfg(target_os = "linux")]
pub(crate) fn renew(generation: u64, workspace: &str, line: std::os::fd::OwnedFd) {
    let Some(handed) = tilo_action_line::handed::connection() else {
        return;
    };
    let mut renewed = RENEWED
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Err(error) = replace_line(&mut renewed, &handed.workspace, generation, workspace, line) {
        tracing::warn!(%error, "the window could not reconnect to Passwords");
    }
}

#[cfg(target_os = "linux")]
fn replace_line(
    current: &mut Option<(u64, Arc<LineClient>)>,
    original: &str,
    generation: u64,
    workspace: &str,
    line: std::os::fd::OwnedFd,
) -> std::io::Result<()> {
    if original.is_empty()
        || original != workspace
        || generation == 0
        || current
            .as_ref()
            .is_some_and(|(seen, _)| generation <= *seen)
    {
        return Err(std::io::ErrorKind::PermissionDenied.into());
    }
    *current = Some((generation, Arc::new(LineClient::of_stream(line.into())?)));
    Ok(())
}

#[cfg(all(test, target_os = "linux"))]
#[test]
fn page_recovery_only_accepts_a_newer_service_for_the_original_workspace() {
    use std::io::Read as _;
    use std::os::unix::net::UnixStream;
    let mut current = None;
    let (line, mut first) = UnixStream::pair().unwrap();
    replace_line(&mut current, "lake", 2, "lake", line.into()).unwrap();
    let original = Arc::clone(&current.as_ref().unwrap().1);
    for (gen_number, workspace) in [(0, "lake"), (1, "lake"), (2, "lake"), (3, "other")] {
        let (line, mut server) = UnixStream::pair().unwrap();
        assert!(replace_line(&mut current, "lake", gen_number, workspace, line.into()).is_err());
        assert!(Arc::ptr_eq(&original, &current.as_ref().unwrap().1));
        assert_eq!(server.read(&mut [0_u8]).unwrap(), 0);
    }
    let (line, mut next) = UnixStream::pair().unwrap();
    replace_line(&mut current, "lake", 3, "lake", line.into()).unwrap();
    assert!(!Arc::ptr_eq(&original, &current.as_ref().unwrap().1));
    // A replacement starts silent, even with a user of the first line.
    next.set_nonblocking(true).unwrap();
    assert_eq!(
        next.read(&mut [0_u8]).unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
    drop(original);
    first
        .set_read_timeout(Some(std::time::Duration::from_secs(1)))
        .unwrap();
    assert_eq!(first.read(&mut [0_u8]).unwrap(), 0);
}

/// The vault this window asks on its own connection, waking the window with `wake` as each call
/// answers.
pub struct NativeVault {
    wake: tilo_process_services::wake::WakeHandle,
}

impl NativeVault {
    #[must_use]
    pub fn new(wake: tilo_process_services::wake::WakeHandle) -> Self {
        Self { wake }
    }

    /// Call `target` with `argument`, answering what it said through `done`, then waking the
    /// window. `on_behalf_of` is the running call of the app's action the call continues: the
    /// daemon decides it as whoever made that call too.
    fn call(
        &self,
        (target, argument): (RemoteActionTarget, Value),
        on_behalf_of: Option<InvocationId>,
        done: impl FnOnce(Result<Value, String>) + Send + 'static,
    ) {
        let Some((line, workspace)) = line() else {
            done(Err(NO_DAEMON.to_owned()));
            return;
        };
        let mut request = InvokeRequest::plain(
            target,
            match argument {
                Value::Object(fields) => fields,
                _ => serde_json::Map::new(),
            },
        );
        request.on_behalf_of = on_behalf_of;
        // The daemon decides who calls by the connection: the call names nobody.
        let caller = Caller::local_person("").in_workspace(&workspace);
        let wake = self.wake.clone();
        line.invoke(&caller, request).then(move |answer| {
            let said = |error: ActionCallError| match error {
                ActionCallError::Refused { reason } => reason,
                other => other.to_string(),
            };
            done(match answer {
                None => Err(UNANSWERED.to_owned()),
                Some(Err(error)) => Err(said(error)),
                Some(Ok(receipt)) => match receipt.status {
                    ReceiptStatus::Completed { output } => Ok(output.value.unwrap_or_default()),
                    ReceiptStatus::Failed { error } => Err(error.message),
                    ReceiptStatus::Rejected { error } => Err(said(error)),
                    ReceiptStatus::Cancelled { .. } => Err("The call was stopped".to_owned()),
                    ReceiptStatus::Accepted => Err(UNANSWERED.to_owned()),
                },
            });
            wake.wake();
        });
    }

    /// The sign-in of the person's website account `account`, for this window to open the
    /// account's own profile with: answered only to Browser's window.
    pub fn website_account(
        &self,
        account: &str,
        done: impl FnOnce(Result<tilo_webview::sessions::SessionCookies, String>) + Send + 'static,
    ) {
        self.call(
            (
                vault_target(VAULT_WEBSITE_ACCOUNT),
                json!({"account": account}),
            ),
            None,
            move |value| {
                done(value.and_then(|value| {
                    let unreadable = || "The vault answered what is no website account".to_owned();
                    let session = value
                        .get("session")
                        .and_then(Value::as_str)
                        .ok_or_else(unreadable)?;
                    serde_json::from_str(session).map_err(|_| unreadable())
                }));
            },
        );
    }
}

/// `value` as the logins it lists.
fn listed(value: Result<Value, String>) -> Result<Vec<VaultLogin>, String> {
    #[derive(serde::Deserialize)]
    struct PageLogins {
        logins: Vec<PageLogin>,
    }
    #[derive(serde::Deserialize)]
    struct PageLogin {
        reference: ItemRef,
        title: String,
        username: String,
        own: bool,
    }
    let logins: PageLogins = serde_json::from_value(value?)
        .map_err(|_| "The vault answered what is no list of logins".to_owned())?;
    Ok(logins
        .logins
        .into_iter()
        .map(|login| VaultLogin {
            item: login.reference.to_string(),
            title: login.title,
            username: login.username,
            own: login.own,
        })
        .collect())
}

/// The item `item` names, or why it names none.
fn item_of(item: &str) -> Result<ItemRef, String> {
    ItemRef::parse(item).ok_or_else(|| "That is no login of the vault's".to_owned())
}

impl LoginVault for NativeVault {
    fn logins(&self, site: &str, asked_by: LoginInvocation, done: Answered<Vec<VaultLogin>>) {
        self.call(
            (vault_target(VAULT_PAGE_LOGINS), json!({"site": site})),
            Some(InvocationId(asked_by)),
            move |value| done(listed(value)),
        );
    }

    fn keep(
        &self,
        site: &str,
        username: &str,
        password: ReleasedText,
        replacing: Option<&str>,
        asked_by: LoginInvocation,
        done: Answered<()>,
    ) {
        let replacing = match replacing.map(item_of).transpose() {
            Ok(replacing) => replacing,
            Err(why) => return done(Err(why)),
        };
        let Some(secret) = password.take() else {
            return done(Err("The form's password was taken already".to_owned()));
        };
        let argument = json!({
            "site": site,
            "username": username,
            "secret": String::clone(&secret),
            "replacing": replacing,
        });
        self.call(
            (vault_target(VAULT_KEEP_PAGE_LOGIN), argument),
            Some(InvocationId(asked_by)),
            move |value| done(value.map(drop)),
        );
    }

    fn forget(
        &self,
        site: &str,
        item: &str,
        asked_by: LoginInvocation,
        done: Answered<Vec<VaultLogin>>,
    ) {
        let item = match item_of(item) {
            Ok(item) => item,
            Err(why) => return done(Err(why)),
        };
        self.call(
            (
                vault_target(VAULT_FORGET_PAGE_LOGIN),
                json!({"site": site, "item": item}),
            ),
            Some(InvocationId(asked_by)),
            move |value| done(listed(value)),
        );
    }

    fn fill(
        &self,
        (site, item): (&str, &str),
        asked_by: LoginInvocation,
        done: Answered<(String, ReleasedText)>,
    ) {
        let item = match item_of(item) {
            Ok(item) => item,
            Err(why) => return done(Err(why)),
        };
        self.call(
            (item.target(VAULT_PAGE_FILL), json!({"site": site})),
            Some(InvocationId(asked_by)),
            move |value| {
                done(value.and_then(|value| {
                    #[derive(serde::Deserialize)]
                    struct PageFilled {
                        username: String,
                        secret: String,
                    }
                    let filled: PageFilled = serde_json::from_value(value)
                        .map_err(|_| "The vault answered what is no login".to_owned())?;
                    Ok((filled.username, ReleasedText::new(filled.secret)))
                }));
            },
        );
    }

    fn website_sign_ins(
        &self,
        held: Vec<String>,
        done: Answered<Vec<(String, tilo_webview::sessions::SessionCookies)>>,
    ) {
        self.call(
            (vault_target(VAULT_WEBSITE_SIGN_INS), json!({"held": held})),
            None,
            move |value| done(value.and_then(signed_in)),
        );
    }

    fn website_accounts(&self, done: Answered<Vec<tilo_page_engine::WebsiteAccount>>) {
        self.call(
            (vault_target(VAULT_WEBSITE_ACCOUNTS), json!({})),
            None,
            move |value| done(value.and_then(accounts_listed)),
        );
    }

    fn forget_website_account(
        &self,
        account: &str,
        done: Answered<Vec<tilo_page_engine::WebsiteAccount>>,
    ) {
        self.call(
            (
                vault_target(VAULT_FORGET_WEBSITE_ACCOUNT),
                json!({"account": account}),
            ),
            None,
            move |value| done(value.and_then(accounts_listed)),
        );
    }
}

/// `value` as the website accounts it lists.
fn accounts_listed(value: Value) -> Result<Vec<tilo_page_engine::WebsiteAccount>, String> {
    #[derive(serde::Deserialize)]
    struct WebsiteAccounts {
        accounts: Vec<WebsiteAccount>,
    }
    #[derive(serde::Deserialize)]
    struct WebsiteAccount {
        id: String,
        service: String,
        title: String,
    }
    let answered: WebsiteAccounts = serde_json::from_value(value)
        .map_err(|_| "The vault answered what is no list of website accounts".to_owned())?;
    Ok(answered
        .accounts
        .into_iter()
        .map(|account| tilo_page_engine::WebsiteAccount {
            id: account.id,
            service: account.service,
            title: account.title,
        })
        .collect())
}

/// `value` as the website sign-ins it hands, each with the name the window holds it by.
fn signed_in(
    value: Value,
) -> Result<Vec<(String, tilo_webview::sessions::SessionCookies)>, String> {
    #[derive(serde::Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct WebsiteSignIns {
        sign_ins: Vec<WebsiteSignIn>,
    }
    #[derive(serde::Deserialize)]
    struct WebsiteSignIn {
        held: String,
        session: String,
    }
    let unreadable = || "The vault answered what is no website sign-in".to_owned();
    let answered: WebsiteSignIns = serde_json::from_value(value).map_err(|_| unreadable())?;
    answered
        .sign_ins
        .into_iter()
        .map(|sign_in| {
            let session = serde_json::from_str(&sign_in.session).map_err(|_| unreadable())?;
            Ok((sign_in.held, session))
        })
        .collect()
}
