//! The page this window shows: one engine, one reader of its events, and the answers to the
//! app's page calls.
//!
//! An app's actions run in another process from the window that holds the engine. A page call
//! arrives as `ToUi::Page` carrying the request as JSON, the window asks its page
//! ([`tilo_page_engine`]), and the answer goes back as `ToApp::PageAnswer`. The same session
//! feeds the view its page's events, so the engine's one event stream is read exactly once.

use std::cell::RefCell;
use std::rc::Rc;

pub use tilo_page_engine::Arrived;
use tilo_page_engine::{PageSession, codec};
use tilo_render_protocol::patch::PageAccess;
use tilo_ui_webview as webview;
use tilo_webview::{PageRequest, SharedEngine, WebViewCommand};

/// The page of one window, made when the window first needs it.
pub type Page = Rc<RefCell<Option<PageSession>>>;

/// Have the window of `page` browse as a visitor: it was opened for whoever works its record (an
/// agent), not for the person. Its page starts now, on a profile of its own that goes when the
/// window closes; it is offered none of the person's saved logins and opens none of the sign-ins
/// they brought, whatever the app asks of it. A page the window already started for the person
/// goes.
pub fn browse_as_visitor(page: &Page) {
    let profile = if page
        .borrow()
        .as_ref()
        .is_some_and(PageSession::withholds_captures)
    {
        Disposable::PrivateVisitor
    } else {
        Disposable::Visitor
    };
    // An agent starts afresh even if this window already showed a person's private page.
    // The unavailable session itself reports any failure to the window.
    let _ = install_disposable(page, profile, None);
}

/// Engine events arrive between frames, including in a private or visitor window.
fn wake_window(engine: &SharedEngine) {
    let wake = ui::WakeHandle::new();
    engine.set_waker(Box::new(move || wake.wake()));
}

/// The engine of `page`, made now when the window has none: the window's one page.
#[must_use]
pub fn engine_of(page: &Page) -> SharedEngine {
    let mut held = page.borrow_mut();
    if let Some(session) = held.as_ref() {
        session.engine().clone()
    } else {
        let engine = webview::new_page_engine();
        wake_window(&engine);
        #[cfg_attr(
            target_arch = "wasm32",
            expect(unused_mut, reason = "a web page has no vault")
        )]
        let mut session = PageSession::new(engine.clone());
        #[cfg(not(target_arch = "wasm32"))]
        session.set_vault(vault());
        held.replace(session);
        engine
    }
}

/// The engine of the page the window shows beside or over its own — an extension's side panel,
/// the page it asked the person to sign in on — when one is open. The window draws it in its
/// second `ui.WebView`, and its one session reads that engine's events.
#[must_use]
pub fn panel_engine(page: &Page) -> Option<SharedEngine> {
    page.borrow().as_ref().and_then(PageSession::panel_engine)
}

/// The workspace's vault, which keeps the page's logins, asked on this window's own connection
/// and waking the window that runs now as it answers. A page in a web browser has none: its
/// window has no daemon to ask.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn vault() -> std::rc::Rc<dyn tilo_page_engine::LoginVault> {
    std::rc::Rc::new(crate::page_vault::NativeVault::new(
        tilo_process_services::wake::WakeHandle::new(),
    ))
}

/// Connect future requests from the confirmed window to the same
/// launcher's new service. A call already in flight stays on its line.
#[cfg(target_os = "linux")]
pub fn renew_vault(generation: u64, workspace: &str, line: std::os::fd::OwnedFd) {
    crate::page_vault::renew(generation, workspace, line);
}

/// The file beside the Browser's profile that names the sign-ins it holds.
#[cfg(not(target_arch = "wasm32"))]
const SIGN_INS_HELD: &str = "tilo-sign-ins";

/// What opens the person's website accounts (Slack, Discord) on profiles of their own, each
/// signed in as its account: the window's host's, which keeps those profiles.
pub trait AccountProfiles: Send + Sync {
    /// Open the account `session` is the sign-in of on its own profile, signed in as it: the
    /// engine, where the account opens, and what keeps the profile until the window closes. It
    /// is called off the window's thread, and may take as long as the engine takes to start.
    ///
    /// # Errors
    /// Why the account did not open, in the person's words.
    fn open(
        &self,
        session: tilo_webview::sessions::SessionCookies,
    ) -> Result<tilo_page_engine::Arrived, String>;

    /// Delete the profile of the account `account` on this device, with all it kept. One that
    /// is not here is gone already.
    ///
    /// # Errors
    /// A window holds the account open, or the profile could not be deleted: in the person's
    /// words.
    fn forget(&self, account: &str) -> Result<(), String>;

    /// Delete the profile of every account but `accounts` on this device: what the workspace
    /// no longer holds, removed here or elsewhere. A profile a window holds stays until the
    /// next time.
    fn keep_only(&self, accounts: &[String]);
}

/// What asking the page left to do.
pub enum Asked {
    /// The operation answered at once (a navigation, a zoom): what the app reads.
    Answered(String),
    /// The page was asked; its answer comes with the action `action`.
    Waiting(u32),
}

/// An unnamed request can inspect an ordinary page but cannot operate it.
///
/// # Errors
/// The request is no JSON the page reads, or the window keeps no page.
pub fn ask(
    page: &Page,
    request: &str,
    accounts: Option<&std::sync::Arc<dyn AccountProfiles>>,
) -> Result<Asked, String> {
    ask_with_picker(
        page,
        request,
        accounts,
        None,
        None,
        false,
        PageAccess::Inspect,
    )
}

/// Check the operation the engine would actually receive, after decoding the
/// app's request. New operations never become available to readers implicitly.
fn permitted(access: PageAccess, operation: &codec::Ask) -> bool {
    match access {
        PageAccess::Inspect => matches!(
            operation,
            codec::Ask::Page(
                PageRequest::Outline { .. }
                    | PageRequest::Changes { .. }
                    | PageRequest::Fields { .. }
                    | PageRequest::Log { .. }
            )
        ),
        PageAccess::Operate => true,
        PageAccess::AnswerPrompt => matches!(
            operation,
            codec::Ask::Command(
                WebViewCommand::PermissionDecision { allow: true, .. }
                    | WebViewCommand::ExtensionPermissionDecision { allow: true, .. }
                    | WebViewCommand::AnswerHttpAuth {
                        credentials: Some(_),
                        ..
                    }
                    | WebViewCommand::AnswerDownload {
                        leaving: tilo_webview::Leaving::Allowed,
                        ..
                    }
                    | WebViewCommand::AnswerDeparture {
                        leaving: tilo_webview::Leaving::Allowed,
                        ..
                    }
            )
        ),
    }
}

#[expect(
    clippy::too_many_lines,
    reason = "one arm per page request, each its own action"
)]
pub(crate) fn ask_with_picker(
    page: &Page,
    request: &str,
    accounts: Option<&std::sync::Arc<dyn AccountProfiles>>,
    picker: Option<&std::sync::Arc<dyn crate::window::PagePicker>>,
    actor: Option<tilo_webview::PageActor>,
    local_owner: bool,
    access: PageAccess,
) -> Result<Asked, String> {
    let operation = codec::decode(request)?;
    let owner = actor.as_ref().filter(|_| local_owner);
    // Check before *any* call into the active engine, including raw commands,
    // navigation, a read of existing asks and profile switches.
    if page
        .borrow()
        .as_ref()
        .is_some_and(|session| !session.allows_page_call(owner))
    {
        let answer = match operation {
            // These already answer only that this profile has no accounts.
            codec::Ask::Account { .. } | codec::Ask::SignIns | codec::Ask::ForgetAccount { .. } => {
                codec::visitor()
            }
            _ => codec::refused("This page is private"),
        };
        return Ok(Asked::Answered(answer));
    }
    let access = if actor.is_some() {
        access
    } else {
        PageAccess::Inspect
    };
    if !permitted(access, &operation) {
        // A legacy sender cannot establish a private profile with no owner.
        // The first view must still be withheld, even if it arrives next.
        if actor.is_none()
            && matches!(operation, codec::Ask::Private | codec::Ask::Visitor)
            && page.borrow().is_none()
        {
            page.borrow_mut().replace(PageSession::unavailable_private(
                "This window could not verify who opened the page".to_owned(),
            ));
        }
        return Ok(Asked::Answered(codec::refused(
            "This call may only inspect the page",
        )));
    }
    if access == PageAccess::Inspect && page.borrow().is_none() {
        return Ok(Asked::Answered(codec::refused(
            "This window has no page yet",
        )));
    }
    match operation {
        // A page opened private starts its window's engine on a fresh, disposable profile. It is
        // the window's to make before anything else is asked. Never carry an ordinary profile
        // into a private page, even if something already asked the window for its engine.
        codec::Ask::Private => {
            let profile = match page.borrow().as_ref() {
                Some(session) if session.withholds_captures() => None,
                Some(session) if session.is_private() => Some(Disposable::PrivateVisitor),
                _ => Some(Disposable::Private),
            };
            if let Some(profile) = profile {
                install_disposable(page, profile, owner.cloned())?;
            }
            Ok(Asked::Answered(codec::accepted()))
        }
        codec::Ask::Visitor => {
            let isolated = page
                .borrow()
                .as_ref()
                .filter(|session| session.is_private())
                .map(|session| session.engine().clone());
            if let Some(engine) = isolated {
                // A repeated visitor request can only add restrictions. In particular,
                // it cannot make an existing private window reviewable.
                engine.hold_departures();
            } else {
                install_disposable(page, Disposable::Visitor, None)?;
            }
            Ok(Asked::Answered(codec::accepted()))
        }
        // The sites the person brought their sign-ins of open signed in in the page's profile,
        // which names beside itself the sign-ins it holds. A page on a profile of its own (a
        // visitor's window: the app asks no private page for them) opens none, and says it
        // browses as a visitor.
        codec::Ask::SignIns => {
            let _ = engine_of(page);
            if page.borrow().as_ref().is_some_and(PageSession::is_private) {
                return Ok(Asked::Answered(codec::visitor()));
            }
            // Opening an ordinary window probes for imported sign-ins. Where the launcher
            // offered no vault transport, answer the caller without starting an import or
            // posting a login failure on every page. A configured connection that fails
            // still reports its error through the usual credential note.
            #[cfg(not(target_arch = "wasm32"))]
            if !tilo_action_line::handed::was_handed() {
                return Ok(Asked::Answered(codec::refused(
                    crate::page_vault::NO_DAEMON,
                )));
            }
            #[cfg(not(target_arch = "wasm32"))]
            if let Some(profile) = tilo_webview::chromium::browsing_profile() {
                session_of(page, |session| {
                    session.open_sign_ins(profile.join(SIGN_INS_HELD));
                })?;
            }
            Ok(Asked::Answered(codec::accepted()))
        }
        // The person's website accounts that open in a window of their own: the vault's answer
        // reaches the app as a note. A private page (a visitor's) asks for none.
        codec::Ask::Accounts => {
            let _ = engine_of(page);
            if_session(page, PageSession::list_accounts);
            keep_listed_accounts(page, accounts);
            Ok(Asked::Answered(codec::accepted()))
        }
        // A website account the person removes: its profile on this device goes first, so
        // nothing it kept outlives the account, then the account leaves the workspace. A window
        // that holds it open keeps it, and says so.
        codec::Ask::ForgetAccount { account } => forget_account(page, &account, accounts),
        // A page that opens one of the person's website accounts settles its engine before
        // anything else is asked: the account's own, signed in as it, which the window's host
        // opens off this thread. A visitor's page opens none.
        codec::Ask::Account { account, url } => open_account(page, &account, url, accounts),
        // An extension the person chose arrives as the address of its bytes in this device's
        // content store: an app names no host path, so the window reads the package here and
        // hands the engine the bytes.
        codec::Ask::ExtensionInstall { file } => {
            let bytes = package_bytes(&file)?;
            let _ = engine_of(page);
            session_of(page, |session| {
                session.command(WebViewCommand::ExtensionInstall {
                    request_id: 1,
                    bytes,
                });
            })?;
            Ok(Asked::Answered(codec::accepted()))
        }
        // A login action names the page's document and site, which are the session's to know
        // and the app's never to see: the session asks the page for them and acts after, with
        // the engine and the workspace's vault.
        codec::Ask::Login {
            origin,
            ask,
            asked_by,
        } => {
            // A vault operation must keep the initiating invocation alive while the helper
            // identifies the document and the vault authorizes that caller.
            session_of(page, |session| {
                match session.login(&origin, ask, asked_by) {
                    Ok(Some(action)) => Asked::Waiting(action),
                    Ok(None) => Asked::Answered(codec::accepted()),
                    Err(why) => Asked::Answered(codec::refused(why)),
                }
            })
        }
        // What the person types in the address, presses Enter on or leaves, and the page an
        // extension showed beside this one going: the window's session keeps the bookkeeping
        // and tells the app through its notes.
        codec::Ask::AddressTyped {
            text,
            extension,
            name,
            rest,
        } => {
            let mut held = page.borrow_mut();
            let session = held
                .as_mut()
                .ok_or_else(|| "this window has no page".to_owned())?;
            let addressed = extension.map(|id| tilo_page_engine::Addressed {
                id,
                name,
                text: rest,
            });
            session.address_typed(&text, addressed.as_ref());
            Ok(Asked::Answered(codec::accepted()))
        }
        codec::Ask::AddressEntered { text } => {
            if_session(page, |session| session.address_entered(&text));
            Ok(Asked::Answered(codec::accepted()))
        }
        codec::Ask::AddressLeft => {
            if_session(page, PageSession::address_left);
            Ok(Asked::Answered(codec::accepted()))
        }
        codec::Ask::DownloadAgain { url, job } => {
            let engine = engine_of(page);
            if picker.is_some() {
                // A new attempt needs the site's response and a fresh approval.
                engine.send(WebViewCommand::StartDownload { uri: url });
                return Ok(Asked::Answered(codec::accepted()));
            }
            let mut held = page.borrow_mut();
            let session = held
                .as_mut()
                .ok_or_else(|| "this window has no page".to_owned())?;
            session.download_again(&url, &job);
            Ok(Asked::Answered(codec::accepted()))
        }
        codec::Ask::CancelDownload { transfer } => {
            session_of(page, |session| session.cancel_download(&transfer))??;
            Ok(Asked::Answered(codec::accepted()))
        }
        #[cfg(not(target_arch = "wasm32"))]
        codec::Ask::Command(WebViewCommand::AnswerDownload {
            id,
            leaving: tilo_webview::Leaving::Allowed,
        }) if picker.is_some() => {
            let picker = picker
                .cloned()
                .ok_or_else(|| "This window has no save dialog".to_owned())?;
            session_of(page, |session| {
                session.save_download(id, move |name, source| {
                    let (send, receive) = std::sync::mpsc::channel();
                    let cancel = tilo_process_services::portal::PickCancellation::default();
                    let choice = cancel.clone();
                    let wake = ui::WakeHandle::new();
                    let name = name.to_owned();
                    let started = std::thread::Builder::new()
                        .name("tilo-page-save".to_owned())
                        .spawn(move || {
                            let _ = send.send(picker.save_download(&name, source, &choice));
                            wake.wake();
                        });
                    if let Err(error) = started {
                        tracing::warn!(%error, "could not start the save dialog");
                    }
                    tilo_page_engine::PendingSave::new(receive, move || cancel.cancel())
                })
            })??;
            Ok(Asked::Answered(codec::accepted()))
        }
        codec::Ask::PanelClose => {
            if_session(page, PageSession::close_panel);
            Ok(Asked::Answered(codec::accepted()))
        }
        // A navigation answers when the page commits it, not when the engine was handed it: an
        // action that reads the page next reads the page it went to.
        codec::Ask::Command(WebViewCommand::Navigate(url)) => {
            let _ = engine_of(page);
            session_of(page, |session| session.navigate_for(owner, url)).map(Asked::Waiting)
        }
        codec::Ask::Command(command) => {
            let _ = engine_of(page);
            session_of(page, |session| session.try_command(command))??;
            Ok(Asked::Answered(codec::accepted()))
        }
        codec::Ask::Asks => {
            let _ = engine_of(page);
            let mut held = page.borrow_mut();
            let session = held
                .as_mut()
                .ok_or_else(|| "this window has no page".to_owned())?;
            session.poll();
            Ok(Asked::Answered(codec::asks_json(session.asks())))
        }
        codec::Ask::Page(request) => {
            let _ = engine_of(page);
            let mut held = page.borrow_mut();
            let session = held
                .as_mut()
                .ok_or_else(|| "this window has no page".to_owned())?;
            Ok(Asked::Waiting(session.ask(actor, request)))
        }
    }
}

/// What a page that asks for a website account is told where its window opens none.
const NO_ACCOUNTS: &str = "This window cannot open your accounts";

#[cfg(not(target_arch = "wasm32"))]
fn display_account(engine: SharedEngine) -> SharedEngine {
    wake_window(&engine);
    webview::paint::PaintEngine::streaming(engine)
}

/// Open the person's website account `account` in the window of `page`: the page shows that it
/// is on its way, the vault is asked for the account's sign-in on the window's own connection,
/// and `accounts` opens its profile off this thread. A page the window already started for the
/// person goes; a visitor's page opens none, and says so.
#[cfg(not(target_arch = "wasm32"))]
fn open_account(
    page: &Page,
    account: &str,
    url: Option<String>,
    accounts: Option<&std::sync::Arc<dyn AccountProfiles>>,
) -> Result<Asked, String> {
    if page.borrow().as_ref().is_some_and(PageSession::is_private) {
        return Ok(Asked::Answered(codec::visitor()));
    }
    let accounts = std::sync::Arc::clone(accounts.ok_or_else(|| NO_ACCOUNTS.to_owned())?);
    webview::paint::forget_share();
    let (send, arriving) = std::sync::mpsc::channel();
    let wake = tilo_process_services::wake::WakeHandle::new();
    let vault = crate::page_vault::NativeVault::new(wake.clone());
    vault.website_account(account, move |session| {
        let opened = std::thread::Builder::new()
            .name("tilo-page-account".to_owned())
            .spawn(move || {
                // A window that closed meanwhile has nobody to hand the engine to; what keeps the
                // profile goes with the answer.
                drop(send.send(session.and_then(|session| accounts.open(session))));
                wake.wake();
            });
        if let Err(error) = opened {
            tracing::error!(%error, "an account's profile could not be opened off the window");
        }
    });
    let placeholder: SharedEngine =
        tilo_webview::chromium::UnavailableEngine::new("Opening your account…".to_owned());
    page.borrow_mut().replace(PageSession::new_arriving_with(
        placeholder,
        arriving,
        url,
        display_account,
    ));
    Ok(Asked::Answered(codec::accepted()))
}

/// Remove the person's website account `account`: its profile on this device goes first, then
/// the account leaves the workspace, the app told the accounts that remain. A visitor's page
/// removes none, and says so.
fn forget_account(
    page: &Page,
    account: &str,
    accounts: Option<&std::sync::Arc<dyn AccountProfiles>>,
) -> Result<Asked, String> {
    let _ = engine_of(page);
    if page.borrow().as_ref().is_some_and(PageSession::is_private) {
        return Ok(Asked::Answered(codec::visitor()));
    }
    accounts
        .ok_or_else(|| NO_ACCOUNTS.to_owned())?
        .forget(account)?;
    session_of(page, |session| session.forget_account(account))?;
    Ok(Asked::Answered(codec::accepted()))
}

/// Delete the profiles on this device of the accounts the workspace no longer holds, as the vault
/// lists them on the window's own connection, off the window's thread. A list the vault did not
/// answer deletes nothing. A visitor's page lists none.
#[cfg(not(target_arch = "wasm32"))]
fn keep_listed_accounts(page: &Page, accounts: Option<&std::sync::Arc<dyn AccountProfiles>>) {
    use tilo_page_engine::LoginVault as _;
    let Some(accounts) = accounts.map(std::sync::Arc::clone) else {
        return;
    };
    if page.borrow().as_ref().is_some_and(PageSession::is_private) {
        return;
    }
    let vault = crate::page_vault::NativeVault::new(tilo_process_services::wake::WakeHandle::new());
    vault.website_accounts(Box::new(move |listed| {
        let Ok(listed) = listed else {
            return;
        };
        let listed: Vec<String> = listed.into_iter().map(|account| account.id).collect();
        let kept = std::thread::Builder::new()
            .name("tilo-page-accounts".to_owned())
            .spawn(move || accounts.keep_only(&listed));
        if let Err(error) = kept {
            tracing::error!(%error, "removed accounts' profiles could not be deleted");
        }
    }));
}

/// A page in a web browser keeps no account's profile.
#[cfg(target_arch = "wasm32")]
fn keep_listed_accounts(_page: &Page, _accounts: Option<&std::sync::Arc<dyn AccountProfiles>>) {}

/// A page in a web browser opens no account: its window has no daemon to ask.
#[cfg(target_arch = "wasm32")]
fn open_account(
    _page: &Page,
    _account: &str,
    _url: Option<String>,
    _accounts: Option<&std::sync::Arc<dyn AccountProfiles>>,
) -> Result<Asked, String> {
    Err(NO_ACCOUNTS.to_owned())
}

/// A fresh Chromium engine with its own disposable profile. Drop the profile immediately
/// if the engine did not start.
fn disposable_engine() -> Result<(SharedEngine, std::path::PathBuf), String> {
    let root = tilo_webview::chromium::allocate_private_root()?;
    let engine = match webview::new_private_page_engine(&root) {
        Ok(engine) => engine,
        Err(why) => {
            tilo_webview::chromium::release_private_root(&root);
            return Err(why);
        }
    };
    wake_window(&engine);
    Ok((engine, root))
}

#[derive(Clone, Copy)]
enum Disposable {
    Private,
    Visitor,
    PrivateVisitor,
}

/// A private window never advertises a page to the shell. An agent never loses its
/// departure guard. A failed start must keep both out of the person's ordinary profile.
fn install_disposable(
    page: &Page,
    profile: Disposable,
    owner: Option<tilo_webview::PageActor>,
) -> Result<(), String> {
    webview::paint::forget_share();
    let (engine, root) = match disposable_engine() {
        Ok(started) => started,
        Err(why) => {
            page.borrow_mut()
                .replace(PageSession::unavailable_private(why.clone()));
            return Err(why);
        }
    };
    let session = match profile {
        Disposable::Private => PageSession::new_private_for(engine, root, owner),
        Disposable::Visitor => {
            PageSession::new_visitor(webview::paint::PaintEngine::streaming(engine), root)
        }
        Disposable::PrivateVisitor => {
            engine.hold_departures();
            PageSession::new_private_for(engine, root, owner)
        }
    };
    page.borrow_mut().replace(session);
    Ok(())
}

/// Do `act` with the window's page session, refusing when the window keeps no page.
fn session_of<T>(page: &Page, act: impl FnOnce(&mut PageSession) -> T) -> Result<T, String> {
    let mut held = page.borrow_mut();
    let session = held
        .as_mut()
        .ok_or_else(|| "this window has no page".to_owned())?;
    Ok(act(session))
}

/// Do `act` with the window's page session, when it has one: with none, there is nothing to do.
fn if_session(page: &Page, act: impl FnOnce(&mut PageSession)) {
    if let Some(session) = page.borrow_mut().as_mut() {
        act(session);
    }
}

/// The bytes the content address `file` (`tilo-blob://<hash>`) names, from this device's content
/// store: what the person chose, read where a sandboxed app may not.
fn package_bytes(file: &str) -> Result<Vec<u8>, String> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        read_package(
            |hash| tilo_content_device::device().and_then(|store| store.read(hash)),
            file,
        )
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = file;
        Err("this host keeps no content store".to_owned())
    }
}

/// The bytes the content address `file` names, as `read` answers the content at a reference: a
/// host path names no content a sandboxed app may hold. A page's host keeps no store to read.
#[cfg(not(target_arch = "wasm32"))]
fn read_package(read: impl Fn(&str) -> Option<Vec<u8>>, file: &str) -> Result<Vec<u8>, String> {
    let hash = file
        .strip_prefix("tilo-blob://")
        .ok_or_else(|| format!("`{file}` is no file's address"))?;
    read(hash).ok_or_else(|| "the package is not on this device".to_owned())
}

/// Take the answers the page has given since the window last looked, oldest first.
#[must_use]
pub fn answers(page: &Page) -> Vec<(u32, String)> {
    let mut held = page.borrow_mut();
    let Some(session) = held.as_mut() else {
        return Vec::new();
    };
    session.poll();
    session
        .answers()
        .into_iter()
        .map(|(action, answer)| (action, codec::encode(&answer)))
        .collect()
}

/// What the page started and stopped waiting on the person's yes for since the window last
/// looked, each encoded for the app (`ToApp::PagePrompt`), oldest first.
#[must_use]
pub fn prompts(page: &Page) -> Vec<String> {
    let mut page = page.borrow_mut();
    let Some(session) = page.as_mut() else {
        return Vec::new();
    };
    session.poll();
    session.prompts().iter().map(codec::prompt_json).collect()
}

/// The page's file choosers a person's click opened since the window last took them, oldest
/// first: the window asks the host's picker and answers each with [`answer_chooser`].
#[must_use]
pub fn choosers(page: &Page) -> Vec<tilo_webview::FileChooser> {
    let mut held = page.borrow_mut();
    let Some(session) = held.as_mut() else {
        return Vec::new();
    };
    session.poll();
    session.choosers()
}

/// What the page said of itself that the app's record carries (a download moving, the pages it
/// can go to) since the window last took it, each encoded for the app, oldest first.
#[must_use]
pub fn notes(page: &Page) -> Vec<String> {
    let mut held = page.borrow_mut();
    let Some(session) = held.as_mut() else {
        return Vec::new();
    };
    session.poll();
    session.notes()
}

/// Whether the page said anything of itself since the window last took it.
#[must_use]
pub fn notes_waiting(page: &Page) -> bool {
    page.borrow_mut().as_mut().is_some_and(|session| {
        session.poll();
        session.has_notes()
    })
}

/// Whether a file chooser started waiting since the window last took them.
#[must_use]
pub fn choosers_waiting(page: &Page) -> bool {
    page.borrow_mut().as_mut().is_some_and(|session| {
        session.poll();
        session.has_choosers()
    })
}

/// Answer the page's file chooser `id` with exactly the paths the person picked, or with none
/// to cancel it.
pub fn answer_chooser(page: &Page, id: u32, paths: Vec<String>) {
    let mut held = page.borrow_mut();
    let Some(session) = held.as_mut() else {
        return;
    };
    session.answer_chooser(id, paths);
}

/// Whether the page started or stopped waiting on the person's yes since the window last took
/// it ([`prompts`]): the window then owes the app a message.
#[must_use]
pub fn prompts_waiting(page: &Page) -> bool {
    page.borrow_mut().as_mut().is_some_and(|session| {
        session.poll();
        session.has_prompts()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use tilo_webview::{WebViewEvent, test_engine::TestEngine};

    /// These controls are the window owner's, including profile selection
    /// and sign-in requests. Exercise them through the same permission check.
    fn owner_asks(
        page: &Page,
        request: &str,
        accounts: Option<&std::sync::Arc<dyn AccountProfiles>>,
    ) -> Result<Asked, String> {
        let owner =
            tilo_webview::PageActor::handle(&tilo_actions::ActionInvoker::person("ada").acting.by);
        ask_with_picker(
            page,
            request,
            accounts,
            None,
            owner,
            true,
            PageAccess::Operate,
        )
    }

    #[test]
    fn page_recovery_discards_delayed_print_and_extension_replies() {
        use tilo_webview::WebViewEngine as _;
        let engine = TestEngine::new();
        let mut session = PageSession::new(engine.clone());
        let url = "https://page.test/one";
        session.open_at(url.into());
        session.poll();
        session.poll();
        let _ = session.notes();
        let page: Page = Rc::new(RefCell::new(Some(session)));
        let print = r#"{"op":"print"}"#;
        for request in [print, r#"{"op":"extension_update_check"}"#] {
            assert!(matches!(
                owner_asks(&page, request, None),
                Ok(Asked::Answered(_))
            ));
        }
        // Chromium has accepted both requests. Their callbacks haven't reached
        // the window when the replacement takes over the same live engine.
        let late = engine.drain_events();
        assert!(matches!(
            late.as_slice(),
            [
                WebViewEvent::PrintResult { .. },
                WebViewEvent::ExtensionUpdates { .. }
            ]
        ));
        assert!(page.borrow_mut().as_mut().unwrap().resume(url, || true));
        for event in late {
            engine.push_event(event);
        }
        assert!(
            notes(&page).is_empty(),
            "no old file or update reached the new host"
        );
        assert!(matches!(
            owner_asks(&page, print, None),
            Ok(Asked::Answered(_))
        ));
        let current = notes(&page);
        assert_eq!(current.len(), 1);
        let note: serde_json::Value = serde_json::from_str(&current[0]).unwrap();
        assert_eq!(note["note"], "print");
        assert_eq!(note["ok"], true);
        assert!(notes(&page).is_empty());
    }

    #[test]
    fn an_unnamed_page_request_cannot_operate_or_start_a_regular_profile() {
        let empty = Page::default();
        let Ok(Asked::Answered(answer)) = ask(
            &empty,
            r#"{"op":"navigate","url":"https://example.test"}"#,
            None,
        ) else {
            panic!("the unnamed navigation must stop before the engine starts");
        };
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&answer).unwrap()["ok"],
            false
        );
        assert!(empty.borrow().is_none());
        let _ = ask(&empty, r#"{"op":"private"}"#, None);
        assert!(empty.borrow().as_ref().unwrap().withholds_captures());
        let engine = TestEngine::new();
        empty.borrow_mut().replace(PageSession::new(engine.clone()));
        let Ok(Asked::Waiting(_)) = ask(&empty, r#"{"op":"outline"}"#, None) else {
            panic!("an ordinary document can be inspected");
        };
        let Ok(Asked::Answered(answer)) = ask(
            &empty,
            r#"{"op":"fill","element":"d1e4","text":"ignored","access":"operate"}"#,
            None,
        ) else {
            panic!("no actor requested this write");
        };
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&answer).unwrap()["ok"],
            false
        );
        assert_eq!(engine.commands().len(), 1);
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn every_vault_action_waits_on_its_own_invocation() {
        for action in ["list", "save", "update", "delete", "fill", "fill_field"] {
            let caller = tilo_actions::InvocationId::new();
            let request = serde_json::json!({
                "op": "credential", "credential": action, "origin": "https://example.test",
                "element": "d1e7", "form": "2", "capture": "3", "account": "vault.item:1",
                "on_behalf_of": caller,
            })
            .to_string();
            assert!(
                matches!(codec::decode(&request), Ok(codec::Ask::Login { asked_by: Some(id), .. }) if id == caller.0)
            );
            let engine = TestEngine::new();
            let mut session = PageSession::new(engine.clone());
            session.set_vault(vault());
            let page: Page = Rc::new(RefCell::new(Some(session)));
            let Ok(Asked::Waiting(action)) = owner_asks(&page, &request, None) else {
                panic!("the initiating invocation stays open");
            };
            assert!(answers(&page).is_empty());
            let Some(WebViewCommand::Credentials(check)) = engine.commands().pop() else {
                panic!("the helper must first identify the secure document");
            };
            engine.push_event(WebViewEvent::CredentialResult(
                tilo_webview::CredentialReply {
                    request_id: check.request_id,
                    action: "status".to_owned(),
                    origin: check.origin,
                    document: String::new(),
                    success: false,
                    message: "Secure form access unavailable".to_owned(),
                    forms: Vec::new(),
                    capture: None,
                    username: None,
                    late: false,
                    password: None,
                },
            ));
            let replies = answers(&page);
            assert_eq!(replies.len(), 1);
            assert_eq!(replies[0].0, action);
            let result: serde_json::Value = serde_json::from_str(&replies[0].1).unwrap();
            assert_eq!(result["ok"], false);
            assert_eq!(result["code"], "refused");
            assert!(answers(&page).is_empty());
            assert_eq!(notes(&page).len(), 1);
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn an_unstamped_or_invalid_login_never_reaches_the_helper_or_vault() {
        let engine = TestEngine::new();
        let mut session = PageSession::new(engine.clone());
        session.set_vault(vault());
        let page: Page = Rc::new(RefCell::new(Some(session)));
        for action in ["list", "save", "update", "delete", "fill", "fill_field"] {
            for stamp in [
                None,
                Some("invalid"),
                Some("00000000-0000-0000-0000-000000000000"),
            ] {
                let mut request = serde_json::json!({
                    "op": "credential", "credential": action, "origin": "https://example.test",
                    "element": "d1e7", "form": "2", "capture": "3", "account": "vault.item:1",
                });
                if let Some(named) = stamp {
                    request[codec::ASKED_BY] = named.into();
                }
                let Ok(Asked::Answered(answer)) = owner_asks(&page, &request.to_string(), None)
                else {
                    panic!("a vault operation without a caller must stop at once");
                };
                let result: serde_json::Value = serde_json::from_str(&answer).unwrap();
                assert_eq!(result["ok"], false);
                assert_eq!(result["code"], "refused");
                assert_eq!(notes(&page).len(), 1);
            }
        }
        assert!(engine.commands().is_empty());
        assert!(answers(&page).is_empty());
    }

    #[test]
    fn private_and_visitor_windows_refuse_explicit_logins_immediately() {
        for visitor in [false, true] {
            let engine = TestEngine::new();
            let root =
                std::env::temp_dir().join(format!("tilo-no-login-root-{}", std::process::id()));
            let session = if visitor {
                PageSession::new_visitor(engine.clone(), root)
            } else {
                PageSession::new_private(engine.clone(), root)
            };
            let page: Page = Rc::new(RefCell::new(Some(session)));
            for action in ["list", "discover", "fill", "fill_field", "save"] {
                let request = serde_json::json!({
                    "op": "credential", "credential": action, "origin": "https://example.test",
                    "element": "d1e7", "form": "1", "capture": "3", "account": "vault.item:1",
                    "on_behalf_of": "52f8c510-23d4-4a71-9a3e-375240582941",
                });
                let Ok(Asked::Answered(answer)) = owner_asks(&page, &request.to_string(), None)
                else {
                    panic!("a private window must refuse at once");
                };
                let answer: serde_json::Value = serde_json::from_str(&answer).unwrap();
                assert_eq!(answer["ok"], false);
                assert_eq!(answer["code"], "refused");
            }
            assert!(engine.commands().is_empty());
            assert!(notes(&page).is_empty());
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn no_optional_transport_skips_the_startup_notice_but_reports_a_requested_login() {
        assert!(!tilo_action_line::handed::was_handed());
        let engine = TestEngine::new();
        let mut session = PageSession::new(engine.clone());
        session.set_vault(vault());
        let page: Page = Rc::new(RefCell::new(Some(session)));
        let Ok(Asked::Answered(answer)) = owner_asks(&page, r#"{"op":"sign_ins"}"#, None) else {
            panic!("the window answers its startup check");
        };
        let answer: serde_json::Value = serde_json::from_str(&answer).expect("an answer");
        assert_eq!(answer["ok"], false);
        assert_eq!(answer["message"], crate::page_vault::NO_DAEMON);
        assert!(notes(&page).is_empty(), "no automatic Logins banner");

        // A person choosing Saved logins on an eligible site still hears the failure.
        let request = serde_json::json!({
            "op": "credential", "credential": "list", "origin": "https://example.test",
            "on_behalf_of": tilo_actions::InvocationId::new(),
        });
        let Ok(Asked::Waiting(call)) = owner_asks(&page, &request.to_string(), None) else {
            panic!("a login request waits for the helper and vault");
        };
        let Some(WebViewCommand::Credentials(request)) = engine.commands().pop() else {
            panic!("the engine must identify the current document");
        };
        engine.push_event(WebViewEvent::CredentialResult(
            tilo_webview::CredentialReply {
                request_id: request.request_id,
                action: "status".to_owned(),
                origin: request.origin,
                document: "1".to_owned(),
                success: true,
                message: String::new(),
                forms: Vec::new(),
                capture: None,
                username: None,
                late: false,
                password: None,
            },
        ));
        let said = notes(&page);
        assert_eq!(said.len(), 1);
        let note: serde_json::Value = serde_json::from_str(&said[0]).expect("a login note");
        assert_eq!(note["did"], "list");
        assert_eq!(note["success"], false);
        assert_eq!(note["message"], crate::page_vault::NO_DAEMON);
        let replies = answers(&page);
        assert_eq!(replies.len(), 1);
        assert_eq!(replies[0].0, call);
        let failure: serde_json::Value = serde_json::from_str(&replies[0].1).unwrap();
        assert_eq!(failure["ok"], false);
        assert_eq!(failure["message"], crate::page_vault::NO_DAEMON);
    }

    /// A window opened for an agent starts its page on a profile of its own, which holds none of
    /// the person's cookies, and opens none of the sign-ins they brought when the app asks: it
    /// says it browses as a visitor instead.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_window_opened_for_an_agent_holds_none_of_the_persons_sign_ins() {
        let page = Page::default();
        browse_as_visitor(&page);
        assert!(
            page.borrow().is_some(),
            "the page starts before the window shows anything"
        );
        let Ok(Asked::Answered(answer)) = owner_asks(&page, r#"{"op":"sign_ins"}"#, None) else {
            panic!("a visitor's window answers at once");
        };
        let answer: serde_json::Value = serde_json::from_str(&answer).expect("JSON");
        assert_eq!(answer["code"], "visitor", "{answer}");
        assert_eq!(answer["ok"], false, "{answer}");
        // A private page keeps no vault, so it is offered no saved login and asks for no sign-in.
        assert!(
            page.borrow()
                .as_ref()
                .expect("the page started")
                .is_private(),
            "the page browses on a profile of its own, not the person's"
        );
        // Going private may never restore the person's sign-ins or permit a live share.
        let _ = owner_asks(&page, r#"{"op":"private"}"#, None);
        assert!(page.borrow().as_ref().expect("kept").withholds_captures());
        let Ok(Asked::Answered(again)) = owner_asks(&page, r#"{"op":"sign_ins"}"#, None) else {
            panic!("a visitor's window answers at once");
        };
        assert_eq!(again, codec::visitor());
        assert!(page.borrow().as_ref().expect("kept").is_private());

        // Nor does it open a website account of the person's, whatever the app asks.
        let accounts: std::sync::Arc<dyn AccountProfiles> = std::sync::Arc::new(Refused);
        let Ok(Asked::Answered(account)) = owner_asks(
            &page,
            r#"{"op":"account","account":"slack-1"}"#,
            Some(&accounts),
        ) else {
            panic!("a visitor's window answers at once");
        };
        assert_eq!(account, codec::visitor());
        assert!(page.borrow().as_ref().expect("kept").is_private());
        // Nor does it remove one: no profile of the person's is touched.
        let Ok(Asked::Answered(forgot)) = owner_asks(
            &page,
            r#"{"op":"forget_account","account":"slack-1"}"#,
            Some(&accounts),
        ) else {
            panic!("a visitor's window answers at once");
        };
        assert_eq!(forgot, codec::visitor());
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn visitor_and_private_requests_can_only_add_restrictions() {
        let window = ui::hosted_window::HostedWindow::new();
        let _scope = ui::window_toolbar::enter(Some(&window));
        let root = || tilo_webview::chromium::allocate_private_root().expect("an isolated root");
        let visitor = TestEngine::new();
        let retained = webview::paint::PaintEngine::streaming(visitor.clone());
        let page: Page = Rc::new(RefCell::new(Some(PageSession::new_visitor(
            retained.clone(),
            root(),
        ))));
        let visit = r#"{"op":"visitor"}"#;
        let private = r#"{"op":"private"}"#;
        assert!(owner_asks(&page, visit, None).is_ok());
        assert!(visitor.holds_departures());
        assert!(webview::paint::share_capable());
        webview::paint::set_share_watched(true);
        let _ = owner_asks(&page, private, None);
        assert!(
            page.borrow()
                .as_ref()
                .expect("private")
                .withholds_captures()
        );
        assert!(engine_of(&page).wrapped().is_none());
        assert!(!webview::paint::share_capable());
        assert!(!webview::paint::share_watched());
        drop(retained);

        let isolated = TestEngine::new();
        let person =
            tilo_webview::PageActor::handle(&tilo_actions::ActionInvoker::person("ada").acting.by);
        page.borrow_mut().replace(PageSession::new_private_for(
            isolated.clone(),
            root(),
            person.clone(),
        ));
        assert!(
            ask_with_picker(
                &page,
                visit,
                None,
                None,
                person.clone(),
                true,
                PageAccess::Operate
            )
            .is_ok()
        );
        assert!(isolated.holds_departures());
        assert!(
            ask_with_picker(
                &page,
                private,
                None,
                None,
                person,
                true,
                PageAccess::Operate
            )
            .is_ok()
        );
        assert!(page.borrow().as_ref().expect("kept").withholds_captures());
        assert!(!webview::paint::share_capable());
    }

    /// Opens no account, and says so if it is asked.
    struct Refused;
    impl AccountProfiles for Refused {
        fn open(
            &self,
            _session: tilo_webview::sessions::SessionCookies,
        ) -> Result<tilo_page_engine::Arrived, String> {
            Err("asked to open an account".to_owned())
        }
        fn forget(&self, account: &str) -> Result<(), String> {
            Err(format!("asked to delete the profile of {account}"))
        }
        fn keep_only(&self, accounts: &[String]) {
            panic!("asked to keep only {accounts:?}")
        }
    }

    /// A page that opens one of the person's website accounts starts on a placeholder while the
    /// account is on its way, never on the person's own profile, and says why when the account
    /// does not come: a window with no connection to the daemon has no vault to ask for it, and
    /// its host is never asked to open one. A window whose host opens none refuses at once.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn an_account_page_waits_for_its_account_and_says_why_it_did_not_come() {
        let accounts: std::sync::Arc<dyn AccountProfiles> = std::sync::Arc::new(Refused);
        let page = Page::default();
        let Ok(Asked::Answered(answer)) = owner_asks(
            &page,
            r#"{"op":"account","account":"slack-1"}"#,
            Some(&accounts),
        ) else {
            panic!("the window answers at once");
        };
        assert_eq!(answer, codec::accepted());
        assert!(
            !page
                .borrow()
                .as_ref()
                .expect("the page started")
                .is_private(),
            "an account's page is no visitor's"
        );
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        let said = loop {
            if let Some(note) = notes(&page).into_iter().next() {
                break serde_json::from_str::<serde_json::Value>(&note).expect("JSON");
            }
            assert!(
                std::time::Instant::now() < deadline,
                "the page said nothing of its account"
            );
            std::thread::yield_now();
        };
        assert_eq!(said["note"], "account");
        assert_eq!(said["open"], false);
        assert_eq!(
            said["message"],
            crate::page_vault::NO_DAEMON,
            "the vault was asked, not the host"
        );

        let page = Page::default();
        assert_eq!(
            owner_asks(&page, r#"{"op":"account","account":"slack-1"}"#, None).err(),
            Some(NO_ACCOUNTS.to_owned())
        );
    }

    #[test]
    fn a_chosen_package_is_read_from_the_content_store_by_its_address() {
        let store = tilo_content::ContentStore::memory();
        let hash = store.put(b"a package").expect("kept");
        let file = format!("tilo-blob://{hash}");
        assert_eq!(
            read_package(|hash| store.read(hash), &file).expect("the package"),
            b"a package"
        );
        assert!(
            read_package(|hash| store.read(hash), "/home/ada/reader.crx").is_err(),
            "a host path names no content"
        );
        assert!(
            read_package(|_| None, &file).is_err(),
            "a package this device does not hold is missing"
        );
    }

    /// The navigation `page` asked for as `request`, waited on: the action the window holds
    /// until the page commits it, so the app's next action acts on the page it went to.
    fn navigation(page: &Page, request: &str) -> u32 {
        match owner_asks(page, request, None) {
            Ok(Asked::Waiting(action)) => action,
            Ok(Asked::Answered(answer)) => panic!(
                "a navigation answers only once the page commits it, not at once with {answer}"
            ),
            Err(why) => panic!("a navigation could not be asked: {why}"),
        }
    }

    /// A navigation answers when the page commits it, never when the engine was handed it: an
    /// app that reads the page straight after going somewhere reads the page it went to, so no
    /// read can run against a document the navigation already tore down.
    #[test]
    fn a_navigation_answers_when_the_page_commits_it() {
        let engine = TestEngine::new();
        engine.hold_navigation_outcomes();
        let shared: SharedEngine = engine.clone();
        let page: Page = Rc::new(RefCell::new(Some(PageSession::new(shared))));

        let action = navigation(&page, r#"{"op":"navigate","url":"https://second.test/"}"#);
        assert!(
            answers(&page).is_empty(),
            "the app was answered before its page committed the navigation"
        );
        assert!(
            page.borrow().as_ref().expect("kept").waiting_for(action),
            "the navigation gave up waiting for its page"
        );

        // The page commits: whose document is here now, and the answer the app waited on.
        engine.release_navigation(action);
        let answered = answers(&page);
        assert_eq!(answered.len(), 1, "one navigation answers once");
        let (answered_action, answer) = &answered[0];
        assert_eq!(*answered_action, action);
        let answer: serde_json::Value = serde_json::from_str(answer).expect("JSON");
        assert_eq!(answer["ok"], true, "{answer}");
        assert_eq!(answer["url"], "https://second.test/", "{answer}");
    }

    /// A navigation the engine cannot carry out answers the person with what went wrong instead
    /// of leaving the action waiting for good.
    #[test]
    fn a_navigation_that_fails_answers_with_what_went_wrong() {
        let engine = TestEngine::new();
        engine.fail_address("https://gone.test/", "The site could not be reached");
        let shared: SharedEngine = engine;
        let page: Page = Rc::new(RefCell::new(Some(PageSession::new(shared))));

        let action = navigation(&page, r#"{"op":"navigate","url":"https://gone.test/"}"#);
        let answered = answers(&page);
        assert_eq!(answered.len(), 1, "a failed navigation answers");
        assert_eq!(answered[0].0, action);
        let answer: serde_json::Value = serde_json::from_str(&answered[0].1).expect("JSON");
        assert_eq!(answer["ok"], false, "{answer}");
        assert_eq!(
            answer["message"], "The site could not be reached",
            "{answer}"
        );
        let mut page = page.borrow_mut();
        let session = page.as_mut().expect("the failed page");
        assert!(
            std::iter::from_fn(|| session.next_event()).any(|event| matches!(
                event,
                WebViewEvent::LoadFailed { uri, error }
                    if uri == "https://gone.test/" && error == "The site could not be reached"
            )),
            "the view also hears the page's load failure"
        );
    }

    /// A navigation to another place in the document the page is on commits no load: it answers
    /// at once, and a read after it reads that same document.
    #[test]
    fn a_navigation_within_the_shown_document_waits_on_no_load() {
        let engine = TestEngine::new();
        let shared: SharedEngine = engine.clone();
        let page: Page = Rc::new(RefCell::new(Some(PageSession::new(shared))));
        engine.push_event(WebViewEvent::UriChanged("https://page.test/one".to_owned()));
        // The window reads the page's events each frame, so it knows the address it shows.
        let _ = answers(&page);

        let action = navigation(
            &page,
            r#"{"op":"navigate","url":"https://page.test/one#two"}"#,
        );
        let answered = answers(&page);
        assert_eq!(
            answered.len(),
            1,
            "a same-document navigation waits on no load"
        );
        assert_eq!(answered[0].0, action);
        let answer: serde_json::Value = serde_json::from_str(&answered[0].1).expect("JSON");
        assert_eq!(answer["ok"], true, "{answer}");
        assert!(
            engine.commands().iter().any(|command| {
                matches!(
                    command,
                    WebViewCommand::Navigate(url) if url.as_str() == "https://page.test/one#two"
                )
            }),
            "the page was sent to the new place in its own document"
        );
    }

    #[test]
    fn a_navigation_gesture_and_history_entry_protect_the_same_page_reads() {
        use tilo_ui_base::{gesture::NavDirection, widget::Widget};
        use tilo_webview::NavigationCommand;

        let engine = TestEngine::new();
        let page: Page = Rc::new(RefCell::new(Some(PageSession::new(engine.clone()))));
        let mut view =
            tilo_ui_model::widget::WebView::new(engine.clone()).with_page(Some(page.clone()));
        for section in ["weather", "sports"] {
            view.open_at(Some(format!("https://paper.example.test/{section}")));
            assert!(answers(&page).is_empty());
        }
        engine.hold_navigation_outcomes();
        let inspect = || {
            let actor = tilo_webview::PageActor::listed("reader");
            let Ok(Asked::Waiting(read)) = ask_with_picker(
                &page,
                r#"{"op":"outline"}"#,
                None,
                None,
                actor,
                false,
                PageAccess::Inspect,
            ) else {
                panic!("the reader can ask for an outline")
            };
            let replies = answers(&page);
            assert_eq!(replies.len(), 1);
            assert_eq!(replies[0].0, read);
            serde_json::from_str::<serde_json::Value>(&replies[0].1).unwrap()
        };
        assert!(view.on_nav_gesture(NavDirection::Back, &(), &()));
        let settle = |expected, section: &str| {
            let commands = engine.commands();
            let Some(WebViewCommand::ScopedNavigation {
                request_id,
                command,
            }) = commands.last()
            else {
                panic!("history needs its own outcome")
            };
            assert_eq!(command, &expected);
            assert_eq!(inspect()["ok"], false);
            engine.release_navigation(*request_id);
            let fresh = inspect();
            assert_eq!(fresh["ok"], true);
            assert_eq!(
                fresh["url"],
                format!("https://paper.example.test/{section}")
            );
        };
        settle(NavigationCommand::Back, "weather");
        assert!(owner_asks(&page, r#"{"op":"history","direction":"forward"}"#, None).is_ok());
        assert!(answers(&page).is_empty());
        assert!(owner_asks(&page, r#"{"op":"history_entry","entry":2}"#, None).is_ok());
        settle(
            NavigationCommand::HistoryEntry {
                history_request_id: 1,
                id: 2,
            },
            "sports",
        );
        assert!(owner_asks(&page, r#"{"op":"history_entry","entry":0}"#, None).is_err());
        assert_eq!(inspect()["ok"], true);

        let replacement = TestEngine::new();
        page.borrow_mut()
            .replace(PageSession::new(replacement.clone()));
        assert!(!view.on_nav_gesture(NavDirection::Forward, &(), &()));
        assert!(replacement.commands().is_empty());
    }

    // Hold the view's command before dispatch. The old renderer can still answer.
    struct QueuedView {
        engine: std::sync::Arc<TestEngine>,
        commands: std::sync::Mutex<Vec<WebViewCommand>>,
    }
    impl tilo_webview::WebViewEngine for QueuedView {
        fn send(&self, command: WebViewCommand) {
            if matches!(
                command,
                WebViewCommand::Navigate(_) | WebViewCommand::ScopedNavigation { .. }
            ) {
                self.commands.lock().unwrap().push(command);
            } else {
                self.engine.send(command);
            }
        }
        fn navigate_owned(
            &self,
            request_id: u32,
            command: tilo_webview::NavigationCommand,
        ) -> Result<(), String> {
            self.send(WebViewCommand::ScopedNavigation {
                request_id,
                command,
            });
            Ok(())
        }
        fn frames(&self) -> tilo_webview::FrameSlot {
            self.engine.frames()
        }
        fn drain_events(&self) -> Vec<WebViewEvent> {
            self.engine.drain_events()
        }
    }

    #[test]
    fn view_navigation_waits_for_its_own_destination_before_inspection() {
        use std::sync::{Arc, Mutex};
        use tilo_webview::{NavigationCommand, WebViewEngine};

        let engine = TestEngine::new();
        let queued = Arc::new(QueuedView {
            engine: engine.clone(),
            commands: Mutex::default(),
        });
        let page: Page = Rc::new(RefCell::new(Some(PageSession::new(queued.clone()))));
        let attach =
            || tilo_ui_model::widget::WebView::new(queued.clone()).with_page(Some(page.clone()));
        let mut view = attach();
        let local = "https://paper.example.test/local";
        let sports = "https://paper.example.test/sports";
        let final_url = "https://paper.example.test/results";
        let inspect = || {
            let Ok(Asked::Waiting(read)) = ask_with_picker(
                &page,
                r#"{"op":"outline"}"#,
                None,
                None,
                tilo_webview::PageActor::listed("reader"),
                false,
                PageAccess::Inspect,
            ) else {
                panic!("the reader can ask for an outline")
            };
            let replies = answers(&page);
            assert_eq!(replies.len(), 1);
            assert_eq!(replies[0].0, read);
            serde_json::from_str::<serde_json::Value>(&replies[0].1).unwrap()
        };
        engine.send(WebViewCommand::Navigate(local.into()));
        assert_eq!(inspect()["url"], local);
        let before = engine.commands().len();
        view.open_at(Some(sports.into()));
        let early = inspect();
        assert_eq!(
            early["ok"], false,
            "the view still read the previous article: {early}"
        );
        assert_eq!(engine.commands().len(), before);
        let id = match queued.commands.lock().unwrap().as_slice() {
            [
                WebViewCommand::ScopedNavigation {
                    request_id,
                    command: NavigationCommand::Navigate { url },
                },
            ] if url == sports => *request_id,
            _ => panic!("the view needs a single owned navigation"),
        };
        let finish = |request_id, uri: &str| {
            engine.push_event(WebViewEvent::NavigationOutcome {
                request_id,
                uri: uri.into(),
                error: None,
            });
        };
        engine.send(WebViewCommand::Navigate(sports.into()));
        finish(id + 100, sports);
        assert_eq!(inspect()["ok"], false);
        engine.send(WebViewCommand::Navigate(final_url.into()));
        assert_eq!(inspect()["ok"], false);
        finish(id, final_url);
        assert_eq!(inspect()["url"], final_url);
        drop(view);
        let mut again = attach();
        again.open_at(Some(final_url.into()));
        assert_eq!(queued.commands.lock().unwrap().len(), 1);
        assert_eq!(inspect()["url"], final_url);

        // A link followed within the page has no view command to acknowledge.
        // Deliver its address before its load finishes, across a new attachment.
        engine.send(WebViewCommand::Navigate(local.into()));
        let events = engine.drain_events();
        assert!(matches!(events.first(), Some(WebViewEvent::UriChanged(uri)) if uri == local));
        engine.push_event(WebViewEvent::UriChanged(local.into()));
        let mut linked = attach();
        linked.open_at(Some(local.into()));
        assert_eq!(queued.commands.lock().unwrap().len(), 1);
        assert_eq!(inspect()["ok"], false);
        engine.push_event(WebViewEvent::LoadFinishedAt { uri: local.into() });
        assert_eq!(inspect()["url"], local);
    }

    #[test]
    fn a_retained_view_switches_profiles_and_does_not_repeat_a_committed_navigation() {
        let ordinary = TestEngine::new();
        let page: Page = Rc::new(RefCell::new(Some(PageSession::new(ordinary.clone()))));
        let mut view =
            tilo_ui_model::widget::WebView::new(ordinary.clone()).with_page(Some(Rc::clone(&page)));
        let url = "https://example.test/read";
        let _ = navigation(
            &page,
            r#"{"op":"navigate","url":"https://example.test/read"}"#,
        );
        assert_eq!(answers(&page).len(), 1);
        let before = ordinary.commands().len();
        view.open_at(Some(url.to_owned()));
        assert_eq!(
            ordinary.commands().len(),
            before,
            "the page was already there"
        );

        // A new view of the same page record must not re-navigate it either.
        let mut again =
            tilo_ui_model::widget::WebView::new(ordinary.clone()).with_page(Some(Rc::clone(&page)));
        again.open_at(Some(url.to_owned()));
        assert_eq!(ordinary.commands().len(), before);

        // A late private request replaces even a live ordinary profile and fails closed
        // when this test machine has no Chromium installed.
        let _ = owner_asks(&page, r#"{"op":"private"}"#, None);
        let private = engine_of(&page);
        assert!(page.borrow().as_ref().expect("page").withholds_captures());
        view.open_at(None);
        assert!(std::sync::Arc::ptr_eq(view.engine(), &private));
        assert!(
            private.wrapped().is_none(),
            "a private window offers no page"
        );
        assert_eq!(ordinary.current_uri().as_deref(), Some(url));
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn an_account_link_opens_once_on_its_own_profile_when_the_engine_arrives() {
        let link = "https://app.example.test/read";
        // The page may arrive before or after the first view, and a window opened
        // by an older app can learn the link from the view alone.
        for (request, before) in [
            (
                r#"{"op":"account","account":"app-1","url":"https://app.example.test/read"}"#,
                false,
            ),
            (r#"{"op":"account","account":"app-1"}"#, true),
        ] {
            let codec::Ask::Account { url, .. } = codec::decode(request).expect("an account")
            else {
                panic!("this is the account's first address");
            };
            let window = ui::hosted_window::HostedWindow::new();
            let _scope = ui::window_toolbar::enter(Some(&window));
            let (send, arriving) = std::sync::mpsc::channel();
            let placeholder = TestEngine::new();
            let page: Page = Rc::new(RefCell::new(Some(PageSession::new_arriving_with(
                placeholder.clone(),
                arriving,
                url,
                display_account,
            ))));
            let mut view = tilo_ui_model::widget::WebView::new(placeholder.clone())
                .with_page(Some(Rc::clone(&page)));
            if before {
                view.open_at(Some(link.to_owned()));
            }
            assert!(placeholder.current_uri().is_none());
            assert!(!webview::paint::share_capable());

            let account = TestEngine::new();
            send.send(Ok(Arrived {
                engine: account.clone(),
                url: "https://app.example.test/home".to_owned(),
                held: Box::new(()),
            }))
            .expect("the window still holds the page");
            assert!(answers(&page).is_empty());
            view.open_at(Some(link.to_owned()));
            let engine = engine_of(&page);
            assert!(std::sync::Arc::ptr_eq(view.engine(), &engine));
            assert!(webview::paint::share_capable());
            assert_eq!(account.current_uri().as_deref(), Some(link));
            let opened = account
                .commands()
                .into_iter()
                .filter(|command| matches!(command, WebViewCommand::Navigate(_)))
                .count();
            assert_eq!(opened, 1);
        }
    }
}
