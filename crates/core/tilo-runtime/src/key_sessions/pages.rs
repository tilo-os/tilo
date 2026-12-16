//! A workspace's apps as web pages, served by the device that holds it (`/w/<workspace>/...`).
//!
//! An app's page is a view the device opens on the app's own process for whoever opened the
//! page, as any window is shown elsewhere ([`PageViews`]): its window lays the view out and
//! answers the page's markup, and what the person does on the page comes back to it as the
//! view's semantic actions. The device keeps no copy of what the page shows.
//!
//! The workspace's desktop (`/w/<workspace>/desktop`) is a view of the shell (`so.tilo.shell`)
//! opened the same way: the layout the workspace's people share, read and changed through the
//! layout's actions as the page's person. Where the shell leaves a window to the device that
//! shows it, the page shows that window's own page in the well ([`DesktopWells`]), and the
//! pointer's gestures on the shell reach the view's widgets as a device's do, so a window is
//! moved and resized here through the same arranging actions as on a device.
//!
//! Every page runs in a run of the key that opened it, admitted by the certificate the page's
//! link verified as its person on that browser ([`super::KeySessions`]): the view acts as that
//! run's caller, and what the page asks the device goes through its run.
//!
//! The workspace's front page and its search are the device's own pages, and everything they
//! show is asked of that run: the apps and actions they may use from its catalogue, what the
//! workspace holds from its search, and who is here from its presence. A row's action runs as
//! any caller's invocation does, admitted where every other one is.

use std::collections::{BTreeSet, HashMap};
use std::fmt::Write as _;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use tilo_actions::remote::native_media::{
    BROWSER_UNANSWERED, Command, PAGE_CARRIES_NO_CALL, Request, Roster, Snapshot, State, WATCH_HOLD,
};
use tilo_actions::remote::{
    APPLICATION_OPEN_ACTION, Caller, CatalogueQuery, Here, InvocationReceipt, InvokeArgument,
    InvokeRequest, Pending, ReceiptStatus, RemoteActionTarget, SIGNED_ARGUMENT, SignFacts,
    SignedCall, WORKSPACE_GOVERNANCE_PROVIDER, WORKSPACE_INVITE, pending,
    workspace_governance_operation,
};
use tilo_actions::{ActionAddress, ActionOutput, InvocationId, InvocationUpdate};
use tilo_lock::MutexRecover as _;
use tilo_server_protocol::page::window::{DesktopAsk, WindowAsk, WindowLink};
use tilo_server_protocol::page::{
    CallAnswer, DESKTOP, OpenedPage, OwnRecordAsk, OwnRecordSigned, PageAction, PageAddress,
    PageNotice, PagePatch, PageRefusal, PointerEvent, encode_part,
};
use tilo_ui_base::page_css::escape;
use tilo_workspace_records::search::FOUND_FILE;
use tilo_workspace_service::app_serving::{AppPages, FOLLOW_EVERY, LIVE_FOLLOW_EVERY, PageAct};

use super::{Runs, SessionHost};

mod carried;
use collab_types::WorkspaceId;
use tilo_actions::remote::ActionCallError;
use tilo_user_identity::DeviceCert;

/// The app name a page address carries for the workspace's search
/// (`/w/<workspace>/search/<words>`): not an app but the system's own search over what the
/// workspace holds.
const SEARCH_APP: &str = "search";

/// How long a page waits on the dispatch or on its window before it says the page is
/// unavailable.
const ANSWER_WITHIN: Duration = Duration::from_secs(30);

/// The windows a device shows on web pages: a view of an app, opened for the page's person.
pub trait PageViews: Send + Sync {
    /// A window of the app `app` (its id, among the apps the catalogue lists `caller`) in
    /// `workspace`, shown for `caller` and acting as them on the key `certificate` certifies, as
    /// the page's link verified it, started as any window of the app is.
    ///
    /// # Errors
    /// The workspace has no such app, or its window could not be started.
    fn open(
        &self,
        workspace: &str,
        app: &str,
        opened_for: (&Caller, &DeviceCert),
    ) -> Result<WindowLink, PageRefusal>;

    /// The member `signer` certifies pressed in the window of `instance`, a window of `app`, for
    /// the one call `call` hashes ([`tilo_actions::remote::press_call`]), as the act they signed
    /// on their device for it says, checked: the serial this device issues the press with, as a
    /// compositor issues one to the window its person pressed in. That call names it, once, and
    /// is decided as that member on that device, carrying `act`, the act they signed. `None`
    /// where the device attests no press.
    fn pressed(
        &self,
        _app: &str,
        _instance: u64,
        _signed: (&DeviceCert, &str, &tilo_actions::remote::SignedCall),
    ) -> Option<u32> {
        None
    }
}

/// The notifications the person of a page is shown on their devices, as the record of their
/// devices keeps them: the one place a notification dismissed on any of their devices leaves all
/// of them. A page raises them as browser notifications while it is not in front, and answers the
/// ones its person dismisses there.
pub trait PersonNotices: Send + Sync {
    /// The notifications `caller`'s person is shown at `now_ms`: the ones nobody answered and
    /// whose time has not run out, named as the record has them.
    fn shown(&self, caller: &Caller, now_ms: i64) -> Vec<PageNotice>;

    /// The person answered the notification `id` on `device` (its key): they dismissed it, so it
    /// leaves the record every device of theirs reads.
    ///
    /// # Errors
    /// The record refused the answer, or this device reaches none of the person's.
    fn answer(&self, caller: &Caller, device: &[u8; 32], id: &str) -> Result<(), String>;
}

/// Where a call a member's browser signed on their own shell record goes: their own devices,
/// which keep their own workspace and decide the call by the signature alone. The device showing
/// the page carries it there and keeps nothing.
pub trait OwnRecords: Send + Sync {
    /// Carry `call`, signed by a browser of a member of `desktop` on their own shell record, to
    /// that member's devices as `desktop` lists them: what one answered, exactly as it answered.
    fn carry(
        &self,
        desktop: &str,
        call: SignedCall,
    ) -> Pending<Result<InvocationReceipt, ActionCallError>>;
}

/// Someone the workspace's live presence says is here: the name everyone here calls them, the
/// member they are when their presence names one, and what they are doing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Present {
    pub label: String,
    /// The member this is, as its presence names one: the agent every surface names it by.
    pub member: Option<String>,
    /// The person behind the device, by their root key, once its certificate named them.
    pub user: Option<String>,
    /// Whether an agent said this, rather than a person.
    pub agent: bool,
    /// What they are doing, as their presence says it.
    pub activity: Option<String>,
}

/// The workspaces' live presence, as a page's people view reads it.
pub trait PagePresence: Send + Sync {
    /// Everyone `workspace`'s live presence says is here now.
    fn present(&self, workspace: &str) -> Vec<Present>;

    /// Woken when what [`Self::present`] or [`Self::calls`] answers may have changed.
    fn moved(&self) -> Arc<tokio::sync::Notify>;

    /// Who is in each of `workspace`'s calls now, as their presence says it and the calls'
    /// rules let them be shown.
    fn calls(&self, workspace: &str) -> Vec<Roster>;
}

/// The pages a device serves, each by its number.
#[derive(Clone, Default)]
pub struct Pages(Arc<Inner>);

#[derive(Default)]
struct Inner {
    /// The runs of the keys that open pages: also whose keys this device holds revoked, what a
    /// call a page's reader signed is checked against.
    runs: OnceLock<Arc<Runs>>,
    views: OnceLock<Arc<dyn PageViews>>,
    /// The person's notifications, once the daemon keeps them in the record of their devices.
    notices: OnceLock<Arc<dyn PersonNotices>>,
    /// The workspaces' live presence, once the daemon runs one: who is here on a front page.
    presence: OnceLock<Arc<dyn PagePresence>>,
    /// Where a call a page's person signed on their own shell record is carried.
    own_records: OnceLock<Arc<dyn OwnRecords>>,
    open: Mutex<HashMap<u64, Arc<Mutex<Held>>>>,
    /// How a page's view reaches the browser that shows it when it asks for a call: what the
    /// view's device cannot carry itself, because the microphone, camera and the workspace's
    /// live session are in the browser.
    calls: Mutex<CallRoutes>,
    /// Woken when a view queues a call step, so a page's stream tells the browser at once.
    calls_woken: Arc<tokio::sync::Notify>,
    /// Woken when a page's view joins a call: a watch this device holds for a page in no call
    /// is the browser's to answer from then on.
    call_began: tokio::sync::Notify,
    next: AtomicU64,
}

/// Where each page's call steps go: the pages whose views show a call, the steps their views
/// asked for and not yet handed to the browser, and who waits for each answer.
#[derive(Default)]
struct CallRoutes {
    /// By page number, what a call's request names the page by.
    routes: HashMap<u64, CallRoute>,
    /// The answer a step waits for, by the page's number and the step's request id.
    waiting: HashMap<(u64, u64), tilo_actions::remote::Completer<Result<Snapshot, String>>>,
    /// The call on its person's own shell record a page's browser was asked to sign, waited
    /// for by the page's number and the ask's request id.
    signing: HashMap<(u64, u64), tilo_actions::remote::Completer<Result<SignedCall, String>>>,
    /// The number the next step of a page is asked by.
    next: u64,
}

struct CallRoute {
    /// The workspace's id, as a call's request names it.
    workspace: WorkspaceId,
    /// The app's full id (`so.tilo.chat`), as a call's request names it.
    app: String,
    /// The person the page was opened for, as a call's request names the view's caller.
    person: String,
    /// The steps the view asked for and the browser has not been given yet.
    steps: Vec<(u64, Request)>,
    /// The calls on the person's own shell record the browser is to sign and has not been
    /// given yet.
    signs: Vec<OwnRecordAsk>,
    /// When the view last said which call pictures it shows: the tiles it draws just changed, so
    /// the page follows its window closely for a while instead of every couple of seconds.
    tiles_at: Option<tilo_clock::time::Instant>,
    /// The instance whose view the page shows: only a command of that instance reaches it.
    instance: u64,
    /// The process that runs the instance, once one of its commands came: what a crashed view
    /// is known by.
    pid: Option<u64>,
    /// Whether the browser carries a call for the page, as its last answer said.
    carrying: bool,
    /// The joins and leaves the browser has not answered, even ones the page stopped waiting
    /// for, and the question of what it carries the page asks it first: until each is answered,
    /// the browser may be in a call, so the view's steps go to it.
    unanswered: BTreeSet<u64>,
}

/// A request of a page's browser the page stops waiting for when this is dropped.
struct GiveUp<'a>(&'a Inner, u64);

impl Drop for GiveUp<'_> {
    fn drop(&mut self) {
        self.0.call_timed_out(self.1);
    }
}

/// What a page does with one command of its view's call.
pub enum CallAsked {
    /// The browser has it, under this request id: what to wait on for its answer.
    Asked(u64, tilo_actions::remote::Pending<Result<Snapshot, String>>),
    /// The page carries no call, so the command is answered here and the browser is not asked.
    Answered(Box<Result<Snapshot, String>>),
    /// The page carries no call and the view asks who is in the calls: answered from the
    /// workspace's presence ([`Pages::no_call`]), at once, or held while `revision` is current.
    NoCall { revision: Option<u64> },
}

enum Held {
    /// An app's window, shown on the page: the app it shows, by its id, and the workspace it is
    /// in, which a call its reader signed names.
    App {
        window: Box<WindowLink>,
        workspace: String,
        app: String,
        /// What the page shows where the view leaves a window to the device: the desktop's.
        wells: Option<Box<DesktopWells>>,
        /// The front page's side, which the desktop stands beside there: it carries no element
        /// number of the view's own, so a patch reaches the view alone; its people stand at
        /// [`PEOPLE`] and are drawn again where they are. `None` on every other page.
        side: Option<Side>,
    },
    /// The workspace's front page while its desktop's window opens: the side, shown at once,
    /// beside the place the desktop takes once it is drawn.
    Home(Box<Home>),
    Search(Box<Search>),
}

/// The front page's side, kept in parts so its people are drawn again where they stand: what
/// stands before them, the people section as drawn, and what follows it.
#[derive(Default)]
struct Side {
    before: String,
    people: String,
    after: String,
}

impl Side {
    /// The side whole.
    fn html(&self) -> String {
        format!("{}{}{}", self.before, self.people, self.after)
    }
}

/// A front page whose desktop is still opening ([`Held::Home`]).
struct Home {
    side: Side,
    workspace_id: WorkspaceId,
    workspace: String,
    caller: Caller,
    dispatch: SessionHost,
    /// The desktop's window, opened on a thread of its own: starting the shell's process takes
    /// longer than a page may keep its person waiting for the rest. `None` once it failed.
    opening: Option<std::sync::mpsc::Receiver<Result<OpenedView, PageRefusal>>>,
}

/// A view's window opened for a page: the window, the desktop's wells where it is the
/// desktop, and the page whole as it drew it first (`(title, css, body)`).
struct OpenedView {
    window: WindowLink,
    wells: Option<Box<DesktopWells>>,
    shown: (String, String, String),
    /// Told once the page is held, for a carried shell's line, which waits to be answered until
    /// the page its browser signs on is one this device knows.
    held: Option<std::sync::mpsc::Sender<()>>,
}

/// The window of `app_id` in `workspace` opened through `views` for the page's `caller` on the
/// key `certificate` certifies, showing `show`: the shell's is the desktop, handed the layout as
/// the page's person has it before it draws. A shell that shows its person their own desktop on
/// this computer asks over a line of its own, which `pages` answers.
fn open_view(
    (pages, views): (&Pages, &dyn PageViews),
    (workspace_id, workspace): (WorkspaceId, &str),
    (dispatch, caller, certificate): (&SessionHost, &Caller, &DeviceCert),
    app_id: &str,
    show: Option<String>,
) -> Result<OpenedView, PageRefusal> {
    let mut window = views.open(workspace, app_id, (caller, certificate))?;
    let mut held = None;
    if let Some(line) = window.carried.take() {
        let (page_held, waits) = std::sync::mpsc::channel();
        held = Some(page_held);
        carried::serve(
            carried::Asking {
                pages: pages.clone(),
                dispatch: dispatch.clone(),
                caller: caller.clone(),
                desktop: workspace.to_owned(),
                person: certificate.user_public_key,
            },
            (line, waits),
        );
    }
    let mut wells = (app_id == tilo_app_host::shell::SHELL_APP).then(|| {
        Box::new(DesktopWells {
            workspace_id,
            dispatch: dispatch.clone(),
            caller: caller.clone(),
        })
    });
    if let Some(wells) = &mut wells {
        wells.follow(&mut window)?;
    }
    let shown = window.open(show).map_err(unavailable)?;
    Ok(OpenedView {
        window,
        wells,
        shown,
        held,
    })
}

impl Pages {
    /// Pages each opened in the run `runs` keeps for the key that opened it.
    pub(super) fn over(runs: Arc<Runs>) -> Self {
        let pages = Self::default();
        let _ = pages.0.runs.set(runs);
        pages
    }

    /// Show apps' views through `views` from now on. A second call is ignored.
    pub fn show_through(&self, views: Arc<dyn PageViews>) {
        let _ = self.0.views.set(views);
    }

    /// Read and answer the person's notifications through `notices` from now on: the record of
    /// their devices, which every one of them shows them from. A second call is ignored.
    pub fn notices_through(&self, notices: Arc<dyn PersonNotices>) {
        let _ = self.0.notices.set(notices);
    }

    /// Draw who is here from `presence` from now on: the workspaces' live presence, which a
    /// front page's people section reads and follows. A second call is ignored.
    pub fn presence_through(&self, presence: Arc<dyn PagePresence>) {
        let _ = self.0.presence.set(presence);
    }

    /// Carry the calls a page's person signs on their own shell record through `own_records`
    /// from now on. A second call is ignored.
    pub fn own_records_through(&self, own_records: Arc<dyn OwnRecords>) {
        let _ = self.0.own_records.set(own_records);
    }

    /// `call` on the own shell record of `person` (their root key) for `desktop`, signed by the
    /// browser that shows them that desktop and answered by their own devices: the receipt as
    /// those devices gave it. The record's workspace and id are derived from the person and the
    /// desktop, and the browser signs only exactly that call.
    ///
    /// # Errors
    /// No page shows that desktop to them, its browser did not sign, or their devices refused
    /// the call or could not be reached.
    pub async fn own_shell_record(
        &self,
        desktop: &str,
        person: &[u8; 32],
        (call, argument): (collab_types::ShellRecordCall, InvokeArgument),
    ) -> Result<InvocationReceipt, ActionCallError> {
        let unavailable = |reason: String| ActionCallError::Unavailable { reason };
        let devices = self.0.own_records.get().cloned().ok_or_else(|| {
            unavailable("this device carries no call to another's devices".into())
        })?;
        let context = uuid::Uuid::parse_str(desktop)
            .map_err(|_| unavailable(format!("{desktop} is no workspace id")))?;
        let asked = OwnRecordAsk {
            request_id: 0,
            workspace: tilo_action_policy::roles::person_workspace_id(person),
            record: collab_types::record_id::person_document_for_workspace(
                &format!("tl.{}", tilo_app_host::shell::SHELL_APP),
                context,
            ),
            action: call.action().to_owned(),
            argument,
        };
        let signed = self
            .0
            .ask_own_record(desktop, &hex::encode(person), asked)
            .ok_or_else(|| unavailable("no page shows this desktop".into()))?;
        let signed = match tokio::time::timeout(ANSWER_WITHIN, signed).await {
            Ok(Some(Ok(signed))) => signed,
            Ok(Some(Err(refused))) => return Err(ActionCallError::Refused { reason: refused }),
            Ok(None) => return Err(unavailable("the page closed".into())),
            Err(_) => return Err(unavailable("the browser did not sign the call".into())),
        };
        match devices.carry(desktop, signed).await {
            Some(answered) => answered,
            None => Err(unavailable("the call was not carried".into())),
        }
    }

    /// What the page the daemon opened for `instance` does with `request`, a command of the
    /// process `pid`: none when no page shows that instance.
    pub fn ask_call(&self, instance: u64, pid: u64, request: Request) -> Option<CallAsked> {
        self.0.ask_call(instance, pid, request)
    }

    /// Who is in the calls of the workspace of the page that shows `instance`, while that page
    /// carries none: at once, or once it differs from `revision` or after [`WATCH_HOLD`]. Once
    /// the page joins a call meanwhile, its browser answers instead, as a command of the process
    /// `pid` that runs the instance.
    pub async fn no_call(
        &self,
        (instance, pid): (u64, u64),
        revision: Option<u64>,
    ) -> Result<Snapshot, String> {
        self.0.no_call((instance, pid), revision).await
    }

    /// The process `pid` ended, or its connection did: the call of any page whose view it ran is
    /// muted, so a browser's call does not go on sending behind a view that is gone.
    pub(crate) fn disconnected(&self, pid: u64) {
        self.0.disconnected(pid);
    }

    /// The browser of the page `request_id` was asked of did not answer it in time: the page
    /// stops waiting for it, so the steps after a Join are not held by an answer that may never
    /// come. No other step of the page is touched, and an answer that does come is still taken.
    pub(crate) fn call_timed_out(&self, request_id: u64) {
        self.0.call_timed_out(request_id);
    }

    /// Ask the browser that shows the desktop of `workspace` for `person` (their id) to sign
    /// `asked`, a call on that person's own shell record: what to wait on for the signed call,
    /// or none when no page shows that desktop.
    pub fn ask_own_record(
        &self,
        workspace: &str,
        person: &str,
        asked: OwnRecordAsk,
    ) -> Option<tilo_actions::remote::Pending<Result<SignedCall, String>>> {
        self.0.ask_own_record(workspace, person, asked)
    }
}

impl Inner {
    /// The workspace `workspace_id` names on this device, and the run there of the key
    /// `certificate` certifies, which the page's link verified: the host its calls go through,
    /// and the caller they go as.
    fn run(
        &self,
        workspace_id: WorkspaceId,
        (caller, certificate): (&Caller, &DeviceCert),
    ) -> Result<(String, SessionHost, Caller), PageRefusal> {
        let runs = self
            .runs
            .get()
            .ok_or_else(|| unavailable("this device's actions are not running yet"))?;
        let workspace = runs.workspace(workspace_id).ok_or(PageRefusal::Elsewhere)?;
        let (host, caller) =
            runs.opened(workspace_id, (caller, certificate))
                .map_err(|refusal| match refusal {
                    ActionCallError::Refused { .. } | ActionCallError::NotPermitted => {
                        tracing::info!(%refusal, "a page's key was not admitted to its workspace");
                        PageRefusal::NotMember
                    }
                    ActionCallError::UnknownAction => PageRefusal::Elsewhere,
                    other => unavailable(other),
                })?;
        Ok((workspace, host, caller))
    }

    fn hold(&self, held: Held) -> u64 {
        let page = self.next.fetch_add(1, Ordering::Relaxed).wrapping_add(1);
        self.open
            .lock_recover()
            .insert(page, Arc::new(Mutex::new(held)));
        page
    }

    /// The search of `workspace_id` as `caller` finds `needle` there.
    fn search_page(
        &self,
        workspace_id: WorkspaceId,
        (dispatch, caller): (SessionHost, &Caller),
        needle: &str,
    ) -> OpenedPage {
        let mut search = Search {
            workspace_id,
            dispatch,
            caller: caller.clone(),
            rows: Vec::new(),
            notes: None,
            notice: None,
            copy: None,
            asking: None,
            pending: None,
            signing: None,
            waiting: None,
            waiting_asked: None,
            needle: String::new(),
        };
        search.find(needle);
        let body = search_body(needle, &search.results());
        let page = self.hold(Held::Search(Box::new(search)));
        OpenedPage {
            page,
            title: "Search".to_owned(),
            css: page_css() + HOME_CSS + SEARCH_CSS,
            body,
            // A row's run is the search's own call, which signs nothing of the page.
            app: String::new(),
        }
    }

    fn open_page(
        self: &Arc<Self>,
        workspace_id: WorkspaceId,
        reader: (&Caller, &DeviceCert),
        address: &PageAddress,
    ) -> Result<OpenedPage, PageRefusal> {
        let (workspace, dispatch, caller) = self.run(workspace_id, reader)?;
        let caller = &caller;
        // An app's page is the page of an app the catalogue lists for its person: one it does
        // not list has no page here, as one no app of that name has none, and the refusal is
        // what they read. Never the search page under another app's name.
        let names_app = address.app != SEARCH_APP && address.app != DESKTOP && !address.is_home();
        let named = if names_app {
            Some(app_named(&dispatch, caller, &address.app)?)
        } else {
            None
        };
        if address.app == SEARCH_APP {
            let needle = address.show.as_deref().unwrap_or_default();
            return Ok(self.search_page(workspace_id, (dispatch, caller), needle));
        }
        let views = self
            .views
            .get()
            .ok_or_else(|| unavailable("this device shows no app's window on a page"))?;
        if address.is_home() {
            // The front page is the workspace's desktop with its side beside it: the people,
            // the way into search and the apps a member opens. The side shows at once; the
            // desktop takes its place once its window has drawn ([`Self::desktop_arrived`]).
            let side = self.home_side(workspace_id, &dispatch, caller)?;
            let (sent, opening) = std::sync::mpsc::channel();
            let (views, at, certificate) = (Arc::clone(views), workspace.clone(), reader.1.clone());
            let (hosted, asker, pages) =
                (dispatch.clone(), caller.clone(), Pages(Arc::clone(self)));
            std::thread::spawn(move || {
                let opened = open_view(
                    (&pages, &*views),
                    (workspace_id, &at),
                    (&hosted, &asker, &certificate),
                    tilo_app_host::shell::SHELL_APP,
                    None,
                );
                // A page closed meanwhile takes nothing: its window goes with it here.
                let _ = sent.send(opened);
            });
            let body = beside_body(&side.html(), DESKTOP_WAITING);
            let page = self.hold(Held::Home(Box::new(Home {
                side,
                workspace_id,
                workspace,
                caller: caller.clone(),
                dispatch,
                opening: Some(opening),
            })));
            return Ok(OpenedPage {
                page,
                title: "Tilo".to_owned(),
                css: page_css() + HOME_CSS,
                body,
                // What its acts run once the desktop drew: the shell's.
                app: tilo_app_host::shell::SHELL_APP.to_owned(),
            });
        }
        let app_id = named.unwrap_or_else(|| tilo_app_host::shell::SHELL_APP.to_owned());
        let OpenedView {
            window,
            wells,
            shown: (title, css, body),
            held,
        } = open_view(
            (&Pages(Arc::clone(self)), &**views),
            (workspace_id, &workspace),
            (&dispatch, caller, reader.1),
            &app_id,
            address.show.clone(),
        )?;
        let instance = window.instance;
        let page = self.hold(Held::App {
            window: Box::new(window),
            workspace,
            app: app_id.clone(),
            wells,
            side: None,
        });
        self.route_call(page, workspace_id, &app_id, caller, instance);
        if let Some(held) = held {
            // A line whose page closed meanwhile has gone: nothing waits on this.
            let _ = held.send(());
        }
        Ok(OpenedPage {
            page,
            title,
            css,
            body,
            app: app_id,
        })
    }

    /// The front page `page` (held as `held`) once its desktop's window drew, waiting up to
    /// `within` for it: the page holds the desktop from then on as the desktop's own page does,
    /// with its side beside it, and the view's first draw is what the desktop shows (its body).
    /// `None` while it is still opening, for a page that is no front page waiting for its
    /// desktop, and for one whose desktop could not open, which keeps its side alone.
    fn desktop_arrived(
        &self,
        page: u64,
        held: &mut Held,
        within: Duration,
    ) -> Option<(String, String, String)> {
        let Held::Home(home) = held else {
            return None;
        };
        let opened = match home.opening.as_ref()?.recv_timeout(within) {
            Ok(Ok(opened)) => opened,
            Ok(Err(refusal)) => {
                tracing::warn!(?refusal, "a front page's desktop did not open");
                home.opening = None;
                return None;
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => return None,
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                home.opening = None;
                return None;
            }
        };
        let (workspace_id, caller) = (home.workspace_id, home.caller.clone());
        let instance = opened.window.instance;
        let side = std::mem::take(&mut home.side);
        let workspace = std::mem::take(&mut home.workspace);
        *held = Held::App {
            window: Box::new(opened.window),
            workspace,
            app: tilo_app_host::shell::SHELL_APP.to_owned(),
            wells: opened.wells,
            side: Some(side),
        };
        self.route_call(
            page,
            workspace_id,
            tilo_app_host::shell::SHELL_APP,
            &caller,
            instance,
        );
        if let Some(held) = opened.held {
            // A line whose page closed meanwhile has gone: nothing waits on this.
            let _ = held.send(());
        }
        Some(opened.shown)
    }

    fn act(&self, page: u64, act: Option<PageAct>) -> Result<Vec<PagePatch>, PageRefusal> {
        let held = self
            .open
            .lock_recover()
            .get(&page)
            .cloned()
            .ok_or_else(|| unavailable("the page was closed"))?;
        let mut held = held.lock_recover();
        // A front page's desktop drew since: it takes the place the page kept for it.
        if let Some((_, _, body)) = self.desktop_arrived(page, &mut held, Duration::ZERO) {
            return Ok(vec![PagePatch::Replace { id: 0, html: body }]);
        }
        match (&mut *held, act) {
            (
                Held::App {
                    window,
                    workspace,
                    app,
                    wells,
                    ..
                },
                Some(act),
            ) => {
                let mut patches = match wells {
                    Some(wells) => wells.follow(window)?,
                    None => Vec::new(),
                };
                let invoker = act
                    .signed
                    .as_deref()
                    .map(|call| {
                        let asked = (act.id, act.target.as_deref(), &act.action);
                        self.signer(call, workspace, app, asked)
                    })
                    .transpose()?;
                // A member signed it on their device for the call the control runs, and it
                // checks: this device attests it as that member's press in the window, for that
                // call alone.
                let press = invoker
                    .as_ref()
                    .and_then(|(_, cert, call)| {
                        Some((
                            window.instance?,
                            self.views.get()?,
                            cert,
                            call.as_deref()?,
                            act.signed.as_deref()?,
                        ))
                    })
                    .and_then(|(instance, views, cert, call, signed)| {
                        views.pressed(app, instance, (cert, call, signed))
                    });
                let invoker = invoker.map(|(stamp, _, _)| stamp);
                patches.extend(
                    window
                        .act(&WindowAsk::Act {
                            id: act.id,
                            target: act.target,
                            action: act.action,
                            signed: act.signed,
                            invoker,
                            press,
                        })
                        .map_err(unavailable)?,
                );
                // What the act asked of the desktop (a window's Close, the launcher's Open) is
                // carried out before the page is answered, and the page shows what it left.
                if let Some(wells) = wells {
                    patches.extend(wells.follow(window)?);
                }
                Ok(patches)
            }
            (
                Held::App {
                    window,
                    wells,
                    side,
                    ..
                },
                None,
            ) => {
                let mut patches = match wells {
                    Some(wells) => wells.follow(window)?,
                    None => Vec::new(),
                };
                // Who is here may have moved since the page drew: the people are drawn again
                // where they stand, above the view's own elements.
                if let Some(wells) = wells.as_ref()
                    && let Some(side) = side.as_mut()
                    && let Some(patch) = people_patch(
                        side,
                        self.people(wells.workspace_id, &wells.dispatch, &wells.caller),
                    )
                {
                    patches.push(patch);
                }
                patches.extend(window.changed().map_err(unavailable)?);
                Ok(patches)
            }
            // Nothing on the side acts; the desktop's place takes no act until it drew.
            (Held::Home(home), _) => {
                let people = self.people(home.workspace_id, &home.dispatch, &home.caller);
                Ok(people_patch(&mut home.side, people).into_iter().collect())
            }
            (Held::Search(search), act) => Ok(search.act(act)),
        }
    }

    /// The pointer at `event` on `page`: carried into the view's widgets as a device's pointer
    /// is, so a drag on the page is the same gesture the shell runs natively, and answered with
    /// what it changed. A page showing no window (the search) takes no pointer.
    fn pointer(&self, page: u64, event: PointerEvent) -> Result<Vec<PagePatch>, PageRefusal> {
        let held = self
            .open
            .lock_recover()
            .get(&page)
            .cloned()
            .ok_or_else(|| unavailable("the page was closed"))?;
        let mut held = held.lock_recover();
        if let Some((_, _, body)) = self.desktop_arrived(page, &mut held, Duration::ZERO) {
            return Ok(vec![PagePatch::Replace { id: 0, html: body }]);
        }
        let Held::App { window, wells, .. } = &mut *held else {
            return Ok(Vec::new());
        };
        let mut patches = match wells {
            Some(wells) => wells.follow(window)?,
            None => Vec::new(),
        };
        patches.extend(window.pointer(event).map_err(unavailable)?);
        // A drag commits the layout's action it ends in: carried out before the page is answered.
        if let Some(wells) = wells {
            patches.extend(wells.follow(window)?);
        }
        drop(held);
        Ok(patches)
    }

    /// Draw `page` in the light or dark look `dark` names, as a window follows the system it runs
    /// on: the page whole again, from its window. A front page waits a while for its desktop to
    /// draw, so it is drawn whole in that look; a page showing no window (the search, a front
    /// page whose desktop did not draw) keeps the look it has.
    fn appearance(&self, page: u64, dark: bool) -> Result<Option<OpenedPage>, PageRefusal> {
        let held = self
            .open
            .lock_recover()
            .get(&page)
            .cloned()
            .ok_or_else(|| unavailable("the page was closed"))?;
        let mut held = held.lock_recover();
        self.desktop_arrived(page, &mut held, DESKTOP_WITHIN);
        let Held::App {
            window,
            side,
            app,
            wells,
            ..
        } = &mut *held
        else {
            return Ok(None);
        };
        // The page whole is drawn again: its people are read now, not as the page drew them
        // when it opened.
        if let Some(wells) = wells.as_ref()
            && let Some(side) = side.as_mut()
        {
            side.people = self.people(wells.workspace_id, &wells.dispatch, &wells.caller);
        }
        let side = side.as_ref().map(Side::html);
        let (title, css, body) = beside(
            side.as_deref(),
            window.appearance(dark).map_err(unavailable)?,
        );
        let app = app.clone();
        drop(held);
        Ok(Some(OpenedPage {
            page,
            title,
            css,
            body,
            app,
        }))
    }

    /// The member who signed `call` for an act on the page of `app` in `workspace`, as a change's
    /// stamp names its invoker, the certificate of the device they signed it on, and the call
    /// they signed the act for, if any, once the call checks: a call that does not is refused,
    /// and the act runs nowhere.
    fn signer(
        &self,
        call: &tilo_actions::remote::SignedCall,
        workspace: &str,
        app: &str,
        asked: (u32, Option<&str>, &PageAction),
    ) -> Result<(String, DeviceCert, Option<String>), PageRefusal> {
        let revocations = self
            .runs
            .get()
            .and_then(|runs| runs.devices())
            .map(|devices| devices.revocations())
            .ok_or_else(|| unavailable("this device's actions are not running yet"))?;
        let (cert, pressed) = tilo_server_protocol::invocation::verify_page_call(
            call,
            workspace,
            app,
            asked,
            &revocations,
            tilo_clock::unix_now_ns(),
        )
        .map_err(|error| unavailable(format!("the act's signed call does not check: {error}")))?;
        // A press signed with an agent's key is that agent's, never its person's.
        let person = hex::encode(cert.user_public_key);
        let member = match tilo_workspace_service::workspace_access::certified_agent(&cert)
            .map_err(unavailable)?
        {
            Some(agent) => tilo_member_types::MemberId::agent(agent, person),
            None => tilo_member_types::MemberId::person(person),
        };
        let stamp = collab_types::Stamp::by(&tilo_member_types::Actor::member(member));
        Ok((stamp, cert, pressed))
    }

    /// Point the call steps of `page` at the browser that shows it: a view's call is the
    /// browser's, since its microphone, camera and screen are there.
    fn route_call(
        &self,
        page: u64,
        workspace: WorkspaceId,
        app: &str,
        caller: &Caller,
        instance: Option<u64>,
    ) {
        let acting = caller.acting();
        let person = acting
            .person_id()
            .or_else(|| acting.acted_for_person())
            .map_or_else(|| acting.by.to_string(), ToOwned::to_owned);
        let mut calls = self.calls.lock_recover();
        // The browser is asked at once what it carries: one that kept its call across a page it
        // reconnected is in it still, and the view is let reach that call.
        let probe = calls.next;
        calls.next = calls.next.saturating_add(1);
        calls.routes.insert(
            page,
            CallRoute {
                workspace,
                app: app.to_owned(),
                person,
                steps: vec![(probe, Request::new(Command::Status))],
                signs: Vec::new(),
                tiles_at: None,
                instance: instance.unwrap_or(u64::MAX),
                pid: None,
                carrying: false,
                // Until the browser says what it carries, it may be in a call: what the view
                // asks meanwhile, a leave included, goes to the browser.
                unanswered: BTreeSet::from([probe]),
            },
        );
    }

    /// The call steps the view of `page` asked for since the browser was last given them.
    fn take_calls(&self, page: u64) -> Vec<(u64, Request)> {
        self.calls
            .lock_recover()
            .routes
            .get_mut(&page)
            .map(|route| std::mem::take(&mut route.steps))
            .unwrap_or_default()
    }

    /// What the page shown for `instance` does with `request`, a command of the process `pid`:
    /// the browser carries it while the page carries a call or one of its joins or leaves is
    /// unanswered, and a Join always; otherwise it is answered here, as a view in no call reads it.
    fn ask_call(&self, instance: u64, pid: u64, request: Request) -> Option<CallAsked> {
        let mut calls = self.calls.lock_recover();
        let page = calls
            .routes
            .iter()
            .filter(|(_, route)| route.instance == instance)
            .map(|(page, _)| *page)
            .max()?;
        let route = calls.routes.get_mut(&page)?;
        route.pid = Some(pid);
        let moves = matches!(request.command, Command::Join { .. } | Command::Leave);
        let joins = matches!(request.command, Command::Join { .. });
        if !(joins || route.carrying || !route.unanswered.is_empty()) {
            // The browser is not in a call for this page, nor about to be: no live peer opens
            // for a view that only looks, and its controls are told there is no call.
            return Some(match request.command {
                Command::Show { .. } | Command::Leave => {
                    CallAsked::Answered(Box::new(Ok(Snapshot::idle())))
                }
                Command::Watch { revision } => CallAsked::NoCall {
                    revision: Some(revision),
                },
                Command::Status => CallAsked::NoCall { revision: None },
                _ => CallAsked::Answered(Box::new(Err(PAGE_CARRIES_NO_CALL.to_owned()))),
            });
        }
        let request_id = calls.next;
        calls.next = calls.next.saturating_add(1);
        let route = calls.routes.get_mut(&page)?;
        // The tiles a view shows are the things that appear and go as a call moves: the page
        // follows closely while they settle, so a camera that comes on shows at once.
        if matches!(request.command, Command::Show { .. }) {
            route.tiles_at = Some(tilo_clock::time::now());
        }
        if moves {
            route.unanswered.insert(request_id);
        }
        route.steps.push((request_id, request));
        let (done, wait) = tilo_actions::remote::pending();
        calls.waiting.insert((page, request_id), done);
        drop(calls);
        // The streams waiting now, and one still getting there: a step queued between the last
        // drain and the next wait must not go unheard.
        self.calls_woken.notify_waiters();
        self.calls_woken.notify_one();
        if joins {
            self.call_began.notify_waiters();
        }
        Some(CallAsked::Asked(request_id, wait))
    }

    /// The calls of the workspace of the page shown for `instance` while it carries none, as
    /// the workspace's presence says them: `Err` with the call to ask its browser instead once
    /// it carries one, and none once no page shows it.
    fn no_call_now(&self, instance: u64) -> Option<Result<Snapshot, ()>> {
        let calls = self.calls.lock_recover();
        let route = calls
            .routes
            .iter()
            .filter(|(_, route)| route.instance == instance)
            .max_by_key(|(page, _)| **page)
            .map(|(_, route)| route)?;
        if route.carrying || !route.unanswered.is_empty() {
            return Some(Err(()));
        }
        let workspace = route.workspace.to_string();
        drop(calls);
        let mut snapshot = Snapshot::idle();
        snapshot.rosters = self
            .presence
            .get()
            .map(|presence| presence.calls(&workspace))
            .unwrap_or_default();
        // The revision a watch names is what the rosters say: the browser's own revisions start
        // again once it carries the call.
        let mut hasher = std::hash::DefaultHasher::new();
        std::hash::Hash::hash(&format!("{:?}", snapshot.rosters), &mut hasher);
        snapshot.revision = std::hash::Hasher::finish(&hasher).max(1);
        Some(Ok(snapshot))
    }

    async fn no_call(
        &self,
        (instance, pid): (u64, u64),
        revision: Option<u64>,
    ) -> Result<Snapshot, String> {
        let hold = tokio::time::sleep(WATCH_HOLD);
        tokio::pin!(hold);
        let moved = self.presence.get().map(|presence| presence.moved());
        loop {
            let began = self.call_began.notified();
            let heard = moved.as_ref().map(|moved| moved.notified());
            tokio::pin!(began, heard);
            began.as_mut().enable();
            if let Some(heard) = heard.as_mut().as_pin_mut() {
                heard.enable();
            }
            let snapshot = match self.no_call_now(instance) {
                None => return Err(PAGE_CARRIES_NO_CALL.to_owned()),
                Some(Ok(snapshot)) => snapshot,
                // The page joined a call while the view watched: what it is in is the browser's
                // to say, from its own revisions.
                Some(Err(())) => return self.ask_browser(instance, pid).await,
            };
            if revision.is_none_or(|seen| seen != snapshot.revision) {
                return Ok(snapshot);
            }
            let woken = async {
                match heard.as_mut().as_pin_mut() {
                    Some(heard) => tokio::select! {
                        () = began => {}
                        () = heard => {}
                    },
                    None => began.await,
                }
            };
            tokio::select! {
                () = woken => {}
                () = hold.as_mut() => return Ok(snapshot),
            }
        }
    }

    /// The call the browser of the page shown for `instance` carries now, by a watch it answers
    /// at once, asked as a command of the process `pid` that runs the instance.
    async fn ask_browser(&self, instance: u64, pid: u64) -> Result<Snapshot, String> {
        let Some(CallAsked::Asked(request_id, answered)) =
            self.ask_call(instance, pid, Request::new(Command::Watch { revision: 0 }))
        else {
            return Err(PAGE_CARRIES_NO_CALL.to_owned());
        };
        // The page stops waiting for the answer once this returns or is dropped, answered or
        // not: giving up a request the browser already answered does nothing.
        let _given_up = GiveUp(self, request_id);
        match tokio::time::timeout(tilo_actions::remote::native_media::REPLY_TIMEOUT, answered)
            .await
        {
            Ok(Some(answer)) => answer,
            Ok(None) => Err(PAGE_CARRIES_NO_CALL.to_owned()),
            Err(_) => Err(BROWSER_UNANSWERED.to_owned()),
        }
    }

    fn disconnected(&self, pid: u64) {
        let mut calls = self.calls.lock_recover();
        let pages: Vec<u64> = calls
            .routes
            .iter()
            .filter(|(_, route)| {
                route.pid == Some(pid) && (route.carrying || !route.unanswered.is_empty())
            })
            .map(|(page, _)| *page)
            .collect();
        // Nothing the browser captures goes on: its microphone, its camera and its shared
        // screen are each turned off.
        let quiet = [
            Command::SetMuted { muted: true },
            Command::SetCamera { on: false },
            Command::SetScreen { on: false },
        ];
        for page in &pages {
            for command in &quiet {
                let request_id = calls.next;
                calls.next = calls.next.saturating_add(1);
                if let Some(route) = calls.routes.get_mut(page) {
                    route
                        .steps
                        .push((request_id, Request::new(command.clone())));
                }
            }
        }
        drop(calls);
        if !pages.is_empty() {
            self.calls_woken.notify_waiters();
            self.calls_woken.notify_one();
        }
    }

    /// The browser of the page `request_id` was asked of did not answer it in time: the page
    /// stops waiting for it. A join or leave stays unanswered, so its answer, if it comes, still
    /// says what the page carries.
    pub(crate) fn call_timed_out(&self, request_id: u64) {
        let mut calls = self.calls.lock_recover();
        // A request id is minted once across every page: it names the page it was queued on.
        let key = calls
            .waiting
            .keys()
            .find(|(_, id)| *id == request_id)
            .copied();
        let done = key.and_then(|key| calls.waiting.remove(&key));
        drop(calls);
        if let Some(done) = done {
            done.complete(Err(BROWSER_UNANSWERED.to_owned()));
        }
    }

    /// What the browser answered to the step `request_id` of `page`: taken even when the page
    /// stopped waiting for it. The browser answers in the order it carries the page's steps out,
    /// each with the call as that step left it, so the latest answer says whether the page
    /// carries a call.
    fn answer_call(&self, page: u64, request_id: u64, answer: CallAnswer) {
        let mut calls = self.calls.lock_recover();
        let done = calls.waiting.remove(&(page, request_id));
        let answered = match answer {
            CallAnswer::Answered(snapshot) => Ok(*snapshot),
            CallAnswer::Refused(why) => Err(why),
        };
        if let Some(route) = calls.routes.get_mut(&page) {
            route.unanswered.remove(&request_id);
            match &answered {
                Ok(snapshot) => {
                    route.carrying = !matches!(
                        snapshot.state,
                        State::Idle | State::Ended | State::Unavailable
                    );
                }
                // A browser that says it carries no call is in none; any other refusal says
                // nothing of the call, so the page keeps asking the browser.
                Err(why) if why == PAGE_CARRIES_NO_CALL => route.carrying = false,
                Err(_) => {}
            }
        }
        drop(calls);
        if let Some(done) = done {
            done.complete(answered);
        }
    }

    /// How often the stream of `page` asks what changed on it: closely while the tiles its view
    /// shows a call in settle, and the slower pace otherwise.
    fn follow_every(&self, page: u64) -> std::time::Duration {
        /// How long a view's tiles take to settle after it said which pictures it shows: the
        /// window patches the change asks for follow in this time, so a camera that comes on
        /// shows at once, and the page goes back to its own pace after.
        const TILES_SETTLE: std::time::Duration = std::time::Duration::from_secs(2);
        let asked_at = self
            .calls
            .lock_recover()
            .routes
            .get(&page)
            .and_then(|route| route.tiles_at);
        let showing = asked_at
            .is_some_and(|at| tilo_clock::time::now().saturating_duration_since(at) < TILES_SETTLE);
        if showing {
            LIVE_FOLLOW_EVERY
        } else {
            FOLLOW_EVERY
        }
    }

    /// Let go of what `page`'s view asked of its browser, answering each as unanswered: its
    /// page is closed.
    /// Ask the browser that shows the desktop of `workspace` for `person` (their id) to sign
    /// `asked`, a call on that person's own shell record: what to wait on for the signed call,
    /// or `None` when no page shows that desktop. The browser signs it only as exactly such a
    /// call, under its own fresh invocation id and issue time.
    fn ask_own_record(
        &self,
        workspace: &str,
        person: &str,
        mut asked: OwnRecordAsk,
    ) -> Option<tilo_actions::remote::Pending<Result<SignedCall, String>>> {
        let mut calls = self.calls.lock_recover();
        let wanted = WorkspaceId::parse(workspace);
        let page = calls
            .routes
            .iter()
            .filter(|(_, route)| {
                Some(route.workspace) == wanted
                    && route.app == tilo_app_host::shell::SHELL_APP
                    && route.person == person
            })
            .map(|(page, _)| *page)
            .max()?;
        asked.request_id = calls.next;
        calls.next = calls.next.saturating_add(1);
        let request_id = asked.request_id;
        if let Some(route) = calls.routes.get_mut(&page) {
            route.signs.push(asked);
        }
        let (done, wait) = tilo_actions::remote::pending();
        calls.signing.insert((page, request_id), done);
        drop(calls);
        self.calls_woken.notify_waiters();
        self.calls_woken.notify_one();
        Some(wait)
    }

    /// The calls on its person's own shell record the browser of `page` is to sign, since they
    /// were last taken.
    fn take_own_record_asks(&self, page: u64) -> Vec<OwnRecordAsk> {
        self.calls
            .lock_recover()
            .routes
            .get_mut(&page)
            .map(|route| std::mem::take(&mut route.signs))
            .unwrap_or_default()
    }

    /// What the browser of `page` answered to the ask `request_id`.
    fn answer_own_record(&self, page: u64, request_id: u64, answer: OwnRecordSigned) {
        let done = self
            .calls
            .lock_recover()
            .signing
            .remove(&(page, request_id));
        if let Some(done) = done {
            done.complete(match answer {
                OwnRecordSigned::Signed(call) => Ok(*call),
                OwnRecordSigned::Refused(why) => Err(why),
            });
        }
    }

    fn forget_page(&self, page: u64) {
        let mut calls = self.calls.lock_recover();
        calls.routes.remove(&page);
        let signing: Vec<(u64, u64)> = calls
            .signing
            .keys()
            .filter(|(of, _)| *of == page)
            .copied()
            .collect();
        for key in signing {
            if let Some(done) = calls.signing.remove(&key) {
                done.complete(Err("the page closed".to_owned()));
            }
        }
        let waiting: Vec<(u64, u64)> = calls
            .waiting
            .keys()
            .filter(|(of, _)| *of == page)
            .copied()
            .collect();
        for key in waiting {
            if let Some(done) = calls.waiting.remove(&key) {
                done.complete(Err("the page closed".to_owned()));
            }
        }
    }
}

/// The desktop a page's shell shows, as the page's person has it: the layout, read in their run
/// as their own session reads it, and each window's own page in the well the shell leaves it,
/// for the apps the page's person may open. A well is where the compositor shows a window's
/// surface on a device; a page shows the same window's own page in it, never a list of its own.
/// What the shell's views ask of the layout (a window's Close, the launcher's Open, a drag) is
/// carried out here, in the same run, as that person: never as the shell, and never beyond what
/// the person's own session could do. Read again before each answer, so a window someone else
/// opened anywhere shows here too.
struct DesktopWells {
    workspace_id: WorkspaceId,
    dispatch: SessionHost,
    caller: Caller,
}

impl DesktopWells {
    /// The most rounds of a view's asks one follow carries out before it answers: each round
    /// hands the view the layout its last asks left, which it may answer with more.
    const ROUNDS: usize = 4;

    /// Hand `window` the desktop as the layout has it now, and carry out what its view asked of
    /// the layout since: what that changed on the page.
    fn follow(&self, window: &mut WindowLink) -> Result<Vec<PagePatch>, PageRefusal> {
        let mut patches = Vec::new();
        for _ in 0..Self::ROUNDS {
            let (layout, wells) = self.read()?;
            let (changed, asked) = window.desktop(layout, wells).map_err(unavailable)?;
            patches.extend(changed);
            if asked.is_empty() {
                break;
            }
            for ask in asked {
                self.carry_out(ask);
            }
        }
        Ok(patches)
    }

    /// Carry out `ask`, one of the layout's actions the page's view asked for, as the page's
    /// person in their run: what their grants refuse is refused here as it is on their devices.
    fn carry_out(&self, ask: DesktopAsk) {
        let action = ask.action.clone();
        match self.layout_call(&ask.action, InvokeArgument::Json(ask.argument)) {
            Ok(ReceiptStatus::Completed { .. }) => {}
            Ok(status) => {
                tracing::info!(%action, ?status, "a page's change of the layout did not run");
            }
            Err(refusal) => {
                tracing::info!(%action, ?refusal, "a page's change of the layout did not run");
            }
        }
    }

    /// The receipt of `invocation`, which the dispatch took, once it ends.
    fn outcome_of(&self, invocation: InvocationId) -> Result<InvocationReceipt, PageRefusal> {
        let started = tilo_clock::now();
        loop {
            // Asked for before the look, so an end between the two still wakes the wait.
            let change = self.dispatch.next_change(&self.caller, &invocation);
            let state = self
                .dispatch
                .observe(&self.caller, &invocation)
                .ok_or_else(|| unavailable("the device no longer knows of the layout's call"))?;
            if state.is_terminal() {
                return Ok(state.receipt());
            }
            let left =
                ANSWER_WITHIN.saturating_sub(tilo_clock::now().saturating_duration_since(started));
            let Some(change) = change.filter(|_| !left.is_zero()) else {
                return Err(unavailable("the layout did not answer in time"));
            };
            if change.wait_timeout(left).is_err() {
                return Err(unavailable("the layout did not answer in time"));
            }
        }
    }

    /// Call the layout's `action` with `argument` as the page's person in their run: how it
    /// ended.
    fn layout_call(
        &self,
        action: &str,
        argument: InvokeArgument,
    ) -> Result<ReceiptStatus, PageRefusal> {
        let request = InvokeRequest {
            asks: false,
            invocation: InvocationId::new(),
            target: RemoteActionTarget {
                provider: crate::device::layout::PROVIDER.to_owned(),
                address: ActionAddress::new(crate::device::layout::RESOURCE, action),
            },
            argument,
            context: None,
            confirmation: None,
            revision: None,
            on_behalf_of: None,
            wait_ms: None,
            appearance: None,
            signed: None,
        };
        let invocation = request.invocation;
        let receipt = waited(self.dispatch.invoke(&self.caller, request))?.map_err(unavailable)?;
        // The run's dispatch answers a host step once it is admitted; its outcome follows.
        Ok(match receipt.status {
            ReceiptStatus::Accepted => self.outcome_of(invocation)?.status,
            status => status,
        })
    }

    /// The layout as the page's person reads it, and each window on it, by its key, as its own
    /// page in the well it shows in.
    fn read(
        &self,
    ) -> Result<
        (
            serde_json::Value,
            std::collections::BTreeMap<String, String>,
        ),
        PageRefusal,
    > {
        let read = match self.layout_call("read", InvokeArgument::None)? {
            ReceiptStatus::Completed { output } => output.value.unwrap_or_default(),
            ReceiptStatus::Rejected { error } => return Err(unavailable(error)),
            ReceiptStatus::Failed { error } => return Err(unavailable(error.message)),
            ReceiptStatus::Accepted | ReceiptStatus::Cancelled { .. } => {
                return Err(unavailable("the layout was not read"));
            }
        };
        let listed: Vec<String> = openable(&self.dispatch, &self.caller)?
            .into_iter()
            .map(|(app_id, _)| app_id)
            .collect();
        let mut wells = std::collections::BTreeMap::new();
        for window in read
            .get("windows")
            .and_then(serde_json::Value::as_array)
            .into_iter()
            .flatten()
        {
            let field = |name: &str| {
                window
                    .get(name)
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default()
            };
            let (key, app, title, record) = (
                field("key"),
                field("app"),
                field("app_title"),
                field("record"),
            );
            if key.is_empty() || !listed.iter().any(|listed| listed == app) {
                continue;
            }
            let href = PageAddress {
                workspace: self.workspace_id.to_string(),
                app: page_app_name(app).to_owned(),
                show: (!record.is_empty()).then(|| record.to_owned()),
            }
            .path();
            // The window's own page fills the well, as its surface fills the same well on a
            // device: the shell draws the frame around it, and a drag on that frame is the
            // shell's gesture, here as there.
            wells.insert(
                key.to_owned(),
                format!(
                    "<iframe class=\"tilo-window-page\" title=\"{}\" src=\"{}\" loading=\"lazy\" \
                     style=\"display:block;width:100%;height:100%;border:0\"></iframe>",
                    escape(title),
                    escape(&href)
                ),
            );
        }
        Ok((read, wells))
    }
}

/// Run `work` off the page's own thread: a window and the dispatch answer in their own time.
fn off_thread<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> Pending<T> {
    let (done, answer) = pending();
    std::thread::spawn(move || done.complete(work()));
    answer
}

impl AppPages for Pages {
    fn open(
        &self,
        workspace_id: WorkspaceId,
        (caller, certificate): (&Caller, &DeviceCert),
        address: PageAddress,
    ) -> Pending<Result<OpenedPage, PageRefusal>> {
        let inner = Arc::clone(&self.0);
        let (caller, certificate) = (caller.clone(), certificate.clone());
        off_thread(move || inner.open_page(workspace_id, (&caller, &certificate), &address))
    }

    fn act(
        &self,
        _workspace_id: WorkspaceId,
        page: u64,
        act: Option<PageAct>,
    ) -> Pending<Result<Vec<PagePatch>, PageRefusal>> {
        let inner = Arc::clone(&self.0);
        off_thread(move || inner.act(page, act))
    }

    fn pointer(
        &self,
        _workspace_id: WorkspaceId,
        page: u64,
        event: PointerEvent,
    ) -> Pending<Result<Vec<PagePatch>, PageRefusal>> {
        let inner = Arc::clone(&self.0);
        off_thread(move || inner.pointer(page, event))
    }

    fn appearance(
        &self,
        _workspace_id: WorkspaceId,
        page: u64,
        dark: bool,
    ) -> Pending<Result<Option<OpenedPage>, PageRefusal>> {
        let inner = Arc::clone(&self.0);
        off_thread(move || inner.appearance(page, dark))
    }

    fn close(&self, _workspace_id: WorkspaceId, page: u64) {
        // The window's link closes with it, and the window goes.
        self.0.open.lock_recover().remove(&page);
        self.0.forget_page(page);
    }

    fn take_calls(&self, _workspace_id: WorkspaceId, page: u64) -> Vec<(u64, Request)> {
        self.0.take_calls(page)
    }

    fn answer_call(&self, page: u64, request_id: u64, answer: CallAnswer) {
        self.0.answer_call(page, request_id, answer);
    }

    fn take_own_record_asks(&self, _workspace_id: WorkspaceId, page: u64) -> Vec<OwnRecordAsk> {
        self.0.take_own_record_asks(page)
    }

    fn answer_own_record(&self, page: u64, request_id: u64, answer: OwnRecordSigned) {
        self.0.answer_own_record(page, request_id, answer);
    }

    fn calls_waker(&self) -> Option<Arc<tokio::sync::Notify>> {
        Some(Arc::clone(&self.0.calls_woken))
    }

    fn presence_waker(&self) -> Option<Arc<tokio::sync::Notify>> {
        self.0.presence.get().map(|presence| presence.moved())
    }

    fn follow_every(&self, page: u64) -> std::time::Duration {
        self.0.follow_every(page)
    }

    fn notices(&self, caller: &Caller, now_ms: i64) -> Pending<Vec<PageNotice>> {
        let Some(notices) = self.0.notices.get().cloned() else {
            return Pending::ready(Vec::new());
        };
        let caller = caller.clone();
        off_thread(move || notices.shown(&caller, now_ms))
    }

    fn answer_notice(
        &self,
        caller: &Caller,
        device: &[u8; 32],
        id: &str,
    ) -> Pending<Result<(), String>> {
        let Some(notices) = self.0.notices.get().cloned() else {
            return Pending::ready(Ok(()));
        };
        let (caller, id, device) = (caller.clone(), id.to_owned(), *device);
        off_thread(move || notices.answer(&caller, &device, &id))
    }
}

fn unavailable(error: impl std::fmt::Display) -> PageRefusal {
    PageRefusal::Unavailable(error.to_string())
}

/// What `answer` settles to, or why the page waited on it in vain.
fn waited<T>(answer: Pending<T>) -> Result<T, PageRefusal> {
    match answer.wait_timeout(ANSWER_WITHIN) {
        Ok(Some(value)) => Ok(value),
        Ok(None) => Err(unavailable("the device dropped the page's question")),
        Err(_) => Err(unavailable("the device did not answer in time")),
    }
}

/// The stylesheet every page of the device's own starts from: the theme's and the shared page
/// rules.
fn page_css() -> String {
    tilo_ui_base::page_css::theme_css(&tilo_ui_base::Theme::default())
        + tilo_ui_base::page_css::PAGE_CSS
}

/// An app's page name: the last part of its id (`notes` for `so.tilo.notes`).
fn page_app_name(app_id: &str) -> &str {
    app_id.rsplit_once('.').map_or(app_id, |(_, last)| last)
}

/// What the workspace's catalogue lists `caller`: the apps they may use and their records, or
/// only the rows of the action `action` wherever it is published.
fn catalogue(
    dispatch: &SessionHost,
    caller: &Caller,
    action: Option<&str>,
) -> Result<tilo_actions::remote::CataloguePage, PageRefusal> {
    waited(dispatch.query(
        caller,
        CatalogueQuery {
            max_results: 200,
            action: action.map(str::to_owned),
            ..CatalogueQuery::default()
        },
    ))?
    .map_err(unavailable)
}

/// The apps `caller` may open in the workspace, as `(app id, title)`: each app publishing its
/// records there, titled by its own top resource when it lists one, and each app the workspace
/// installed that the catalogue offers them to open, titled by its name. An installed app need
/// not be running: its page starts it.
fn openable(
    dispatch: &SessionHost,
    caller: &Caller,
) -> Result<Vec<(String, Option<String>)>, PageRefusal> {
    let listed = catalogue(dispatch, caller, None)?;
    let installed = catalogue(dispatch, caller, Some(APPLICATION_OPEN_ACTION))?;
    let mut apps: Vec<(String, Option<String>)> = Vec::new();
    for provider in &listed.providers {
        let title = listed
            .rows
            .iter()
            .find(|row| row.app_id == provider.app_id && row.parent_resource.is_empty())
            .map(|row| row.resource.label.clone());
        apps.push((provider.app_id.clone(), title));
    }
    for (app, title) in installed.apps_to_open() {
        if !apps.iter().any(|(known, _)| *known == app) {
            apps.push((app, Some(title)));
        }
    }
    Ok(apps)
}

/// The apps `caller` may open in the workspace, as `(title, page name)`, by title.
fn apps(dispatch: &SessionHost, caller: &Caller) -> Result<Vec<(String, String)>, PageRefusal> {
    let mut apps: Vec<(String, String)> = Vec::new();
    for (app_id, title) in openable(dispatch, caller)? {
        let name = page_app_name(&app_id);
        if name.is_empty() || apps.iter().any(|(_, known)| known == name) {
            continue;
        }
        apps.push((title.unwrap_or_else(|| field_title(name)), name.to_owned()));
    }
    apps.sort();
    Ok(apps)
}

/// The id of the app a page names (`notes`, or its whole id), among the apps `caller` may open
/// in the workspace, running or only installed.
fn app_named(dispatch: &SessionHost, caller: &Caller, name: &str) -> Result<String, PageRefusal> {
    openable(dispatch, caller)?
        .into_iter()
        .map(|(app_id, _)| app_id)
        .find(|app_id| app_id == name || page_app_name(app_id) == name)
        .ok_or(PageRefusal::NoSuchApp)
}

/// The number the people section stands at on the front page: above any number a view's own
/// elements take, so the section is drawn again alone and a view's patch never reaches it.
const PEOPLE: u32 = u32::MAX;

impl Inner {
    /// The side of the workspace's front page, beside its desktop: its way into search, who is
    /// here and what they are doing, and the apps a member opens, each a link to its own page.
    fn home_side(
        &self,
        workspace_id: WorkspaceId,
        dispatch: &SessionHost,
        caller: &Caller,
    ) -> Result<Side, PageRefusal> {
        let apps = apps(dispatch, caller)?;
        let mut after = String::from("<ul class=\"tilo-home-apps\">");
        for (title, name) in &apps {
            let _ = write!(
                after,
                "<li><a class=\"tilo-home-app\" href=\"/w/{workspace_id}/{name}\">{icon}\
                 <span>{title}</span></a></li>",
                icon = initial_tile(title),
                name = escape(name),
                title = escape(title),
            );
        }
        after.push_str("</ul></aside>");
        Ok(Side {
            before: format!(
                "<aside class=\"tilo-view tilo-home\"><h1 class=\"tilo-home-title\">Tilo</h1>\
                 <a class=\"tilo-home-search\" href=\"/w/{workspace_id}/{SEARCH_APP}\" \
                 aria-label=\"Search the workspace\">Search apps, actions and records</a>\
                 <a class=\"tilo-home-desktop\" href=\"/w/{workspace_id}/{DESKTOP}\">Desktop</a>"
            ),
            people: self.people(workspace_id, dispatch, caller),
            after,
        })
    }

    /// Who `workspace`'s live presence says is here now: none until the daemon hands its live
    /// session over.
    fn present(&self, workspace: &str) -> Vec<Present> {
        self.presence
            .get()
            .map(|presence| presence.present(workspace))
            .unwrap_or_default()
    }

    /// The people section of `workspace_id`'s front page now: the workspace's roster, those
    /// the live presence says are here marked and saying what they do.
    fn people(&self, workspace_id: WorkspaceId, dispatch: &SessionHost, caller: &Caller) -> String {
        people_section(
            &dispatch.here(caller).unwrap_or_default(),
            &self.present(&workspace_id.to_string()),
        )
    }
}

/// The people section of a front page: every member of the roster a row, those the live
/// presence says are here marked and saying what they are doing, and whoever is present but
/// not on the roster after them.
fn people_section(roster: &[Here], present: &[Present]) -> String {
    // A person on two of their devices, heard twice, is one here: each member, person or name
    // counts once.
    let mut identities: Vec<&str> = Vec::new();
    // Who is drawn as here: the roster's people and agents the presence names, and the agents
    // present that it does not name yet. A device saying someone is at it always names no
    // member: its word is what lets a board take the runs it speaks for, not a row of its own.
    let shown_here: Vec<&Present> = present
        .iter()
        .filter(|shown| shown.agent || roster.iter().any(|member| is_here(member, shown)))
        .collect();
    for shown in &shown_here {
        let identity = shown
            .member
            .as_deref()
            .or(shown.user.as_deref())
            .unwrap_or(shown.label.as_str());
        if !identities.contains(&identity) {
            identities.push(identity);
        }
    }
    // A page that claims "0 here" of a workspace someone is reading is wrong about them: it
    // says who the people there are, and counts them here only as the presence says.
    let count = if shown_here.is_empty() {
        "People".to_owned()
    } else {
        format!("{} here", identities.len())
    };
    let mut html = format!(
        "<section class=\"tilo-people\" data-p=\"{PEOPLE}\" aria-label=\"People\">\
         <h2 class=\"tilo-people-count\">{count}</h2><ul class=\"tilo-people-list\">"
    );
    let mut rows: Vec<&Here> = roster.iter().collect();
    rows.sort_by(|a, b| a.name.cmp(&b.name));
    let mut drawn: Vec<&Present> = Vec::new();
    for member in rows {
        let shown = present.iter().find(|shown| is_here(member, shown));
        if let Some(shown) = shown {
            drawn.push(shown);
        }
        let _ = write!(
            html,
            "<li class=\"tilo-person\"{present}><span class=\"tilo-person-name\">{name}</span>\
             <span class=\"tilo-person-kind\">{kind}</span>{what}</li>",
            present = if shown.is_some() { " data-present" } else { "" },
            name = escape(&member.name),
            kind = escape(&member.kind),
            what = what_of(shown),
        );
    }
    // An agent here the roster does not name is drawn all the same: the live session knows the
    // run before the workspace's governance lists it, and the name its session goes by is the
    // only row it has.
    for shown in present
        .iter()
        .filter(|shown| shown.agent && !drawn.contains(shown))
    {
        let _ = write!(
            html,
            "<li class=\"tilo-person\" data-present><span class=\"tilo-person-name\">{name}</span>\
             <span class=\"tilo-person-kind\">agent</span>{what}</li>",
            name = escape(&shown.label),
            what = what_of(Some(shown)),
        );
    }
    html.push_str("</ul></section>");
    html
}

/// Whether the presence `shown` is the roster's `member`: a person by the root their devices
/// certify or the name they go by, an agent by the member its presence names — the roster keeps
/// it as `agent:<person>/<id>` and the presence names the id alone — or by its name. An agent
/// works for a person and its presence names that person, so it is never the person themself.
fn is_here(member: &Here, shown: &Present) -> bool {
    if member.kind == "person" {
        return !shown.agent
            && (shown.user.as_deref() == Some(member.who.as_str())
                || shown.label.eq_ignore_ascii_case(&member.name));
    }
    shown.member.as_deref().is_some_and(|named| {
        member.who == named
            || member
                .who
                .strip_prefix("agent:")
                .and_then(|agent| agent.rsplit_once('/'))
                .is_some_and(|(_, id)| id == named)
    }) || shown.label.eq_ignore_ascii_case(&member.name)
}

/// What someone here is doing, as their row says it.
fn what_of(shown: Option<&Present>) -> String {
    shown
        .and_then(|shown| shown.activity.as_deref())
        .map_or_else(String::new, |what| {
            format!("<span class=\"tilo-person-what\">{}</span>", escape(what))
        })
}

/// Draw `side`'s people again when the presence says they differ from what it shows: the
/// section replaced whole, so its rows are the people as they are now.
fn people_patch(side: &mut Side, people: String) -> Option<PagePatch> {
    if side.people == people {
        return None;
    }
    side.people.clone_from(&people);
    Some(PagePatch::Replace {
        id: PEOPLE,
        html: people,
    })
}

/// The page a view `shown` (`(title, css, body)`) makes, with the front page's `side` beside it
/// where it has one: the desktop's view fills the rest, its elements numbered as on the
/// desktop's own page.
fn beside(side: Option<&str>, shown: (String, String, String)) -> (String, String, String) {
    let Some(side) = side else {
        return shown;
    };
    let (_, css, body) = shown;
    ("Tilo".to_owned(), css + HOME_CSS, beside_body(side, &body))
}

/// The front page's body: its `side`, and the desktop's view `desktop` beside it.
fn beside_body(side: &str, desktop: &str) -> String {
    format!(
        "<div class=\"tilo-home-canvas\">{side}<main class=\"tilo-home-canvas-view\">{desktop}\
         </main></div>"
    )
}

/// Where the front page's desktop stands until its window has drawn: the view's own root, by
/// its number, which the view's first draw replaces.
const DESKTOP_WAITING: &str = "<div class=\"tilo-view\" data-p=\"0\"></div>";

/// How long a front page's look waits for its desktop's window to draw, so the page is drawn
/// whole in the look its browser reads pages in.
const DESKTOP_WITHIN: Duration = Duration::from_secs(20);

/// An app's first letter, on the tile its icon stands on.
fn initial_tile(title: &str) -> String {
    let initial = title
        .chars()
        .next()
        .map(|first| first.to_uppercase().to_string());
    format!(
        "<span class=\"tilo-home-initial\">{}</span>",
        escape(initial.as_deref().unwrap_or(""))
    )
}

/// The element number the search results stand at: what a field's keystroke patches in place,
/// under the field the person keeps typing in.
const SEARCH_RESULTS: u32 = 2;

/// The most result rows one search page shows: the field is for finding a thing, not for
/// reading the workspace whole.
const MOST_ROWS: usize = 40;

/// The element number the first result row stands at; the field and the results stand before
/// it.
const SEARCH_FIRST_ROW: u32 = 10;

/// The element numbers of the button that runs the action a row asks fields for, and of the
/// one that puts it away.
const SEARCH_FORM_RUN: u32 = 3;
const SEARCH_FORM_CANCEL: u32 = 4;

/// The element number of what the page asks its browser to sign ([`Signing`]), which the
/// browser answers by.
const SEARCH_SIGN: u32 = 5;

/// The element number of that action's first field: past every row.
const SEARCH_FIRST_FIELD: u32 = 1 << 20;

/// The row that hands an invitation over in one press: the workspace makes a short link at the
/// editor's part, and the page copies it.
const COPY_INVITE_LABEL: &str = "Copy an invite link";
/// What that row says it gives.
const COPY_INVITE_HINT: &str = "Anyone with it joins as an editor";

/// The row that opens the workspace's wait list: the addresses people left at its entry, each to
/// invite or take off, and the invitation mailed to one.
const WAITING_LABEL: &str = "Waiting to join";
/// What that row is for, after its name.
const WAITING_HINT: &str = "Invite people who left their address at the entry";

/// The element numbers the waiting card's own controls stand at, below every row and field: its
/// link to copy (which the page copies) and what closes it.
const WAITING_COPY: u32 = 1 << 19;
const WAITING_CLOSE: u32 = WAITING_COPY.saturating_sub(1);

/// Whether what the person typed is about handing an invitation over in one press: every word
/// they typed begins a word of the row's own.
fn hands_invite(typed: &str) -> bool {
    let words = format!("{COPY_INVITE_LABEL} {COPY_INVITE_HINT}").to_lowercase();
    let words: Vec<&str> = words
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .collect();
    let typed = typed.trim().to_lowercase();
    !typed.is_empty()
        && typed
            .split_whitespace()
            .all(|typed| words.iter().any(|word| word.starts_with(typed)))
}

/// The workspace's search page, as its person left it.
struct Search {
    workspace_id: WorkspaceId,
    dispatch: SessionHost,
    caller: Caller,
    rows: Vec<SearchRow>,
    /// What could not be searched here, when something could not.
    notes: Option<String>,
    /// What the last action answered.
    notice: Option<String>,
    /// The link the last answer offers to hand over in one press: the page copies it, where the
    /// browser takes the write, and shows it to copy by hand where it does not.
    copy: Option<String>,
    /// The fields of the action the person chose, while they fill them.
    asking: Option<Asking>,
    /// The action the page ran and waits on.
    pending: Option<PendingRun>,
    /// The action the page ran that waits for the person's browser to sign its change.
    signing: Option<Signing>,
    /// The workspace's wait list, while the card showing it is open.
    waiting: Option<Waiting>,
    /// The card's press the page waits to read an answer for.
    waiting_asked: Option<WaitingAsked>,
    /// The words the rows were last found for, to come back to when the card closes.
    needle: String,
}

/// The workspace's wait list, while its card is open: its addresses are rows, rendered and run
/// as any search row is.
struct Waiting {
    /// The action that lists it, read again after every press.
    list: RowRun,
    /// Whether the workspace's entry mails an invitation, which the card says.
    mails: bool,
    /// The invitation the card says it made, once one was.
    sent: Option<String>,
    /// What could not be read or done, said in the card.
    error: Option<String>,
}

/// One address on the workspace's wait list.
#[derive(Clone)]
struct WaitingEntry {
    /// Its id on the list, as inviting and removing it name it.
    entry: String,
    contact: String,
    added_at_ns: i64,
    invited_at_ns: Option<i64>,
}

/// What a row on the waiting card is for: opening it, or offering an address.
#[derive(Clone)]
enum WaitingRow {
    Open,
    Invite {
        contact: String,
        added: String,
        invited: Option<String>,
    },
    Remove,
}

/// The card's press the page waits to read an answer for.
enum WaitingAsked {
    Invite(String),
    Remove,
}

/// A run the workspace answered as its caller's device's to sign, as every change of its
/// governance is: that device is the browser showing the page, whose key never reaches this
/// host, so the page asks it to sign the change ([`sign_html`]) and asks again with what it
/// signed.
struct Signing {
    label: String,
    /// The run as the person asked it, without anything signed for it.
    request: InvokeRequest,
    facts: SignFacts,
}

/// What the browser answers the page's ask to sign.
#[derive(serde::Deserialize)]
#[serde(rename_all = "snake_case")]
enum SignAnswer {
    /// The changes its device signed, as [`SIGNED_ARGUMENT`] carries them.
    Signed(serde_json::Value),
    /// Why it signed nothing, in its own words.
    Refused(String),
}

/// One row of a search page: what it says, the page it opens, or the action it runs.
struct SearchRow {
    /// The row's element number (`data-p`): what the page's act names it by.
    id: u32,
    label: String,
    secondary: String,
    href: Option<String>,
    run: Option<RowRun>,
    /// The action the page runs in the person's own browser, when it runs one: its key material
    /// never reaches this host.
    browser: Option<BrowserAction>,
    /// Whether the row stands under the apps.
    app: bool,
    /// What the row is on the waiting card, when the card is open: the control that opened it,
    /// or an address it offers to invite or take off.
    waiting: Option<WaitingRow>,
}

impl SearchRow {
    /// Whether the row runs the action `target` names.
    fn runs(&self, target: &RemoteActionTarget) -> bool {
        self.run.as_ref().is_some_and(|run| run.target == *target)
    }
}

/// An action only the browser can take: the person's root lives there alone (`identity.mjs`), so
/// keeping it with a passkey, signing in with one, or handing this browser over to the site's
/// web-entry setup happens in the page, inside the person's press, and the host keeps no part of
/// it.
#[derive(Clone, Copy)]
enum BrowserAction {
    /// Add a passkey that wraps this browser's person, and have this host keep the envelope
    /// their next browser fetches.
    KeepWithPasskey,
    /// Become, in this browser, the person a passkey kept elsewhere.
    SignInWithPasskey,
    /// The person's own devices: what sets up the agent on another computer, and what makes this
    /// browser a new device of theirs. The setup needs the person's identity, which the site's
    /// entry holds and this page does not, so the page hands the tab over to it.
    DevicesAndAccess,
    /// A workspace of the person's own, made beside the one they are in and opened in place of
    /// it: the page makes it at the host as this browser's device, and goes there.
    NewWorkspace,
}

impl BrowserAction {
    /// What the page names it by (`data-browser`).
    const fn name(self) -> &'static str {
        match self {
            Self::KeepWithPasskey => "keep-with-passkey",
            Self::SignInWithPasskey => "sign-in-with-passkey",
            Self::DevicesAndAccess => "devices-and-access",
            Self::NewWorkspace => "new-workspace",
        }
    }

    /// What the row says, in the words the person's own actions use.
    const fn label(self) -> &'static str {
        match self {
            Self::KeepWithPasskey => "Keep your name and work with a passkey",
            Self::SignInWithPasskey => "Sign in with a passkey",
            Self::DevicesAndAccess => "Devices and access",
            Self::NewWorkspace => "New workspace",
        }
    }

    /// What the row is for, after its name.
    const fn hint(self) -> &'static str {
        match self {
            Self::KeepWithPasskey => "So you come back as yourself on any browser",
            Self::SignInWithPasskey => "Be the person you kept on another browser",
            Self::DevicesAndAccess => "Connect an agent or computer, or pair a new device",
            Self::NewWorkspace => "Make a workspace of your own",
        }
    }

    /// Whether the row is offered as it is drawn, with nothing to arm first. The person's own
    /// devices are theirs to open whichever way this browser reached the workspace; a passkey
    /// row waits for the page to say what this browser already keeps.
    const fn offered_ready(self) -> bool {
        matches!(self, Self::DevicesAndAccess | Self::NewWorkspace)
    }

    /// Whether what the person typed is about this action: its own words hold what was typed,
    /// so the row appears as the word is typed on (`pass`, `passkey`, `sign in`).
    fn found_by(self, typed: &str) -> bool {
        let typed = typed.trim().to_lowercase();
        !typed.is_empty()
            && format!("{} {}", self.label(), self.hint())
                .to_lowercase()
                .contains(&typed)
    }
}

/// The action a search row runs: the target a caller invokes, as the catalogue named it.
#[derive(Clone)]
struct RowRun {
    target: RemoteActionTarget,
    /// The catalogue revision the row was listed at: what an action whose contract asks for
    /// confirmation is shown and refused at.
    revision: String,
    fields: Vec<RowField>,
    /// The arguments the person asked for by pressing the row itself (a row that hands
    /// something over at a part it names), before any its fields fill.
    preset: serde_json::Map<String, serde_json::Value>,
}

/// One thing a row's action needs typed: the parameter it fills, as the action describes it.
#[derive(Clone)]
struct RowField {
    name: String,
    hint: String,
    number: bool,
}

/// A row's action that takes what the person types: its fields and what each holds.
struct Asking {
    label: String,
    run: RowRun,
    values: Vec<String>,
}

struct PendingRun {
    invocation: InvocationId,
    label: String,
}

impl RowField {
    /// The fields the action's required parameters ask for, when each is one a line of typed
    /// text fills; `None` when one is not (an object, a list), which the page has no field for.
    fn of(params: &[tilo_actions::ActionParam]) -> Option<Vec<Self>> {
        use tilo_actions::ParamType;
        params
            .iter()
            .filter(|param| param.required)
            .map(|param| {
                let number = match param.ty {
                    ParamType::Text | ParamType::DateTime | ParamType::Secret => false,
                    ParamType::Integer | ParamType::Number => true,
                    _ => return None,
                };
                Some(Self {
                    name: param.name.to_string(),
                    hint: param.description.to_string(),
                    number,
                })
            })
            .collect()
    }

    /// What `typed` gives this parameter: a number field's text as the number it says, `None`
    /// when it says none.
    fn value(&self, typed: &str) -> Option<serde_json::Value> {
        let typed = typed.trim();
        if typed.is_empty() {
            return None;
        }
        if !self.number {
            return Some(typed.into());
        }
        typed
            .parse::<i64>()
            .map(serde_json::Value::from)
            .ok()
            .or_else(|| {
                typed
                    .parse::<f64>()
                    .ok()
                    .and_then(|n| serde_json::Number::from_f64(n).map(Into::into))
            })
    }
}

impl Search {
    fn next_id(&self) -> u32 {
        SEARCH_FIRST_ROW.saturating_add(u32::try_from(self.rows.len()).unwrap_or(u32::MAX))
    }

    /// Search the workspace for `needle` as the page's person: the apps it names, the records
    /// whose text holds it, and the actions their catalogue offers.
    fn find(&mut self, needle: &str) {
        let typed = needle.trim();
        typed.clone_into(&mut self.needle);
        let query = typed.to_lowercase();
        self.rows.clear();
        self.copy = None;
        let mut notes: Vec<&str> = Vec::new();
        // The apps stand first and always: with nothing typed the page is the way in to all
        // of them.
        match apps(&self.dispatch, &self.caller) {
            Ok(apps) => {
                for (title, name) in apps.into_iter().filter(|(title, name)| {
                    query.is_empty()
                        || title.to_lowercase().contains(&query)
                        || name.contains(&query)
                }) {
                    let id = self.next_id();
                    self.rows.push(SearchRow {
                        id,
                        label: title,
                        secondary: String::new(),
                        href: Some(format!("/w/{}/{name}", self.workspace_id)),
                        run: None,
                        browser: None,
                        app: true,
                        waiting: None,
                    });
                }
            }
            Err(_) => notes.push("The workspace's apps could not be listed here."),
        }
        if !typed.is_empty() {
            self.browser_rows(typed);
            if self.found(typed).is_err() {
                notes.push("The workspace's records could not be searched here.");
            }
            if self.actions(typed).is_err() {
                notes.push("The workspace's actions could not be searched here.");
            }
            if self.rows.iter().all(|row| row.app) && notes.is_empty() {
                notes.push("Nothing here matches.");
            }
        }
        self.notes = (!notes.is_empty()).then(|| notes.join(" "));
    }

    /// The person's own identity actions `typed` is about, which only their browser holds: what
    /// keeps it with a passkey, what signs in with one, and what sets up their other devices,
    /// all run in the page (`page.mjs`), inside the person's press, and never here.
    fn browser_rows(&mut self, typed: &str) {
        for action in [
            BrowserAction::KeepWithPasskey,
            BrowserAction::SignInWithPasskey,
            BrowserAction::DevicesAndAccess,
            BrowserAction::NewWorkspace,
        ] {
            if !action.found_by(typed) {
                continue;
            }
            let id = self.next_id();
            self.rows.push(SearchRow {
                id,
                label: action.label().to_owned(),
                secondary: action.hint().to_owned(),
                href: None,
                run: None,
                browser: Some(action),
                app: false,
                waiting: None,
            });
        }
    }

    /// The records the workspace's search finds for `typed`, each a row that opens its page.
    fn found(&mut self, typed: &str) -> Result<(), PageRefusal> {
        let request = tilo_workspace_records::search::request(
            &tilo_workspace_records::search::SearchAction::Find {
                needle: typed.to_owned(),
                within: None,
            },
        );
        let receipt = waited(self.dispatch.invoke(&self.caller, request))?.map_err(unavailable)?;
        let found = tilo_workspace_records::search::found(receipt).map_err(unavailable)?;
        for found in found.into_iter().filter(|found| found.kind != FOUND_FILE) {
            let Some(app) = found.app.as_deref() else {
                continue;
            };
            let name = page_app_name(app);
            let href = format!(
                "/w/{}/{name}/{sub}",
                self.workspace_id,
                sub = encode_part(&found.resource),
            );
            if self
                .rows
                .iter()
                .any(|row| row.href.as_deref() == Some(href.as_str()))
            {
                continue;
            }
            let id = self.next_id();
            self.rows.push(SearchRow {
                id,
                label: found.label,
                secondary: field_title(name),
                href: Some(href),
                run: None,
                browser: None,
                app: false,
                waiting: None,
            });
        }
        Ok(())
    }

    /// The actions the workspace's records offer for `typed`, which a row runs: the same
    /// invocation an agent or a script makes, decided for this person by the same admission.
    ///
    /// The workspace's own tree (its members, invitations and vault: setting one's name among
    /// them) is asked by name beside them and waited for. The catalogue of the workspace's apps
    /// lists what each provider already keeps, and the tree builds its rows as it is asked.
    #[expect(
        clippy::too_many_lines,
        reason = "one row per action the catalogue lists, read in the order a person searches them"
    )]
    fn actions(&mut self, typed: &str) -> Result<(), PageRefusal> {
        let ask = |provider: Option<&str>| CatalogueQuery {
            needle: typed.to_owned(),
            provider: provider.map(str::to_owned),
            max_results: 40,
            ..CatalogueQuery::default()
        };
        let listed = waited(self.dispatch.query(&self.caller, ask(None)))?.map_err(unavailable)?;
        let tree = tilo_failure::ignored!(
            "a tree this person may not read leaves the apps' actions standing",
            waited(self.dispatch.query(
                &self.caller,
                ask(Some(tilo_actions::remote::WORKSPACE_GOVERNANCE_PROVIDER)),
            ))?
            .ok()
        );
        for page in std::iter::once(listed).chain(tree) {
            for row in page.rows {
                let Some(action) = row.action else { continue };
                let Some(fields) = RowField::of(&action.params) else {
                    continue;
                };
                // The wait list's own actions are the waiting card's: taking an address off it,
                // and mailing an invitation to one, are presses there, where the address is
                // read. Listing it opens the card, named for what a person is looking for.
                let operation =
                    workspace_governance_operation(&action.address).map(|(_, name)| name);
                if matches!(operation, Some("wait-list.remove" | "wait-list.mail")) {
                    continue;
                }
                let wait_list = operation == Some("wait-list.list");
                let target = RemoteActionTarget {
                    provider: row.provider,
                    address: ActionAddress::new(row.resource.id, action.address.action),
                };
                if self.rows.iter().any(|shown| shown.runs(&target)) {
                    continue;
                }
                let id = self.next_id();
                self.rows.push(SearchRow {
                    id,
                    label: if wait_list {
                        WAITING_LABEL.to_owned()
                    } else {
                        action.action_label
                    },
                    secondary: if wait_list {
                        WAITING_HINT.to_owned()
                    } else {
                        row.resource.label
                    },
                    href: None,
                    run: Some(RowRun {
                        target,
                        revision: page.revision.clone(),
                        fields,
                        preset: serde_json::Map::new(),
                    }),
                    browser: None,
                    app: false,
                    waiting: wait_list.then_some(WaitingRow::Open),
                });
            }
        }
        // One press hands an invitation over: the workspace makes a short link at the editor's
        // part (the link the mail to an address carries), and the page copies it. Offered to
        // whoever the workspace lets invite, which its own catalogue says by listing the action.
        if hands_invite(typed) {
            let invite = waited(self.dispatch.query(
                &self.caller,
                CatalogueQuery {
                    needle: WORKSPACE_INVITE.to_owned(),
                    provider: Some(WORKSPACE_GOVERNANCE_PROVIDER.to_owned()),
                    max_results: 10,
                    ..CatalogueQuery::default()
                },
            ))
            .ok()
            .and_then(Result::ok);
            if let Some(page) = invite
                && let Some(target) = page.rows.iter().find_map(|row| {
                    let action = row.action.as_ref()?;
                    (action.address.action == WORKSPACE_INVITE).then(|| RemoteActionTarget {
                        provider: row.provider.clone(),
                        address: ActionAddress::new(
                            row.resource.id.clone(),
                            action.address.action.clone(),
                        ),
                    })
                })
            {
                let id = self.next_id();
                self.rows.push(SearchRow {
                    id,
                    label: COPY_INVITE_LABEL.to_owned(),
                    secondary: COPY_INVITE_HINT.to_owned(),
                    href: None,
                    run: Some(RowRun {
                        target,
                        revision: page.revision,
                        fields: Vec::new(),
                        preset: serde_json::Map::from_iter([(
                            "role".to_owned(),
                            serde_json::Value::String("editor".to_owned()),
                        )]),
                    }),
                    browser: None,
                    app: false,
                    waiting: None,
                });
            }
        }
        Ok(())
    }

    /// Act on the page: typing narrows it, a row runs its action, and with nothing done, an
    /// action it ran that has settled says so.
    fn act(&mut self, act: Option<PageAct>) -> Vec<PagePatch> {
        let Some(PageAct { id, action, .. }) = act else {
            return if self.settled() {
                self.patched()
            } else {
                Vec::new()
            };
        };
        match action {
            PageAction::Value(text) if id >= SEARCH_FIRST_FIELD => {
                // What the person types into a field of the action they chose is kept until
                // they run it.
                if let Some(value) = self.asking.as_mut().and_then(|asking| {
                    let field = usize::try_from(id.checked_sub(SEARCH_FIRST_FIELD)?).ok()?;
                    asking.values.get_mut(field)
                }) {
                    *value = text;
                }
                return Vec::new();
            }
            PageAction::Activate if id == SEARCH_FORM_CANCEL => self.asking = None,
            PageAction::Activate if id == SEARCH_FORM_RUN => self.run_asked(),
            PageAction::Value(answer) if id == SEARCH_SIGN => self.signed(&answer),
            // The waiting card's own controls: its link (copied by the page, which asks here
            // too) and what closes it, which puts the search's own rows back.
            PageAction::Activate if id == WAITING_COPY => return Vec::new(),
            PageAction::Activate if id == WAITING_CLOSE => {
                self.waiting = None;
                self.waiting_asked = None;
                self.find(&self.needle.clone());
            }
            PageAction::Value(text) => {
                self.notice = None;
                self.waiting = None;
                self.waiting_asked = None;
                self.find(&text);
            }
            PageAction::Activate => self.run_row(id),
            // The search page lays out at any size and has nothing that steps.
            PageAction::Toggle
            | PageAction::Focus
            | PageAction::Select { .. }
            | PageAction::Increment
            | PageAction::Decrement
            | PageAction::Resize { .. } => return Vec::new(),
        }
        self.patched()
    }

    /// Run the row numbered `id`'s action, or ask for its fields first. The row that opens the
    /// wait list reads it instead; a row on its card is any other row, run the same way.
    fn run_row(&mut self, id: u32) {
        if self.pending.is_some() {
            return;
        }
        let Some((label, waiting, run)) = self
            .rows
            .iter()
            .find(|row| row.id == id)
            .map(|row| (row.label.clone(), row.waiting.clone(), row.run.clone()))
        else {
            return;
        };
        let Some(run) = run else {
            return;
        };
        match waiting {
            Some(WaitingRow::Open) => {
                self.open_waiting(run);
                return;
            }
            Some(WaitingRow::Invite { contact, .. }) => {
                self.waiting_asked = Some(WaitingAsked::Invite(contact));
            }
            Some(WaitingRow::Remove) => self.waiting_asked = Some(WaitingAsked::Remove),
            None => {}
        }
        if run.fields.is_empty() {
            let mut run = run;
            let argument = if run.preset.is_empty() {
                InvokeArgument::None
            } else {
                InvokeArgument::Json(std::mem::take(&mut run.preset))
            };
            self.invoke(label, run, argument);
        } else {
            self.asking = Some(Asking {
                label,
                values: vec![String::new(); run.fields.len()],
                run,
            });
        }
    }

    /// Open the waiting card: list the addresses left at the workspace's entry as its own
    /// wait-list action answers them, and offer each as a row that invites or takes it off.
    #[expect(
        clippy::too_many_lines,
        reason = "one row per address, with the invite and remove it runs"
    )]
    fn open_waiting(&mut self, list: RowRun) {
        self.notice = None;
        self.copy = None;
        self.asking = None;
        self.waiting_asked = None;
        self.rows.clear();
        let Some((workspace, _)) = workspace_governance_operation(&list.target.address) else {
            self.waiting = Some(Waiting {
                list,
                mails: false,
                sent: None,
                error: Some("The waiting action names no workspace.".to_owned()),
            });
            return;
        };
        let workspace = workspace.to_owned();
        let request = InvokeRequest {
            asks: false,
            invocation: InvocationId::new(),
            target: list.target.clone(),
            argument: InvokeArgument::None,
            context: None,
            confirmation: None,
            revision: Some(list.revision.clone()),
            on_behalf_of: None,
            wait_ms: None,
            appearance: None,
            signed: None,
        };
        let read = waited(self.dispatch.invoke(&self.caller, request))
            .map_err(|refusal| refused_words(&refusal))
            .and_then(|receipt| receipt.map_err(|error| error.to_string()))
            .and_then(|receipt| match receipt.status {
                ReceiptStatus::Completed { output } => waiting_list_of(&output)
                    .ok_or_else(|| "The waiting addresses do not read.".to_owned()),
                other => Err(said_of_status(WAITING_LABEL, other)),
            });
        let (entries, mails) = match read {
            Ok(read) => read,
            Err(reason) => {
                self.waiting = Some(Waiting {
                    list,
                    mails: false,
                    sent: None,
                    error: Some(reason),
                });
                return;
            }
        };
        let run = |verb: &str| RowRun {
            target: RemoteActionTarget::workspace_governance(&workspace, verb),
            revision: list.revision.clone(),
            fields: Vec::new(),
            preset: serde_json::Map::new(),
        };
        for entry in entries {
            let (_, added) = at_when(entry.added_at_ns);
            let last_invited = entry.invited_at_ns.map(|ns| at_when(ns).1);
            let mut invite = run(WORKSPACE_INVITE);
            invite.preset.insert(
                "role".to_owned(),
                serde_json::Value::String("editor".to_owned()),
            );
            invite.preset.insert(
                "wait_list_entry".to_owned(),
                serde_json::Value::String(entry.entry.clone()),
            );
            let id = self.next_id();
            self.rows.push(SearchRow {
                id,
                label: if entry.invited_at_ns.is_none() {
                    "Invite"
                } else {
                    "Invite again"
                }
                .to_owned(),
                secondary: String::new(),
                href: None,
                run: Some(invite),
                browser: None,
                app: false,
                waiting: Some(WaitingRow::Invite {
                    contact: entry.contact,
                    added,
                    invited: last_invited,
                }),
            });
            let mut remove = run("wait-list.remove");
            remove
                .preset
                .insert("entry".to_owned(), serde_json::Value::String(entry.entry));
            let id = self.next_id();
            self.rows.push(SearchRow {
                id,
                label: "Remove".to_owned(),
                secondary: String::new(),
                href: None,
                run: Some(remove),
                browser: None,
                app: false,
                waiting: Some(WaitingRow::Remove),
            });
        }
        self.waiting = Some(Waiting {
            list,
            mails,
            sent: None,
            error: None,
        });
    }

    /// Say what the last run answered: on the waiting card where it stands, or as the page's
    /// notice.
    fn route(&mut self, said: String, done: bool) {
        let Some(asked) = self.waiting_asked.take() else {
            self.notice = Some(said);
            return;
        };
        if let Some(waiting) = self.waiting.as_mut() {
            match (asked, done) {
                (WaitingAsked::Invite(contact), true) => {
                    waiting.error = None;
                    waiting.sent = Some(if waiting.mails {
                        format!("Invitation emailed to {contact}.")
                    } else {
                        format!("Invitation made for {contact}: copy the link.")
                    });
                }
                (WaitingAsked::Remove, true) => waiting.error = None,
                (_, false) => waiting.error = Some(said),
            }
        }
        self.refresh_waiting();
    }

    /// Read the wait list again, keeping what the card just said.
    fn refresh_waiting(&mut self) {
        let Some((list, sent, error, copy)) = self.waiting.as_ref().map(|waiting| {
            (
                waiting.list.clone(),
                waiting.sent.clone(),
                waiting.error.clone(),
                self.copy.clone(),
            )
        }) else {
            return;
        };
        self.open_waiting(list);
        self.copy = copy;
        if let Some(waiting) = self.waiting.as_mut() {
            waiting.sent = sent;
            waiting.error = error;
        }
    }

    /// Run the action the page asked the person's fields for, with what they typed. A field
    /// left empty is said, and nothing runs.
    fn run_asked(&mut self) {
        let Some(asking) = self.asking.take() else {
            return;
        };
        let mut arguments = asking.run.preset.clone();
        for (field, typed) in asking.run.fields.iter().zip(&asking.values) {
            let Some(value) = field.value(typed) else {
                self.notice = Some(format!(
                    "{}: {}",
                    field_title(&field.name),
                    if field.number && !typed.trim().is_empty() {
                        "write a number."
                    } else {
                        "write something first."
                    }
                ));
                self.asking = Some(asking);
                return;
            };
            arguments.insert(field.name.clone(), value);
        }
        self.invoke(asking.label, asking.run, InvokeArgument::Json(arguments));
    }

    fn invoke(&mut self, label: String, run: RowRun, argument: InvokeArgument) {
        let request = InvokeRequest {
            asks: false,
            invocation: InvocationId::new(),
            target: run.target,
            argument,
            context: None,
            confirmation: None,
            revision: Some(run.revision),
            on_behalf_of: None,
            wait_ms: None,
            appearance: None,
            signed: None,
        };
        self.ask(label, request, None);
    }

    /// Ask `request` and say what it answered. A change the browser is asked to sign is asked of
    /// it, unless it signed on these `facts` already: the host did not take what it signed.
    fn ask(&mut self, label: String, request: InvokeRequest, signed_on: Option<&SignFacts>) {
        let invocation = request.invocation;
        self.signing = None;
        self.copy = None;
        let answered = waited(self.dispatch.invoke(&self.caller, request.clone()));
        // The host answers it in its receipt or as its refusal, as the way the call took decides.
        if let Ok(
            Err(ActionCallError::SignatureRequired(facts))
            | Ok(InvocationReceipt {
                status:
                    ReceiptStatus::Rejected {
                        error: ActionCallError::SignatureRequired(facts),
                    },
                ..
            }),
        ) = &answered
            && signed_on != Some(&**facts)
        {
            // Nothing is said meanwhile: the browser signs at once, and the run's answer follows.
            let mut request = request;
            if let InvokeArgument::Json(arguments) = &mut request.argument {
                arguments.remove(SIGNED_ARGUMENT);
            }
            let facts = (**facts).clone();
            self.signing = Some(Signing {
                label,
                request,
                facts,
            });
            self.notice = None;
            return;
        }
        let receipt = answered.and_then(|admitted| admitted.map_err(unavailable));
        match receipt {
            Ok(InvocationReceipt {
                status: ReceiptStatus::Accepted,
                ..
            }) => {
                if self.waiting_asked.is_none() {
                    self.notice = Some(format!("Running {label}…"));
                }
                self.pending = Some(PendingRun { invocation, label });
            }
            Ok(InvocationReceipt {
                status: ReceiptStatus::Completed { output },
                ..
            }) => {
                if label == COPY_INVITE_LABEL || self.waiting_asked.is_some() {
                    self.copy = invite_link_of(&output);
                }
                let said = said_of(&label, &output);
                self.route(said, true);
            }
            Ok(InvocationReceipt { status, .. }) => {
                let said = said_of_status(&label, status);
                self.route(said, false);
            }
            Err(refusal) => {
                let said = format!("{label}: {}", refused_words(&refusal));
                self.route(said, false);
            }
        }
    }

    /// The browser answered the page's ask to sign: the run is asked again with the changes its
    /// device signed, or the person reads why it signed none.
    fn signed(&mut self, answer: &str) {
        let Some(Signing {
            label,
            mut request,
            facts,
        }) = self.signing.take()
        else {
            return;
        };
        let changes = match serde_json::from_str(answer) {
            Ok(SignAnswer::Signed(changes)) => changes,
            Ok(SignAnswer::Refused(reason)) => {
                let said = format!("{label}: {reason}");
                self.route(said, false);
                return;
            }
            Err(error) => {
                let said = format!("{label}: this browser's answer does not read: {error}");
                self.route(said, false);
                return;
            }
        };
        let mut arguments = match request.argument {
            InvokeArgument::Json(arguments) => arguments,
            _ => serde_json::Map::new(),
        };
        arguments.insert(SIGNED_ARGUMENT.to_owned(), changes);
        request.argument = InvokeArgument::Json(arguments);
        request.invocation = InvocationId::new();
        self.ask(label, request, Some(&facts));
    }

    /// Whether the action the page waits on has settled: say what it answered.
    fn settled(&mut self) -> bool {
        let Some(run) = self.pending.as_ref() else {
            return false;
        };
        let label = run.label.clone();
        let update = self
            .dispatch
            .observe(&self.caller, &run.invocation)
            .map(|state| state.update);
        match update {
            Some(InvocationUpdate::Succeeded { output, .. }) => {
                if label == COPY_INVITE_LABEL || self.waiting_asked.is_some() {
                    self.copy = invite_link_of(&output);
                }
                let said = said_of(&label, &output);
                self.route(said, true);
            }
            Some(InvocationUpdate::Failed { error, .. }) => {
                let said = format!("{label}: {}", error.message);
                self.route(said, false);
            }
            Some(InvocationUpdate::Cancelled { message, .. }) => {
                let said = format!("{label}: {}", message.as_deref().unwrap_or("stopped."));
                self.route(said, false);
            }
            Some(_) => return false,
            None => {
                let said = format!("{label}: the device no longer knows of it.");
                self.route(said, false);
            }
        }
        self.pending = None;
        true
    }

    /// The results as they stand, under the field.
    fn results(&self) -> String {
        let mut html = results_html(
            &self.rows,
            self.notice.as_deref(),
            self.notes.as_deref(),
            self.copy.as_deref(),
            self.waiting.as_ref(),
        );
        if let Some(asking) = &self.asking {
            html = asking_html(&asking.label, &asking.run.fields, &asking.values) + &html;
        }
        if let Some(signing) = &self.signing {
            html += &sign_html(signing);
        }
        html
    }

    fn patched(&self) -> Vec<PagePatch> {
        vec![PagePatch::Replace {
            id: SEARCH_RESULTS,
            html: results_div(&self.results()),
        }]
    }
}

/// What an admission answered at once, as a person reads it.
fn said_of_status(label: &str, status: ReceiptStatus) -> String {
    match status {
        ReceiptStatus::Completed { output } => said_of(label, &output),
        ReceiptStatus::Failed { error } => format!("{label}: {}", error.message),
        ReceiptStatus::Rejected { error } => format!("{label}: {error}"),
        ReceiptStatus::Cancelled { message } => {
            format!("{label}: {}", message.as_deref().unwrap_or("stopped."))
        }
        ReceiptStatus::Accepted => format!("Running {label}…"),
    }
}

fn refused_words(refusal: &PageRefusal) -> String {
    match refusal {
        PageRefusal::Unavailable(reason) => reason.clone(),
        other => format!("{other:?}"),
    }
}

/// A parameter's or an app's name as a title: `display_name` reads "Display name".
fn field_title(name: &str) -> String {
    let words = name.replace(['_', '-'], " ");
    let mut chars = words.chars();
    chars
        .next()
        .map(|first| first.to_uppercase().chain(chars).collect())
        .unwrap_or_default()
}

/// The link an invitation's answer offers to hand over in one press: the short link the
/// workspace keeps the invitation under, the one its mail to an address carries, else the
/// invitation's own.
fn invite_link_of(output: &ActionOutput) -> Option<String> {
    let Some(serde_json::Value::Object(fields)) = &output.value else {
        return None;
    };
    ["short_link", "link"]
        .iter()
        .find_map(|key| fields.get(*key).and_then(serde_json::Value::as_str))
        .map(str::to_owned)
}

/// What the action `label` answered, as a person reads it: the value it answered with, when it
/// names something readable, or that it is done.
fn said_of(label: &str, output: &ActionOutput) -> String {
    let said = match &output.value {
        Some(serde_json::Value::String(text)) => Some(text.clone()),
        Some(serde_json::Value::Object(fields)) => ["short_link", "link", "url", "text", "message"]
            .iter()
            .find_map(|key| fields.get(*key).and_then(serde_json::Value::as_str))
            .map(str::to_owned),
        _ => None,
    };
    let said: String = said
        .unwrap_or_else(|| "Done.".to_owned())
        .chars()
        .take(600)
        .collect();
    format!("{label}: {said}")
}

/// The fields the action `label` asks for, holding what was typed: a form over the rows, its
/// first field taking the caret.
fn asking_html(label: &str, fields: &[RowField], values: &[String]) -> String {
    let mut out = format!(
        "<form class=\"tilo-search-form\" aria-label=\"{label}\"><h2>{label}</h2>",
        label = escape(label)
    );
    for (index, (field, value)) in fields.iter().zip(values).enumerate() {
        let id = SEARCH_FIRST_FIELD.saturating_add(u32::try_from(index).unwrap_or(u32::MAX));
        let _ = write!(
            out,
            "<label class=\"tilo-search-form-field\"><span>{title}</span>\
             <input name=\"{name}\" type=\"{kind}\" data-a=\"value\" data-p=\"{id}\" \
             value=\"{value}\"{focus}><small>{hint}</small></label>",
            title = escape(&field_title(&field.name)),
            name = escape(&field.name),
            kind = if field.number { "number" } else { "text" },
            value = escape(value),
            focus = if index == 0 { " autofocus" } else { "" },
            hint = escape(&field.hint),
        );
    }
    let _ = write!(
        out,
        "<div class=\"tilo-search-form-actions\">\
         <button type=\"button\" data-a=\"activate\" data-p=\"{SEARCH_FORM_CANCEL}\">Cancel</button>\
         <button type=\"submit\" data-a=\"activate\" data-p=\"{SEARCH_FORM_RUN}\">{}</button>\
         </div></form>",
        escape(label)
    );
    out
}

/// The rows of the search page, grouped: the apps, then what the workspace holds and what its
/// actions offer; or the waiting card, whose addresses are rows too. `notice` says what the last
/// action answered, and `notes` what could not be searched here.
fn results_html(
    rows: &[SearchRow],
    notice: Option<&str>,
    notes: Option<&str>,
    copy: Option<&str>,
    waiting: Option<&Waiting>,
) -> String {
    let mut out = String::new();
    if let Some(notice) = notice {
        // A link answered to be handed over in one press: the page copies it (`page.mjs`), and
        // the notice shows it for a person whose browser takes no write.
        match copy {
            Some(link) => {
                let _ = write!(
                    out,
                    "<p class=\"tilo-search-notice\" role=\"status\" data-copy=\"{}\">{}</p>",
                    escape(link),
                    escape(notice)
                );
            }
            None => {
                let _ = write!(
                    out,
                    "<p class=\"tilo-search-notice\" role=\"status\">{}</p>",
                    escape(notice)
                );
            }
        }
    }
    if let Some(notes) = notes {
        let _ = write!(out, "<p class=\"tilo-search-note\">{}</p>", escape(notes));
    }
    if let Some(waiting) = waiting {
        out.push_str(
            "<section class=\"tilo-search-group tilo-waiting\" aria-label=\"Waiting to join\">\
             <h2>Waiting to join</h2>",
        );
        if rows.is_empty() && waiting.error.is_none() {
            out.push_str("<p class=\"tilo-waiting-none\">Nobody is waiting to join.</p>");
        } else if !rows.is_empty() {
            out.push_str(
                "<p class=\"tilo-waiting-note\">They asked to join without an invitation. Invite \
                 sends them a link to join; they leave the list once they join.</p><ul>",
            );
            for row in rows.iter().take(MOST_ROWS) {
                out.push_str(&search_row_html(row));
            }
            out.push_str("</ul>");
        }
        if let Some(sent) = &waiting.sent {
            let copy = copy.map_or_else(String::new, |link| {
                format!(
                    " <button type=\"button\" data-a=\"activate\" data-p=\"{WAITING_COPY}\" \
                     data-copy=\"{}\">Copy link</button>",
                    escape(link)
                )
            });
            let _ = write!(
                out,
                "<p class=\"tilo-waiting-sent\" role=\"status\">{copy}{}</p>",
                escape(sent)
            );
        }
        match &waiting.error {
            Some(error) => {
                let _ = write!(
                    out,
                    "<p class=\"tilo-entry-error\" role=\"alert\">{}</p>",
                    escape(error)
                );
            }
            None => out.push_str("<p class=\"tilo-entry-error\" role=\"alert\" hidden></p>"),
        }
        let _ = write!(
            out,
            "<button type=\"button\" class=\"tilo-waiting-close\" data-a=\"activate\" \
             data-p=\"{WAITING_CLOSE}\">Close</button></section>"
        );
        return out;
    }
    for (app, heading) in [(true, "Apps"), (false, "Actions and records")] {
        let group: Vec<&SearchRow> = rows
            .iter()
            .filter(|row| row.app == app)
            .take(MOST_ROWS)
            .collect();
        if group.is_empty() {
            continue;
        }
        let _ = write!(
            out,
            "<section class=\"tilo-search-group\" aria-label=\"{heading}\"><h2>{heading}</h2><ul>"
        );
        for row in group {
            out.push_str(&search_row_html(row));
        }
        out.push_str("</ul></section>");
    }
    out
}

/// The results element, holding `contents`: the one element a search page patches.
fn results_div(contents: &str) -> String {
    format!("<div class=\"tilo-search-results\" data-p=\"{SEARCH_RESULTS}\">{contents}</div>")
}

/// One row of a search page: the address it stands for when it is on the waiting card, then the
/// page it opens or the action it runs.
fn search_row_html(row: &SearchRow) -> String {
    let mut out = String::new();
    let who = match &row.waiting {
        Some(WaitingRow::Invite {
            contact,
            added,
            invited,
        }) => {
            let invited = invited.as_deref().map_or_else(String::new, |at| {
                format!(
                    "<time class=\"tilo-waiting-invited\">Invited {}</time>",
                    escape(at)
                )
            });
            format!(
                "<span class=\"tilo-waiting-who\">\
                 <span class=\"tilo-waiting-contact\" title=\"{}\">{}</span>\
                 <time class=\"tilo-waiting-added\">{}</time>{invited}</span>",
                escape(contact),
                escape(contact),
                escape(added)
            )
        }
        _ => String::new(),
    };
    let secondary = if row.secondary.is_empty() {
        String::new()
    } else {
        format!(
            "<span class=\"tilo-search-row-kind\">{}</span>",
            escape(&row.secondary)
        )
    };
    let label = escape(&row.label);
    let kind = if matches!(row.waiting.as_ref(), Some(WaitingRow::Invite { .. })) {
        " tilo-waiting-invite"
    } else {
        ""
    };
    let _ = match (&row.href, row.browser) {
        (Some(href), _) => write!(
            out,
            "<li>{who}<a class=\"tilo-search-row\" href=\"{}\">\
             <span class=\"tilo-search-row-label\">{label}</span>{secondary}</a></li>",
            escape(href),
        ),
        // A browser's own action: the page runs it, so it is drawn now and offered once
        // the page can (`page.mjs`, the rows it arms); the person's own devices are offered
        // as drawn.
        (None, Some(browser)) => write!(
            out,
            "<li>{who}<button class=\"tilo-search-row\" type=\"button\" data-a=\"browser\" \
             data-browser=\"{}\"{}><span class=\"tilo-search-row-label\">{label}\
             </span>{secondary}</button></li>",
            browser.name(),
            if browser.offered_ready() {
                ""
            } else {
                " disabled"
            },
        ),
        (None, None) => write!(
            out,
            "<li>{who}<button class=\"tilo-search-row{kind}\" type=\"button\" \
             data-a=\"activate\" data-p=\"{}\"><span class=\"tilo-search-row-label\">{label}\
             </span>{secondary}</button></li>",
            row.id,
        ),
    };
    out
}

/// The wait list a workspace's listing action answered, as the card shows it: the addresses
/// waiting, oldest first, and whether its entry mails an invitation.
fn waiting_list_of(output: &ActionOutput) -> Option<(Vec<WaitingEntry>, bool)> {
    let Some(serde_json::Value::Object(fields)) = &output.value else {
        return None;
    };
    let mails = fields
        .get("mails")
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(false);
    let entries = fields
        .get("entries")?
        .as_array()?
        .iter()
        .filter_map(|entry| {
            let entry = entry.as_object()?;
            Some(WaitingEntry {
                entry: entry.get("entry")?.as_str()?.to_owned(),
                contact: entry.get("contact")?.as_str()?.to_owned(),
                added_at_ns: entry
                    .get("added_at_ns")
                    .and_then(serde_json::Value::as_i64)
                    .unwrap_or_default(),
                invited_at_ns: entry
                    .get("invited_at_ns")
                    .and_then(serde_json::Value::as_i64),
            })
        })
        .collect();
    Some((entries, mails))
}

/// When an address was left on the wait list, or invited, as a person reads it in the device's
/// zone, and the same instant as its `datetime` names it.
fn at_when(ns: i64) -> (String, String) {
    jiff::Timestamp::from_millisecond(ns / 1_000_000).map_or_else(
        |_| (String::new(), String::new()),
        |at| {
            (
                at.to_string(),
                tilo_local_time::at(at)
                    .strftime("%Y-%m-%d %H:%M")
                    .to_string(),
            )
        },
    )
}

/// What the page asks its browser to sign, unseen: the change the host named (`data-sign`) for
/// the run the person asked (`data-sign-request`), which the browser checks against what they
/// typed before its device signs it.
fn sign_html(signing: &Signing) -> String {
    format!(
        "<div hidden data-p=\"{SEARCH_SIGN}\" data-sign=\"{}\" data-sign-request=\"{}\"></div>",
        escape(&serde_json::to_string(&signing.facts).unwrap_or_default()),
        escape(&serde_json::to_string(&signing.request).unwrap_or_default()),
    )
}

/// The search page `needle` reached with and the results it answers with: a field where the
/// person keeps typing, over what the workspace's search found.
fn search_body(needle: &str, results: &str) -> String {
    format!(
        "<div class=\"tilo-view tilo-search\" data-p=\"0\" data-focus=\"1\">\
         <div class=\"tilo-search-bar\">\
         <input class=\"tilo-search-field\" type=\"search\" data-a=\"value\" data-t=\"search\" \
         data-p=\"1\" value=\"{needle}\" placeholder=\"Search apps, actions and records\" \
         aria-label=\"Search\"></div>{results}</div>",
        needle = escape(needle),
        results = results_div(results),
    )
}

/// The workspace's front page: a side of its people and its apps as tiles beside the
/// workspace's desktop, on the theme's own ground; on a phone the side stands over the desktop.
const HOME_CSS: &str = "\
.tilo-home-canvas{display:grid;grid-template-columns:minmax(240px,300px) minmax(0,1fr);height:100dvh;\
background:var(--tilo-ground);}\
.tilo-home-canvas>.tilo-home{padding:24px 20px;border-right:1px solid var(--tilo-border);}\
.tilo-home-canvas .tilo-home-apps{grid-template-columns:repeat(auto-fill,minmax(84px,1fr));}\
.tilo-home-canvas .tilo-home-app{padding:12px 6px;}\
.tilo-home-canvas .tilo-home-initial{width:40px;height:40px;}\
.tilo-home-canvas-view{display:flex;min-width:0;min-height:0;}\
.tilo-home-canvas-view>*{flex:1;min-width:0;}\
.tilo-home-canvas-view>.tilo-view{height:100%;}\
@media (max-width:720px){.tilo-home-canvas{grid-template-columns:minmax(0,1fr);\
grid-template-rows:auto minmax(0,1fr);}.tilo-home-canvas>.tilo-home{max-height:40dvh;border-right:0;\
border-bottom:1px solid var(--tilo-border);}}\
.tilo-home{height:100%;box-sizing:border-box;overflow-y:auto;display:flex;flex-direction:column;gap:20px;\
padding:clamp(24px,6vh,56px) clamp(20px,6vw,64px);background:var(--tilo-ground);}\
.tilo-home-title{margin:0;font-size:18px;font-weight:600;}\
.tilo-home-search{display:block;box-sizing:border-box;max-width:880px;padding:12px 16px;\
border-radius:12px;background:var(--tilo-raised);color:var(--tilo-text-dim);\
text-decoration:none;font-size:16px;}\
.tilo-home-search:hover{color:var(--tilo-text);}\
.tilo-home-search:focus-visible{outline:2px solid var(--tilo-accent);outline-offset:-2px;}\
.tilo-home-desktop{align-self:flex-start;padding:8px 14px;border-radius:10px;background:var(--tilo-raised);\
color:var(--tilo-text);text-decoration:none;font-size:14px;font-weight:500;}\
.tilo-home-desktop:hover{background:var(--tilo-hover);}\
.tilo-home-desktop:focus-visible{outline:2px solid var(--tilo-accent);outline-offset:-2px;}\
.tilo-home-apps{display:grid;grid-template-columns:repeat(auto-fill,minmax(118px,1fr));\
gap:8px;margin:0;padding:0;list-style:none;max-width:880px;}\
.tilo-home-app{display:flex;flex-direction:column;align-items:center;gap:10px;padding:18px 10px;\
border-radius:14px;color:var(--tilo-text);text-decoration:none;font-size:13px;font-weight:500;}\
.tilo-home-app:hover{background:var(--tilo-hover);}\
.tilo-home-app:active{background:var(--tilo-press);}\
.tilo-home-app:focus-visible{outline:2px solid var(--tilo-accent);outline-offset:-2px;}\
.tilo-people{display:flex;flex-direction:column;gap:8px;max-width:880px;}\
.tilo-people-count{margin:0;font-size:13px;font-weight:600;color:var(--tilo-text-dim);}\
.tilo-people-list{display:flex;flex-direction:column;gap:2px;margin:0;padding:0;list-style:none;}\
.tilo-person{display:flex;align-items:baseline;gap:8px;padding:6px 8px;border-radius:8px;font-size:14px;opacity:.55;}\
.tilo-person[data-present]{opacity:1;}\
.tilo-person[data-present] .tilo-person-name::before{content:\"\";display:inline-block;width:6px;height:6px;\
margin-right:8px;border-radius:50%;background:var(--tilo-accent);vertical-align:middle;}\
.tilo-person-name{font-weight:500;}\
.tilo-person-kind{font-size:12px;color:var(--tilo-text-tertiary);}\
.tilo-person-what{margin-left:auto;font-size:13px;color:var(--tilo-text-dim);}\
.tilo-home-initial{width:52px;height:52px;border-radius:12px;display:grid;place-items:center;\
background:var(--tilo-raised);color:var(--tilo-text-dim);font-size:22px;font-weight:600;}";

/// The search page's own ground: the field on the front page's ground, over the rows it finds.
const SEARCH_CSS: &str = "\
.tilo-search{height:100%;overflow-y:auto;display:flex;flex-direction:column;gap:20px;\
padding:clamp(24px,6vh,56px) clamp(20px,6vw,64px);background:var(--tilo-ground);}\
.tilo-search-bar{max-width:880px;}\
.tilo-search-field{width:100%;box-sizing:border-box;padding:12px 16px;border:0;outline:none;\
border-radius:12px;background:var(--tilo-raised);color:var(--tilo-text);font:inherit;font-size:16px;}\
.tilo-search-field:focus-visible{outline:2px solid var(--tilo-accent);outline-offset:-2px;}\
.tilo-search-results{display:flex;flex-direction:column;gap:20px;max-width:880px;}\
.tilo-search-group{display:flex;flex-direction:column;gap:6px;}\
.tilo-search-group h2{margin:0;font-size:13px;font-weight:600;color:var(--tilo-text-dim);}\
.tilo-search-group ul{display:flex;flex-direction:column;gap:2px;margin:0;padding:0;list-style:none;}\
.tilo-search-row{display:flex;align-items:baseline;gap:10px;padding:8px 10px;border-radius:8px;\
color:var(--tilo-text);text-decoration:none;font-size:14px;}\
.tilo-search-row:hover{background:var(--tilo-hover);}\
.tilo-search-row:active{background:var(--tilo-press);}\
.tilo-search-row:focus-visible{outline:2px solid var(--tilo-accent);outline-offset:-2px;}\
.tilo-search-row:disabled{opacity:.55;cursor:default;}\
.tilo-search-row:disabled:hover{background:none;}\
.tilo-search-row-label{font-weight:500;}\
.tilo-search-row-kind{margin-left:auto;font-size:12px;color:var(--tilo-text-tertiary);}\
.tilo-search-note{margin:0;font-size:14px;color:var(--tilo-text-dim);}\
.tilo-search-notice{margin:0;font-size:14px;color:var(--tilo-text);}\
.tilo-search-form{display:flex;flex-direction:column;gap:12px;padding:16px;border-radius:12px;\
background:var(--tilo-raised);}\
.tilo-search-form h2{margin:0;font-size:15px;font-weight:600;}\
.tilo-search-form-field{display:flex;flex-direction:column;gap:4px;font-size:13px;font-weight:500;}\
.tilo-search-form-field input{box-sizing:border-box;padding:8px 10px;border:1px solid var(--tilo-border);\
border-radius:8px;background:var(--tilo-ground);color:var(--tilo-text);font:inherit;font-size:14px;}\
.tilo-search-form-field input:focus-visible{outline:2px solid var(--tilo-accent);outline-offset:-1px;}\
.tilo-search-form-field small{font-weight:400;color:var(--tilo-text-dim);}\
.tilo-search-form-actions{display:flex;justify-content:flex-end;gap:8px;}\
.tilo-search-form-actions button{padding:7px 14px;border:0;border-radius:8px;font:inherit;font-size:14px;\
background:var(--tilo-hover);color:var(--tilo-text);}\
.tilo-search-form-actions button[type=submit]{background:var(--tilo-accent);color:var(--tilo-on-accent);}\
.tilo-waiting-note,.tilo-waiting-none{margin:0;font-size:13px;color:var(--tilo-text-dim);}\
.tilo-waiting li{display:flex;align-items:center;gap:10px;padding:4px 10px;border-radius:8px;}\
.tilo-waiting-who{display:flex;flex-direction:column;gap:2px;flex:1;min-width:0;}\
.tilo-waiting-contact{font-size:14px;font-weight:500;overflow:hidden;text-overflow:ellipsis;\
white-space:nowrap;}\
.tilo-waiting-added,.tilo-waiting-invited{font-size:12px;color:var(--tilo-text-tertiary);}\
.tilo-waiting li button,.tilo-waiting-close{padding:6px 12px;border:0;border-radius:8px;\
font:inherit;font-size:13px;background:var(--tilo-hover);color:var(--tilo-text);}\
.tilo-waiting li button.tilo-waiting-invite{background:var(--tilo-accent);color:var(--tilo-on-accent);}\
.tilo-waiting-sent{margin:0;font-size:13px;color:var(--tilo-text);}\
.tilo-waiting-sent button{padding:2px 8px;border:0;border-radius:6px;font:inherit;font-size:12px;\
background:var(--tilo-hover);color:var(--tilo-text);}\
.tilo-entry-error{margin:0;font-size:13px;color:var(--tilo-danger);}\
.tilo-waiting-close{align-self:flex-start;}\
.tilo-devices,.tilo-pair,.tilo-entry-card{display:flex;flex-direction:column;gap:10px;max-width:880px;padding:16px;\
border-radius:12px;background:var(--tilo-raised);}\
.tilo-devices h2,.tilo-pair h2,.tilo-entry-card h2{margin:0;font-size:15px;font-weight:600;}\
.tilo-devices p,.tilo-pair p,.tilo-entry-card p{margin:0;font-size:13px;color:var(--tilo-text-dim);}\
.tilo-devices button,.tilo-pair button,.tilo-entry-card button{align-self:flex-start;padding:8px 14px;border:0;border-radius:8px;\
font:inherit;font-size:14px;font-weight:500;background:var(--tilo-hover);color:var(--tilo-text);cursor:pointer;}\
.tilo-devices button[data-setup]{background:var(--tilo-accent);color:var(--tilo-on-accent);}\
.tilo-devices button:hover,.tilo-pair button:hover,.tilo-entry-card button:hover{filter:brightness(1.08);}\
.tilo-devices button:focus-visible,.tilo-pair button:focus-visible,.tilo-entry-card button:focus-visible{outline:2px solid var(--tilo-accent);}\
.tilo-pair input,.tilo-entry-card input{box-sizing:border-box;padding:8px 10px;border:1px solid var(--tilo-border);\
border-radius:8px;background:var(--tilo-ground);color:var(--tilo-text);font:inherit;font-size:13px;}\
.tilo-pair-actions{display:flex;gap:8px;}\
.tilo-entry-card label{display:flex;flex-direction:column;gap:4px;font-size:13px;font-weight:500;}";

#[cfg(test)]
#[path = "pages_call_tests.rs"]
mod call_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_search_for_the_persons_own_things_offers_them_as_drawn() {
        assert!(BrowserAction::DevicesAndAccess.found_by("devices and access"));
        assert!(BrowserAction::DevicesAndAccess.found_by("pair"));
        assert!(!BrowserAction::DevicesAndAccess.found_by("passkey"));
        assert!(BrowserAction::NewWorkspace.found_by("new workspace"));
        let row = |id: u32, action: BrowserAction| SearchRow {
            id,
            label: action.label().to_owned(),
            secondary: action.hint().to_owned(),
            href: None,
            run: None,
            browser: Some(action),
            app: false,
            waiting: None,
        };
        let html = results_html(
            &[
                row(10, BrowserAction::DevicesAndAccess),
                row(11, BrowserAction::KeepWithPasskey),
                row(12, BrowserAction::NewWorkspace),
            ],
            None,
            None,
            None,
            None,
        );
        assert!(
            html.contains("data-browser=\"devices-and-access\"><span"),
            "the person's devices are pressed as drawn: {html}"
        );
        assert!(
            html.contains("data-browser=\"keep-with-passkey\" disabled"),
            "a passkey row waits for the page to say what this browser keeps: {html}"
        );
        assert!(
            html.contains("data-browser=\"new-workspace\"><span"),
            "a new workspace is pressed as drawn: {html}"
        );
    }

    #[test]
    fn a_search_for_copying_an_invite_finds_the_one_press_row() {
        assert!(hands_invite("copy invite"));
        assert!(hands_invite("Copy an invite"));
        assert!(!hands_invite("set your name"));
        assert!(!hands_invite("invitations"));
    }

    #[test]
    fn an_invitation_answers_the_short_link_a_person_hands_over() {
        let output = ActionOutput {
            value: Some(serde_json::json!({
                "link": "https://site.example/#/w/abc?invite=long",
                "short_link": "https://site.example/#/w/abc?invite=short",
            })),
            resources: Vec::new(),
        };
        assert_eq!(
            invite_link_of(&output).as_deref(),
            Some("https://site.example/#/w/abc?invite=short")
        );
        assert_eq!(
            said_of(COPY_INVITE_LABEL, &output),
            format!("{COPY_INVITE_LABEL}: https://site.example/#/w/abc?invite=short")
        );
    }

    #[test]
    fn the_waiting_addresses_read_as_the_workspace_lists_them() {
        let output = ActionOutput {
            value: Some(serde_json::json!({
                "mails": true,
                "entries": [
                    {"entry": "aa", "contact": "ada@example.com", "added_at_ns": 1_000_000_000,
                     "invited_at_ns": null},
                    {"entry": "bb", "contact": "grace@example.com", "added_at_ns": 2_000_000_000,
                     "invited_at_ns": 3_000_000_000_i64},
                ],
            })),
            resources: Vec::new(),
        };
        let (entries, mails) = waiting_list_of(&output).expect("the wait list reads");
        assert!(mails);
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].entry, "aa");
        assert_eq!(entries[0].contact, "ada@example.com");
        assert_eq!(entries[0].invited_at_ns, None);
        assert_eq!(entries[1].invited_at_ns, Some(3_000_000_000));
    }

    #[test]
    fn the_waiting_card_draws_each_address_with_its_presses() {
        let row = SearchRow {
            id: SEARCH_FIRST_ROW,
            label: "Invite".to_owned(),
            secondary: String::new(),
            href: None,
            run: Some(RowRun {
                target: RemoteActionTarget::workspace_governance("abc", WORKSPACE_INVITE),
                revision: "1".to_owned(),
                fields: Vec::new(),
                preset: serde_json::Map::new(),
            }),
            browser: None,
            app: false,
            waiting: Some(WaitingRow::Invite {
                contact: "ada@example.com".to_owned(),
                added: "2026-11-21 20:48".to_owned(),
                invited: None,
            }),
        };
        let mut waiting = Waiting {
            list: RowRun {
                target: RemoteActionTarget::workspace_governance("abc", "wait-list.list"),
                revision: "1".to_owned(),
                fields: Vec::new(),
                preset: serde_json::Map::new(),
            },
            mails: true,
            sent: None,
            error: None,
        };
        let rows = std::slice::from_ref(&row);
        let card = results_html(rows, None, None, None, Some(&waiting));
        assert!(card.contains("class=\"tilo-search-group tilo-waiting\""));
        assert!(card.contains("class=\"tilo-waiting-contact\""));
        assert!(card.contains("ada@example.com"));
        assert!(card.contains("tilo-waiting-invite"));
        assert!(card.contains("Invite</span></button>"));
        assert!(
            card.contains(&format!("data-p=\"{WAITING_CLOSE}\"")),
            "Close: {card}"
        );
        assert!(!card.contains("tilo-waiting-sent"));
        waiting.sent = Some("Invitation emailed to ada@example.com.".to_owned());
        assert!(
            results_html(rows, None, None, None, Some(&waiting))
                .contains("Invitation emailed to ada@example.com.")
        );
    }

    /// A member the workspace's roster names.
    fn member(who: &str, name: &str, kind: &str) -> Here {
        Here {
            who: who.to_owned(),
            name: name.to_owned(),
            kind: kind.to_owned(),
            works_in: None,
            devices: Vec::new(),
        }
    }

    /// Someone the live presence says is here.
    fn said(
        label: &str,
        member: Option<&str>,
        user: Option<&str>,
        agent: bool,
        activity: &str,
    ) -> Present {
        Present {
            label: label.to_owned(),
            member: member.map(str::to_owned),
            user: user.map(str::to_owned),
            agent,
            activity: Some(activity.to_owned()),
        }
    }

    #[test]
    fn the_people_show_who_the_live_presence_says_is_here() {
        let roster = [
            member("bo-root", "Bo", "person"),
            // The roster names an agent `agent:<person>/<id>`, and the agent's own name is
            // what the workspace calls it.
            member("agent:bo-root/grant-key", "Reviewer", "agent"),
            member("al-root", "Al", "person"),
        ];
        let present = [
            // The agent's session goes by the name its client gave it, names the agent's id
            // alone, and works for the person whose root its presence carries.
            said(
                "check",
                Some("grant-key"),
                Some("bo-root"),
                true,
                "Looking at the apps",
            ),
            // A run the live session knows before the roster lists it is here too.
            said("Scout", None, None, true, "Writing"),
            // The device that hosts the run says it is at the run, by its own name: no row of
            // its own, or a name that holds the agent's would be read as the agent.
            said("Reviewer on job", None, None, false, "Reviewing"),
        ];
        let html = people_section(&roster, &present);
        assert!(html.contains(&format!("data-p=\"{PEOPLE}\"")), "{html}");
        assert!(
            html.contains("<h2 class=\"tilo-people-count\">2 here</h2>"),
            "{html}"
        );
        assert!(
            !html.contains("Reviewer on job"),
            "the device's own word is no row: {html}"
        );
        assert!(
            html.contains(
                "<li class=\"tilo-person\" data-present>\
                 <span class=\"tilo-person-name\">Reviewer</span>\
                 <span class=\"tilo-person-kind\">agent</span>\
                 <span class=\"tilo-person-what\">Looking at the apps</span></li>"
            ),
            "the agent is here by its own id, saying what it does: {html}"
        );
        assert!(
            !html.contains(">check<"),
            "the session's name is no second row: {html}"
        );
        assert!(
            html.contains(
                "<li class=\"tilo-person\"><span class=\"tilo-person-name\">Bo</span>\
                 <span class=\"tilo-person-kind\">person</span></li>"
            ),
            "the agent working for Bo does not make Bo here: {html}"
        );
        assert!(
            html.contains(
                "<li class=\"tilo-person\"><span class=\"tilo-person-name\">Al</span>\
                 <span class=\"tilo-person-kind\">person</span></li>"
            ),
            "a member away is a row, not marked here: {html}"
        );
        assert!(
            html.contains(
                "<li class=\"tilo-person\" data-present>\
                 <span class=\"tilo-person-name\">Scout</span>\
                 <span class=\"tilo-person-kind\">agent</span>\
                 <span class=\"tilo-person-what\">Writing</span></li>"
            ),
            "someone here the roster does not name is drawn: {html}"
        );
    }

    #[test]
    fn a_presence_change_patches_the_open_pages_people() {
        let roster = [member("bo-root", "Bo", "person")];
        let reading = said("Bo", None, Some("bo-root"), false, "Reading");
        let mut side = Side {
            before: "<aside class=\"tilo-view tilo-home\">".to_owned(),
            people: people_section(&roster, std::slice::from_ref(&reading)),
            after: "</aside>".to_owned(),
        };
        let same = people_section(&roster, std::slice::from_ref(&reading));
        assert!(
            people_patch(&mut side, same).is_none(),
            "a presence that did not move draws nothing again"
        );
        let writing = said("Bo", None, Some("bo-root"), false, "Writing");
        let moved = people_section(&roster, std::slice::from_ref(&writing));
        let patch = people_patch(&mut side, moved).expect("the activity moved: the page is told");
        match patch {
            PagePatch::Replace { id, html } => {
                assert_eq!(id, PEOPLE, "the section is replaced where it stands");
                assert!(html.contains("Writing"), "{html}");
            }
            other => panic!("the people are replaced, not {other:?}"),
        }
        assert!(
            !side.html().contains("Reading"),
            "the side keeps the people as drawn: {}",
            side.html()
        );
    }

    /// A dispatch that names these people, as the broker a page's run goes through does.
    struct Roster(Vec<Here>);

    impl tilo_actions::remote::ActionProvider for Roster {
        fn query(
            &self,
            _caller: &Caller,
            _query: CatalogueQuery,
        ) -> Pending<Result<tilo_actions::remote::CataloguePage, ActionCallError>> {
            Pending::ready(Ok(tilo_actions::remote::CataloguePage::default()))
        }

        fn invoke(
            &self,
            _caller: &Caller,
            _request: InvokeRequest,
        ) -> Pending<Result<InvocationReceipt, ActionCallError>> {
            Pending::ready(Err(ActionCallError::UnknownAction))
        }

        fn here(&self, _caller: &Caller) -> Option<Vec<Here>> {
            Some(self.0.clone())
        }

        fn observe(
            &self,
            _caller: &Caller,
            _id: &tilo_actions::InvocationId,
        ) -> Option<tilo_actions::remote::InvocationState> {
            None
        }

        fn cancel(
            &self,
            _caller: &Caller,
            _id: &tilo_actions::InvocationId,
        ) -> Pending<Result<(), ActionCallError>> {
            Pending::ready(Err(ActionCallError::UnknownAction))
        }
    }

    /// The live presence a page reads.
    struct Live(Vec<Present>);

    impl PagePresence for Live {
        fn present(&self, _workspace: &str) -> Vec<Present> {
            self.0.clone()
        }

        fn moved(&self) -> Arc<tokio::sync::Notify> {
            Arc::new(tokio::sync::Notify::new())
        }

        fn calls(&self, _workspace: &str) -> Vec<tilo_actions::remote::native_media::Roster> {
            Vec::new()
        }
    }

    #[test]
    fn the_people_read_the_pages_dispatch_and_its_live_presence() {
        const WORKSPACE: &str = "0f8fad5b-d9cb-469f-a165-70867728950e";
        let pages = Pages::default();
        pages.presence_through(Arc::new(Live(vec![said(
            "check",
            Some("grant-key"),
            Some("bo-root"),
            true,
            "Looking at the apps",
        )])));
        let host: SessionHost = Arc::new(Roster(vec![
            member("bo-root", "Bo", "person"),
            member("agent:bo-root/grant-key", "Reviewer", "agent"),
        ]));
        let caller = Caller::local_person("bo-root").in_workspace(WORKSPACE);
        let workspace = WorkspaceId::parse(WORKSPACE).expect("a workspace id");
        let html = pages.0.people(workspace, &host, &caller);
        assert!(
            html.contains(
                "<li class=\"tilo-person\" data-present>\
                 <span class=\"tilo-person-name\">Reviewer</span>\
                 <span class=\"tilo-person-kind\">agent</span>\
                 <span class=\"tilo-person-what\">Looking at the apps</span></li>"
            ),
            "the page's people come from its dispatch and the live presence: {html}"
        );
        assert!(
            html.contains("<h2 class=\"tilo-people-count\">1 here</h2>"),
            "{html}"
        );
    }
}
