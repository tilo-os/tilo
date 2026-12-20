//! The page a window shows, one request at a time, with no UI of its own.
//!
//! A window holds one engine and one [`PageSession`]: the session asks the engine to do what the
//! page's actions say (`PageRequest`), keeps the answers until the frame that carries them back
//! to whoever asked, and takes every other event the engine reports into a queue the view
//! reads. The engine's events have one reader — this session — so a page's navigation and its
//! answers never take each other's.

pub mod codec;

mod accounts;
mod asks;
mod downloads;
mod logins;
pub mod omnibox;
mod prompts;
mod sign_ins;

pub use accounts::{Arrived, Arriving, WebsiteAccount};
pub use asks::{Asks, ExtensionButton, ExtensionNotice, Menu};
pub use downloads::{PendingSave, SaveResult};
pub use logins::{Answered, LoginAsk, LoginInvocation, LoginVault, VaultLogin};
pub use omnibox::Addressed;
pub use prompts::{Prompt, PromptChange, PromptKey, PromptKind, Prompts};

use std::collections::{BTreeSet, HashMap, VecDeque};
use std::rc::Rc;
use std::sync::{Arc, Weak, mpsc};

use logins::VaultAnswer;

use tilo_webview::{
    ExtensionSidePanelChange, FileChooser, NavigationCommand, PageActor, PageFailure,
    PageNavigation, PageReply, PageRequest, PageResourceNote, SharedEngine, WebViewCommand,
    WebViewEvent,
};

/// The most sign-ins loaded out of sight at once: the pages of an extension's sign-in a private
/// window shows nobody.
const QUIET_SIGN_INS: usize = 4;

/// What the page shown beside the window's own is: whose page it is, where it shows, and what
/// for.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PanelInfo {
    /// `side` for an extension's side panel, `sign-in` for the page it asked the person to sign
    /// in on, `popup` for a page a script opened in a window the site sized.
    pub kind: String,
    /// The engine's identifier of the extension whose page it is.
    pub id: String,
    /// The address the page shows.
    pub url: String,
    /// Whether the person is shown it: a sign-in they may not be asked on loads out of sight.
    pub interactive: bool,
}

/// An extension's page beside the window's page (`chrome.sidePanel`), or the sign-in page it
/// asked the person to sign in on: a page of its own, in a second engine of the window's, so
/// the page the person browsed stays where it is.
struct PanelPage {
    engine: SharedEngine,
    info: PanelInfo,
}

/// Being private is a property of the window even if starting a disposable profile failed.
/// A failed window must never be treated as one of the person's signed-in windows.
enum PrivateProfile {
    Open(std::path::PathBuf),
    Visitor(std::path::PathBuf),
    Unavailable,
}

/// The identity of a picture the main view painted. Only a verified pause
/// holds the renderer's allocation across the replacement's first resize.
struct Drawing {
    pixels: Weak<Vec<u8>>,
    paused: Option<tilo_webview::Frame>,
}

/// After the view requests a new document, neither a visual event nor a
/// failed load proves that the old renderer has been replaced.
#[derive(Clone, Copy, PartialEq, Eq)]
enum ViewLoad {
    Idle,
    Waiting(u32),
    Interrupted,
}

/// One app window's page: its engine, the actions waiting for an answer, and the events its
/// view shows.
pub struct PageSession {
    engine: SharedEngine,
    drawn: Option<Drawing>,
    /// The replacement view has yet to paint the document at its own size.
    awaiting_paint: bool,
    /// Commands answered immediately can produce a note much later. The
    /// engine echoes the binding that asked, even after the app reconnects.
    binding: u32,
    /// The engine checks a chosen entry against the snapshot it published.
    history_snapshot: u32,
    /// The id of the last page action asked about.
    next: u32,
    /// The actions whose answers have not come.
    waiting: BTreeSet<u32>,
    /// Named callers' reads of this document, until handed back to the window.
    document_reads: BTreeSet<u32>,
    /// Every admitted navigation until its own terminal outcome. Only app actions
    /// also have a waiting caller. History and reload have no target address yet.
    navigating: HashMap<u32, String>,
    view_load: ViewLoad,
    /// The address the page showed last: a navigation within the document it is on commits
    /// no new document, so it has nothing to wait for.
    shown: String,
    /// The address the view last asked for, also while an account's engine is starting.
    /// This follows the page when the window rebuilds the view.
    view_address: Option<String>,
    /// The document at `shown` is still available. A failure leaves the address in
    /// the window for retry, but it must disappear from the person's other devices.
    available: bool,
    /// The answers that came and wait to be carried to whoever asked.
    answers: Vec<(u32, Result<PageReply, PageFailure>)>,
    /// The engine's other events, in the order they came, for the view to show.
    events: VecDeque<WebViewEvent>,
    /// What the page waits on and last reported of itself, as its overlays and the app's records
    /// read it: a dialog, a sign-in, a permission, a held request, its context menu.
    asks: Asks,
    /// What the page waits on a person's yes for, as the window raises and withdraws it.
    prompts: Prompts,
    /// The page's file choosers a person's click opened, waiting for the host's picker: the
    /// window answers each and the page is never left waiting on one.
    choosers: Vec<FileChooser>,
    /// What the page says of itself that the app's own record carries (a download saved, the
    /// pages it can go to), for the window to hand the app as its calls: the record moves while
    /// the person looks.
    notes: Vec<String>,
    /// The number this window keeps a download's request under ([`tilo_engine_loader::kept`]),
    /// so what it never handed over goes when it closes.
    keeper: u64,
    /// The downloads the person retries, waiting on what a request for their address carries
    /// from this page now: the job each ended as, by the number the engine was asked under.
    again: HashMap<u32, String>,
    /// The engine's number for the next download asked again.
    again_next: u32,
    /// What the window last told the app of each download an extension started, which the
    /// engine saves: its state, and how far it came in tenths.
    extension_downloads: HashMap<u32, (String, u64)>,
    /// Transfers using the person's picker, bound to this page and its engine.
    downloads: downloads::Transfers,
    /// The engine's number for the next ask about the video the page shows.
    media_next: u64,
    /// Only this document's logins and pending requests, across the engine and the vault.
    logins: logins::Logins,
    /// The workspace's vault, which keeps the page's logins: none in a private window.
    vault: Option<Rc<dyn LoginVault>>,
    /// What the vault answered, from whichever thread it answered on.
    vault_answers: (mpsc::Sender<VaultAnswer>, mpsc::Receiver<VaultAnswer>),
    /// Profile-wide account and website sign-in calls still waiting on the vault.
    vault_pending: usize,
    /// A private page's disposable root, which this session's engine started on and which goes
    /// when the session does: nothing a private window read or signed in to is kept.
    private_profile: Option<PrivateProfile>,
    /// Only the authenticated local actor who opened a private profile can
    /// operate its page. None means the engine accepts no such requests.
    private_owner: Option<PageActor>,
    /// The page an extension showed beside this one, or the one it asked the person to sign in
    /// on: the window's second engine, and what it shows.
    panel: Option<PanelPage>,
    /// Sign-ins an extension may not ask the person about, loading out of sight: their pages go
    /// once the engine closes them, and nothing of them is shown.
    quiet_sign_ins: Vec<SharedEngine>,
    /// What the person types after an extension's keyword in the address, and what the extension
    /// says of it.
    omnibox: omnibox::Omnibox,
    /// The sites the person brought their sign-ins of, opening in this page's profile.
    sign_ins: Option<sign_ins::SignIns>,
    /// The website account's engine this page waits on, while its window's host opens the
    /// account's own profile ([`Self::new_arriving`]).
    arriving: Option<accounts::Opening>,
    /// What keeps the website account's profile this page shows, once its engine arrived: it
    /// goes with the page.
    account: Option<Box<dyn std::any::Any + Send>>,
}

impl PageSession {
    #[must_use]
    pub fn new(engine: SharedEngine) -> Self {
        Self {
            engine,
            drawn: None,
            awaiting_paint: false,
            binding: 1,
            history_snapshot: 1,
            next: 0,
            waiting: BTreeSet::new(),
            document_reads: BTreeSet::new(),
            navigating: HashMap::new(),
            view_load: ViewLoad::Idle,
            shown: String::new(),
            view_address: None,
            available: false,
            answers: Vec::new(),
            events: VecDeque::new(),
            asks: Asks::default(),
            prompts: Prompts::default(),
            choosers: Vec::new(),
            notes: Vec::new(),
            keeper: tilo_engine_loader::kept::owner(),
            again: HashMap::new(),
            again_next: 0,
            extension_downloads: HashMap::new(),
            downloads: downloads::Transfers::default(),
            media_next: 0,
            logins: logins::Logins::default(),
            vault: None,
            vault_answers: mpsc::channel(),
            vault_pending: 0,
            private_profile: None,
            private_owner: None,
            panel: None,
            quiet_sign_ins: Vec::new(),
            omnibox: omnibox::Omnibox::default(),
            sign_ins: None,
            arriving: None,
            account: None,
        }
    }

    /// The page of a window opened private: `engine` is already started on `root`, a fresh
    /// profile that holds nothing the person signed in to, and this session removes it when the
    /// window closes.
    #[must_use]
    pub fn new_private(engine: SharedEngine, root: std::path::PathBuf) -> Self {
        Self::new_private_for(engine, root, None)
    }

    /// A private window bound to the owner the app host authenticated at open.
    #[must_use]
    pub fn new_private_for(
        engine: SharedEngine,
        root: std::path::PathBuf,
        owner: Option<PageActor>,
    ) -> Self {
        let mut session = Self::new(engine);
        session.private_profile = Some(PrivateProfile::Open(root));
        session.private_owner = owner;
        session
    }

    /// A page an agent visits on a disposable profile. Like a private page it has no vault.
    /// Unlike a person's private window the owner may review what the agent is doing.
    #[must_use]
    pub fn new_visitor(engine: SharedEngine, root: std::path::PathBuf) -> Self {
        engine.hold_departures();
        let mut session = Self::new(engine);
        session.private_profile = Some(PrivateProfile::Visitor(root));
        session
    }

    /// A user's private window is excluded from captures and live shares, including its
    /// failure screen if no isolated profile was available.
    #[must_use]
    pub fn withholds_captures(&self) -> bool {
        matches!(
            self.private_profile,
            Some(PrivateProfile::Open(_) | PrivateProfile::Unavailable)
        )
    }

    /// Check the live profile, even if a caller names an ordinary page.
    /// Visitor profiles are disposable but can still be operated by agents.
    #[must_use]
    pub fn allows_page_call(&self, actor: Option<&PageActor>) -> bool {
        !self.withholds_captures()
            || self
                .private_owner
                .as_ref()
                .is_some_and(|owner| Some(owner) == actor)
    }

    /// A private window whose profile could not be created. The reason reaches the view and
    /// page actions through the usual engine failure path, and the window still has no vault.
    #[must_use]
    pub fn unavailable_private(why: String) -> Self {
        let mut session = Self::new(tilo_webview::chromium::UnavailableEngine::new(why));
        session.private_profile = Some(PrivateProfile::Unavailable);
        session
    }

    /// Whether this page is private: nothing it reads or signs in to is kept, and its history is
    /// kept nowhere.
    #[must_use]
    pub fn is_private(&self) -> bool {
        self.private_profile.is_some()
    }

    /// Keep this page's logins in `vault`. A private page keeps none and is offered none.
    pub fn set_vault(&mut self, vault: Rc<dyn LoginVault>) {
        if !self.is_private() {
            self.vault = Some(vault);
        }
    }

    /// The engine this window shows its page with.
    #[must_use]
    pub fn engine(&self) -> &SharedEngine {
        &self.engine
    }

    /// Whether the local view's address is already on screen. Applying the address
    /// reported by the engine should not make it load the page again.
    #[must_use]
    pub fn shows_address(&self, address: &str) -> bool {
        self.shown == address
    }

    /// Apply the view's initial address once. An address reported back by the same page,
    /// or already on the way, must not cause an extra navigation or lose the scroll position.
    /// A website account opens the requested document when its own engine arrives.
    pub fn open_at(&mut self, address: String) {
        if address.is_empty() || self.view_address.as_ref() == Some(&address) {
            return;
        }
        // A link followed inside the document may already have changed the
        // address. Reattaching its view must not send it there a second time.
        if self.ordinary_page() {
            self.poll();
        }
        if !self.arriving()
            && !self.shows_address(&address)
            && !self.navigating.values().any(|target| target == &address)
            && let Err(error) = self.try_command(WebViewCommand::Navigate(address.clone()))
        {
            self.events.push_back(WebViewEvent::LoadFailed {
                uri: address.clone(),
                error,
            });
        }
        self.view_address = Some(address);
    }

    /// The main document a view may offer to continue on another of the person's devices.
    /// Only a window on the ordinary profile participates. An app's pending navigation and
    /// a sign-in it shows beside the page are never the document to offer.
    #[must_use]
    pub fn continuable_address(&self) -> Option<&str> {
        (self.available
            && !self.is_private()
            && self.arriving.is_none()
            && self.account.is_none()
            && self.panel.is_none()
            && self.navigating.is_empty()
            && self.view_load == ViewLoad::Idle
            && !self.shown.is_empty())
        .then_some(self.shown.as_str())
    }

    /// Can this ordinary page stay in its window when the instance serving the same
    /// document changes? The window verifies the document and its owner independently.
    /// A permission or download the app already heard about can still be waiting on it.
    #[must_use]
    pub fn can_resume(&self, address: &str) -> bool {
        self.continuable_address() == Some(address)
            && !self.pending_work()
            && !self.asks.loading
            && self.asks.dialog.is_none()
            && self.asks.menu.is_none()
            && !self.prompts.pending()
            && !self.downloads.pending()
            && self.again.is_empty()
            && self.quiet_sign_ins.is_empty()
            && self.omnibox.state().is_none()
    }

    /// Finish a verified handover. Keep the live engine and its request counters.
    /// Only the old view may consume its events or redeem what its calls left behind.
    /// Check again after reading what arrived while the replacement was opening.
    /// If the new instance cannot be acknowledged, leave the old session intact.
    #[must_use]
    pub fn resume(&mut self, address: &str, acknowledge: impl FnOnce() -> bool) -> bool {
        if !self.can_resume(address) {
            return false;
        }
        // Chromium carries a positive signed integer. Never reuse a binding.
        let Some(next) = self
            .binding
            .checked_add(1)
            .filter(|id| i32::try_from(*id).is_ok())
        else {
            return false;
        };
        self.poll();
        if !self.can_resume(address) || !acknowledge() {
            return false;
        }
        self.binding = next;
        self.awaiting_paint = true;
        self.events.clear();
        // The same document still shows its forms, login choices and any
        // capture. Keep its identity and reset guard until it really changes,
        // including a reload at the same URL. No pending vault call can pass
        // can_resume, and no old reply can reach the new connection.
        self.vault_answers = mpsc::channel();
        self.vault = None;
        tilo_engine_loader::kept::forget(self.keeper);
        self.keeper = tilo_engine_loader::kept::owner();
        true
    }

    /// A pending read and a reply already in this batch can both describe the
    /// retired document, including on a reload of the very same address.
    fn retire_drawing(&mut self) {
        self.drawn = None;
        if self.document_reads.is_empty() {
            return;
        }
        let stale = || PageFailure::new("refused", "The page changed before the read finished");
        for (id, answer) in &mut self.answers {
            if self.document_reads.remove(id) && answer.is_ok() {
                *answer = Err(stale());
            }
        }
        for id in std::mem::take(&mut self.document_reads) {
            self.cancel(id);
            self.answers.push((id, Err(stale())));
        }
    }

    /// The main view calls this for a fitting picture drawn into its scene,
    /// never for a proposed frame or a measurement.
    pub fn painted(&mut self, frame: &tilo_webview::Frame) {
        self.awaiting_paint = false;
        self.drawn =
            (self.continuable_address().is_some() && !self.asks.loading).then(|| Drawing {
                pixels: Arc::downgrade(&frame.rgba),
                paused: None,
            });
    }

    /// Whether this is the exact frame the person saw in the ordinary view.
    #[must_use]
    pub fn showed_frame(&self, frame: &tilo_webview::Frame) -> bool {
        self.drawn.as_ref().is_some_and(|seen| {
            std::ptr::eq(seen.pixels.as_ptr(), Arc::as_ptr(&frame.rgba))
                && self.continuable_address().is_some()
                && !self.asks.loading
        })
    }

    /// The window has checked the document, its owner and its profile and
    /// wants to keep exactly the picture it is showing through an outage.
    pub fn pause_picture(&mut self, frame: &tilo_webview::Frame) -> bool {
        if self.showed_frame(frame)
            && let Some(drawing) = &mut self.drawn
        {
            drawing.paused = Some(frame.clone());
            return true;
        }
        false
    }

    /// Never substitute an intermediate or unseen frame at the old size.
    #[must_use]
    pub fn paused_picture(&self) -> Option<&tilo_webview::Frame> {
        let frame = self.drawn.as_ref()?.paused.as_ref()?;
        (self.awaiting_paint && self.showed_frame(frame)).then_some(frame)
    }

    /// Input must wait for the first live paint after the window returns.
    #[must_use]
    pub fn awaiting_paint(&self) -> bool {
        self.awaiting_paint
    }

    /// Send a command admitted by the window that answers the app immediately.
    /// Later replies naming an earlier binding cannot run actions in this one.
    pub fn command(&mut self, command: WebViewCommand) {
        if let Err(error) = self.try_command(command) {
            self.events.push_back(WebViewEvent::LoadFailed {
                uri: self.shown.clone(),
                error,
            });
        }
    }

    /// An immediate command can still fail admission. Once queued, ordinary
    /// history and reload must fence reads even before the first engine event.
    ///
    /// # Errors
    /// The engine could not reserve the navigation or enqueue its command.
    pub fn try_command(&mut self, mut command: WebViewCommand) -> Result<(), String> {
        match &mut command {
            WebViewCommand::PrintToPdf { request_id }
            | WebViewCommand::ExtensionList { request_id }
            | WebViewCommand::ExtensionInstall { request_id, .. }
            | WebViewCommand::ExtensionInstallStore { request_id, .. }
            | WebViewCommand::ExtensionEnable { request_id, .. }
            | WebViewCommand::ExtensionRemove { request_id, .. }
            | WebViewCommand::ExtensionUpdateCheck { request_id }
            | WebViewCommand::RequestSiteStatus { request_id, .. }
            | WebViewCommand::SiteAction { request_id, .. }
            | WebViewCommand::RequestNavigationHistory { request_id, .. } => {
                *request_id = self.binding;
            }
            WebViewCommand::NavigateToHistoryEntry { request_id, .. } => {
                *request_id = self.history_snapshot;
            }
            _ => {}
        }
        let navigation = match &command {
            WebViewCommand::Navigate(url) => {
                self.available = false;
                if self.ordinary_page() {
                    self.view_load = ViewLoad::Interrupted;
                }
                NavigationCommand::Navigate { url: url.clone() }
            }
            WebViewCommand::NavigateToHistoryEntry { request_id, id } => {
                NavigationCommand::HistoryEntry {
                    history_request_id: *request_id,
                    id: *id,
                }
            }
            WebViewCommand::GoBack => NavigationCommand::Back,
            WebViewCommand::GoForward => NavigationCommand::Forward,
            WebViewCommand::Reload => NavigationCommand::Reload,
            _ => {
                self.engine.send(command);
                return Ok(());
            }
        };
        self.retire_drawing();
        self.reset_logins();
        // Keep the wider visual URL range. A visual-only load has no
        // receipt, so it cannot reopen inspection by itself.
        if !self.ordinary_page()
            || matches!(&navigation, NavigationCommand::Navigate { url }
                if url.len() > NavigationCommand::MAX_URL_BYTES)
        {
            self.engine.send(command);
            return Ok(());
        }
        self.next = self.next.wrapping_add(1);
        self.start_navigation(self.next, navigation)
    }

    fn start_navigation(&mut self, id: u32, navigation: NavigationCommand) -> Result<(), String> {
        let address = match &navigation {
            NavigationCommand::Navigate { url } => url.clone(),
            _ => String::new(),
        };
        self.engine.navigate_owned(id, navigation)?;
        if self.view_load != ViewLoad::Idle {
            self.view_load = ViewLoad::Waiting(id);
        }
        self.navigating.insert(id, address);
        Ok(())
    }

    fn ordinary_page(&self) -> bool {
        !self.is_private() && !self.arriving() && self.account.is_none()
    }

    /// Every incoming engine action, including a navigation, has its own
    /// answer even when the active profile refuses it before dispatch.
    fn start_page_call(&mut self, actor: Option<&PageActor>) -> bool {
        self.next = self.next.wrapping_add(1);
        if !self.allows_page_call(actor) {
            self.answers.push((
                self.next,
                Err(PageFailure::new("refused", "This page is private")),
            ));
            return false;
        }
        self.waiting.insert(self.next);
        true
    }

    /// Ask the page to do something as `actor` (`None` for the one unnamed actor a window has
    /// always had), and answer its id: the answer comes in [`Self::poll`] and [`Self::answers`].
    pub fn ask(&mut self, actor: Option<PageActor>, request: PageRequest) -> u32 {
        // Tab logs and waits can span navigations. An operation can itself
        // navigate, and its caller still needs the original outcome.
        let document_read = actor.is_some()
            && self.ordinary_page()
            && request.only_observes()
            && !matches!(
                request,
                PageRequest::Log { .. }
                    | PageRequest::Network { .. }
                    | PageRequest::Console { .. }
                    | PageRequest::Settle { .. }
            );
        if document_read {
            // Consume changes preceding this read before giving it an id.
            self.poll();
        }
        if !self.start_page_call(actor.as_ref()) {
            return self.next;
        }
        let request_id = self.next;
        if document_read {
            if !self.navigating.is_empty() || self.view_load != ViewLoad::Idle || self.asks.loading
            {
                self.waiting.remove(&request_id);
                let why = if self.view_load == ViewLoad::Interrupted {
                    "The window could not confirm the new page"
                } else {
                    "The page is still navigating"
                };
                self.answers
                    .push((request_id, Err(PageFailure::new("refused", why))));
                return request_id;
            }
            self.document_reads.insert(request_id);
        }
        self.engine.send(WebViewCommand::Page {
            request_id,
            actor,
            request,
        });
        request_id
    }

    /// Stop waiting for `action`: whoever asked gave up, and the page must not hold the next
    /// action behind this one.
    pub fn cancel(&mut self, action: u32) {
        if self.document_reads.remove(&action) {
            self.answers.retain(|(id, _)| *id != action);
        }
        if self.cancel_login(action) {
            return;
        }
        if self.waiting.remove(&action) {
            if self.navigating.remove(&action).is_some() {
                if self.view_load == ViewLoad::Waiting(action) {
                    self.view_load = ViewLoad::Interrupted;
                }
                self.engine
                    .send(WebViewCommand::CancelScopedNavigation { request_id: action });
            } else {
                self.engine
                    .send(WebViewCommand::CancelPage { request_id: action });
            }
        }
    }

    /// Navigate the page to `url` and answer its id: the answer comes in [`Self::poll`] and
    /// [`Self::answers`] once the page commits the navigation, or once the engine says why it
    /// did not. An action that reads the page next therefore reads the page it went to, never
    /// the one it left or a page still on its way.
    pub fn navigate(&mut self, url: String) -> u32 {
        self.navigate_for(None, url)
    }

    /// Navigate for the caller the window admitted, under the same profile
    /// check as a read or an operation in the document.
    pub fn navigate_for(&mut self, actor: Option<&PageActor>, url: String) -> u32 {
        // A site may have moved since the last frame. Decide whether only
        // the fragment changes against the latest address the engine sent.
        if self.ordinary_page() {
            self.poll();
        }
        if !self.start_page_call(actor) {
            return self.next;
        }
        let request_id = self.next;
        self.retire_drawing();
        // A navigation to another place in the document the page is on commits nothing: there
        // is no load to wait for, and a read after it reads that same document.
        if self.shown != url
            && (!self.ordinary_page()
                || (self.available
                    && self.navigating.is_empty()
                    && self.view_load == ViewLoad::Idle))
            && without_fragment(&self.shown) == without_fragment(&url)
        {
            self.engine.send(WebViewCommand::Navigate(url.clone()));
            self.waiting.remove(&request_id);
            self.answers.push((request_id, Ok(navigation_reply(url))));
            return request_id;
        }
        self.reset_logins();
        if let Err(why) =
            self.start_navigation(request_id, NavigationCommand::Navigate { url: url.clone() })
        {
            // The engine refused the navigation outright: answer now, so nobody waits on a
            // navigation that never started, and say it where the page would be, as a failed
            // unowned navigation does.
            self.waiting.remove(&request_id);
            self.events.push_back(WebViewEvent::LoadFailed {
                uri: url,
                error: why.clone(),
            });
            self.answers
                .push((request_id, Err(PageFailure::new("refused", why))));
        }
        request_id
    }

    /// Answer the navigation `request_id` as it ended, when the app still waits on it.
    fn navigation_answered(&mut self, request_id: u32, uri: String, error: Option<&String>) {
        if self.navigating.remove(&request_id).is_none() {
            return;
        }
        if self.view_load == ViewLoad::Waiting(request_id) {
            self.view_load = if error.is_some() {
                ViewLoad::Interrupted
            } else {
                ViewLoad::Idle
            };
        }
        if !self.waiting.remove(&request_id) {
            return;
        }
        let answer = match error {
            None => Ok(navigation_reply(uri)),
            Some(why) => Err(PageFailure::new("refused", why.clone())),
        };
        self.answers.push((request_id, answer));
    }

    /// Take what the engine reported: the answers to the actions asked, and the page's other
    /// events for the view. A window calls this once a frame, before it draws.
    #[expect(clippy::too_many_lines, reason = "one arm per kind of page event")]
    pub fn poll(&mut self) {
        self.poll_arriving();
        self.downloads.poll(&mut self.notes);
        let mut loaded = false;
        let events = self.engine.drain_events();
        // Discard even a result queued just before a navigation in this batch. A new document
        // can have the exact same address and form numbers as the one it replaced.
        self.poll_logins(&events);
        for event in events {
            match &event {
                WebViewEvent::PrintResult { request_id, .. }
                | WebViewEvent::ExtensionList { request_id, .. }
                | WebViewEvent::ExtensionOutcome { request_id, .. }
                | WebViewEvent::ExtensionUpdates { request_id, .. }
                | WebViewEvent::SiteResult { request_id, .. }
                | WebViewEvent::SiteStatus(tilo_webview::SiteStatus { request_id, .. })
                | WebViewEvent::NavigationHistory { request_id, .. }
                    if *request_id != self.binding =>
                {
                    continue;
                }
                // A document finished loading: what video it shows is asked for once it is
                // there, so the app can offer to float it and the window has it to hand.
                WebViewEvent::LoadFinished | WebViewEvent::LoadFinishedAt { .. } => {
                    self.retire_drawing();
                    if matches!(&event, WebViewEvent::LoadFinishedAt { uri } if uri == &self.shown)
                    {
                        self.available = true;
                        self.asks.loading = false;
                    }
                    loaded = true;
                }
                WebViewEvent::PageResult { request_id, result } => {
                    // A field filled from the vault is this session's own ask: the app hears
                    // how it ended, and nothing of what was written.
                    if self.field_answered(*request_id, result) {
                        continue;
                    }
                    // An answer to an action cancelled meanwhile is dropped: nobody waits for
                    // it, and the page settled it as asked.
                    if !self.navigating.contains_key(request_id) && self.waiting.remove(request_id)
                    {
                        self.answers.push((*request_id, result.clone()));
                    }
                    continue;
                }
                // A page's file chooser is answered by the host's picker, never shown as the
                // page's own event: the window takes it from here and asks the person.
                WebViewEvent::FileChooser(chooser) => {
                    self.choosers.push(chooser.clone());
                    continue;
                }
                WebViewEvent::FileChooserClosed { id } => {
                    self.choosers.retain(|chooser| chooser.id != *id);
                    continue;
                }
                // A download the person saved is the app's own to fetch: the window keeps what
                // its request carried in this process, and the app's call names only the handle
                // the download redeems once as it starts. Cookies never enter a record.
                WebViewEvent::DownloadRequest { again: false, .. }
                    if self.downloads.uses_picker() =>
                {
                    // Older helpers can offer credentials instead of continuing the
                    // response. A separate app process cannot redeem them.
                    continue;
                }
                WebViewEvent::DownloadRequest {
                    id,
                    url,
                    name,
                    referrer,
                    cookies,
                    user_agent,
                    again,
                } => {
                    // One asked again names the job of the download the person retries; one
                    // nobody here asked for is dropped with its cookies.
                    let retried = if *again {
                        match self.again.remove(id) {
                            Some(job) => Some(job),
                            None => continue,
                        }
                    } else {
                        None
                    };
                    let context = serde_json::json!({
                        "referrer": referrer,
                        "cookies": cookies,
                        "user_agent": user_agent,
                    });
                    let request = tilo_engine_loader::kept::keep(self.keeper, context.to_string());
                    self.notes.push(codec::download_note(
                        url,
                        name,
                        &request,
                        retried.as_deref(),
                    ));
                    continue;
                }
                WebViewEvent::DownloadUpdated {
                    extension: false, ..
                } => {
                    self.prompts.apply(&event);
                    self.downloads.update(&event, &self.engine, &mut self.notes);
                    continue;
                }
                // A download an extension started is the engine's to save and the extension's to
                // follow, and the Browser's list shows it too: the window tells the app as its
                // state changes and each tenth of the way.
                WebViewEvent::DownloadUpdated {
                    id,
                    state,
                    name,
                    url,
                    path,
                    received,
                    total,
                    error,
                    extension: true,
                    ..
                } => {
                    let step = received.saturating_mul(10).checked_div(*total).unwrap_or(0);
                    let said = (state.clone(), step);
                    if self.extension_downloads.insert(*id, said.clone()) != Some(said) {
                        self.notes
                            .push(codec::extension_download_note(&codec::SeenDownload {
                                id: *id,
                                state,
                                name,
                                url,
                                path,
                                received: *received,
                                total: *total,
                                error,
                            }));
                    }
                }
                // The video the page shows appeared or went with its page: the app's record
                // carries what it offers to float, and it moves while the person looks.
                WebViewEvent::MediaElement { .. }
                | WebViewEvent::MediaElementUnavailable { .. } => {
                    self.notes.push(codec::media_note());
                }
                WebViewEvent::NavigationHistory {
                    request_id,
                    direction,
                    entries,
                } => {
                    self.history_snapshot = *request_id;
                    self.notes.push(codec::history_note(*direction, entries));
                }
                // What is installed and what installing, turning on or removing came to: the
                // app's record's, never the page's own event.
                WebViewEvent::ExtensionList {
                    installed, message, ..
                } => {
                    self.notes.push(codec::extensions_note(installed, message));
                    continue;
                }
                // A press on an extension's toolbar button that opens a page of the extension's
                // own is a popup: the app keeps it as a page of the browser.
                WebViewEvent::ExtensionOpenPopup { url, .. } => {
                    self.notes.push(codec::open_note(url, true));
                    continue;
                }
                // An extension asks for its side panel beside this page: the window shows it in
                // its second engine, which the extension's page is told of first.
                WebViewEvent::ExtensionSidePanel { id, change } => {
                    if self.side_panel_changed(id, change) {
                        let info = self.panel_info();
                        self.notes.push(codec::panel_note(info.as_ref()));
                    }
                    continue;
                }
                // It asks the person to sign in: the window shows the page in its second engine,
                // which the host watches for where the sign-in ends, as it watches a tab it
                // bound. One that may not ask them loads out of sight, as in Chrome.
                WebViewEvent::ExtensionSignIn {
                    id,
                    url,
                    interactive,
                    flow,
                } => {
                    self.sign_in_asked(id, url, *interactive, *flow);
                    continue;
                }
                // What the address offers the extension it addresses: the app's record's, never
                // the page's own event.
                WebViewEvent::ExtensionOmniboxSuggestions { .. }
                | WebViewEvent::ExtensionOmniboxDefault { .. } => {
                    if self.omnibox.apply(&event) {
                        self.note_omnibox();
                    }
                    continue;
                }
                WebViewEvent::ExtensionOutcome {
                    ok,
                    kind,
                    message,
                    id,
                    ..
                } => {
                    self.notes
                        .push(codec::extension_outcome_note(*ok, kind, message, id));
                    continue;
                }
                // What asking the store for newer versions came to: the app's record's too.
                WebViewEvent::ExtensionUpdates {
                    checked,
                    updated,
                    failed,
                    ..
                } => {
                    self.notes
                        .push(codec::extension_updates_note(*checked, updated, failed));
                }
                // The page written as a PDF: where it went is the app's to hand on, never the
                // page's own event.
                WebViewEvent::PrintResult {
                    ok,
                    path,
                    name,
                    message,
                    ..
                } => {
                    self.notes.push(codec::print_note(*ok, path, name, message));
                    continue;
                }
                // How the engine answered a login action: the forms it found, the capture it
                // took, a fill, or the status the session asked to learn the page's document and
                // site, which is not the person's to see: their own action follows with them.
                WebViewEvent::CredentialResult(reply) => {
                    self.engine_answered(reply);
                    // The vault takes a password synchronously, or nobody gets it.
                    if let Some(password) = &reply.password {
                        drop(password.take());
                    }
                    continue;
                }
                // A sign-in the person brought, which the profile took or did not: the window's
                // own, never the page's event.
                WebViewEvent::ServiceSessionResult(reply) if self.sign_in_opened(reply) => {
                    continue;
                }
                // The page came into or out of fullscreen: its window fills the screen while it
                // is in it and shows the way out, which the app's record keeps.
                WebViewEvent::FullscreenChanged(on) if self.asks.fullscreen != *on => {
                    self.notes.push(codec::fullscreen_note(*on));
                }
                // A navigation the app asked for ended: the action that asked for it is
                // answered, so what it does next acts on the page it went to.
                WebViewEvent::NavigationOutcome {
                    request_id,
                    uri,
                    error,
                } => {
                    self.navigation_answered(*request_id, uri.clone(), error.as_ref());
                }
                // A visual failure has no owner. It can belong to an earlier
                // load at the same URL, even while a retry is queued.
                WebViewEvent::LoadFailed { .. } => {
                    self.retire_drawing();
                    self.available = false;
                }
                // The address the page shows: a navigation to another place in this document
                // has nothing to commit, and is answered without waiting for a load.
                WebViewEvent::UriChanged(uri) => {
                    self.retire_drawing();
                    self.shown.clone_from(uri);
                    self.available = true;
                }
                WebViewEvent::RendererTerminated
                | WebViewEvent::TabClosed
                | WebViewEvent::TabDetached => {
                    self.retire_drawing();
                    if self.ordinary_page() {
                        self.view_load = ViewLoad::Interrupted;
                    }
                    self.available = false;
                    self.asks.loading = false;
                }
                _ => {}
            }
            self.asks.apply(&event);
            self.prompts.apply(&event);
            self.events.push_back(event);
        }
        if loaded {
            self.media_next = self.media_next.wrapping_add(1);
            self.engine.send(WebViewCommand::RequestMediaElement {
                request_id: self.media_next,
            });
        }
        // Pages a script opened: a plain new tab is the app's page, which the system shows in a
        // window of its own, and a popup the site sized is adopted into the window's second
        // engine and shown beside the page, as the deleted app showed one.
        while let Ok(answer) = self.vault_answers.1.try_recv() {
            match answer {
                VaultAnswer::Login(id, answer) => self.login_answered(id, answer),
                VaultAnswer::SignIns(result) => {
                    self.vault_pending = self.vault_pending.saturating_sub(1);
                    self.sign_ins_answered(result);
                }
                VaultAnswer::Accounts(result) => {
                    self.vault_pending = self.vault_pending.saturating_sub(1);
                    self.notes.push(codec::accounts_note(&result));
                }
            }
        }
        for (url, _foreground) in self.engine.take_new_tab_requests() {
            self.notes.push(codec::open_note(&url, false));
        }
        self.engine.accept_popups();
        for popup in self.engine.take_popups() {
            match self.engine.adopt_popup(popup.id) {
                Ok(engine) => {
                    self.panel = Some(PanelPage {
                        engine,
                        info: PanelInfo {
                            kind: "popup".to_owned(),
                            id: popup.id.to_string(),
                            url: popup.url,
                            interactive: true,
                        },
                    });
                    let info = self.panel_info();
                    self.notes.push(codec::panel_note(info.as_ref()));
                }
                // A window that cannot hold the page beside it still keeps it as one.
                Err(_) => self.notes.push(codec::open_note(&popup.url, true)),
            }
        }
        // The window's second page, and the sign-in pages nobody is shown: what they said since
        // the last frame, and whether they are still there at all.
        self.poll_panel();
        self.poll_quiet_sign_ins();
    }

    /// What the window's second page became: where it went, or that it went (its sign-in ended,
    /// its engine closed it). A page that is gone is taken out of the window's, and the app is
    /// told through [`Self::notes`].
    fn poll_panel(&mut self) {
        let Some(panel) = self.panel.as_mut() else {
            return;
        };
        let mut url = None;
        let mut closed = false;
        for event in panel.engine.drain_events() {
            match event {
                WebViewEvent::TabClosed | WebViewEvent::TabDetached => closed = true,
                WebViewEvent::UriChanged(uri) => url = Some(uri),
                _ => {}
            }
        }
        if closed {
            self.panel = None;
            self.notes.push(codec::panel_note(None));
            return;
        }
        let changed = match self.panel.as_mut() {
            Some(panel) if url.as_deref().is_some_and(|url| panel.info.url != *url) => {
                panel.info.url = url.unwrap_or_default();
                Some(panel.info.clone())
            }
            _ => None,
        };
        if let Some(info) = changed {
            self.notes.push(codec::panel_note(Some(&info)));
        }
    }

    /// The sign-ins nobody is shown: one whose page the engine closed goes with it.
    fn poll_quiet_sign_ins(&mut self) {
        let mut kept = Vec::with_capacity(self.quiet_sign_ins.len());
        for engine in self.quiet_sign_ins.drain(..) {
            let closed = engine
                .drain_events()
                .iter()
                .any(|event| matches!(event, WebViewEvent::TabClosed | WebViewEvent::TabDetached));
            if !closed {
                kept.push(engine);
            }
        }
        self.quiet_sign_ins = kept;
    }

    /// What the window's second page shows, when one is open.
    #[must_use]
    pub fn panel(&self) -> Option<&PanelInfo> {
        self.panel.as_ref().map(|panel| &panel.info)
    }

    /// The engine of the window's second page (an extension's side panel, a sign-in page, a
    /// popup a script opened), when one is open: the page the window draws beside or over the
    /// one the person browsed.
    #[must_use]
    pub fn panel_engine(&self) -> Option<SharedEngine> {
        self.panel.as_ref().map(|panel| panel.engine.clone())
    }

    fn panel_info(&self) -> Option<PanelInfo> {
        self.panel.as_ref().map(|panel| panel.info.clone())
    }

    /// The extension asked for its side panel beside this page: show it in the window's second
    /// engine, or put it where it went or take it away. Whether the window's page changed.
    fn side_panel_changed(&mut self, id: &str, change: &ExtensionSidePanelChange) -> bool {
        let shows = self
            .panel
            .as_ref()
            .is_some_and(|panel| panel.info.kind == "side" && panel.info.id == id);
        let url = match change {
            ExtensionSidePanelChange::Open(url) => url.clone(),
            ExtensionSidePanelChange::Toggle(url) if !shows => url.clone(),
            ExtensionSidePanelChange::Options(Some(url)) if shows => url.clone(),
            ExtensionSidePanelChange::Toggle(_)
            | ExtensionSidePanelChange::Options(None)
            | ExtensionSidePanelChange::Close
                if shows =>
            {
                self.panel = None;
                return true;
            }
            _ => return false,
        };
        if let Some(panel) = self
            .panel
            .as_mut()
            .filter(|panel| panel.info.kind == "side" && panel.info.id == id)
        {
            if panel.info.url != url {
                panel.engine.send(WebViewCommand::Navigate(url.clone()));
                panel.info.url = url;
                return true;
            }
            return false;
        }
        let Ok(engine) = self.engine.create_tab() else {
            return false;
        };
        // Its "current tab" is the page beside it, which the extension may script as its own
        // page when it asked for the panel.
        engine.send(WebViewCommand::ExtensionSidePanelPage { id: id.to_owned() });
        engine.send(WebViewCommand::Navigate(url.clone()));
        self.panel = Some(PanelPage {
            engine,
            info: PanelInfo {
                kind: "side".to_owned(),
                id: id.to_owned(),
                url,
                interactive: true,
            },
        });
        true
    }

    /// The extension asked the person to sign in: show the page in the window's second engine,
    /// which the host watches for the address that ends the sign-in, or load it out of sight
    /// when it may not ask them. Whether the window showed one.
    fn sign_in_asked(&mut self, id: &str, url: &str, interactive: bool, flow: u32) {
        let Ok(engine) = self.engine.create_tab() else {
            return;
        };
        engine.send(WebViewCommand::ExtensionSignInPanel {
            id: id.to_owned(),
            flow,
        });
        engine.send(WebViewCommand::Navigate(url.to_owned()));
        if !interactive {
            self.quiet_sign_ins.push(engine);
            if self.quiet_sign_ins.len() > QUIET_SIGN_INS {
                self.quiet_sign_ins.remove(0);
            }
            return;
        }
        self.panel = Some(PanelPage {
            engine,
            info: PanelInfo {
                kind: "sign-in".to_owned(),
                id: id.to_owned(),
                url: url.to_owned(),
                interactive,
            },
        });
        let info = self.panel_info();
        self.notes.push(codec::panel_note(info.as_ref()));
    }

    /// What the person typed in the address: `addressed` is the extension whose keyword what is
    /// typed starts with, when it starts with one, and what follows it.
    pub fn address_typed(&mut self, text: &str, addressed: Option<&Addressed>) {
        if self.omnibox.typed(text, addressed, &self.engine) {
            self.note_omnibox();
        }
    }

    /// The person left the address without Enter: the extension hears of it.
    pub fn address_left(&mut self) {
        if self.omnibox.leave(&self.engine) {
            self.note_omnibox();
        }
    }

    /// The person pressed Enter, or chose a row: the extension hears what it was given.
    pub fn address_entered(&mut self, text: &str) {
        if let Some(id) = self.omnibox.session_id() {
            self.engine.send(WebViewCommand::ExtensionOmnibox {
                id,
                input: tilo_webview::OmniboxInput::Entered {
                    text: text.to_owned(),
                },
            });
        }
        self.omnibox.entered(text);
        self.note_omnibox();
    }

    /// Ask the page what a request for `url` carries from it now, for the download the person
    /// retries, whose job ended as `job`: the app's call that follows names that job and the
    /// handle the context is kept under, as a saved download's does.
    pub fn download_again(&mut self, url: &str, job: &str) {
        self.again_next = self.again_next.wrapping_add(1).max(1);
        self.again.insert(self.again_next, job.to_owned());
        self.engine.send(WebViewCommand::RequestDownload {
            id: self.again_next,
            uri: url.to_owned(),
        });
    }

    /// Close the page the extension showed beside this one: its side panel, or the sign-in page
    /// it asked the person to sign in on. A sign-in closed this way ends as refused, which the
    /// engine tells the extension.
    pub fn close_panel(&mut self) {
        if self.panel.take().is_some() {
            self.notes.push(codec::panel_note(None));
        }
    }

    fn note_omnibox(&mut self) {
        let state = self.omnibox.state();
        self.notes.push(codec::omnibox_note(state.as_ref()));
    }

    /// The answers that came since the last call, oldest first.
    pub fn answers(&mut self) -> Vec<(u32, Result<PageReply, PageFailure>)> {
        for (id, _) in &self.answers {
            self.document_reads.remove(id);
        }
        std::mem::take(&mut self.answers)
    }

    /// The next event of the page for its view, in the order it came.
    pub fn next_event(&mut self) -> Option<WebViewEvent> {
        self.events.pop_front()
    }

    /// Whether `action` still waits for its answer.
    #[must_use]
    pub fn waiting_for(&self, action: u32) -> bool {
        self.waiting.contains(&action) || self.waiting_for_login(action)
    }

    /// What the page waits on and last reported of itself.
    #[must_use]
    pub fn asks(&self) -> &Asks {
        &self.asks
    }

    /// What the page started and stopped waiting on a person's yes for since the window last
    /// took it, in the order it changed.
    pub fn prompts(&mut self) -> Vec<PromptChange> {
        self.prompts.take()
    }

    /// Whether a prompt started or stopped waiting since the window last took them.
    #[must_use]
    pub fn has_prompts(&self) -> bool {
        self.prompts.changed()
    }

    /// The page's file choosers that started waiting since the window last took them, oldest
    /// first: the window asks the person with the host's picker and answers each.
    pub fn choosers(&mut self) -> Vec<FileChooser> {
        std::mem::take(&mut self.choosers)
    }

    /// Whether a file chooser started waiting since the window last took them.
    #[must_use]
    pub fn has_choosers(&self) -> bool {
        !self.choosers.is_empty()
    }

    /// What the page said of itself since the window last took it, oldest first, each encoded
    /// for the app (`ToApp::PagePrompt`): a download saved, the pages it can go to.
    pub fn notes(&mut self) -> Vec<String> {
        self.notes.append(&mut self.logins.notes);
        std::mem::take(&mut self.notes)
    }

    /// Whether the page said anything of itself since the window last took it.
    #[must_use]
    pub fn has_notes(&self) -> bool {
        !self.notes.is_empty() || !self.logins.notes.is_empty()
    }

    /// Answer the page's file chooser `id` with exactly the paths the person picked, or with
    /// none to cancel it.
    pub fn answer_chooser(&self, id: u32, paths: Vec<String>) {
        self.engine
            .send(WebViewCommand::AnswerFileChooser { id, paths });
    }

    /// Whether the page has something for the window: an answer to carry, or an event to show.
    #[must_use]
    pub fn busy(&self) -> bool {
        !self.events.is_empty() || self.pending_work()
    }

    fn pending_work(&self) -> bool {
        !self.waiting.is_empty()
            || !self.answers.is_empty()
            || self.prompts.changed()
            || !self.choosers.is_empty()
            || self.login_deadline().is_some()
            || self.vault_pending > 0
            || self.sign_ins_opening()
            || self.arriving()
            || self.has_notes()
    }
}

impl Drop for PageSession {
    fn drop(&mut self) {
        // A download the window handed over and the app never started can no longer start.
        tilo_engine_loader::kept::forget(self.keeper);
        // The engine's own supervisor removes a private root once its child has exited; a
        // window that closed before one started leaves the root to this.
        if let Some(PrivateProfile::Open(root) | PrivateProfile::Visitor(root)) =
            self.private_profile.take()
        {
            tilo_webview::chromium::release_private_root(&root);
        }
    }
}

/// What a page that went to `uri` answers the action that sent it there.
fn navigation_reply(uri: String) -> PageReply {
    PageReply {
        url: uri,
        message: String::new(),
        outline: None,
        data: None,
        image: None,
        navigation: PageNavigation::Started,
        loading: false,
        record: PageResourceNote::default(),
    }
}

/// `url` without its fragment: two addresses that differ only in it name the same document.
fn without_fragment(url: &str) -> &str {
    url.split_once('#').map_or(url, |(address, _)| address)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tilo_webview::{
        CredentialAction, CredentialRequest, FillInto, MediaElementInfo, test_engine::TestEngine,
    };

    /// A document that finished loading is asked what video it shows: the answer waits in the
    /// asks for the app and its window, and the app is told the page's video changed so it reads
    /// it. A document with no video says so the same way.
    #[test]
    fn a_loaded_page_is_asked_what_video_it_shows_and_tells_the_app_when_it_changes() {
        let test = TestEngine::new();
        let engine: SharedEngine = test.clone();
        let mut session = PageSession::new(engine);
        let video = MediaElementInfo {
            element_id: "video:1".to_owned(),
            viewport_rect: [0.0, 0.1, 1.0, 0.5],
            intrinsic_size: [1_280, 720],
            label: "A talk on maps".to_owned(),
        };
        test.set_media_element(Some(video.clone()));
        test.push_event(WebViewEvent::LoadFinished);
        session.poll();
        assert!(
            test.commands()
                .iter()
                .any(|command| matches!(command, WebViewCommand::RequestMediaElement { .. })),
            "the loaded page is asked what video it shows"
        );
        session.poll();
        assert_eq!(
            session.asks().media.as_ref(),
            Some(&video),
            "the video waits in the asks for the app and its window"
        );
        assert!(session.has_notes(), "the app is told the page's video");
        let notes = session.notes();
        assert!(
            notes.iter().any(|note| note.contains(r#""note":"media""#)),
            "a media note: {notes:?}"
        );

        // The page went elsewhere and shows no video: what waited is gone, and the app is told
        // once the new document says it shows none.
        test.set_media_element(None);
        test.push_event(WebViewEvent::UriChanged("https://example.org/".to_owned()));
        session.poll();
        assert_eq!(
            session.asks().media,
            None,
            "another document shows no video"
        );
        test.push_event(WebViewEvent::LoadFinished);
        session.poll();
        session.poll();
        assert_eq!(session.asks().media, None);
        assert!(
            session
                .notes()
                .iter()
                .any(|note| note.contains(r#""note":"media""#)),
            "the app is told the page shows no video"
        );
    }

    /// A page's outline is asked once and answered once, and the page's own events stay theirs.
    #[test]
    fn an_answer_comes_once_and_the_pages_events_reach_its_view() {
        let test = TestEngine::new();
        let engine: SharedEngine = test.clone();
        let mut session = PageSession::new(engine);
        let action = session.ask(
            None,
            PageRequest::Outline {
                from: None,
                frame: None,
            },
        );
        assert!(session.waiting_for(action));
        session.poll();
        let answers = session.answers();
        assert_eq!(answers.len(), 1, "one answer, for one action");
        assert_eq!(answers[0].0, action);
        assert!(
            answers[0].1.is_ok(),
            "the outline answers: {:?}",
            answers[0].1
        );
        assert!(!session.waiting_for(action), "the action is answered");

        // What the page reports of itself is the view's, not an answer's: it waits in order.
        test.push_event(WebViewEvent::UriChanged("https://example.org/".to_owned()));
        session.poll();
        assert!(matches!(
            session.next_event(),
            Some(WebViewEvent::UriChanged(uri)) if uri == "https://example.org/"
        ));
        assert!(session.next_event().is_none());
        assert!(session.answers().is_empty(), "events are not answers");
    }

    /// A file input's chooser is the window's to ask with the host's picker, never the page's
    /// own event, and the answer goes back with exactly the paths the person chose.
    #[test]
    fn a_file_chooser_is_the_windows_and_its_answer_is_the_persons_paths() {
        let test = TestEngine::new();
        let engine: SharedEngine = test.clone();
        let mut session = PageSession::new(engine);
        test.push_event(WebViewEvent::FileChooser(tilo_webview::FileChooser {
            id: 7,
            mode: tilo_webview::FileChooserMode::One,
            title: "Upload".to_owned(),
            accept: vec!["image/png".to_owned()],
        }));
        session.poll();
        assert!(session.has_choosers());
        let choosers = session.choosers();
        assert_eq!(choosers.len(), 1, "one chooser waits: {choosers:?}");
        assert_eq!(choosers[0].id, 7);
        assert!(
            session.next_event().is_none(),
            "the chooser is not an event the page's view draws"
        );

        session.answer_chooser(7, vec!["/home/ada/picture.png".to_owned()]);
        assert!(
            test.commands().iter().any(|command| matches!(
                command,
                WebViewCommand::AnswerFileChooser { id, paths }
                    if *id == 7 && paths == &["/home/ada/picture.png".to_owned()]
            )),
            "the page is answered with the person's path: {:?}",
            test.commands()
        );
    }

    /// A vault that answers at once, keeping what it was asked: the logins it lists, and what
    /// filling answers.
    /// A login the fake vault was handed: its site, name, password and the login it replaces.
    type Kept = (String, String, String, Option<String>);

    #[derive(Default)]
    struct FakeVault {
        asked: std::cell::RefCell<Vec<String>>,
        callers: std::cell::RefCell<Vec<LoginInvocation>>,
        kept: std::cell::RefCell<Vec<Kept>>,
        refuse_fill: Option<String>,
        defer: bool,
        held: std::cell::RefCell<Vec<Box<dyn FnOnce()>>>,
        /// The website sign-ins it keeps, by the name a window holds each by.
        sign_ins: Vec<(String, tilo_webview::sessions::SessionCookies)>,
    }

    const CALLER: LoginInvocation = LoginInvocation::from_u128(1);
    const TYPED: &str = "synthetic-typed-password";
    const KEPT: &str = "synthetic-vault-password";

    fn login(item: &str, username: &str) -> VaultLogin {
        VaultLogin {
            item: item.to_owned(),
            title: "example.org".to_owned(),
            username: username.to_owned(),
            own: true,
        }
    }

    impl FakeVault {
        fn answer(&self, reply: impl FnOnce() + 'static) {
            if self.defer {
                self.held.borrow_mut().push(Box::new(reply));
            } else {
                reply();
            }
        }

        fn release(&self) {
            for reply in self.held.take() {
                reply();
            }
        }
    }

    impl LoginVault for FakeVault {
        fn logins(&self, site: &str, asked_by: LoginInvocation, done: Answered<Vec<VaultLogin>>) {
            self.callers.borrow_mut().push(asked_by);
            self.asked.borrow_mut().push(format!("logins {site}"));
            self.answer(move || done(Ok(vec![login("vault.item:1", "ada")])));
        }
        fn keep(
            &self,
            site: &str,
            username: &str,
            password: tilo_webview::ReleasedText,
            replacing: Option<&str>,
            asked_by: LoginInvocation,
            done: Answered<()>,
        ) {
            self.callers.borrow_mut().push(asked_by);
            let secret = password.take().map(|p| p.to_string()).unwrap_or_default();
            self.kept.borrow_mut().push((
                site.to_owned(),
                username.to_owned(),
                secret,
                replacing.map(str::to_owned),
            ));
            self.answer(move || done(Ok(())));
        }
        fn forget(
            &self,
            site: &str,
            item: &str,
            asked_by: LoginInvocation,
            done: Answered<Vec<VaultLogin>>,
        ) {
            self.callers.borrow_mut().push(asked_by);
            self.asked
                .borrow_mut()
                .push(format!("forget {item} {site}"));
            self.answer(move || done(Ok(Vec::new())));
        }
        fn fill(
            &self,
            (site, item): (&str, &str),
            asked_by: LoginInvocation,
            done: Answered<(String, tilo_webview::ReleasedText)>,
        ) {
            self.callers.borrow_mut().push(asked_by);
            self.asked.borrow_mut().push(format!("fill {item} {site}"));
            let result = match &self.refuse_fill {
                Some(why) => Err(why.clone()),
                None => Ok((
                    "ada".to_owned(),
                    tilo_webview::ReleasedText::new(KEPT.to_owned()),
                )),
            };
            self.answer(move || done(result));
        }
        fn website_sign_ins(
            &self,
            held: Vec<String>,
            done: Answered<Vec<(String, tilo_webview::sessions::SessionCookies)>>,
        ) {
            self.asked
                .borrow_mut()
                .push(format!("sign-ins but {}", held.join(",")));
            done(Ok(self
                .sign_ins
                .iter()
                .filter(|(name, _)| !held.contains(name))
                .cloned()
                .collect()));
        }
        fn website_accounts(&self, done: Answered<Vec<crate::WebsiteAccount>>) {
            self.asked.borrow_mut().push("accounts".to_owned());
            done(Ok(vec![crate::WebsiteAccount {
                id: "slack-1".to_owned(),
                service: "slack".to_owned(),
                title: "Slack (Work)".to_owned(),
            }]));
        }
        fn forget_website_account(
            &self,
            account: &str,
            done: Answered<Vec<crate::WebsiteAccount>>,
        ) {
            self.asked.borrow_mut().push(format!("forget {account}"));
            done(Ok(Vec::new()));
        }
    }

    /// A website sign-in of the person's own, for every site, with one cookie of `site`'s.
    fn web_sign_in(id: &str, site: &str) -> tilo_webview::sessions::SessionCookies {
        use tilo_webview::sessions::{Cookie, SameSite, Service, SessionCookies};
        SessionCookies {
            schema: 1,
            session_id: id.to_owned(),
            service: Service::Web,
            identity_public_key: [7; 32],
            setup_binding: "workspace".to_owned(),
            source_snapshot_digest: [1; 32],
            cookies: vec![Cookie {
                host: site.to_owned(),
                domain: site.to_owned(),
                host_only: true,
                name: "session".to_owned(),
                value: "synthetic-cookie".to_owned(),
                path: "/".to_owned(),
                expires_unix_seconds: None,
                secure: true,
                http_only: true,
                same_site: SameSite::Lax,
            }],
            origin_storage: Vec::new(),
        }
    }

    /// The sign-ins the session handed its engine, by the number each was asked under.
    fn sign_ins_handed(test: &std::sync::Arc<TestEngine>) -> Vec<(u32, String)> {
        test.commands()
            .iter()
            .filter_map(|command| match command {
                WebViewCommand::ImportServiceSession(request) => {
                    Some((request.request_id, request.session.session_id.clone()))
                }
                _ => None,
            })
            .collect()
    }

    fn first_import() -> String {
        format!("web-1:{}", "01".repeat(32))
    }

    /// The sites the person brought their sign-ins of open signed in in the window's profile:
    /// each sign-in the profile does not hold is handed to the engine, one at a time, written
    /// down beside the profile once the engine took it, and never asked for again; one the engine
    /// refused is said and asked for again next time. None of it is the page's own event.
    #[test]
    fn a_window_opens_its_profile_signed_in_to_each_site_the_person_brought_once() {
        let held_at = std::env::temp_dir().join(format!(
            "tilo-page-sign-ins-{}-{}",
            std::process::id(),
            line!()
        ));
        drop(std::fs::remove_file(&held_at));
        let brought = || {
            // The engine refuses a sign-in whose cookies ran out meanwhile.
            let mut ran_out = web_sign_in("web-2", "example.net");
            ran_out.cookies[0].expires_unix_seconds = Some(1);
            FakeVault {
                sign_ins: vec![
                    (first_import(), web_sign_in("web-1", "example.org")),
                    (format!("web-2:{}", "01".repeat(32)), ran_out),
                ],
                ..FakeVault::default()
            }
        };
        let (test, mut session, vault) = with_vault(brought());
        session.open_sign_ins(held_at.clone());
        session.poll();
        assert_eq!(*vault.asked.borrow(), ["sign-ins but "]);
        let handed = |test: &std::sync::Arc<TestEngine>| {
            sign_ins_handed(test)
                .into_iter()
                .map(|(_, id)| id)
                .collect::<Vec<_>>()
        };
        assert_eq!(handed(&test), ["web-1"], "the engine takes one at a time");
        assert!(session.busy(), "the session waits on the engine's answer");
        session.poll();
        assert_eq!(handed(&test), ["web-1", "web-2"]);
        session.poll();
        assert!(
            session.next_event().is_none(),
            "a sign-in is no event of the page's"
        );
        assert_eq!(
            std::fs::read_to_string(&held_at).unwrap(),
            format!("{}\n", first_import()),
            "only what the profile took is written down"
        );
        let said: Vec<serde_json::Value> = session
            .notes()
            .iter()
            .map(|note| serde_json::from_str(note).unwrap())
            .collect();
        assert_eq!(said.len(), 1, "{said:?}");
        assert_eq!(said[0]["did"], "sign_ins");
        assert_eq!(said[0]["success"], false);
        assert!(!session.busy(), "nothing waits on the engine or the vault");

        // The next window asks only for what its profile does not hold.
        let (test, mut session, vault) = with_vault(brought());
        session.open_sign_ins(held_at.clone());
        session.poll();
        assert_eq!(
            *vault.asked.borrow(),
            [format!("sign-ins but {}", first_import())]
        );
        assert_eq!(handed(&test), ["web-2"]);
        // An answer to a number this session never asked under is the page's own.
        test.push_event(WebViewEvent::ServiceSessionResult(
            tilo_webview::ServiceSessionReply {
                request_id: 99,
                session_id: "web-9".to_owned(),
                service: tilo_webview::sessions::Service::Web,
                imported: true,
                cookie_count: 1,
                origin_storage_count: 0,
            },
        ));
        session.poll();
        assert!(matches!(
            session.next_event(),
            Some(WebViewEvent::ServiceSessionResult(reply)) if reply.request_id == 99
        ));
        drop(std::fs::remove_file(&held_at));
    }

    /// Closing the last window or signing out at the site does not select a
    /// previously imported sign-in again. An unreadable receipt is not a fresh profile.
    #[test]
    fn reopening_a_signed_out_profile_does_not_repeat_an_import() {
        let root = tilo_webview::chromium::allocate_private_root().unwrap();
        let record = root.join("held");
        let reopen = || {
            let (engine, mut page, vault) = with_vault(FakeVault {
                sign_ins: vec![(first_import(), web_sign_in("web-1", "example.org"))],
                ..FakeVault::default()
            });
            page.open_sign_ins(record.clone());
            page.poll();
            page.poll();
            let warnings = page.notes();
            let asks = vault.asked.borrow().len();
            assert_eq!(warnings.len(), usize::from(asks == 0));
            if asks == 0 {
                assert_eq!(note_of(&warnings)["success"], false);
            }
            assert!(!page.busy());
            (sign_ins_handed(&engine).len(), asks)
        };
        assert_eq!(reopen(), (1, 1));
        assert_eq!(
            std::fs::read_to_string(&record).unwrap(),
            format!("{}\n", first_import())
        );
        // The next engine has no cookies. Only the receipt survives.
        assert_eq!(reopen(), (0, 1));
        for damaged in [
            b"".as_slice(),
            b"web-1:a",
            b"web-1:00\n",
            b"unsupported\n",
            &[0xff],
        ] {
            std::fs::write(&record, damaged).unwrap();
            assert_eq!(
                reopen(),
                (0, 0),
                "an incomplete record cannot authorize a replay"
            );
        }
        std::fs::remove_file(&record).unwrap();
        #[cfg(unix)]
        {
            let other = root.join("other");
            std::fs::write(&other, format!("{}\n", first_import())).unwrap();
            std::os::unix::fs::symlink(&other, &record).unwrap();
            assert_eq!(reopen(), (0, 0));
            std::fs::remove_file(&record).unwrap();
            std::fs::hard_link(&other, &record).unwrap();
            assert_eq!(reopen(), (0, 0));
            std::fs::remove_file(&record).unwrap();
        }
        std::fs::create_dir(&record).unwrap();
        assert_eq!(reopen(), (0, 0));
        tilo_webview::chromium::release_private_root(&root);
    }

    /// A late vault answer cannot put a signed-out site back in a shared profile.
    #[test]
    fn only_one_window_imports_the_same_selection() {
        let root = tilo_webview::chromium::allocate_private_root().unwrap();
        let record = root.join("held");
        let open = |byte: u8| {
            let mut selected = web_sign_in("web-1", "example.org");
            selected.source_snapshot_digest = [byte; 32];
            let (engine, mut page, _) = with_vault(FakeVault {
                sign_ins: vec![(
                    format!("web-1:{}", format!("{byte:02x}").repeat(32)),
                    selected,
                )],
                ..FakeVault::default()
            });
            page.open_sign_ins(record.clone());
            (engine, page)
        };
        let (one, mut first) = open(1);
        let (two, mut during) = open(1);
        let (three, mut late) = open(1);
        first.poll();
        assert_eq!(sign_ins_handed(&one).len(), 1);
        during.poll();
        assert!(sign_ins_handed(&two).is_empty());
        assert!(!during.busy());
        first.poll();
        assert!(!first.busy());
        late.poll();
        assert!(sign_ins_handed(&three).is_empty());
        assert!(!late.busy());
        let (new, mut selected_again) = open(2);
        selected_again.poll();
        selected_again.poll();
        assert_eq!(sign_ins_handed(&new).len(), 1);
        assert_eq!(
            std::fs::read_to_string(&record).unwrap(),
            format!("{}\nweb-1:{}\n", first_import(), "02".repeat(32))
        );
        tilo_webview::chromium::release_private_root(&root);
    }

    /// A page with no vault, a private one above all, opens no sign-in.
    #[test]
    fn a_page_with_no_vault_opens_no_sign_in() {
        let test = TestEngine::new();
        let mut session = PageSession::new(test.clone());
        session.open_sign_ins(std::env::temp_dir().join("tilo-page-sign-ins-none"));
        session.poll();
        assert!(sign_ins_handed(&test).is_empty());
        assert!(!session.busy());
    }

    /// The engine's answer to a login action.
    fn reply(
        test: &std::sync::Arc<TestEngine>,
        action: &str,
        success: bool,
        origin: &str,
        document: &str,
    ) -> tilo_webview::CredentialReply {
        tilo_webview::CredentialReply {
            request_id: last_credential(test).request_id,
            action: action.to_owned(),
            origin: origin.to_owned(),
            document: document.to_owned(),
            success,
            message: if success {
                "Ready"
            } else {
                "Page changed or secure form access is unavailable"
            }
            .to_owned(),
            forms: Vec::new(),
            capture: None,
            username: None,
            late: false,
            password: None,
        }
    }

    fn last_credential(test: &std::sync::Arc<TestEngine>) -> CredentialRequest {
        match test.commands().last() {
            Some(WebViewCommand::Credentials(request)) => request.clone(),
            other => panic!("a credential action was sent: {other:?}"),
        }
    }

    fn with_vault(vault: FakeVault) -> (std::sync::Arc<TestEngine>, PageSession, Rc<FakeVault>) {
        let test = TestEngine::new();
        let mut session = PageSession::new(test.clone());
        let vault = Rc::new(vault);
        session.set_vault(vault.clone());
        (test, session, vault)
    }

    /// The person's own window lists the website accounts that open in a window of their own, as
    /// the vault answers them, and tells the app; a private window asks the vault nothing.
    #[test]
    fn a_window_lists_the_persons_website_accounts_for_the_app() {
        let (_test, mut session, vault) = with_vault(FakeVault::default());
        session.list_accounts();
        session.poll();
        assert_eq!(*vault.asked.borrow(), ["accounts"]);
        let said: serde_json::Value = serde_json::from_str(&session.notes()[0]).unwrap();
        assert_eq!(said["note"], "accounts");
        let listed: serde_json::Value =
            serde_json::from_str(said["accounts"].as_str().unwrap()).unwrap();
        assert_eq!(
            listed,
            serde_json::json!([{"account": "slack-1", "service": "slack", "title": "Slack (Work)"}])
        );

        let vault = Rc::new(FakeVault::default());
        let mut private = PageSession::new_private(
            TestEngine::new(),
            std::env::temp_dir().join(format!("tilo-no-private-root-{}", std::process::id())),
        );
        private.set_vault(vault.clone());
        private.list_accounts();
        private.poll();
        assert!(vault.asked.borrow().is_empty());
        assert!(private.notes().is_empty());
    }

    /// A login action asks the engine where the page is first, and acts on the document and the
    /// site the engine names, whatever the app said: the question itself is not the person's
    /// to see.
    #[test]
    fn a_login_action_names_the_pages_own_document_and_site() {
        let (test, mut session, vault) = with_vault(FakeVault::default());
        session
            .login(
                "https://elsewhere.example",
                LoginAsk::Engine(CredentialAction::Discover),
                None,
            )
            .unwrap();
        assert!(matches!(
            last_credential(&test).action,
            CredentialAction::Status
        ));
        test.push_event(WebViewEvent::CredentialResult(reply(
            &test,
            "status",
            true,
            "https://example.org",
            "4",
        )));
        session.poll();
        let discover = last_credential(&test);
        assert!(matches!(discover.action, CredentialAction::Discover));
        assert_eq!(
            (discover.origin.as_str(), discover.document.as_str()),
            ("https://example.org", "4")
        );
        assert!(
            session.notes().is_empty(),
            "the status is not the person's to see"
        );

        let call = session
            .login("https://elsewhere.example", LoginAsk::List, Some(CALLER))
            .unwrap()
            .unwrap();
        test.push_event(WebViewEvent::CredentialResult(reply(
            &test,
            "status",
            true,
            "https://example.org",
            "4",
        )));
        session.poll();
        assert_eq!(*vault.asked.borrow(), ["logins https://example.org"]);
        assert_eq!(*vault.callers.borrow(), [CALLER]);
        assert_login_completed(&mut session, call);
        let note: serde_json::Value = serde_json::from_str(&session.notes()[0]).unwrap();
        assert_eq!(note["did"], "list");
        let accounts: serde_json::Value =
            serde_json::from_str(note["accounts"].as_str().unwrap()).unwrap();
        assert_eq!(accounts[0]["account"], "vault.item:1");
        assert_eq!(accounts[0]["username"], "ada");
    }

    /// What a person typed goes from the engine to the vault, for the site the page is at, and
    /// into no note: the app hears it was saved, and the site's logins as they are now.
    #[test]
    fn a_saved_login_goes_from_the_engine_to_the_vault_alone() {
        let (test, mut session, vault) = with_vault(FakeVault::default());
        let call = session
            .login(
                "https://example.org",
                LoginAsk::Update {
                    capture: "3".to_owned(),
                    item: "vault.item:1".to_owned(),
                },
                Some(CALLER),
            )
            .unwrap()
            .unwrap();
        test.push_event(WebViewEvent::CredentialResult(reply(
            &test,
            "status",
            true,
            "https://example.org",
            "4",
        )));
        session.poll();
        let take = last_credential(&test);
        assert!(matches!(&take.action, CredentialAction::Take { capture } if capture == "3"));
        let mut taken = reply(&test, "take", true, "https://example.org", "4");
        taken.username = Some("ada".to_owned());
        taken.password = Some(tilo_webview::ReleasedText::new(TYPED.to_owned()));
        test.push_event(WebViewEvent::CredentialResult(taken));
        session.poll();
        assert_eq!(
            *vault.kept.borrow(),
            [(
                "https://example.org".to_owned(),
                "ada".to_owned(),
                TYPED.to_owned(),
                Some("vault.item:1".to_owned())
            )]
        );
        let notes = session.notes();
        assert!(notes.iter().all(|note| !note.contains(TYPED)));
        let said: Vec<serde_json::Value> = notes
            .iter()
            .map(|note| serde_json::from_str(note).unwrap())
            .collect();
        assert_eq!(said[0]["did"], "update");
        assert_eq!(said[0]["success"], true);
        assert_eq!(said[1]["did"], "list");
        assert_eq!(*vault.callers.borrow(), [CALLER, CALLER]);
        assert_login_completed(&mut session, call);
        while session.next_event().is_some() {}
        assert!(!session.busy(), "nothing waits on the engine or the vault");
    }

    fn assert_login_completed(session: &mut PageSession, call: u32) {
        let answered = session.answers();
        assert_eq!(answered.len(), 1);
        assert_eq!(answered[0].0, call);
        let answer = answered[0]
            .1
            .as_ref()
            .expect("the login operation completed");
        assert!(answer.data.is_none() && answer.record.is_empty());
        assert!(!codec::encode(&answered[0].1).contains(KEPT));
        assert!(!codec::encode(&answered[0].1).contains(TYPED));
        assert!(!session.waiting_for(call));
    }

    fn assert_login_failed(session: &mut PageSession, call: u32, code: &str) {
        let answered = session.answers();
        assert_eq!(answered.len(), 1);
        assert_eq!(answered[0].0, call);
        assert!(matches!(&answered[0].1, Err(failure) if failure.code == code));
        assert!(!session.waiting_for(call));
    }

    /// Filling asks the vault for the site the engine says the page is at, and hands the engine
    /// the login for that document; a fill the vault refuses fills nothing and says why.
    #[test]
    fn a_fill_hands_the_vaults_login_to_the_engine_or_says_why_not() {
        let (test, mut session, vault) = with_vault(FakeVault::default());
        let call = session
            .login(
                "https://elsewhere.example",
                LoginAsk::Fill {
                    form: "2".to_owned(),
                    item: "vault.item:1".to_owned(),
                },
                Some(CALLER),
            )
            .unwrap()
            .expect("the fill waits");
        assert!(session.waiting_for(call));
        test.push_event(WebViewEvent::CredentialResult(reply(
            &test,
            "status",
            true,
            "https://example.org",
            "4",
        )));
        session.poll();
        assert_eq!(
            *vault.asked.borrow(),
            ["fill vault.item:1 https://example.org"]
        );
        assert_eq!(*vault.callers.borrow(), [CALLER]);
        let fill = last_credential(&test);
        assert_eq!(
            (fill.origin.as_str(), fill.document.as_str()),
            ("https://example.org", "4")
        );
        match &fill.action {
            CredentialAction::Fill {
                form,
                username,
                password,
            } => {
                assert_eq!((form.as_str(), username.as_str()), ("2", "ada"));
                assert_eq!(password.take().as_deref().map(String::as_str), Some(KEPT));
            }
            other => panic!("a fill: {other:?}"),
        }
        assert!(
            session.answers().is_empty(),
            "the helper has not confirmed the fill"
        );
        test.push_event(WebViewEvent::CredentialResult(reply(
            &test,
            "fill",
            true,
            "https://example.org",
            "4",
        )));
        session.poll();
        assert_login_completed(&mut session, call);
        assert!(session.notes().iter().all(|note| !note.contains(KEPT)));

        let (test, mut session, _) = with_vault(FakeVault {
            refuse_fill: Some("Browser may not fill this login yet".to_owned()),
            ..FakeVault::default()
        });
        let call = session
            .login(
                "https://example.org",
                LoginAsk::Fill {
                    form: "2".to_owned(),
                    item: "vault.item:9".to_owned(),
                },
                Some(CALLER),
            )
            .unwrap()
            .expect("the fill waits");
        assert!(session.waiting_for(call));
        test.push_event(WebViewEvent::CredentialResult(reply(
            &test,
            "status",
            true,
            "https://example.org",
            "4",
        )));
        session.poll();
        assert!(
            matches!(last_credential(&test).action, CredentialAction::Status),
            "nothing filled"
        );
        let note: serde_json::Value = serde_json::from_str(&session.notes()[0]).unwrap();
        assert_eq!(note["did"], "fill");
        assert_eq!(note["success"], false);
        assert_eq!(note["message"], "Browser may not fill this login yet");
        assert_login_failed(&mut session, call, "refused");
    }

    /// A field filled from a login goes from the vault to the engine alone: the vault is asked
    /// for the site the engine says the page is at, whatever the app said; the engine is handed
    /// the secret bound to that site, which it writes only into that site's own page; and the
    /// app hears how it ended and nothing of the secret. A login the vault does not release
    /// there (kept for another site, or not this app's to fill) fills nothing and says why.
    #[test]
    fn a_secret_field_is_filled_from_the_vault_for_the_pages_own_site_alone() {
        let (test, mut session, vault) = with_vault(FakeVault::default());
        let call = session
            .login(
                "https://bank.example",
                LoginAsk::FillField {
                    element: "e7".to_owned(),
                    item: "vault.item:1".to_owned(),
                },
                Some(CALLER),
            )
            .unwrap()
            .expect("the fill waits");
        assert!(session.waiting_for(call));
        test.push_event(WebViewEvent::CredentialResult(reply(
            &test,
            "status",
            true,
            "https://phish.example",
            "4",
        )));
        session.poll();
        assert_eq!(
            *vault.asked.borrow(),
            ["fill vault.item:1 https://phish.example"],
            "the vault decides for the engine's site, not the app's word for it"
        );
        assert_eq!(*vault.callers.borrow(), [CALLER]);
        let released = test.released_fills();
        assert_eq!(released.len(), 1, "one fill handed to the engine");
        assert_eq!(released[0].element, "e7");
        assert_eq!(released[0].at, "https://phish.example");
        assert_eq!(released[0].into, FillInto::Password);
        assert_eq!(released[0].text.as_deref(), Some(KEPT));
        assert!(session.answers().is_empty());
        session.poll();
        let notes = session.notes();
        assert!(notes.iter().all(|note| !note.contains(KEPT)));
        let said: serde_json::Value = serde_json::from_str(&notes[0]).unwrap();
        assert_eq!(said["did"], "fill_field");
        assert_eq!(said["success"], true);
        assert_login_completed(&mut session, call);
        while session.next_event().is_some() {}
        assert!(!session.busy(), "nothing waits on the engine or the vault");

        let (test, mut session, _) = with_vault(FakeVault {
            refuse_fill: Some("This login is kept for another site".to_owned()),
            ..FakeVault::default()
        });
        let call = session
            .login(
                "https://bank.example",
                LoginAsk::FillField {
                    element: "e7".to_owned(),
                    item: "vault.item:1".to_owned(),
                },
                Some(CALLER),
            )
            .unwrap()
            .expect("the fill waits");
        assert!(session.waiting_for(call));
        test.push_event(WebViewEvent::CredentialResult(reply(
            &test,
            "status",
            true,
            "https://phish.example",
            "4",
        )));
        session.poll();
        assert!(test.released_fills().is_empty(), "nothing filled");
        let note: serde_json::Value = serde_json::from_str(&session.notes()[0]).unwrap();
        assert_eq!(note["did"], "fill_field");
        assert_eq!(note["success"], false);
        assert_eq!(note["message"], "This login is kept for another site");
        assert_login_failed(&mut session, call, "refused");
    }

    /// A page the engine will not reach (not secure, or moved on) says so in the action's own
    /// answer, and nothing is asked of the engine or the vault for it.
    #[test]
    fn a_login_action_the_engine_refuses_is_answered_in_its_own_words() {
        let (test, mut session, vault) = with_vault(FakeVault::default());
        let call = session
            .login("http://example.org", LoginAsk::List, Some(CALLER))
            .unwrap()
            .unwrap();
        let before = test.commands().len();
        test.push_event(WebViewEvent::CredentialResult(reply(
            &test,
            "status",
            false,
            "http://example.org",
            "",
        )));
        session.poll();
        assert_eq!(test.commands().len(), before);
        assert_login_failed(&mut session, call, "refused");
        assert!(vault.asked.borrow().is_empty());
        let note: serde_json::Value = serde_json::from_str(&session.notes()[0]).unwrap();
        assert_eq!(note["did"], "list");
        assert_eq!(note["success"], false);
        assert_eq!(
            note["message"],
            "Page changed or secure form access is unavailable"
        );
    }

    fn field_login() -> LoginAsk {
        LoginAsk::FillField {
            element: "e7".to_owned(),
            item: "vault.item:1".to_owned(),
        }
    }

    fn secure_status(test: &std::sync::Arc<TestEngine>) -> WebViewEvent {
        WebViewEvent::CredentialResult(reply(test, "status", true, "https://example.org", "4"))
    }

    fn assert_only_reset(session: &mut PageSession) {
        let notes = session.notes();
        assert_eq!(notes.len(), 1);
        let reset: serde_json::Value = serde_json::from_str(&notes[0]).unwrap();
        assert_eq!(reset["note"], "credential");
        assert_eq!(reset["did"], "reset");
        assert_eq!(reset["success"], true);
        assert_eq!(reset["accounts"], "[]");
        assert_eq!(reset["forms"], "[]");
        assert_eq!(reset["capture"], "");
    }

    #[test]
    fn page_recovery_keeps_displayed_login_choices_bound_to_the_same_document() {
        let site = "https://example.org";
        let (engine, mut page, vault) = with_vault(FakeVault::default());
        page.open_at(site.into());
        page.poll();
        page.poll();
        let _ = page.notes();
        page.login(site, LoginAsk::Engine(CredentialAction::Discover), None)
            .unwrap();
        engine.push_event(secure_status(&engine));
        page.poll();
        let mut discovered = reply(&engine, "discover", true, site, "4");
        discovered.forms.push(tilo_webview::CredentialForm {
            id: "form-1".into(),
            username: "ada".into(),
            kind: "login".into(),
        });
        engine.push_event(WebViewEvent::CredentialResult(discovered));
        page.poll();
        assert!(page.notes().iter().any(|note| note.contains("form-1")));

        let listed = page
            .login(site, LoginAsk::List, Some(CALLER))
            .unwrap()
            .unwrap();
        engine.push_event(secure_status(&engine));
        page.poll();
        assert_login_completed(&mut page, listed);
        assert!(
            page.notes()
                .iter()
                .any(|note| note.contains("vault.item:1"))
        );
        page.login(
            site,
            LoginAsk::Engine(CredentialAction::Capture {
                form: "form-1".into(),
            }),
            None,
        )
        .unwrap();
        engine.push_event(secure_status(&engine));
        page.poll();
        let mut captured = reply(&engine, "capture", true, site, "4");
        captured.capture = Some("candidate-1".into());
        engine.push_event(WebViewEvent::CredentialResult(captured));
        page.poll();
        assert!(page.notes().iter().any(|note| note.contains("candidate-1")));

        let before = engine.commands().len();
        assert!(page.resume(site, || true));
        page.open_at(site.into());
        assert_eq!(engine.commands().len(), before);
        assert!(page.notes().is_empty(), "the same document is still open");
        assert_eq!(*vault.callers.borrow(), [CALLER]);
        assert!(
            page.vault.is_none(),
            "the old vault connection was released"
        );
        engine.push_event(WebViewEvent::LoadFinishedAt { uri: site.into() });
        page.poll();
        assert_only_reset(&mut page);
        assert_eq!(*vault.callers.borrow(), [CALLER], "no lookup was replayed");
        assert!(engine.released_fills().is_empty());
    }

    #[test]
    fn out_of_order_vault_reads_and_deletes_keep_their_own_callers() {
        let site = "https://example.org";
        let other = LoginInvocation::from_u128(2);
        let (test, mut session, vault) = with_vault(FakeVault {
            defer: true,
            ..FakeVault::default()
        });
        let list = session
            .login(site, LoginAsk::List, Some(CALLER))
            .unwrap()
            .unwrap();
        let listed = secure_status(&test);
        let delete = session
            .login(
                site,
                LoginAsk::Delete {
                    item: "vault.item:1".to_owned(),
                },
                Some(other),
            )
            .unwrap()
            .unwrap();
        test.push_event(secure_status(&test));
        test.push_event(listed);
        session.poll();
        assert_eq!(*vault.callers.borrow(), [other, CALLER]);
        assert!(session.waiting_for(list) && session.waiting_for(delete));
        assert!(session.answers().is_empty());
        session.cancel(list);
        vault.release();
        session.poll();
        assert_login_completed(&mut session, delete);
        assert!(!session.waiting_for(list));
        let notes = session.notes();
        assert_eq!(notes.len(), 1);
        let deleted: serde_json::Value = serde_json::from_str(&notes[0]).unwrap();
        assert_eq!(deleted["did"], "delete");
        assert!(session.login_deadline().is_none());
    }

    #[test]
    fn a_save_and_its_follow_up_list_share_one_live_caller_and_deadline() {
        let site = "https://example.org";
        for reload in [false, true] {
            let (test, mut session, vault) = with_vault(FakeVault {
                defer: true,
                ..FakeVault::default()
            });
            let call = session
                .login(
                    site,
                    LoginAsk::Save {
                        capture: "3".to_owned(),
                    },
                    Some(CALLER),
                )
                .unwrap()
                .unwrap();
            let deadline = session.login_deadline().unwrap();
            test.push_event(secure_status(&test));
            session.poll();
            let mut taken = reply(&test, "take", true, site, "4");
            taken.username = Some("ada".to_owned());
            taken.password = Some(tilo_webview::ReleasedText::new(TYPED.to_owned()));
            test.push_event(WebViewEvent::CredentialResult(taken));
            session.poll();
            assert!(session.waiting_for(call));
            assert_eq!(*vault.callers.borrow(), [CALLER]);
            vault.release();
            session.poll();
            assert!(session.waiting_for(call));
            assert!(session.answers().is_empty());
            assert_eq!(session.login_deadline(), Some(deadline));
            assert_eq!(*vault.callers.borrow(), [CALLER, CALLER]);
            if reload {
                test.push_event(WebViewEvent::UriChanged(site.into()));
            }
            vault.release();
            session.poll();
            // The save committed before the reload. No stale list can cross that boundary.
            assert_login_completed(&mut session, call);
            if reload {
                assert_only_reset(&mut session);
            } else {
                let notes = session.notes();
                assert_eq!(notes.len(), 2);
                let listed: serde_json::Value = serde_json::from_str(&notes[1]).unwrap();
                assert_eq!(listed["did"], "list");
            }
            assert!(session.login_deadline().is_none());
        }
    }

    #[test]
    fn reloading_the_same_address_discards_every_pending_vault_reply() {
        let site = "https://example.org";
        for ask in [
            LoginAsk::List,
            LoginAsk::Delete {
                item: "vault.item:1".to_owned(),
            },
            LoginAsk::Save {
                capture: "3".to_owned(),
            },
            LoginAsk::Update {
                capture: "3".to_owned(),
                item: "vault.item:1".to_owned(),
            },
            LoginAsk::Fill {
                form: "1".to_owned(),
                item: "vault.item:1".to_owned(),
            },
            field_login(),
        ] {
            let (test, mut session, vault) = with_vault(FakeVault {
                defer: true,
                ..FakeVault::default()
            });
            test.push_event(WebViewEvent::UriChanged(site.to_owned()));
            session.poll();
            assert!(
                session.notes().is_empty(),
                "no login to reset on first load"
            );
            let saving = matches!(ask, LoginAsk::Save { .. } | LoginAsk::Update { .. });
            let call = session.login(site, ask, Some(CALLER)).unwrap().unwrap();
            test.push_event(secure_status(&test));
            session.poll();
            if saving {
                let mut taken = reply(&test, "take", true, site, "4");
                taken.username = Some("ada".to_owned());
                taken.password = Some(tilo_webview::ReleasedText::new(TYPED.to_owned()));
                test.push_event(WebViewEvent::CredentialResult(taken));
                session.poll();
            }
            assert_eq!(vault.held.borrow().len(), 1);
            assert!(session.answers().is_empty());
            vault.release();
            test.push_event(WebViewEvent::LoadFinishedAt {
                uri: site.to_owned(),
            });
            session.poll();
            assert_only_reset(&mut session);
            assert!(test.released_fills().is_empty());
            assert!(!test.commands().iter().any(|command| matches!(
                command,
                WebViewCommand::Credentials(CredentialRequest {
                    action: CredentialAction::Fill { .. },
                    ..
                })
            )));
            assert!(
                vault.held.borrow().is_empty(),
                "an obsolete save does not re-list logins"
            );
            assert_login_failed(&mut session, call, "cancelled");
            assert_eq!(*vault.callers.borrow(), [CALLER]);
            assert!(session.login_deadline().is_none());
        }
    }

    #[test]
    fn a_new_document_drops_the_pages_previous_forms_captures_and_late_takes() {
        let site = "https://example.org";
        for ask in [
            LoginAsk::Engine(CredentialAction::Discover),
            LoginAsk::Engine(CredentialAction::Capture {
                form: "2".to_owned(),
            }),
            LoginAsk::Save {
                capture: "3".to_owned(),
            },
        ] {
            let (test, mut session, vault) = with_vault(FakeVault::default());
            session.login(site, ask, Some(CALLER)).unwrap();
            test.push_event(secure_status(&test));
            session.poll();
            let requested = last_credential(&test);
            let mut late = reply(&test, requested.action.name(), true, site, "4");
            let password = tilo_webview::ReleasedText::new(TYPED.to_owned());
            if matches!(requested.action, CredentialAction::Take { .. }) {
                late.password = Some(password.clone());
                late.username = Some("ada".to_owned());
            }
            test.push_event(WebViewEvent::UriChanged(format!("{site}/other")));
            session.poll();
            assert_only_reset(&mut session);
            test.push_event(WebViewEvent::CredentialResult(late));
            session.poll();
            assert!(vault.kept.borrow().is_empty());
            assert!(session.notes().is_empty());
            if matches!(requested.action, CredentialAction::Take { .. }) {
                assert!(password.held_bytes().is_none());
            }
        }
    }

    #[test]
    fn a_cancelled_status_cannot_start_a_later_fill_or_receive_its_answer() {
        let site = "https://example.org";
        let (test, mut session, vault) = with_vault(FakeVault::default());
        let cancelled = session
            .login(site, field_login(), Some(CALLER))
            .unwrap()
            .unwrap();
        let first = secure_status(&test);
        session
            .login(site, LoginAsk::Engine(CredentialAction::Cancel), None)
            .unwrap();
        assert_login_failed(&mut session, cancelled, "cancelled");
        assert_only_reset(&mut session);
        let second = session
            .login(site, field_login(), Some(CALLER))
            .unwrap()
            .unwrap();
        let current = secure_status(&test);
        test.push_event(first);
        session.poll();
        assert!(vault.asked.borrow().is_empty());
        assert!(session.waiting_for(second));
        test.push_event(current);
        session.poll();
        assert_eq!(test.released_fills().len(), 1);
        // The answer to the internal field write is already queued. Cancelling now must
        // discard that reply too, including all the page's record data.
        session.cancel(second);
        session.poll();
        assert!(!session.waiting_for(second));
        assert!(session.answers().is_empty());
        assert!(session.notes().is_empty());
        assert!(
            test.commands()
                .iter()
                .any(|command| matches!(command, WebViewCommand::CancelPage { .. }))
        );
    }

    #[test]
    fn an_unanswered_fill_expires_once_and_never_writes_a_late_secret() {
        let (test, mut session, vault) = with_vault(FakeVault {
            defer: true,
            ..FakeVault::default()
        });
        let call = session
            .login("https://example.org", field_login(), Some(CALLER))
            .unwrap()
            .unwrap();
        let deadline = session
            .login_deadline()
            .expect("the idle window has a wake");
        test.push_event(secure_status(&test));
        session.poll();
        assert!(session.waiting_for(call));
        assert_eq!(session.login_deadline(), Some(deadline));
        tilo_clock::testing::with_monotonic_time(deadline, || session.poll());
        assert_login_failed(&mut session, call, "timeout");
        assert!(session.login_deadline().is_none());
        assert_eq!(session.notes().len(), 1);
        vault.release();
        session.poll();
        assert!(test.released_fills().is_empty());
        assert!(session.answers().is_empty());
        assert!(session.notes().is_empty());
    }

    /// A page with no vault to ask (a private one) is offered no logins and keeps none.
    #[test]
    fn a_page_without_a_vault_offers_and_keeps_no_logins() {
        let test = TestEngine::new();
        let mut session = PageSession::new(test.clone());
        let refused = session
            .login(
                "https://example.org",
                LoginAsk::Save {
                    capture: "3".to_owned(),
                },
                Some(CALLER),
            )
            .unwrap_err();
        assert_eq!(refused, logins::NO_VAULT);
        assert!(test.commands().is_empty(), "nothing is taken from the form");
        let note: serde_json::Value = serde_json::from_str(&session.notes()[0]).unwrap();
        assert_eq!(note["did"], "save");
        assert_eq!(note["success"], false);
        assert_eq!(note["message"], logins::NO_VAULT);
    }

    /// A private page's profile is its window's alone and goes when the page does: nothing it
    /// read or signed in to is kept for the next window.
    #[test]
    fn a_private_page_owns_the_profile_it_goes_with() {
        let root = tilo_webview::chromium::allocate_private_root().expect("a private root");
        assert!(
            tilo_webview::chromium::is_owned_private_root(&root),
            "a root this browser made is one it may remove"
        );
        let session = PageSession::new_private(TestEngine::new(), root.clone());
        assert!(session.is_private());
        assert!(session.withholds_captures());
        drop(session);
        assert!(!root.exists(), "the private profile goes with the page");
    }

    #[test]
    fn a_private_page_only_sends_its_owners_requests_to_the_engine() {
        let engine = TestEngine::new();
        let root = tilo_webview::chromium::allocate_private_root().expect("a private root");
        let owner = PageActor::listed("owner");
        let stranger = PageActor::listed("other");
        let mut session = PageSession::new_private_for(engine.clone(), root, owner.clone());
        let url = "https://example.test/denied";
        let denied = [
            session.ask(None, PageRequest::Log { since: 0 }),
            session.ask(stranger.clone(), PageRequest::Fields { frame: None }),
            session.navigate(url.to_owned()),
            session.navigate_for(stranger.as_ref(), url.to_owned()),
        ];
        let answers = session.answers();
        assert_eq!(answers.len(), denied.len());
        for ((id, answer), expected) in answers.into_iter().zip(denied) {
            assert_eq!(id, expected);
            assert_eq!(answer.unwrap_err().code, "refused");
        }
        assert!(engine.commands().is_empty());
        let read = session.ask(owner, PageRequest::Fields { frame: None });
        session.poll();
        assert!(matches!(session.answers().as_slice(), [(id, Ok(_))] if *id == read));
        assert_eq!(engine.commands().len(), 1);
    }

    #[test]
    fn isolation_survives_a_failed_start_and_visitors_still_hold_departures() {
        let failed = PageSession::unavailable_private("No temporary directory".to_owned());
        assert!(failed.is_private());
        assert!(failed.withholds_captures());
        let engine = TestEngine::new();
        let root = tilo_webview::chromium::allocate_private_root().expect("a visitor root");
        let visitor = PageSession::new_visitor(engine.clone(), root.clone());
        assert!(visitor.is_private());
        assert!(
            !visitor.withholds_captures(),
            "the owner can review an agent"
        );
        assert!(engine.holds_departures());
        drop(visitor);
        assert!(!root.exists(), "the visitor's profile goes with its window");
    }

    #[test]
    fn a_finished_page_offers_reload_only_for_the_current_address() {
        let test = TestEngine::new();
        let mut page = PageSession::new(test.clone());
        let current = "https://example.org/second";
        test.push_event(WebViewEvent::UriChanged(current.into()));
        test.push_event(WebViewEvent::LoadFinishedAt {
            uri: "https://example.org/first".into(),
        });
        page.poll();
        assert!(page.asks().loading);
        test.push_event(WebViewEvent::TitleChanged("Reading room".into()));
        test.push_event(WebViewEvent::LoadFinishedAt {
            uri: current.into(),
        });
        page.poll();
        assert!(!page.asks().loading);
        assert_eq!(page.asks().title, "Reading room");
        test.push_event(WebViewEvent::UriChanged("https://example.org/third".into()));
        page.poll();
        assert!(page.asks().title.is_empty());
    }

    #[test]
    fn only_an_available_ordinary_document_can_be_offered() {
        let test = TestEngine::new();
        let mut session = PageSession::new(test.clone());
        let url = "https://example.org/read";
        assert_eq!(session.continuable_address(), None);
        test.push_event(WebViewEvent::UriChanged(url.into()));
        session.poll();
        assert_eq!(session.continuable_address(), Some(url));
        test.push_event(WebViewEvent::LoadFailed {
            uri: url.into(),
            error: "offline".into(),
        });
        session.poll();
        assert!(session.shows_address(url));
        assert_eq!(session.continuable_address(), None);
        test.push_event(WebViewEvent::LoadFinishedAt { uri: url.into() });
        session.poll();
        assert_eq!(session.continuable_address(), Some(url));
        test.push_event(WebViewEvent::RendererTerminated);
        session.poll();
        assert_eq!(session.continuable_address(), None);
        for visitor in [false, true] {
            let engine = TestEngine::new();
            let root = tilo_webview::chromium::allocate_private_root().unwrap();
            let mut isolated = if visitor {
                PageSession::new_visitor(engine.clone(), root)
            } else {
                PageSession::new_private(engine.clone(), root)
            };
            engine.push_event(WebViewEvent::UriChanged(url.into()));
            isolated.poll();
            assert!(isolated.shows_address(url));
            assert_eq!(isolated.continuable_address(), None);
        }
    }

    /// A page that is not private keeps this device's profile.
    #[test]
    fn an_ordinary_page_is_not_private() {
        assert!(!PageSession::new(TestEngine::new()).is_private());
    }

    #[test]
    fn page_recovery_keeps_only_the_exact_drawing_until_repaint_or_navigation() {
        let engine = TestEngine::new();
        let mut page = PageSession::new(engine.clone());
        let url = "https://page.test/article";
        page.open_at(url.into());
        page.poll();
        page.poll();
        let _ = page.notes();
        let original = page.engine().frames().lock().unwrap().clone().unwrap();
        assert!(!page.showed_frame(&original));
        assert!(!page.pause_picture(&original));
        page.painted(&original);
        assert!(page.pause_picture(&original));
        assert!(!page.resume(url, || false));
        assert!(!page.awaiting_paint());
        assert!(page.paused_picture().is_none());
        assert!(page.resume(url, || true));
        assert!(page.awaiting_paint());
        assert!(page.showed_frame(&original));

        // The same article painted again at the same size has identical
        // pixels. It is still a different drawing.
        engine.hold_frames(false);
        let next = page.engine().frames().lock().unwrap().clone().unwrap();
        assert_eq!(next.rgba, original.rgba);
        assert!(!page.showed_frame(&next));
        assert!(!page.pause_picture(&next));
        assert!(Arc::ptr_eq(
            &page.paused_picture().unwrap().rgba,
            &original.rgba
        ));
        page.painted(&next);
        assert!(!page.awaiting_paint());
        assert!(page.paused_picture().is_none());
        assert!(!page.showed_frame(&original));

        assert!(page.pause_picture(&next));
        assert!(page.resume(url, || true));
        engine.push_event(WebViewEvent::UriChanged(url.into()));
        page.poll();
        assert!(!page.showed_frame(&next));
        assert!(!page.pause_picture(&next));
        assert!(page.paused_picture().is_none());
    }

    #[test]
    fn page_recovery_needs_an_idle_ordinary_document_and_a_live_recipient() {
        let address = "https://page.test/one";
        let settled = |page: &mut PageSession| {
            page.open_at(address.into());
            page.poll();
            page.poll();
            let _ = page.notes();
            assert!(page.shows_address(address));
        };
        let engine = TestEngine::new();
        let mut page = PageSession::new(engine.clone());
        settled(&mut page);
        assert!(page.can_resume(address));
        let held = tilo_engine_loader::kept::keep(page.keeper, "pending".into());
        assert!(!page.resume(address, || false));
        assert_eq!(
            tilo_engine_loader::kept::redeem(&held).as_deref(),
            Some("pending")
        );
        let action = page.ask(None, PageRequest::Fields { frame: None });
        assert!(!page.resume(address, || panic!("a page call is still pending")));
        page.poll();
        assert!(matches!(page.answers().as_slice(), [(id, _)] if *id == action));
        let held = tilo_engine_loader::kept::keep(page.keeper, "pending".into());
        let before = engine.commands().len();
        assert!(page.resume(address, || true));
        page.open_at(address.into());
        assert_eq!(engine.commands().len(), before, "no replay or second load");
        assert_eq!(tilo_engine_loader::kept::redeem(&held), None);

        let (send, arriving) = mpsc::channel();
        let mut account = PageSession::new_arriving(TestEngine::new(), arriving);
        send.send(Ok(Arrived {
            engine: TestEngine::new(),
            url: address.into(),
            held: Box::new(()),
        }))
        .unwrap();
        settled(&mut account);
        assert!(!account.resume(address, || panic!("a website account cannot move")));
        for visitor in [false, true] {
            let root = tilo_webview::chromium::allocate_private_root().unwrap();
            let mut isolated = if visitor {
                PageSession::new_visitor(TestEngine::new(), root)
            } else {
                PageSession::new_private(TestEngine::new(), root)
            };
            settled(&mut isolated);
            assert!(!isolated.resume(address, || panic!("a disposable profile cannot move")));
        }
    }

    /// The page written as a PDF is the app's note, naming the file the engine wrote and what
    /// it is called.
    #[test]
    fn a_printed_page_is_a_note_naming_the_pdf() {
        let test = TestEngine::new();
        let mut session = PageSession::new(test.clone());
        test.push_event(WebViewEvent::PrintResult {
            request_id: 1,
            ok: true,
            path: "/home/ada/.local/share/tilo/chromium/print/Example page.pdf".into(),
            name: "Example page.pdf".into(),
            message: String::new(),
        });
        session.poll();
        let note: serde_json::Value =
            serde_json::from_str(&session.notes()[0]).expect("the note is JSON");
        assert_eq!(note["note"], "print");
        assert_eq!(note["ok"], true);
        assert_eq!(
            note["path"],
            "/home/ada/.local/share/tilo/chromium/print/Example page.pdf"
        );
        assert_eq!(note["name"], "Example page.pdf");
    }

    /// An extension's toolbar button is what the engine last said of it, and a reset takes them
    /// all away; the button a press opens a page from is a popup the app keeps as a page.
    #[test]
    fn an_extensions_toolbar_button_is_what_the_engine_last_said() {
        let test = TestEngine::new();
        let mut session = PageSession::new(test.clone());
        test.push_event(WebViewEvent::ExtensionAction {
            id: "abcdefghijklmnopabcdefghijklmnop".to_owned(),
            global: false,
            change: tilo_webview::ExtensionActionChange {
                badge: Some(Some("3".to_owned())),
                title: Some(Some("Read later".to_owned())),
                popup: None,
                enabled: None,
                icon: None,
            },
        });
        test.push_event(WebViewEvent::ExtensionAction {
            id: "ponmlkjihgfedcbaponmlkjihgfedcba".to_owned(),
            global: false,
            change: tilo_webview::ExtensionActionChange {
                enabled: Some(Some(false)),
                ..Default::default()
            },
        });
        session.poll();
        let buttons = &session.asks().extension_buttons;
        assert_eq!(buttons.len(), 2, "two buttons: {buttons:?}");
        assert!(buttons[0].enabled, "a button nobody dimmed takes a press");
        assert!(
            !buttons[1].enabled,
            "a button its extension dimmed does not"
        );
        assert_eq!(buttons[0].badge, "3");
        assert_eq!(buttons[0].title, "Read later");

        test.push_event(WebViewEvent::ExtensionActionReset);
        session.poll();
        assert!(
            session.asks().extension_buttons.is_empty(),
            "a reset takes them all away"
        );

        test.push_event(WebViewEvent::ExtensionOpenPopup {
            id: "abcdefghijklmnopabcdefghijklmnop".to_owned(),
            url: "https://example.org/popup".to_owned(),
        });
        session.poll();
        let note: serde_json::Value = serde_json::from_str(&session.notes()[0]).expect("a note");
        assert_eq!(note["note"], "open");
        assert_eq!(note["url"], "https://example.org/popup");
        assert_eq!(note["popup"], true, "a popup is shown as a page of its own");
    }

    /// An extension's notification is kept while it shows and gone when the extension takes it
    /// back, and the person's press on one of its buttons reaches the engine by number.
    #[test]
    fn an_extensions_notification_is_kept_until_the_extension_takes_it_back() {
        let test = TestEngine::new();
        let mut session = PageSession::new(test.clone());
        test.push_event(WebViewEvent::ExtensionNotification {
            id: "abcdefghijklmnopabcdefghijklmnop".to_owned(),
            notification: "n1".to_owned(),
            notice: Some(tilo_webview::ExtensionNotice {
                title: "Saved".to_owned(),
                message: "Three pages kept".to_owned(),
                context: String::new(),
                items: Vec::new(),
                buttons: vec!["Open".to_owned(), "Later".to_owned()],
                progress: None,
                silent: false,
            }),
        });
        session.poll();
        let notices = &session.asks().extension_notices;
        assert_eq!(notices.len(), 1, "one notification: {notices:?}");
        assert_eq!(notices[0].title, "Saved");
        assert_eq!(notices[0].buttons, ["Open", "Later"]);

        test.push_event(WebViewEvent::ExtensionNotification {
            id: "abcdefghijklmnopabcdefghijklmnop".to_owned(),
            notification: "n1".to_owned(),
            notice: None,
        });
        session.poll();
        assert!(
            session.asks().extension_notices.is_empty(),
            "the extension took it back"
        );
    }

    /// A page a script opened (a popup the site sized, a plain new tab) is a note the window
    /// hands the app, never the page's own event.
    #[test]
    fn pages_a_script_opens_are_notes_for_the_app() {
        let test = TestEngine::new();
        let engine: SharedEngine = test.clone();
        let mut session = PageSession::new(engine.clone());
        test.push_new_tab_request("https://example.org/new");
        // The page holds a popup for a window that asked for them, which is what the session
        // says at each poll.
        engine.accept_popups();
        test.push_popup(9, "https://example.org/sign-in", 420, 640);
        session.poll();
        let notes = session.notes();
        assert_eq!(notes.len(), 2, "a new tab and a popup: {notes:?}");
        let parsed: Vec<serde_json::Value> = notes
            .iter()
            .map(|note| serde_json::from_str(note).expect("a note is JSON"))
            .collect();
        assert_eq!(parsed[0]["note"], "open");
        assert_eq!(parsed[0]["url"], "https://example.org/new");
        assert_eq!(parsed[0]["popup"], false);
        // The popup is adopted into the window's second engine, which is the panel the window
        // draws beside the page, and it is there the app is told of it.
        assert_eq!(parsed[1]["note"], "panel");
        assert_eq!(parsed[1]["open"], true);
        assert_eq!(parsed[1]["kind"], "popup");
        assert_eq!(parsed[1]["url"], "https://example.org/sign-in");
        let panel = session.panel().expect("the popup is shown beside the page");
        assert_eq!(panel.kind, "popup");
        assert_eq!(panel.url, "https://example.org/sign-in");
        assert!(session.panel_engine().is_some());
    }

    /// Like a busy host, accept the command but leave the first article in the
    /// renderer until the test dispatches the queued navigation.
    #[test]
    fn document_reads_cannot_overtake_queued_history_or_reload() {
        use tilo_webview::WebViewEngine;
        struct Busy {
            engine: Arc<TestEngine>,
            queued: std::sync::Mutex<Option<WebViewCommand>>,
        }
        impl WebViewEngine for Busy {
            fn send(&self, command: WebViewCommand) {
                match command {
                    WebViewCommand::GoBack
                    | WebViewCommand::GoForward
                    | WebViewCommand::Reload
                    | WebViewCommand::ScopedNavigation { .. } => {
                        assert!(self.queued.lock().unwrap().replace(command).is_none());
                    }
                    _ => self.engine.send(command),
                }
            }
            fn navigate_owned(
                &self,
                request_id: u32,
                command: NavigationCommand,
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
        let engine = TestEngine::new();
        let busy = Arc::new(Busy {
            engine: engine.clone(),
            queued: std::sync::Mutex::new(None),
        });
        let mut page = PageSession::new(busy.clone());
        let local = "https://paper.example.test/local";
        let sports = "https://paper.example.test/sports";
        for url in [local, sports] {
            engine.send(WebViewCommand::Navigate(url.into()));
            page.poll();
        }
        let reader = PageActor::listed("reader");
        let outline = || PageRequest::Outline {
            from: None,
            frame: None,
        };
        for (command, destination) in [
            (WebViewCommand::GoBack, local),
            (WebViewCommand::GoForward, sports),
            (WebViewCommand::Reload, sports),
        ] {
            page.command(command);
            let read = page.ask(reader.clone(), outline());
            let log = page.ask(reader.clone(), PageRequest::Log { since: 0 });
            page.poll();
            let results = page.answers();
            assert!(
                matches!(results.as_slice(), [(id, Err(why)), (other, Ok(_))]
                if *id == read && why.code == "refused" && *other == log),
                "read overtook navigation: {results:?}"
            );
            assert!(!engine.commands().iter().any(
                |cmd| matches!(cmd, WebViewCommand::Page { request_id, .. } if *request_id == read)
            ));
            engine.send(busy.queued.lock().unwrap().take().unwrap());
            page.poll();
            let fresh = page.ask(reader.clone(), outline());
            page.poll();
            assert!(matches!(page.answers().as_slice(), [(id, Ok(answer))]
                if *id == fresh && answer.url == destination));
        }
    }

    #[test]
    fn document_reads_require_a_new_receipt_after_an_interrupted_view_load() {
        let engine = TestEngine::new();
        engine.hold_navigation_outcomes();
        let mut page = PageSession::new(engine.clone());
        let article = "https://paper.example.test/weather";
        let read = |page: &mut PageSession| {
            let id = page.ask(
                PageActor::listed("reader"),
                PageRequest::Fields { frame: None },
            );
            page.poll();
            let mut answers = page.answers();
            assert_eq!(answers.len(), 1);
            let (answered, result) = answers.pop().unwrap();
            assert_eq!(answered, id);
            result
        };
        page.open_at(article.into());
        let first = match engine.commands().as_slice() {
            [WebViewCommand::ScopedNavigation { request_id, .. }] => *request_id,
            _ => panic!("a view load needs an owner"),
        };
        let replacement = page.navigate(article.into());
        page.cancel(replacement);
        engine.release_navigation(replacement);
        engine.release_navigation(first);
        assert_eq!(read(&mut page).unwrap_err().code, "refused");
        assert!(!page.can_resume(article));

        let retry = page.navigate(article.into());
        // Chromium retires the renderer before it fails the owner.
        engine.push_event(WebViewEvent::RendererTerminated);
        engine.push_event(WebViewEvent::NavigationOutcome {
            request_id: retry,
            uri: article.into(),
            error: Some("Renderer terminated".into()),
        });
        engine.release_navigation(retry);
        page.poll();
        assert!(matches!(page.answers().as_slice(), [(id, Err(why))]
            if *id == retry && why.message == "Renderer terminated"));
        assert_eq!(read(&mut page).unwrap_err().code, "refused");

        let fresh = page.navigate(article.into());
        engine.release_navigation(fresh);
        page.poll();
        assert!(matches!(page.answers().as_slice(), [(id, Ok(_))] if *id == fresh));
        assert_eq!(read(&mut page).unwrap().url, article);
    }

    #[test]
    fn document_reads_cannot_follow_an_unconfirmed_visual_only_address() {
        let engine = TestEngine::new();
        let mut page = PageSession::new(engine.clone());
        let long = format!(
            "https://paper.example.test/{}",
            "x".repeat(NavigationCommand::MAX_URL_BYTES)
        );
        page.open_at(long.clone());
        assert_eq!(engine.current_uri(), Some(long));
        let reader = PageActor::listed("reader");
        let read = page.ask(reader.clone(), PageRequest::Fields { frame: None });
        page.poll();
        assert!(
            matches!(page.answers().as_slice(), [(id, Err(why))] if *id == read && why.code == "refused")
        );
        let gone = "https://paper.example.test/gone";
        engine.fail_address(gone, "Article unavailable");
        page.open_at(gone.into());
        let failed = page.ask(reader.clone(), PageRequest::Fields { frame: None });
        page.poll();
        assert!(matches!(page.answers().as_slice(), [(id, Err(_))] if *id == failed));
        assert!(std::iter::from_fn(|| page.next_event()).any(|event|
            matches!(event, WebViewEvent::LoadFailed { uri, error } if uri == gone && error == "Article unavailable")));
        let local = "https://paper.example.test/local";
        page.open_at(local.into());
        let fresh = page.ask(reader, PageRequest::Fields { frame: None });
        page.poll();
        assert!(
            matches!(page.answers().as_slice(), [(id, Ok(reply))] if *id == fresh && reply.url == local)
        );
    }

    #[test]
    fn document_reads_ignore_unowned_failures_and_recycled_outcomes() {
        let engine = TestEngine::new();
        let mut page = PageSession::new(engine.clone());
        let url = "https://paper.example.test/local";
        engine.hold_navigation_outcomes();
        let nav = page.navigate(url.into());
        engine.push_event(WebViewEvent::LoadFailed {
            uri: url.into(),
            error: "older load".into(),
        });
        engine.push_event(WebViewEvent::PageResult {
            request_id: nav,
            result: Ok(navigation_reply("https://paper.example.test/old".into())),
        });
        page.poll();
        assert!(
            page.waiting_for(nav),
            "an unowned failure ended the new navigation"
        );
        engine.release_navigation(nav);
        page.poll();
        assert!(matches!(page.answers().as_slice(), [(id, Ok(_))] if *id == nav));
        let reader = PageActor::listed("reader");
        let cancelled = page.ask(reader.clone(), PageRequest::Fields { frame: None });
        page.cancel(cancelled);
        let read = page.ask(reader, PageRequest::Fields { frame: None });
        engine.push_event(WebViewEvent::PageResult {
            request_id: cancelled,
            result: Ok(navigation_reply("https://paper.example.test/old".into())),
        });
        engine.push_event(WebViewEvent::NavigationOutcome {
            request_id: nav,
            uri: url.into(),
            error: Some("late".into()),
        });
        page.poll();
        assert!(matches!(page.answers().as_slice(), [(id, Ok(_))] if *id == read));
    }

    #[test]
    fn document_reads_distinguish_a_fragment_from_returning_to_a_previous_article() {
        let engine = TestEngine::new();
        let mut page = PageSession::new(engine.clone());
        let article = "https://paper.example.test/weather";
        page.open_at(article.into());
        page.poll();
        let reader = PageActor::listed("reader");
        let read =
            |page: &mut PageSession| page.ask(reader.clone(), PageRequest::Fields { frame: None });
        let previous = read(&mut page);
        let fragment = page.navigate(format!("{article}#today"));
        page.poll();
        assert!(
            matches!(page.answers().as_slice(), [(id, Err(why)), (nav, Ok(_))]
            if *id == previous && why.code == "refused" && *nav == fragment)
        );
        let current = read(&mut page);
        page.poll();
        assert!(matches!(page.answers().as_slice(), [(id, Ok(_))] if *id == current));

        // A site-initiated change was reported since the window last polled.
        // Going back to weather is now a full navigation, even with a fragment.
        engine.push_event(WebViewEvent::UriChanged(
            "https://paper.example.test/sports".into(),
        ));
        engine.hold_navigation_outcomes();
        let back = page.navigate(format!("{article}#tomorrow"));
        let early = read(&mut page);
        page.poll();
        assert!(page.waiting_for(back));
        assert!(matches!(page.answers().as_slice(), [(id, Err(why))]
            if *id == early && why.code == "refused"));
        engine.release_navigation(back);
        page.poll();
        assert!(matches!(page.answers().as_slice(), [(id, Ok(_))] if *id == back));
    }

    #[test]
    fn document_reads_after_stop_wait_for_the_matching_outcome() {
        let engine = TestEngine::new();
        let mut page = PageSession::new(engine.clone());
        let url = "https://paper.example.test/local";
        page.open_at(url.into());
        page.poll();
        engine.hold_navigation_outcomes();
        page.command(WebViewCommand::Reload);
        let reload = engine
            .commands()
            .into_iter()
            .find_map(|command| match command {
                WebViewCommand::ScopedNavigation {
                    request_id,
                    command: NavigationCommand::Reload,
                } => Some(request_id),
                _ => None,
            })
            .unwrap();
        page.command(WebViewCommand::StopLoading);
        assert!(engine.commands().contains(&WebViewCommand::StopLoading));
        let fields = |page: &mut PageSession| {
            page.ask(
                PageActor::listed("reader"),
                PageRequest::Fields { frame: None },
            )
        };
        let blocked = fields(&mut page);
        page.poll();
        assert!(
            matches!(page.answers().as_slice(), [(id, Err(why))] if *id == blocked && why.code == "refused")
        );
        engine.push_event(WebViewEvent::NavigationOutcome {
            request_id: reload,
            uri: url.into(),
            error: Some("Navigation was stopped".into()),
        });
        let retry = fields(&mut page);
        page.poll();
        assert!(
            matches!(page.answers().as_slice(), [(id, Ok(reply))] if *id == retry && reply.url == url)
        );

        let nav = page.navigate("https://paper.example.test/sports".into());
        page.cancel(nav);
        assert!(
            engine
                .commands()
                .contains(&WebViewCommand::CancelScopedNavigation { request_id: nav })
        );
        engine.release_navigation(nav);
        page.poll();
        assert!(page.answers().is_empty());
        assert!(!page.waiting_for(nav));
    }

    #[test]
    fn document_reads_wait_for_a_committed_navigation() {
        let engine = TestEngine::new();
        engine.hold_navigation_outcomes();
        let mut page = PageSession::new(engine.clone());
        let article = "https://paper.example.test/weather";
        let nav = page.navigate(article.into());
        let read = || PageRequest::Outline {
            from: None,
            frame: None,
        };
        let actor = PageActor::listed("reader");
        let early = page.ask(actor.clone(), read());
        page.poll();
        assert!(matches!(page.answers().as_slice(), [(id, Err(failure))]
            if *id == early && failure.code == "refused"));
        assert!(
            !engine
                .commands()
                .iter()
                .any(|cmd| matches!(cmd, WebViewCommand::Page { .. }))
        );
        assert!(page.waiting_for(nav));
        engine.release_navigation(nav);
        page.poll();
        assert!(matches!(page.answers().as_slice(), [(id, Ok(_))] if *id == nav));
        let fresh = page.ask(actor, read());
        page.poll();
        assert!(matches!(page.answers().as_slice(), [(id, Ok(reply))]
            if *id == fresh && reply.url == article));
    }

    #[test]
    fn document_reads_retire_even_when_a_reload_keeps_the_address() {
        let engine = TestEngine::new();
        let mut page = PageSession::new(engine);
        let article = "https://paper.example.test/local";
        let reader = PageActor::listed("reader");
        let outline = || PageRequest::Outline {
            from: None,
            frame: None,
        };
        page.open_at(article.into());
        let first = page.ask(reader.clone(), outline());
        page.poll();
        assert!(matches!(page.answers().as_slice(), [(id, Ok(reply))]
            if *id == first && reply.url == article));

        // An already buffered answer and one still in the engine's queue.
        let fields = page.ask(reader.clone(), PageRequest::Fields { frame: None });
        page.poll();
        let read = page.ask(reader.clone(), outline());
        page.command(WebViewCommand::Reload);
        page.poll();
        let answers = page.answers();
        assert_eq!(answers.len(), 2);
        for ((id, result), expected) in answers.into_iter().zip([fields, read]) {
            assert_eq!(id, expected);
            assert_eq!(result.unwrap_err().code, "refused");
        }
        assert!(!page.waiting_for(read));
        let fresh = page.ask(reader, outline());
        page.poll();
        assert!(matches!(page.answers().as_slice(), [(id, Ok(reply))]
            if *id == fresh && reply.url == article));
    }

    #[test]
    fn document_reads_drop_old_results_without_rewriting_other_outcomes() {
        let engine = TestEngine::new();
        let mut page = PageSession::new(engine.clone());
        let reader = PageActor::listed("reader");
        let fields = || PageRequest::Fields { frame: None };
        let cancelled = page.ask(reader.clone(), fields());
        page.cancel(cancelled);
        let buffered = page.ask(reader.clone(), fields());
        page.poll();
        page.cancel(buffered);
        engine.push_page_reply(Err(PageFailure::new("denied", "Reading was declined")));
        let refused = page.ask(reader.clone(), fields());
        let read = page.ask(reader.clone(), fields());
        let log = page.ask(reader.clone(), PageRequest::Log { since: 0 });
        // The engine reports a different document after answering, in the same batch.
        engine.push_event(WebViewEvent::UriChanged(
            "https://paper.example.test/sport".into(),
        ));
        page.poll();
        assert!(matches!(page.answers().as_slice(),
            [(a, Err(denied)), (b, Err(stale)), (c, Ok(_))]
            if *a == refused && denied.code == "denied" && *b == read
                && stale.code == "refused" && *c == log));
        let last = page.ask(reader, fields());
        engine.push_event(WebViewEvent::RendererTerminated);
        page.poll();
        assert!(matches!(page.answers().as_slice(), [(id, Err(_))] if *id == last));
        page.poll();
        assert!(page.answers().is_empty());
    }

    #[test]
    fn a_cancelled_action_holds_neither_the_page_nor_an_answer() {
        let engine: SharedEngine = TestEngine::new();
        let mut session = PageSession::new(engine.clone());
        let action = session.ask(
            None,
            PageRequest::Outline {
                from: None,
                frame: None,
            },
        );
        session.cancel(action);
        assert!(!session.waiting_for(action));
        session.poll();
        assert!(
            session.answers().is_empty(),
            "a cancelled action has no answer"
        );
    }

    fn note_of(notes: &[String]) -> serde_json::Value {
        serde_json::from_str(notes.last().expect("a note")).expect("a note is JSON")
    }

    /// An extension's side panel opens in a page of its own, in a second engine of the window's
    /// that is told whose panel it is first, and closes when the extension or the person says so.
    #[test]
    fn an_extensions_side_panel_opens_beside_the_page_and_closes() {
        let test = TestEngine::new();
        let mut session = PageSession::new(test.clone());
        let id = "abcdefghijklmnopabcdefghijklmnop".to_owned();
        let url = format!("chrome-extension://{id}/panel.html");
        test.push_event(WebViewEvent::ExtensionSidePanel {
            id: id.clone(),
            change: ExtensionSidePanelChange::Open(url.clone()),
        });
        session.poll();
        let tabs = test.created_tabs();
        assert_eq!(tabs.len(), 1, "the panel is a page of its own");
        let commands = tabs[0].commands();
        assert!(
            commands.contains(&WebViewCommand::ExtensionSidePanelPage { id: id.clone() }),
            "the panel is told whose it is: {commands:?}"
        );
        assert!(
            commands.contains(&WebViewCommand::Navigate(url.clone())),
            "the panel opens its page: {commands:?}"
        );
        let panel = session.panel().expect("the window shows it");
        assert_eq!(panel.kind, "side");
        assert_eq!(panel.id, id);
        assert_eq!(panel.url, url);
        assert!(session.panel_engine().is_some());
        let note = note_of(&session.notes());
        assert_eq!(note["note"], "panel");
        assert_eq!(note["open"], true);
        assert_eq!(note["url"], url);

        // A toggle of the panel that shows closes it, and the app hears of that.
        test.push_event(WebViewEvent::ExtensionSidePanel {
            id: id.clone(),
            change: ExtensionSidePanelChange::Toggle(url.clone()),
        });
        session.poll();
        assert!(session.panel_engine().is_none(), "the panel closed");
        let note = note_of(&session.notes());
        assert_eq!(note["note"], "panel");
        assert_eq!(note["open"], false);

        // And one the person closes goes the same way.
        test.push_event(WebViewEvent::ExtensionSidePanel {
            id,
            change: ExtensionSidePanelChange::Open(url),
        });
        session.poll();
        assert!(session.panel_engine().is_some());
        session.close_panel();
        assert!(session.panel_engine().is_none());
        assert_eq!(note_of(&session.notes())["open"], false);
    }

    /// A panel whose engine closes it (the page went, the sign-in ended) leaves the window, and
    /// the app hears of it.
    #[test]
    fn a_panel_its_engine_closed_leaves_the_window() {
        let test = TestEngine::new();
        let mut session = PageSession::new(test.clone());
        test.push_event(WebViewEvent::ExtensionSignIn {
            id: "abcdefghijklmnopabcdefghijklmnop".to_owned(),
            url: "https://accounts.example.org/sign-in".to_owned(),
            interactive: true,
            flow: 3,
        });
        session.poll();
        let tabs = test.created_tabs();
        assert_eq!(tabs.len(), 1, "the sign-in page is a page of its own");
        assert!(
            tabs[0]
                .commands()
                .contains(&WebViewCommand::ExtensionSignInPanel {
                    id: "abcdefghijklmnopabcdefghijklmnop".to_owned(),
                    flow: 3,
                }),
            "the host watches the page for where the sign-in ends: {:?}",
            tabs[0].commands()
        );
        assert_eq!(session.panel().expect("shown").kind, "sign-in");
        drop(session.notes());

        tabs[0].push_event(WebViewEvent::TabClosed);
        session.poll();
        assert!(
            session.panel_engine().is_none(),
            "the window shows it no more"
        );
        assert_eq!(note_of(&session.notes())["open"], false);
    }

    /// A sign-in the extension may not ask the person about loads out of sight: a page of its
    /// own, which the window does not show.
    #[test]
    fn a_quiet_sign_in_loads_without_a_window_showing_it() {
        let test = TestEngine::new();
        let mut session = PageSession::new(test.clone());
        test.push_event(WebViewEvent::ExtensionSignIn {
            id: "abcdefghijklmnopabcdefghijklmnop".to_owned(),
            url: "https://accounts.example.org/sign-in".to_owned(),
            interactive: false,
            flow: 4,
        });
        session.poll();
        let tabs = test.created_tabs();
        assert_eq!(tabs.len(), 1, "it is still loaded");
        assert!(
            tabs[0].commands().iter().any(|command| matches!(
                command,
                WebViewCommand::ExtensionSignInPanel { flow: 4, .. }
            )),
            "the host watches it too: {:?}",
            tabs[0].commands()
        );
        assert!(
            session.panel_engine().is_none(),
            "nobody is shown it, and the notes say nothing of a panel"
        );
        assert!(
            session
                .notes()
                .iter()
                .all(|note| !note.contains("\"panel\""))
        );
    }

    /// The address hears an extension's keyword: the extension hears the person start and each
    /// change, offers its rows, and hears Enter and their leaving.
    #[test]
    fn the_address_hears_an_extensions_keyword_and_offers_its_rows() {
        let test = TestEngine::new();
        let mut session = PageSession::new(test.clone());
        let id = "abcdefghijklmnopabcdefghijklmnop".to_owned();
        session.address_typed(
            "kw ca",
            Some(&Addressed {
                id: id.clone(),
                name: "Kw finder".to_owned(),
                text: "ca".to_owned(),
            }),
        );
        let told: Vec<_> = test
            .commands()
            .into_iter()
            .filter_map(|command| match command {
                WebViewCommand::ExtensionOmnibox { input, .. } => Some(input),
                _ => None,
            })
            .collect();
        assert!(
            matches!(
                told.as_slice(),
                [
                    tilo_webview::OmniboxInput::Started,
                    tilo_webview::OmniboxInput::Changed { text, request: 1 }
                ] if text == "ca"
            ),
            "the extension hears it started and what is typed: {told:?}"
        );
        let note = note_of(&session.notes());
        assert_eq!(note["note"], "omnibox");
        assert_eq!(note["name"], "Kw finder");

        test.push_event(WebViewEvent::ExtensionOmniboxDefault {
            id: id.clone(),
            description: Some("Look up <match>%s</match>".to_owned()),
        });
        test.push_event(WebViewEvent::ExtensionOmniboxSuggestions {
            id: id.clone(),
            request: 1,
            suggestions: vec![tilo_webview::OmniboxSuggestion {
                content: "cat".to_owned(),
                description: "<match>cat</match> &amp; more".to_owned(),
            }],
        });
        session.poll();
        let note = note_of(&session.notes());
        let rows: serde_json::Value =
            serde_json::from_str(note["rows"].as_str().expect("rows as text"))
                .expect("rows are JSON");
        assert_eq!(
            rows[0]["title"], "Look up ca",
            "Enter does the default suggestion"
        );
        assert_eq!(rows[0]["content"], "ca");
        assert_eq!(rows[1]["title"], "cat & more");
        assert_eq!(rows[1]["content"], "cat");

        session.address_entered("cat");
        assert!(
            test.commands().iter().any(|command| matches!(
                command,
                WebViewCommand::ExtensionOmnibox {
                    input: tilo_webview::OmniboxInput::Entered { text },
                    ..
                } if text == "cat"
            )),
            "the extension hears what was chosen: {:?}",
            test.commands()
        );
        assert_eq!(
            note_of(&session.notes())["id"],
            "",
            "the address addresses no extension once Enter took it"
        );

        session.address_typed(
            "kw c",
            Some(&Addressed {
                id,
                name: "Kw finder".to_owned(),
                text: "c".to_owned(),
            }),
        );
        session.address_left();
        assert!(
            test.commands().iter().any(|command| matches!(
                command,
                WebViewCommand::ExtensionOmnibox {
                    input: tilo_webview::OmniboxInput::Cancelled,
                    ..
                }
            )),
            "the extension hears of the person leaving: {:?}",
            test.commands()
        );
    }

    /// A retried download is fetched signed in, as the one the page offered was: the page is
    /// asked again what a request for the address carries, and the app's call names the job it
    /// takes the place of and a fresh handle, never the cookies.
    #[test]
    fn a_retried_download_carries_the_pages_cookies_again_under_a_new_handle() {
        let test = TestEngine::new();
        let mut session = PageSession::new(test.clone());
        session.download_again("https://example.org/report.pdf", "browser-1");
        session.poll();
        let notes = session.notes();
        assert_eq!(notes.len(), 1, "{notes:?}");
        let note: serde_json::Value = serde_json::from_str(&notes[0]).unwrap();
        assert_eq!(note["note"], "download");
        assert_eq!(note["url"], "https://example.org/report.pdf");
        assert_eq!(note["again"], "browser-1");
        assert!(
            !notes[0].contains("session=test"),
            "the cookies stay in the window"
        );
        let context = tilo_engine_loader::kept::redeem(note["request"].as_str().unwrap())
            .expect("the handle redeems the request's context");
        assert!(context.contains("session=test"), "{context}");

        // An answer nobody here asked for, as from a stale ask, starts nothing.
        test.push_event(WebViewEvent::DownloadRequest {
            id: 99,
            url: "https://example.org/other".to_owned(),
            name: String::new(),
            referrer: String::new(),
            cookies: "session=test".to_owned(),
            user_agent: String::new(),
            again: true,
        });
        session.poll();
        assert!(session.notes().is_empty());
    }

    /// A download an extension started is told to the app as it moves, a tenth of the way at a
    /// time, while one the page offered is not: the Browser's own job reports that one.
    #[test]
    fn an_extensions_download_is_told_to_the_app_as_it_moves() {
        let test = TestEngine::new();
        let mut session = PageSession::new(test.clone());
        let update = |received, state: &str, extension| WebViewEvent::DownloadUpdated {
            id: 4,
            state: state.to_owned(),
            path: if state == "complete" {
                "/home/ada/Downloads/kept.bin"
            } else {
                ""
            }
            .to_owned(),
            name: "kept.bin".to_owned(),
            url: "https://example.org/kept.bin".to_owned(),
            retryable: true,
            received,
            total: 1000,
            error: String::new(),
            extension,
            approved: extension,
        };
        for received in [0, 50, 99, 100, 500, 1000] {
            test.push_event(update(received, "progress", true));
        }
        test.push_event(update(1000, "complete", true));
        test.push_event(update(10, "cancelled", false));
        session.poll();
        let notes: Vec<serde_json::Value> = session
            .notes()
            .iter()
            .map(|note| serde_json::from_str(note).unwrap())
            .collect();
        let steps: Vec<(&str, u64)> = notes
            .iter()
            .map(|note| {
                (
                    note["state"].as_str().unwrap(),
                    note["received"].as_u64().unwrap(),
                )
            })
            .collect();
        assert_eq!(
            steps,
            [
                ("progress", 0),
                ("progress", 100),
                ("progress", 500),
                ("progress", 1000),
                ("complete", 1000)
            ]
        );
        assert!(
            notes
                .iter()
                .all(|note| note["note"] == "extension_download")
        );
        assert_eq!(notes[4]["path"], "/home/ada/Downloads/kept.bin");
    }
}
