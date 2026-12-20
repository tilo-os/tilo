//! This device's windows shared with a workspace, and the windows its members
//! share: the session's side of a window's stream.
//! A person shares a window with the workspace they are in (`share`): the session
//! captures it through the compositor's own read-back, where capture protection
//! blanks a secret window, encodes it on a thread of its own, and publishes its
//! pictures on the workspace's live session, one sealed track per window
//! (`window/<tab>/high`, [`Track::Window`]). The live session is the demand: a window is
//! captured and encoded only while a member's session shows it, and a member that
//! starts showing it is sent a keyframe. The share ends when the person stops it
//! or the window closes, and the workspace's governance stops naming it.
//! A member views a window another device shares by asking the live session for its
//! track; the keyframe's header says the codec, size and colour, and what comes
//! is decoded into that tab's tile here ([`self::peer::PeerRead`]). Its viewer also says it
//! views the window ([`Control::View`]) and sends its input back on the same live session's
//! share track, addressed to the hosting device alone ([`tilo_live::share`]). Another member's
//! input reaches the window through a seat of its own ([`Compositor::open_seat`]),
//! only while the person allows it, and the compositor's firewall refuses every
//! member's input after the cut chord or while the session is locked. A session
//! that exists to be seen (a hosted environment nobody sits at) lets every member
//! the workspace lets edit control what it shares.

use self::peer::PeerViews as _;
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use iroh::EndpointId;
use media::StreamCodec;
use media::realtime::CodecCapabilities;
use neighbour_wire::{PeerId, SurfaceId};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use tilo_action_policy::{Grantee, Role};
use tilo_actions::{ActionAddress, ApiError, ResourceSpec};
use tilo_compositor::capture::Target;
use tilo_compositor::{Compositor, InputEvent, Selection};
use tilo_resource::Effect as _;
use tilo_session_core::surface::Scroll;

use self::peer::{PeerStreamStart, WhyEnded};
use tilo_desktop_model::window_share::{
    device_salts_of, mapped_window, may_publish, may_watch, shares_window, window_node,
    window_of_node, window_shares,
};
use tilo_desktop_model::{
    Layout, Strip, StripId, Tab, TabId, TileContent, WindowGroup, WindowWidth, peer_salt_of,
};
use tilo_device_surfaces::shares::ShareEffect;
use tilo_live::capture::Session as CaptureSession;
use tilo_live::live::Track;
use tilo_live::share::{
    Control, DecodeLimit, InputEvent as SharedInput, MAX_DECODERS, MAX_VIEW_SIDE, Said, View,
};
use tilo_live::video::{Layer, VideoObject};
use tilo_service::{Service, Started, Wake};
use tilo_session_core::desktop::i18n::t;
use tilo_session_core::desktop::state::DesktopHandle;
use tilo_window_share::config::FlatpakShareConfig;
use tilo_window_share::flatpak_share::{EncodedFrame, SharedFlatpakSession};

use crate::landing::{Landings, off_loop};
use crate::sync::Client;
use crate::workspace_view::WorkspaceView;
use tilo_session_client::membership::{Membership, project};

/// The resource the session publishes its window shares on: what it shares,
/// what it waits to share, what it watches and what it received.
pub(crate) const SHARES_RESOURCE: &str = "session:window-share";
/// The shares' action that opens one of this device's programs in a window shared with a
/// workspace, for another of the person's devices ([`ShareEffect::Open`]).
pub(crate) const OPEN_PROGRAM: &str = "open";
/// The shares' action that closes a window opened so ([`ShareEffect::Close`]).
pub(crate) const CLOSE_OPENED: &str = "close";

/// How often a viewer says again which windows of a host it shows: the host ends the streams of a
/// viewer it stops hearing from.
const VIEW_AGAIN: Duration = Duration::from_secs(2);
/// How long a viewer's ask keeps its streams up after the last one arrived.
const VIEW_EXPIRY: Duration = Duration::from_secs(6);

/// [`VIEW_AGAIN`] as a name the environment reads: a test that proves a share outlives the
/// waiting for the viewer to ask again shortens both by this and [`VIEW_EXPIRY_ENV`], and the
/// share it watches has to be renewed that much sooner.
pub const VIEW_AGAIN_ENV: &str = "TILO_WINDOW_SHARE_VIEW_AGAIN_MS";
/// [`VIEW_EXPIRY`] as a name the environment reads: milliseconds.
pub const VIEW_EXPIRY_ENV: &str = "TILO_WINDOW_SHARE_VIEW_EXPIRY_MS";

/// How often a viewer asks again, and how long its ask keeps the streams up: the production
/// periods, or what the environment names (a test that proves a share is renewed has no minutes
/// to spend on it).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ViewPeriods {
    /// How often a viewer's ask is said again.
    pub again: Duration,
    /// How long an ask keeps the streams of what it names up.
    pub expiry: Duration,
}

impl Default for ViewPeriods {
    fn default() -> Self {
        Self {
            again: VIEW_AGAIN,
            expiry: VIEW_EXPIRY,
        }
    }
}

impl ViewPeriods {
    /// The periods the process environment names, or the production ones. A value that is not a
    /// whole number of milliseconds names no period: production's stands, and the log says so.
    #[must_use]
    pub(crate) fn from_env() -> Self {
        let read = |name: &str, fallback: Duration| {
            let Some(named) = std::env::var(name).ok() else {
                return fallback;
            };
            match named.trim().parse::<u64>() {
                Ok(millis) => Duration::from_millis(millis),
                Err(error) => {
                    tracing::warn!(%name, %error, "a share period that is not milliseconds is not used");
                    fallback
                }
            }
        };
        Self {
            again: read(VIEW_AGAIN_ENV, VIEW_AGAIN),
            expiry: read(VIEW_EXPIRY_ENV, VIEW_EXPIRY),
        }
    }
}

/// What the person asks of the shares, as the resource's actions spell it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "do", rename_all = "kebab-case")]
enum ShareCommand {
    /// Share the window `window` (a compositor identifier,
    /// [`Compositor::shareable_windows`]) with `workspace` as the window of `tab`
    /// belonging to `app_id`. An ask that leaves `window`, `app_id` or `workspace` empty means
    /// the window this session shows in `tab`, its app and the workspace the tab stands in
    /// ([`share_of`]): the tab is all that whoever asks at the session's actions can name.
    Share {
        window: String,
        tab: TabId,
        app_id: String,
        workspace: String,
    },
    /// Stop sharing the window of `tab` .
    Stop { tab: TabId },
    /// Let the members viewing the window of `tab` control it (`Some(true)`),
    /// stop them (`Some(false)`), or the other way from how it is.
    AllowInput { tab: TabId, on: Option<bool> },
    /// Show the window another member shares as `tab` of `workspace` .
    Watch { tab: TabId, workspace: String },
    /// Stop showing it.
    Unwatch { tab: TabId, workspace: String },
    /// Close the window of `tab`, which was opened from another device: its share ends with it.
    Close { tab: TabId },
}

/// How a program's launch went, once the loop made it: `None` until it answered.
type Launched = Arc<std::sync::Mutex<Option<Result<(), String>>>>;

/// A program this device opens for another of the person's devices ([`WindowShares::open`]),
/// until its window shows and is shared, or it cannot be.
struct Opening {
    /// The program, by its desktop-file id.
    program: String,
    /// What a person knows it by.
    name: String,
    /// The workspace its window opens in and is shared with.
    workspace: String,
    /// The device it was opened from, by its key.
    from: Option<String>,
    /// The answer its caller waits for: the window, once it shows.
    answer: tilo_actions::remote::Completer<Result<tilo_actions::ActionOutput, ApiError>>,
    /// How its launch went, once the loop made it; `None` before it was asked for.
    launched: Option<Launched>,
    /// The workspace's tabs before the launch: the window comes in one that is not among them.
    before: BTreeSet<TabId>,
    /// The tab its window comes in, once the shell holds one for it.
    tab: Option<TabId>,
}

/// One window this session shares.
struct Hosted {
    /// The compositor's identifier of the window, as the share named it.
    window: String,
    app_id: String,
    workspace: String,
    share: Arc<SharedFlatpakSession>,
    /// Whether a member's session shows the window: its track is asked for on the live session, so it is
    /// captured and encoded.
    shown: bool,
    /// Whether every member the workspace lets edit controls the window, without the person
    /// allowing each: a session that exists to be seen shares its windows so.
    open: bool,
    /// When its frame was last captured.
    captured_at: Option<Instant>,
    /// What the members it streams to decode: a stream is only encoded in a codec every one of them
    /// takes.
    receivers: Vec<CodecCapabilities>,
    /// The members the person let control the window, by the endpoint each asked as: their input
    /// reaches it while they view it, for as long as the share runs, across a restart of its
    /// stream.
    controlled: BTreeSet<EndpointId>,
}

/// A share the session was asked for and has not started: the window it shows was not on screen
/// when it was asked, and the session tries again every pass until it is.
struct Starting {
    window: String,
    tab: TabId,
    app_id: String,
    workspace: String,
    /// Why it is still waiting.
    waiting_for: String,
    /// The members the person let control it, by endpoint, carried across a restart.
    controlled: BTreeSet<EndpointId>,
    /// Whether the window's app draws its page ([`paged`]): the share is that page's and waits
    /// for it, and nothing starts it as pictures.
    page: bool,
}

/// The result of asking the workspace to grant a share. A VM asks its host to sign the
/// grant and must also ask that host to withdraw it, even if its window already closed.
enum GrantWrite {
    Pending,
    Cancelled,
    Refused,
    ThroughHost { workspace: String, app_id: String },
    Page(Box<lifetime::Lease>),
}

/// A member viewing a window of this device: its device, when it last asked, and what it can
/// decode.
struct Asked {
    device: EndpointId,
    at: Instant,
    /// A fresh or renewed view needs an announcement on the next pass.
    renewed: bool,
    /// The largest picture its hardware decoders take, by codec: what its stream is encoded for.
    decode: Vec<DecodeLimit>,
    /// The codecs it decodes in software.
    software: Vec<String>,
    /// What the workspace calls it, which is how the bar names it ([`viewer`]).
    name: String,
}

/// A window another member shares, as this session shows it.
struct Received {
    /// The tab the window stands in: its tile decodes the stream there.
    tab: TabId,
    /// The device sharing it, which its viewer's input and keyframe requests go back to.
    host: EndpointId,
    /// The workspace whose live session its stream came in on, which those go back over.
    workspace: String,
    /// Whether the session holds the tab its tile stands in yet.
    shown: bool,
    /// The stream as its keyframe or its page's announcement says it.
    start: PeerStreamStart,
    /// Whether the stream is the window's page (a `tilo-paint` display list, announced by its
    /// host, [`crate::page_track`]) rather than its pictures: this device asks the live session for the
    /// page's track instead of the window's.
    page: bool,
    /// Whether the tile holds the window now, a decoded picture or its page's whole frame: a
    /// stream of which only the start arrived has a tile and nothing in it.
    pictured: bool,
    /// How this device stands with the window's page while it asks for it and holds none.
    awaited: page::Awaited,
}

/// The state behind the resource: what this session shares, what it watches and what reached it.
/// The service reads it and queues commands; the session's pass carries them out with the
/// compositor and the live session.
#[derive(Default)]
pub(crate) struct WindowShares {
    hosted: BTreeMap<TabId, Hosted>,
    /// The windows whose page this session publishes for the members showing them: their apps draw
    /// them, and nothing of them is captured here.
    pages: BTreeMap<TabId, paged::Paged>,
    /// Which apps' packages say a window of theirs is its page ([`paged`]).
    declared: paged::Declared,
    /// The tracks this device shows of other members' windows (their pictures or pages), by
    /// workspace and the device hosting them: what each live session is asked for, so the ones it stops
    /// showing are published no longer.
    shown_tracks: BTreeMap<String, BTreeMap<EndpointId, BTreeSet<Track>>>,
    starting: Vec<Starting>,
    asked: BTreeMap<(TabId, PeerId), Asked>,
    watching: BTreeMap<(String, TabId), Watched>,
    /// A viewer left. Tell that host the remaining windows this pass, even when there are none.
    withdrawals: BTreeSet<(String, EndpointId)>,
    received: BTreeMap<(PeerId, SurfaceId), Received>,
    commands: Vec<ShareCommand>,
    /// Shares whose viewers' decoders changed, so their stream is encoded again for the codecs all
    /// of them take.
    renegotiate: BTreeSet<TabId>,
    /// How far each workspace's live session came on this device, the live sessions themselves, read
    /// again when `live_seen` moved, and the windows a member's session is sent pictures of now: what
    /// the reading says beside the shares ([`reading`]).
    live: BTreeMap<String, crate::live::LiveState>,
    /// The endpoints this device's relay turned away from each workspace's live session, and why,
    /// as its daemon publishes them.
    turned: crate::live::TurnedAwayLists,
    live_seen: u64,
    live_sessions: BTreeMap<String, std::sync::Weak<dyn CaptureSession>>,
    streaming: BTreeSet<TabId>,
    /// The windows a member shows whose app was asked for its page and has not handed it over
    /// ([`crate::page_track::PageTracks::withheld`]).
    withheld: BTreeSet<TabId>,
    /// The windows a member shows whose page is larger than the live session carries.
    oversized: BTreeSet<TabId>,
    /// When the next page that was asked for is overdue, here or at its app: what the reading
    /// says of it changes then, with nothing arriving to say so.
    page_due: Option<Instant>,
    arrival_due: Option<Instant>,
    /// Moves whenever what the resource says changes.
    revision: u64,
    /// The wake a share's encoder thread rings when a frame is ready.
    wake: Option<Wake>,
    /// The person at this device, as the workspaces' governance names them: the sharer of the
    /// windows this session shares.
    person: String,
    /// The salt this device mints its tabs under: a tab carrying it is this device's window, and
    /// every other tab in a share is another member's.
    salt: u16,
    /// The tabs this session put on the shell because the workspace's governance says another member
    /// shares the window there, by the workspace id it says it in: what it takes away again when
    /// the share ends.
    share: BTreeMap<TabId, OthersShare>,
    /// The seat each member controlling a shared window acts at: its own pointer and keyboard in
    /// that window, beside the person's.
    seats: BTreeMap<(PeerId, SurfaceId), tilo_compositor::Seat>,
    /// How often this device asks again for what it shows, and how long its asks keep another
    /// device's streams up ([`ViewPeriods`]).
    view: ViewPeriods,
    /// Whether this session exists to be seen: a hosted browser environment shares its windows with
    /// the workspace's members the moment they open, since nobody runs it for itself.
    share_by_default: bool,
    /// The devices each workspace's governance admits, as last read and when. It is read only
    /// while the workspace shares a window of a device this session has not heard there, and then
    /// no more often than a view is asked for again.
    admitted: BTreeMap<String, (Instant, Vec<[u8; 32]>)>,
    /// What the loop does once a write into a workspace's governance landed: lent by the session
    /// that runs these shares ([`Self::answer_through`]).
    landings: Option<Rc<Landings>>,
    /// A share that ends before its grant landed must be withdrawn once it does.
    writing: Rc<RefCell<BTreeMap<TabId, GrantWrite>>>,
    /// The windows whose share landed in a governance after it had ended here: taken out of it
    /// again on the next pass.
    ended_early: Rc<RefCell<Vec<TabId>>>,
    /// Whether a write into a governance landed since the last pass: what the resource says may
    /// have changed with it.
    landed: Rc<Cell<bool>>,
    /// Who writes this session's shares into a workspace's governance when its device may write
    /// none itself: a session in a workspace's VM asks its host ([`ShareSource`]).
    share_source: Option<Rc<dyn ShareSource>>,
    /// How each window that runs on another device stands on this session ([`hosts`]).
    elsewhere: Vec<hosts::HostedTab>,
    /// Which apps' windows every device of a workspace opens on its own, on the record the window
    /// shows ([`Self::opened_everywhere_by`]).
    everywhere: Option<fn(&str) -> bool>,
    /// The programs being opened for another of the person's devices.
    opening: Vec<Opening>,
    /// The windows opened for another of the person's devices, by tab, with what the workspace
    /// calls the device they were opened from.
    opened: BTreeMap<TabId, String>,
    /// What starts a program this session opens for another device ([`Self::launch_through`]).
    launches: Option<Arc<crate::launches::Launches>>,
}

/// Who writes the shares of a session whose device has no part in its workspace's governance: the
/// workspace's host, which checks each names a window this device minted before it writes it.
pub(crate) trait ShareSource {
    /// Share the window `tab` of `app_id` with `workspace`'s members, or end that share.
    fn share(
        &self,
        workspace: &str,
        app_id: &str,
        tab: TabId,
        shared: bool,
    ) -> tilo_actions::remote::Pending<Result<(), String>>;
}

/// A window another member shares, as this session shows it on the shell.
struct OthersShare {
    /// The workspace whose governance says so.
    workspace: String,
    /// The device whose grant names this window. A tab alone is not an identity.
    host: EndpointId,
    /// The grant is for this app, from this person. Either changing ends the previous watch.
    app_id: String,
    sharer: String,
    /// A web page is offered until this device asks for it explicitly.
    as_page: bool,
    /// The tab of this session that pictures it: the one its sharer shows it in, or a tab this
    /// device minted where the session holds its own view of the window under that id.
    shown_in: TabId,
    /// Whether the strip it is in was made for it, and goes with it.
    strip: bool,
}

/// A window another device shares in a workspace of this session, as the workspace's governance names
/// it.
struct Shared {
    /// The tab the window is shown in, the one its sharer's session names.
    tab: TabId,
    /// The app the window belongs to.
    app_id: String,
    /// The key of the device the window runs on.
    host: EndpointId,
    /// The person who issued this grant.
    sharer: String,
    /// The workspace the governance says it in.
    workspace: String,
    /// What the workspace calls the device that hosts it.
    host_label: String,
}

/// A window of another member's this device shows.
struct Watched {
    /// The device that hosts the window.
    host: EndpointId,
    /// Whether the person chose to watch. A picture share can start automatically, but must
    /// never turn into a subscription to a page without this choice.
    explicit: bool,
    /// A renewal gets another page announcement, even if the page has not changed.
    /// A silent host must not leave a frozen page looking live.
    last_page: Option<Instant>,
    /// When this device last asked to view it.
    asked_at: Instant,
}

impl WindowShares {
    /// The shares, with `wake` being what a share's encoder rings when it has a frame for the next
    /// pass, `person` the person whose shares the workspaces' governance carries, and `salt` what
    /// this device mints its tabs under.
    pub(crate) fn new(
        wake: Wake,
        person: String,
        salt: u16,
        share_by_default: bool,
    ) -> Rc<RefCell<Self>> {
        Rc::new(RefCell::new(Self {
            wake: Some(wake),
            person,
            salt,
            share_by_default,
            view: ViewPeriods::from_env(),
            ..Self::default()
        }))
    }

    /// Read from `says` which apps' windows every device of a workspace opens on its own
    /// ([`crate::apps::opens_on_every_device`]): such a window is the workspace's already, so it
    /// is never shared and its menu offers no share.
    pub(crate) fn opened_everywhere_by(&mut self, says: fn(&str) -> bool) {
        self.everywhere = Some(says);
    }

    /// Whether every device of a workspace opens a window of `app` on its own.
    fn opens_everywhere(&self, app: &str) -> bool {
        self.everywhere.is_some_and(|says| says(app))
    }

    /// Hear what a workspace's governance answers a share's write through `landings` : the write
    /// runs off the loop, and the session reads the share on the pass after it landed.
    pub(crate) fn answer_through(&mut self, landings: Rc<Landings>) {
        self.landings = Some(landings);
    }

    /// Start the programs another of the person's devices opens here through `launches`, the
    /// session's one way of starting a program.
    pub(crate) fn launch_through(&mut self, launches: Arc<crate::launches::Launches>) {
        self.launches = Some(launches);
    }

    /// Open `program`, one this device lists, in `workspace` for another of the person's devices,
    /// `from` by its key: answered with the window once it shows and is shared with the workspace,
    /// or with why it did not show.
    ///
    /// # Errors
    /// `program` names nothing this device opens for another ([`program_refusal`]), or it was
    /// asked for in no workspace.
    pub(crate) fn open(
        &mut self,
        program: String,
        workspace: String,
        from: Option<String>,
    ) -> Result<Started, ApiError> {
        use tilo_broker_core::services::LauncherServices as _;
        let installed = crate::device_offers::installed();
        let launches = self.launches.clone();
        let tilo_app = |id: &str| {
            launches.as_ref().is_some_and(|launches| {
                launches
                    .applications()
                    .iter()
                    .any(|app| app.package_id == id && !app.unconfined)
            })
        };
        if let Some(why) =
            tilo_action_services::device_offers::program_refusal(&program, &installed, &tilo_app)
        {
            return Err(ApiError::Failed(why));
        }
        if workspace.is_empty() {
            return Err(ApiError::Failed(
                "Open it from a workspace: its window shows there.".into(),
            ));
        }
        let name = installed
            .into_iter()
            .find(|listed| listed.id == program)
            .map_or_else(|| program.clone(), |listed| listed.name);
        let (answer, later) = tilo_actions::remote::pending();
        self.opening.push(Opening {
            program,
            name,
            workspace,
            from,
            answer,
            launched: None,
            before: BTreeSet::new(),
            tab: None,
        });
        self.changed();
        if let Some(wake) = &self.wake {
            wake();
        }
        Ok(Started::Later(later))
    }

    /// Close the window of `tab`, opened from another device: by its own Close or the one the
    /// device it was opened from asks for, the same way.
    ///
    /// # Errors
    /// No window of `tab` was opened from another device.
    pub(crate) fn close_opened(&mut self, tab: TabId) -> Result<Started, ApiError> {
        if !self.opened.contains_key(&tab) {
            return Err(ApiError::Failed(
                "That window wasn't opened from another device.".into(),
            ));
        }
        // Its share ends as a stop ends it, and then the window closes.
        self.queue(ShareCommand::Stop { tab });
        self.queue(ShareCommand::Close { tab });
        Ok(Started::Accepted)
    }

    /// Follow the programs being opened for another device: start each, find the tab its window
    /// comes in, and once the window shows there, share it with the workspace and answer with it.
    /// One its caller stopped waiting for is closed again; one that ended before it showed a
    /// window is answered so.
    fn follow_opening(&mut self, session: &DesktopHandle, tree: &Layout, sync: &Client) {
        let opening = std::mem::take(&mut self.opening);
        for mut open in opening {
            if open.answer.is_abandoned() {
                if let Some(tab) = open.tab {
                    close_tab(session, tab);
                }
                continue;
            }
            let Some(held) = tree
                .workspaces
                .iter()
                .find(|held| held.policy.workspace == open.workspace)
            else {
                open.answer.complete(Err(ApiError::Failed(format!(
                    "This device isn't in that workspace, so {} can't open there.",
                    open.name
                ))));
                continue;
            };
            let Some(launched) = open.launched.clone() else {
                open.before = held.tabs().map(|shown| shown.id).collect();
                match self.launch(&open) {
                    Ok(launched) => {
                        open.launched = Some(launched);
                        self.opening.push(open);
                    }
                    Err(why) => open.answer.complete(Err(ApiError::Failed(why))),
                }
                continue;
            };
            let went = launched
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .clone();
            if let Some(Err(why)) = went {
                open.answer.complete(Err(ApiError::Failed(format!(
                    "{} didn't open: {why}",
                    open.name
                ))));
                continue;
            }
            if open.tab.is_none() {
                open.tab = tab_of_opening(held, &open, went.is_some());
            }
            let Some(tab) = open.tab else {
                self.opening.push(open);
                continue;
            };
            if !held.tabs().any(|shown| shown.id == tab) || session.ended_answer(tab).is_some() {
                close_tab(session, tab);
                open.answer.complete(Err(ApiError::Failed(format!(
                    "{} closed before it showed a window.",
                    open.name
                ))));
                continue;
            }
            let Some(mapped) = mapped_window(&tree.workspaces, tab) else {
                self.opening.push(open);
                continue;
            };
            let node = window_node(&open.workspace, mapped.app_id, tab).to_string();
            let from = opener(sync, &open);
            self.opened.insert(tab, from);
            self.queue(ShareCommand::Share {
                window: String::new(),
                tab,
                app_id: String::new(),
                workspace: open.workspace.clone(),
            });
            open.answer.complete(Ok(tilo_actions::ActionOutput {
                value: serde_json::to_value(tilo_action_services::device_offers::Opened {
                    window: tab.to_string(),
                    node,
                })
                .ok(),
                resources: Vec::new(),
            }));
        }
        // A window opened from another device stays named so only while it is shared: one whose
        // share ended, or that closed, is no longer.
        let (hosted, starting, commands) = (&self.hosted, &self.starting, &self.commands);
        self.opened.retain(|tab, _| {
            hosted.contains_key(tab)
                || starting.iter().any(|start| start.tab == *tab)
                || commands.iter().any(|command| {
                    matches!(command, ShareCommand::Share { tab: shared, .. } if shared == tab)
                })
        });
    }

    /// Start the program `open` names, in its workspace: how the launch went, once the loop made
    /// it, or why it could not be asked for.
    fn launch(&self, open: &Opening) -> Result<Launched, String> {
        let Some(launches) = &self.launches else {
            return Err("This session starts no programs.".into());
        };
        let answer: Launched = Arc::default();
        let replied = Arc::clone(&answer);
        launches
            .launch_soon(
                tilo_app_launch::Launch::Host {
                    desktop_id: open.program.clone(),
                    open: None,
                },
                &open.workspace,
                tilo_broker_core::services::LaunchPlace::Aside,
                move |went| {
                    *replied
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(went);
                },
            )
            .map_err(|why| format!("{} didn't open: {why}", open.name))?;
        Ok(answer)
    }

    /// Have the given source write this session's shares from now on, never the session itself.
    pub(crate) fn shares_from(&mut self, share_source: Rc<dyn ShareSource>) {
        self.share_source = Some(share_source);
    }

    /// The members viewing `tab` of this device: the ones that asked to, in order, each with the
    /// device endpoint whose ask it was. A handle alone is a fold of a key, so who a viewer is
    /// is the endpoint its ask was authenticated as.
    fn viewers(&self, tab: TabId) -> Vec<(PeerId, EndpointId)> {
        self.asked
            .iter()
            .filter(|((asking, _), _)| *asking == tab)
            .map(|((_, peer), asked)| (*peer, asked.device))
            .collect()
    }

    /// Take a command from the resource's actions.
    fn queue(&mut self, command: ShareCommand) {
        self.commands.push(command);
        self.changed();
    }

    fn changed(&mut self) {
        self.revision = self.revision.wrapping_add(1);
    }

    /// One pass of the shares: take what the live session brought and carry out what the person asked,
    /// then show what the workspaces' governance says the members share, encode and publish the
    /// shared windows, and end what is gone.
    pub(crate) fn step(
        &mut self,
        compositor: &mut Compositor,
        session: &DesktopHandle,
        displays: &crate::displays::Displays,
        sync: Option<&Client>,
        view: Option<&Arc<WorkspaceView>>,
        pages: &Rc<RefCell<crate::page_track::PageTracks>>,
        now: Instant,
    ) {
        let Some(sync) = sync else {
            // Without the live session a window cannot be shared: nothing reaches a member, and nothing of
            // theirs arrives.
            if !self.commands.is_empty()
                || !self.hosted.is_empty()
                || !self.pages.is_empty()
                || !self.starting.is_empty()
                || !self.watching.is_empty()
                || !self.share.is_empty()
                || !self.received.is_empty()
            {
                self.commands.clear();
                self.end_all(compositor, session, None, view);
                self.changed();
            }
            self.follow_hosted(session, None, view, now);
            return;
        };
        // What arrived is read first, so a share that starts this pass already knows who views it
        // and in which codec to encode.
        self.take_received(compositor, session, sync, view, pages);
        self.follow_live(sync);
        self.drop_stale_pages(session, now);
        // What was written into a governance since the last pass shows now, and a share that
        // ended while its write was under way is taken out of the governance it landed in.
        if self.landed.replace(false) {
            self.changed();
        }
        let ended_early = std::mem::take(&mut *self.ended_early.borrow_mut());
        for tab in ended_early {
            self.retract(session, view, tab);
        }
        let tree = session.read(Clone::clone);
        self.share_environment_windows(compositor, &tree);
        self.stop_unavailable(session, &tree);
        self.carry_out(compositor, session, &tree, sync, view, pages, now);
        self.admit_page_viewers(&tree, sync, view);
        self.follow_opening(session, &tree, sync);
        self.follow_governance(session, sync, view, now);
        // A stream that reached this device before the session held the tab of its window is decoded
        // there from this pass on.
        self.show_streams(session);
        self.follow_hosted(session, Some(sync), view, now);
        land_displays(session, displays);
        self.renegotiate();
        self.end_silent_viewers(now);
        self.close_left_seats(compositor);
        self.ask_again(compositor, sync, now);
        self.capture(compositor, sync, now);
        self.follow_streams(&pages.borrow(), now);
        // What the members' windows this device shows bring: the pictures and pages the live sessions
        // sent, and the tracks of a window that left the session no longer asked for.
        self.follow_windows(session, sync);
        self.follow_pictured(session);
        self.follow_overdue(now);
        self.end_gone(compositor, session, sync, view);
        // Last, so what the tiles asked for while this pass decoded them reaches the devices
        // hosting the windows.
        self.send_outgoing(session, sync);
    }

    /// When the shares next need a pass of their own: a viewer's ask for a window said again before
    /// its host stops hearing it, an ask that stops counting as this device still viewing what it
    /// asked for, the next frame of a shared window that has someone to send it to, or a page
    /// that was asked for and is overdue from then.
    pub(crate) fn next_deadline(&self) -> Option<Instant> {
        let asked_again = self
            .watching
            .values()
            .filter_map(|watched| watched.asked_at.checked_add(self.view.again));
        let expired = self
            .asked
            .values()
            .filter_map(|asked| asked.at.checked_add(self.view.expiry));
        let frames = self.hosted.values().filter_map(|hosted| {
            if !hosted.shown {
                return None;
            }
            let rate = hosted.share.rate().max(1);
            let frame = Duration::from_secs_f64(1.0 / f64::from(rate));
            hosted.captured_at.and_then(|at| at.checked_add(frame))
        });
        asked_again
            .chain(expired)
            .chain(frames)
            .chain(self.page_due)
            .chain(self.arrival_due)
            .min()
    }

    /// Protection or a loss of publishing rights ends a running or pending share. Neither
    /// lifting protection nor restoring the role should quietly resume it.
    fn stop_unavailable(&mut self, session: &DesktopHandle, tree: &Layout) {
        let starting = self
            .starting
            .iter()
            .map(|s| (s.tab, &s.app_id, &s.workspace));
        let pages = self
            .pages
            .iter()
            .map(|(&tab, s)| (tab, &s.app_id, &s.workspace));
        let pictures = self
            .hosted
            .iter()
            .map(|(&tab, s)| (tab, &s.app_id, &s.workspace));
        for (tab, app, workspace) in starting.chain(pages).chain(pictures) {
            if session.withholds_share(tab, app) || !self.can_publish(tree, workspace) {
                self.commands.push(ShareCommand::Stop { tab });
            }
        }
    }

    fn can_publish(&self, tree: &Layout, workspace: &str) -> bool {
        tree.workspaces.iter().any(|held| {
            held.policy.workspace == workspace && may_publish(&held.policy, &self.person)
        })
    }

    /// Carry out what the person asked: start and stop shares, let a member control one, and ask to
    /// view another member's.
    fn carry_out(
        &mut self,
        compositor: &mut Compositor,
        session: &DesktopHandle,
        tree: &Layout,
        sync: &Client,
        view: Option<&Arc<WorkspaceView>>,
        pages: &Rc<RefCell<crate::page_track::PageTracks>>,
        now: Instant,
    ) {
        let commands = std::mem::take(&mut self.commands);
        for command in commands {
            match command {
                ShareCommand::Share {
                    window,
                    tab,
                    app_id,
                    workspace,
                } => {
                    if self.hosted.contains_key(&tab)
                        || self.pages.contains_key(&tab)
                        || self.starting.iter().any(|start| start.tab == tab)
                        || self.writing.borrow().contains_key(&tab)
                    {
                        continue;
                    }
                    let Some((window, app_id, workspace)) =
                        share_of(compositor, tree, tab, window, app_id, workspace, |app| {
                            session.withholds(app)
                                || self.page_window(app)
                                || pages.borrow().draws_pages(app)
                                || pages.borrow().offers(tab)
                        })
                    else {
                        continue;
                    };
                    // Protection may have changed since the caller asked. The window the shell
                    // actually maps decides, even for a call naming its own app or window.
                    if withheld(session, tree, tab, &app_id) || !self.can_publish(tree, &workspace)
                    {
                        continue;
                    }
                    if self.opens_everywhere(&app_id) {
                        tracing::debug!(
                            tab,
                            app_id,
                            "every device opens this window on its own: nothing to share"
                        );
                        continue;
                    }
                    // The workspace's governance names the window and the device it runs on, which
                    // is how the other members learn of the share. Only this device's own window is
                    // hosted here.
                    if peer_salt_of(tab) == self.salt {
                        let page = self.page_window(&app_id)
                            || pages.borrow().draws_pages(&app_id)
                            || pages.borrow().offers(tab);
                        let publisher = page.then(|| {
                            self.publisher_of(tree, sync.publisher(), &workspace, &app_id, tab)
                        });
                        self.announce(session, view, tab, &app_id, &workspace, publisher);
                    } else {
                        tracing::debug!(
                            tab,
                            "a window another device hosts is not shared from here"
                        );
                    }
                    self.starting.push(Starting {
                        window,
                        tab,
                        app_id,
                        workspace,
                        waiting_for: String::new(),
                        controlled: BTreeSet::new(),
                        page: false,
                    });
                }
                ShareCommand::Stop { tab } => {
                    if let Some(start) = self.starting.iter().find(|start| start.tab == tab) {
                        self.end(&start.workspace, tab, sync);
                    }
                    self.starting.retain(|start| start.tab != tab);
                    if let Some(hosted) = self.hosted.remove(&tab) {
                        self.end(&hosted.workspace, tab, sync);
                    }
                    if let Some(page) = self.pages.remove(&tab) {
                        Self::end_page(&page, sync);
                    }
                    self.retract(session, view, tab);
                    self.asked.retain(|(asking, _), _| *asking != tab);
                    self.renegotiate.remove(&tab);
                    self.close_seats(compositor, tab, None);
                    self.changed();
                }
                ShareCommand::AllowInput { tab, on } => self.allow_input(compositor, tab, on),
                ShareCommand::Watch { tab, workspace } => self.watch(tree, tab, workspace, now),
                ShareCommand::Unwatch { tab, workspace } => {
                    self.unwatch(session, self.shared_as(tab), &workspace);
                }
                ShareCommand::Close { tab } => {
                    if self.opened.remove(&tab).is_some() {
                        close_tab(session, tab);
                        self.changed();
                    }
                }
            }
        }
        self.settle_pages(compositor, tree, sync, &pages.borrow());
        self.start_waiting(compositor, session, tree, sync, view, now);
    }

    /// Only a picture share can accept remote input. A page never has a control seat.
    fn allow_input(&mut self, compositor: &mut Compositor, tab: TabId, on: Option<bool>) {
        let viewers = self.viewers(tab);
        let Some(hosted) = self.hosted.get_mut(&tab) else {
            return;
        };
        let allow = on.unwrap_or_else(|| {
            !viewers
                .iter()
                .any(|(_, device)| hosted.controlled.contains(device))
        });
        for (peer, _) in &viewers {
            hosted.share.set_read_only(*peer, !allow);
        }
        if allow {
            hosted
                .controlled
                .extend(viewers.into_iter().map(|(_, device)| device));
        } else {
            hosted.controlled.clear();
            self.close_seats(compositor, tab, None);
        }
        self.changed();
    }

    /// Ask the device hosting the window this session shows in its tab `tab` for it, in `workspace`.
    /// The tab is this session's; the window is asked for by the tab its sharer shows it in.
    fn watch(&mut self, tree: &Layout, tab: TabId, workspace: String, now: Instant) {
        let Some((shared, host, granted)) = self.watch_target(tree, tab, &workspace) else {
            return;
        };
        if self
            .watching
            .get(&(workspace.clone(), shared))
            .is_some_and(|watch| watch.host == host && watch.explicit == granted)
        {
            return;
        }
        self.watching.insert(
            (workspace, shared),
            Watched {
                host,
                explicit: granted,
                last_page: None,
                asked_at: now.checked_sub(self.view.again).unwrap_or(now),
            },
        );
        self.changed();
    }

    /// Check both when the action is invoked and as it lands. The tab, its published host and
    /// the grant must still agree. Picture clients can also request a view directly, but such
    /// a request cannot turn into permission to follow a page.
    fn watch_target(
        &mut self,
        tree: &Layout,
        tab: TabId,
        workspace: &str,
    ) -> Option<(TabId, EndpointId, bool)> {
        let shared = self.shared_as(tab);
        let place = self.pictured_in(shared);
        let held = tree
            .workspaces
            .iter()
            .find(|held| held.policy.workspace == workspace)?;
        let shown = held.tabs().find(|shown| shown.id == place)?;
        let TileContent::HostedWindow { host, app_id, .. } = &shown.tile else {
            return None;
        };
        let host = device_key(host)?;
        let offer = self.share.get(&shared);
        if let Some(offer) = offer {
            let scope = window_node(workspace, app_id, shared);
            if offer.host != host
                || offer.workspace != workspace
                || offer.app_id != *app_id
                || !may_watch(
                    &held.policy,
                    &self.person,
                    app_id,
                    shared,
                    tilo_clock::unix_now(),
                )
                || !held
                    .policy
                    .everyone
                    .iter()
                    .any(|entry| entry.scope == scope && entry.by == offer.sharer)
            {
                return None;
            }
            return Some((shared, host, true));
        }
        // A call made before a page was offered cannot authorize a later share.
        if self.page_window(app_id) {
            return None;
        }
        Some((shared, host, false))
    }

    /// Drop the tile and its decoded frame immediately. The window stays available to watch
    /// again until the sharer retracts the grant.
    fn unwatch(&mut self, session: &DesktopHandle, tab: TabId, workspace: &str) {
        if let Some(watch) = self.watching.remove(&(workspace.to_owned(), tab)) {
            self.withdrawals.insert((workspace.to_owned(), watch.host));
            self.end_tab(session, tab, WhyEnded::TabGone);
            self.changed();
        }
    }

    /// Run `then` on the loop with what a workspace's governance answered a share's write, once
    /// it landed. The session reads the workspace's shares from the governance first, as the session of
    /// every other device does, and the resource says what changed on the pass that follows. A
    /// write no task ran answers as one the workspace refused.
    fn once_landed<T: Send + 'static>(
        &self,
        session: &DesktopHandle,
        view: Option<&Arc<WorkspaceView>>,
        workspace: &str,
        written: tilo_actions::remote::Pending<Result<T, String>>,
        then: impl FnOnce(Result<T, String>) + 'static,
    ) {
        let Some(landings) = &self.landings else {
            tracing::warn!(workspace, "a share's write has no loop to answer through");
            then(Err("no session loop to receive the grant".to_owned()));
            return;
        };
        let (session, view, workspace) = (session.clone(), view.cloned(), workspace.to_owned());
        let landed = Rc::clone(&self.landed);
        landings.then(written, move |answer| {
            let answer = answer.unwrap_or_else(|| Err("no task ran the write".to_owned()));
            if answer.is_ok()
                && let Some(view) = &view
            {
                project_shares(&session, view, &workspace);
            }
            then(answer);
            landed.set(true);
        });
    }

    /// Write into the governance of the workspace `workspace` that this person shares the window
    /// `tab` of `app_id` : the share grants of the window's own node, which every device of the
    /// workspace reads to show it. The workspace's own governance checks them as it admits them, as
    /// it does any grant.
    ///
    /// A workspace the device's daemon holds takes the share as its member's own change
    /// ([`Membership::share`]), signed with this device's key, so it leaves with the rest of what
    /// this device writes there and every other device of the workspace admits it; the session then
    /// reads it from that governance, as it reads the workspace's people. A workspace that lives
    /// only on this session has no governance to ask and no other device to tell: the session's own
    /// policy takes the grants.
    fn announce(
        &self,
        session: &DesktopHandle,
        view: Option<&Arc<WorkspaceView>>,
        tab: TabId,
        app_id: &str,
        workspace: &str,
        publisher: Option<lifetime::Publisher>,
    ) {
        let node = window_node(workspace, app_id, tab);
        let write = if let Some(source) = &self.share_source {
            let signed = GrantWrite::ThroughHost {
                workspace: workspace.to_owned(),
                app_id: app_id.to_owned(),
            };
            let answer = source.share(workspace, app_id, tab, true);
            Some((
                None,
                answer.map(move |answer| answer.map(|()| Some(signed))),
            ))
        } else if let Some((view, id)) = governing(view, workspace) {
            // This device's signer signs the change and may answer only later: the write runs off
            // the loop, and the session reads the share on the pass after it landed.
            let written = {
                let view = Arc::clone(view);
                let node = node.clone();
                off_loop(async move {
                    if let Some(publisher) = publisher {
                        return publisher
                            .publish(&view, id)
                            .await
                            .map(|lease| lease.map(|lease| GrantWrite::Page(Box::new(lease))));
                    }
                    Membership::of(&view, id)
                        .set_scoped_role(Grantee::role(Role::Viewer), node, Some(Role::Viewer))
                        .await
                        .map(|()| None)
                })
            };
            Some((Some(view), written))
        } else {
            None
        };
        if let Some((view, written)) = write {
            self.writing.borrow_mut().insert(tab, GrantWrite::Pending);
            let (writing, ended_early) = (Rc::clone(&self.writing), Rc::clone(&self.ended_early));
            self.once_landed(session, view, workspace, written, move |answer| {
                let mut writes = writing.borrow_mut();
                let cancelled = matches!(writes.remove(&tab), Some(GrantWrite::Cancelled));
                match answer {
                    Err(error) => {
                        tracing::warn!(%error, tab, "the workspace did not take the window's share");
                        if !cancelled {
                            writes.insert(tab, GrantWrite::Refused);
                        }
                        return;
                    }
                    Ok(Some(signed)) => {
                        writes.insert(tab, signed);
                    }
                    Ok(None) => {}
                }
                // A share that ended while it was being written is in the governance only now:
                // the next pass takes it out again.
                if cancelled {
                    ended_early.borrow_mut().push(tab);
                }
            });
            return;
        }
        let mut tree = session.read(Clone::clone);
        let mut changed = false;
        for held in tree
            .workspaces
            .iter_mut()
            .filter(|held| held.policy.workspace == workspace)
        {
            if !shares_window(&held.policy, tab) {
                held.policy
                    .share_with_everyone(&node, Some(Role::Viewer), &self.person);
                changed = true;
            }
        }
        if changed {
            session.replace_tree(tree);
        }
    }

    /// Take the share of the window `tab` out of the governance of the workspaces addressing the
    /// workspace it was shared with: it is not shared any more, so no device shows it. A workspace
    /// the device's daemon holds ends it in its own governance ([`Membership::unshare`]), whether
    /// or not the session still names it — a window that closed took its grants off the shell as it
    /// went — and one that lives only on this session ends it there.
    fn retract(&mut self, session: &DesktopHandle, view: Option<&Arc<WorkspaceView>>, tab: TabId) {
        // A share still on its way into a governance is not there to end yet: it ends once it
        // landed.
        let write = self.writing.borrow_mut().remove(&tab);
        match write {
            Some(GrantWrite::Pending | GrantWrite::Cancelled) => {
                self.writing.borrow_mut().insert(tab, GrantWrite::Cancelled);
                return;
            }
            Some(GrantWrite::Refused) => return,
            Some(GrantWrite::Page(lease)) => {
                let workspace = lease.workspace().to_owned();
                if let Some((view, id)) = governing(view, &workspace) {
                    let signing = Arc::clone(view);
                    let written = off_loop(async move { lease.end(&signing, id).await });
                    self.once_landed(session, Some(view), &workspace, written, move |answer| {
                        if let Err(error) = answer {
                            tracing::warn!(%error, tab, "the workspace did not end the page grant");
                        }
                    });
                }
                return;
            }
            Some(GrantWrite::ThroughHost { workspace, app_id }) => {
                if let Some(source) = &self.share_source {
                    // The app is part of the node the host signed. Preserve it even if the
                    // window closed or Stop landed while that grant was still being written.
                    let written = source.share(&workspace, &app_id, tab, false);
                    self.once_landed(session, None, &workspace, written, move |answer| {
                        if let Err(error) = answer {
                            tracing::warn!(%error, tab, "the host did not end the window's share");
                        }
                    });
                }
                return;
            }
            None if self.share_source.is_some() => return,
            None => {}
        }
        let shares = |policy: &tilo_action_policy::WorkspacePolicy| shares_window(policy, tab);
        let mut ended = false;
        let workspaces: Vec<String> = session.read(|tree| {
            tree.workspaces
                .iter()
                .map(|held| held.policy.workspace.clone())
                .collect()
        });
        for workspace in &workspaces {
            let Some((view, id)) = governing(view, workspace) else {
                continue;
            };
            let Some(scope) = view.policy(workspace).ok().and_then(|policy| {
                policy
                    .everyone
                    .iter()
                    .map(|entry| entry.scope.clone())
                    .find(|scope| window_of_node(scope).is_some_and(|(_, shared)| shared == tab))
            }) else {
                continue;
            };
            let written = {
                let view = Arc::clone(view);
                off_loop(async move {
                    Membership::of(&view, id)
                        .set_scoped_role(Grantee::role(Role::Viewer), scope, None)
                        .await
                })
            };
            self.once_landed(session, Some(view), workspace, written, move |answer| {
                if let Err(error) = answer {
                    tracing::warn!(%error, tab, "the workspace did not end the window's share");
                }
            });
            ended = true;
        }
        let on_shell = |workspace: &tilo_desktop_model::Workspace| {
            shares(&workspace.policy) && governing(view, &workspace.policy.workspace).is_none()
        };
        if session.read(|tree| tree.workspaces.iter().any(on_shell)) {
            let mut tree = session.read(Clone::clone);
            for workspace in tree
                .workspaces
                .iter_mut()
                .filter(|workspace| on_shell(workspace))
            {
                workspace.end_window_shares(tab);
            }
            session.replace_tree(tree);
            ended = true;
        }
        if ended {
            self.changed();
        }
    }

    /// A workspace grant makes a window available. A watch of a web page is a choice on this
    /// device alone, for this grant. Revoking the grant removes any such watch and its tile.
    fn follow_governance(
        &mut self,
        session: &DesktopHandle,
        sync: &Client,
        view: Option<&Arc<WorkspaceView>>,
        now: Instant,
    ) {
        let mut tree = session.read(Clone::clone);
        let shared = self.shared_in(&tree, sync, view, now);
        // The live protocol names a window by its tab. Two workspaces claiming the same
        // tab are ambiguous, so neither inherits a watch or a decoded frame.
        let mut live = BTreeMap::new();
        for grant in &shared {
            live.entry(grant.tab)
                .and_modify(|held| *held = None)
                .or_insert(Some(grant));
        }
        let mut changed = self.take_ended(session, &mut tree, &live);
        for shared in live.values().copied().flatten() {
            changed |= self.show_shared(session, &mut tree, shared, now);
        }
        if changed {
            session.replace_tree(tree);
        }
    }

    /// The windows another device shares in `tree` 's workspaces, as their governance names them.
    fn shared_in(
        &mut self,
        tree: &Layout,
        sync: &Client,
        view: Option<&Arc<WorkspaceView>>,
        now: Instant,
    ) -> Vec<Shared> {
        let mut shared = Vec::new();
        for held in &tree.workspaces {
            if held.policy.everyone.is_empty() {
                continue;
            }
            let workspace = held.policy.workspace.clone();
            let devices = sync.workspace_devices(&workspace);
            let heard = || {
                devices
                    .iter()
                    .map(|(device, _)| hex::encode(device.as_bytes()))
                    .chain(std::iter::once(hex::encode(sync.publisher().as_bytes())))
            };
            let mut owners = device_salts_of(heard());
            // A device hosts the windows it minted whether or not it said anything of itself
            // here: the workspace's governance admits it, and that is who a share's host is read
            // from when the devices heard do not name one.
            if shares_of_unheard(&held.policy, &owners) {
                let admitted = self.admitted_to(view, &workspace, now);
                owners = device_salts_of(heard().chain(admitted.iter().map(hex::encode)));
            }
            for (tab, share) in window_shares(&held.policy, &owners) {
                if peer_salt_of(tab) == self.salt {
                    // This device's own window: it streams from here, and shows no tab of itself.
                    continue;
                }
                if !may_watch(
                    &held.policy,
                    &self.person,
                    &share.app_id,
                    tab,
                    tilo_clock::unix_now(),
                ) {
                    continue;
                }
                let Some(host) = device_key(&share.host) else {
                    continue;
                };
                // A member may have lost their right to publish since the grant arrived.
                // Drop the offer and any active watch in this pass, including the last frame.
                if !allowed_on_device(tree, sync, view, &workspace, host, |policy, person| {
                    share.published_by(policy, person)
                }) {
                    continue;
                }
                let host_label = devices
                    .iter()
                    .find(|(device, _)| *device == host)
                    .map(|(_, label)| label.clone())
                    .unwrap_or_default();
                shared.push(Shared {
                    tab,
                    app_id: share.app_id,
                    host,
                    sharer: share.sharer,
                    workspace: workspace.clone(),
                    host_label,
                });
            }
        }
        shared
    }

    /// The devices `workspace` 's governance admits, read again once what was read is older than a
    /// view's ask: none for a session that holds no workspaces, or a workspace it cannot read.
    fn admitted_to(
        &mut self,
        view: Option<&Arc<WorkspaceView>>,
        workspace: &str,
        now: Instant,
    ) -> Vec<[u8; 32]> {
        if let Some((read_at, devices)) = self.admitted.get(workspace)
            && now.duration_since(*read_at) < self.view.again
        {
            return devices.clone();
        }
        // The access roster omits devices that keep the workspace. The signed
        // member list also binds a keeper's live, unrevoked certificate to its
        // person. Use the same mapping as the web receiver, including on a
        // device that has not heard the other person's presence yet.
        let devices = match view.map(|view| view.members(workspace)) {
            Some(Ok(members)) => members
                .members
                .iter()
                .filter(|member| !member.removed && member.id.person_id().is_some())
                .filter_map(|member| members.devices.get(&member.id))
                .flatten()
                .copied()
                .collect(),
            Some(Err(error)) => {
                // Said once while it stays so: the reads that follow would say the same.
                if self
                    .admitted
                    .get(workspace)
                    .is_none_or(|(_, known)| !known.is_empty())
                {
                    tracing::warn!(
                        %error,
                        workspace,
                        "the devices the workspace admits cannot be read"
                    );
                }
                Vec::new()
            }
            None => Vec::new(),
        };
        self.admitted
            .insert(workspace.to_owned(), (now, devices.clone()));
        devices
    }

    /// Take the tabs of shares the governance no longer names out of `tree`,
    /// with the watches they were asked for: what ended is shown nowhere.
    fn take_ended(
        &mut self,
        session: &DesktopHandle,
        tree: &mut Layout,
        live: &BTreeMap<TabId, Option<&Shared>>,
    ) -> bool {
        let ended: Vec<TabId> = self
            .share
            .iter()
            .filter_map(|(&tab, offer)| {
                let same = live.get(&tab).copied().flatten().is_some_and(|current| {
                    current.workspace == offer.workspace
                        && current.host == offer.host
                        && current.app_id == offer.app_id
                        && current.sharer == offer.sharer
                });
                (!same).then_some(tab)
            })
            .collect();
        let mut changed = false;
        let mut made_strips = Vec::new();
        for tab in ended {
            let Some(share) = self.share.remove(&tab) else {
                continue;
            };
            if let Some(watch) = self.watching.remove(&(share.workspace.clone(), tab)) {
                self.withdrawals.insert((share.workspace, watch.host));
            }
            // The tab this share put on the shell goes with it, and nothing else does: what the
            // session lists under the sharer's id is this device's own view of the window, or the
            // window itself where it runs only on its host, and goes on running when its share
            // ends.
            let place = share.shown_in;
            if placed_for_share(tree, tab, place) {
                self.end_tab(session, tab, WhyEnded::TabGone);
                changed |= tree.remove_tab(place).is_some();
                if share.strip {
                    made_strips.push(StripId(place));
                }
            } else {
                self.end_tab(session, tab, WhyEnded::SenderStopped);
                self.changed();
            }
        }
        for strip in made_strips {
            changed |= tree.remove_empty_strip(strip);
        }
        changed
    }

    /// Offer the window `shared` names in a tab of `tree`. The tab is the one the session shows
    /// the window in already as one running on its host, and otherwise a new one at the end
    /// of its workspace's last strip:
    /// under its sharer's id where this session holds nothing under it, and under an id this device
    /// mints where the session lists the window as this device's own view of it. That view is what
    /// this device opened, and stays as it is; the shared window is what runs on the sharer's
    /// device, and stands beside it. Answers whether `tree` changed.
    fn show_shared(
        &mut self,
        session: &DesktopHandle,
        tree: &mut Layout,
        shared: &Shared,
        now: Instant,
    ) -> bool {
        let (tab, host, workspace) = (shared.tab, shared.host, shared.workspace.clone());
        let state = self.share.get(&tab).map(|share| share.shown_in);
        let as_page = self.share.get(&tab).is_some_and(|offer| offer.as_page)
            || self.page_window(&shared.app_id);
        let mut changed = false;
        if state.is_none_or(|place| !hosted_for(tree, place, shared)) {
            let claimed: BTreeSet<TabId> =
                self.share.values().map(|share| share.shown_in).collect();
            let held = tree
                .workspaces
                .iter()
                .any(|held| held.policy.workspace == workspace);
            let placed = match hosted_tab_of(tree, shared, self.salt, &claimed) {
                Some(place) => Some((place, false)),
                None if held => {
                    // The place this share stood in was one this device minted, and it is gone from
                    // the shell: a whole-tree replacement — the workspace's layout folded over the
                    // shell — took it along with what the workspace does not hold. Put the same
                    // place back where it stood, so the stream that pictures the window goes on in
                    // the tile it was decoded in, rather than starting over under a new id.
                    let kept = state
                        .filter(|place| peer_salt_of(*place) == self.salt && !shown(tree, *place));
                    let place = match kept {
                        Some(place) => place,
                        None if shown(tree, tab) => session.mint_id(),
                        None => tab,
                    };
                    changed = true;
                    Some((place, add_hosted_tab(tree, shared, place)))
                }
                None => None,
            };
            if let Some((shown_in, strip)) = placed {
                if state.is_some_and(|before| before != shown_in) {
                    // The tab that pictured it shows something else now: its stream is shown
                    // again where the window stands.
                    self.unmount(session, tab);
                }
                self.share.insert(
                    tab,
                    OthersShare {
                        workspace: workspace.clone(),
                        host,
                        app_id: shared.app_id.clone(),
                        sharer: shared.sharer.clone(),
                        as_page,
                        shown_in,
                        strip,
                    },
                );
                self.changed();
            }
        }
        // A new picture share starts as before. Leaving it lasts until a new grant, just as
        // leaving a live page does. A page is never subscribed by the grant alone.
        if state.is_none()
            && !as_page
            && self.share.contains_key(&tab)
            && let std::collections::btree_map::Entry::Vacant(seat) =
                self.watching.entry((workspace, tab))
        {
            seat.insert(Watched {
                host,
                explicit: false,
                last_page: None,
                asked_at: now.checked_sub(self.view.again).unwrap_or(now),
            });
            self.changed();
        }
        changed
    }

    /// Start the shares that can start now, and keep those that cannot waiting with why.
    fn start_waiting(
        &mut self,
        compositor: &mut Compositor,
        session: &DesktopHandle,
        tree: &Layout,
        sync: &Client,
        view: Option<&Arc<WorkspaceView>>,
        now: Instant,
    ) {
        if self.starting.is_empty() {
            return;
        }
        let shareable: Vec<String> = compositor
            .shareable_windows()
            .into_iter()
            .map(|(identifier, _, _)| identifier)
            .collect();
        for mut start in std::mem::take(&mut self.starting) {
            if !shareable.contains(&start.window) {
                // The window closed before it could be shared: the workspace stops naming it as
                // shared.
                tracing::debug!(
                    window = %start.window,
                    "a window to share is gone before its share started"
                );
                self.retract(session, view, start.tab);
                continue;
            }
            if sync.workspace_of(&start.workspace).is_none() {
                t("session-window-share-workspace-left").clone_into(&mut start.waiting_for);
                self.starting.push(start);
                continue;
            }
            if let Some(reason) = self.grant_wait(tree, &start) {
                let waiting_for = t(reason);
                if start.waiting_for != waiting_for {
                    start.waiting_for = waiting_for;
                    self.changed();
                }
                self.starting.push(start);
                continue;
            }
            // A window whose app draws its page hands that page over and never a picture of it:
            // until the page is offered its share waits for it ([`paged`]).
            if start.page {
                self.wait_for_page(start);
                continue;
            }
            match self.begin_share(compositor, sync, &start, now) {
                Ok(hosted) => {
                    self.hosted.insert(start.tab, hosted);
                    self.changed();
                }
                Err(waiting_for) => {
                    start.waiting_for = waiting_for;
                    self.starting.push(start);
                }
            }
        }
    }

    /// Capture and start the stream of one waiting window, or say why it must keep waiting.
    fn begin_share(
        &self,
        compositor: &mut Compositor,
        sync: &Client,
        start: &Starting,
        now: Instant,
    ) -> Result<Hosted, String> {
        let picture = compositor
            .read_back(&Target::window(start.window.clone()))
            .map_err(|error| error.to_string())?;
        let receivers = self.receivers_for(start.tab);
        let share = SharedFlatpakSession::start_negotiated(
            sync.peer(),
            start.app_id.clone(),
            start.tab,
            picture.width,
            picture.height,
            &FlatpakShareConfig::default(),
            &receivers,
        )
        .map(Arc::new)
        .inspect_err(|error| {
            tracing::warn!(
                window = %start.window,
                %error,
                "a window cannot be shared"
            );
        })
        .map_err(|error| error.to_string())?;
        if let Some(wake) = &self.wake
            && let Err(error) = share.encode_in_background(Arc::clone(wake))
        {
            tracing::warn!(%error, "a share encodes on the session's loop");
        }
        share.deposit_captured_rgba(picture.rgba);
        Ok(Hosted {
            window: start.window.clone(),
            app_id: start.app_id.clone(),
            workspace: start.workspace.clone(),
            share,
            shown: false,
            open: self.share_by_default,
            captured_at: Some(now),
            receivers,
            controlled: start.controlled.clone(),
        })
    }

    /// What the members viewing `tab` decode: a stream is encoded in a codec every one of them
    /// takes, no larger than the smallest hardware decoder allows.
    fn receivers_for(&self, tab: TabId) -> Vec<CodecCapabilities> {
        self.asked
            .iter()
            .filter(|((asking, _), _)| *asking == tab)
            .map(|(_, asked)| {
                let limits = decode_limits(&asked.decode);
                CodecCapabilities {
                    hardware_decode: asked
                        .decode
                        .iter()
                        .filter_map(|limit| StreamCodec::from_wire_label(&limit.codec))
                        .collect(),
                    software_decode: CodecCapabilities::parse_labels(&asked.software),
                    hardware_decode_max: limits,
                    ..CodecCapabilities::default()
                }
            })
            .collect()
    }

    /// Encode the shares whose viewers' decoders changed again, so their stream stays one every
    /// viewer takes.
    fn renegotiate(&mut self) {
        if self.renegotiate.is_empty() {
            return;
        }
        let due: Vec<TabId> = std::mem::take(&mut self.renegotiate)
            .into_iter()
            .filter(|tab| self.hosted.contains_key(tab))
            .collect();
        for tab in due {
            let receivers = self.receivers_for(tab);
            let Some(hosted) = self.hosted.get_mut(&tab) else {
                continue;
            };
            // A member that came or went with the decoders the others have changes nothing about
            // the stream: it goes on as it is for the members viewing it, and a member that came
            // starts at the keyframe its live session asks for.
            if decode_alike(&hosted.receivers, &receivers) {
                hosted.receivers = receivers;
                continue;
            }
            self.restart(tab);
        }
    }

    /// End the shares whose window closed, and the ones whose workspace this session no longer
    /// takes part in.
    fn end_gone(
        &mut self,
        compositor: &mut Compositor,
        session: &DesktopHandle,
        sync: &Client,
        view: Option<&Arc<WorkspaceView>>,
    ) {
        if self.hosted.is_empty() && self.pages.is_empty() {
            return;
        }
        let shareable: Vec<String> = compositor
            .shareable_windows()
            .into_iter()
            .map(|(identifier, _, _)| identifier)
            .collect();
        let gone: Vec<TabId> = self
            .hosted
            .iter()
            .filter(|(_, hosted)| {
                !shareable.contains(&hosted.window)
                    || sync.workspace_of(&hosted.workspace).is_none()
            })
            .map(|(tab, _)| *tab)
            .collect();
        // A page's share ends with its window the same way, and its viewers are told so.
        let poured: Vec<TabId> = self
            .pages
            .iter()
            .filter(|(_, page)| {
                !shareable.contains(&page.window) || sync.workspace_of(&page.workspace).is_none()
            })
            .map(|(tab, _)| *tab)
            .collect();
        for tab in gone.into_iter().chain(poured) {
            if let Some(hosted) = self.hosted.remove(&tab) {
                self.end(&hosted.workspace, tab, sync);
            }
            if let Some(page) = self.pages.remove(&tab) {
                Self::end_page(&page, sync);
            }
            // The window is gone, or the workspace it was shared with is: it stops naming it.
            self.retract(session, view, tab);
            self.asked.retain(|(asking, _), _| *asking != tab);
            self.close_seats(compositor, tab, None);
            self.changed();
        }
    }

    /// End every share: the session takes part in no live session.
    fn end_all(
        &mut self,
        _compositor: &mut Compositor,
        session: &DesktopHandle,
        sync: Option<&Client>,
        view: Option<&Arc<WorkspaceView>>,
    ) {
        let hosted = std::mem::take(&mut self.hosted);
        for (tab, share) in hosted {
            if let Some(sync) = sync {
                self.end(&share.workspace, tab, sync);
            }
            self.retract(session, view, tab);
        }
        let pages = std::mem::take(&mut self.pages);
        for (tab, page) in pages {
            if let Some(sync) = sync {
                Self::end_page(&page, sync);
            }
            self.retract(session, view, tab);
        }
        self.shown_tracks.clear();
        for start in std::mem::take(&mut self.starting) {
            self.retract(session, view, start.tab);
        }
        self.asked.clear();
        self.watching.clear();
        self.withdrawals.clear();
        for ((peer, surface), stream) in std::mem::take(&mut self.received) {
            if stream.shown {
                session.end_peer_surface(peer, surface, WhyEnded::LeftWorkspace);
            }
        }
        self.renegotiate.clear();
        self.end_listed_shares(session);
    }

    /// Take away every window this session showed because a workspace's governance said a member
    /// shared it: without the live session no stream of it comes, and the governance that named it is gone
    /// with it.
    fn end_listed_shares(&mut self, session: &DesktopHandle) {
        let share = std::mem::take(&mut self.share);
        if share.is_empty() {
            return;
        }
        let mut tree = session.read(Clone::clone);
        let mut changed = false;
        let mut made_strips = Vec::new();
        for (tab, entry) in share {
            self.watching
                .retain(|(workspace, watched), _| *watched != tab || *workspace != entry.workspace);
            self.end_tab(session, tab, WhyEnded::TabGone);
            // Only the tab this share put on the shell goes: the session's own view of the window
            // stays, and so does a window the workspace's layout lists as running on its host.
            let place = entry.shown_in;
            if placed_for_share(&tree, tab, place) {
                changed |= tree.remove_tab(place).is_some();
                if entry.strip {
                    made_strips.push(StripId(place));
                }
            }
        }
        for strip in made_strips {
            changed |= tree.remove_empty_strip(strip);
        }
        if changed {
            session.replace_tree(tree);
        }
        self.changed();
    }

    /// Tell the members that said they view the window of `tab` that its share ended,
    /// so each lets its tile go rather than waiting on pictures that stopped. A member that shows
    /// it because the workspace's governance names it learns it from the governance too.
    fn end(&self, workspace: &str, tab: TabId, sync: &Client) {
        let ended: Vec<Said> = self
            .asked
            .iter()
            .filter(|((asking, _), _)| *asking == tab)
            .map(|(_, asked)| Said {
                to: *asked.device.as_bytes(),
                control: Control::Ended { tab },
            })
            .collect();
        sync.say(workspace, &ended);
    }

    /// Take what the live session carried in: a member's ask to view this device's windows, their input,
    /// their stream of a window this device shows.
    fn take_received(
        &mut self,
        compositor: &mut Compositor,
        session: &DesktopHandle,
        sync: &Client,
        view: Option<&Arc<WorkspaceView>>,
        pages: &Rc<RefCell<crate::page_track::PageTracks>>,
    ) {
        let arrivals = sync.take_share_objects();
        if arrivals.is_empty() {
            return;
        }
        let mut changed = false;
        for (workspace, heard) in arrivals {
            let Ok(publisher) = EndpointId::from_bytes(&heard.sender) else {
                continue;
            };
            let Some(Said { control, to }) = Said::decode(&heard.body) else {
                continue;
            };
            if to != *sync.publisher().as_bytes() {
                continue;
            }
            // Someone else's speaker is one of the workspace's, by a handle: what a stream came
            // from and what its input names are the same member.
            let from = neighbour_wire::peer_handle(publisher.as_bytes());
            match control {
                // Who asks and whose input it is is the device whose key sealed it, whatever the
                // control says of itself.
                Control::View {
                    views,
                    hardware,
                    software,
                } => {
                    changed |= self.note_views(
                        sync,
                        (from, publisher),
                        &workspace,
                        &views,
                        (&hardware, &software),
                    );
                }
                Control::Input { tab, event } => {
                    let Some(host) = self.hosted.get(&tab).filter(|h| h.workspace == workspace)
                    else {
                        continue;
                    };
                    let app = host.app_id.clone();
                    if self.asked.get(&(tab, from)).is_some_and(|asked| {
                        asked.device == publisher && asked.at.elapsed() <= self.view.expiry
                    }) && session.read(|tree| {
                        !withheld(session, tree, tab, &app)
                            && self.can_publish(tree, &workspace)
                            && self.still_picture_input(tree, &pages.borrow(), tab, &app)
                            && allowed_on_device(
                                tree,
                                sync,
                                view,
                                &workspace,
                                publisher,
                                may_publish,
                            )
                    }) {
                        self.apply_input(compositor, from, publisher, tab, &event);
                    }
                }
                Control::Keyframe { tab, seq } => {
                    if let Some(hosted) = self.hosted.get(&tab)
                        && hosted.workspace == workspace
                    {
                        hosted.share.request_keyframe(seq, Instant::now());
                    } else if self.pages.get(&tab).is_some_and(|page| {
                        page.workspace == workspace
                            && page.announced.get(&from) == Some(&publisher)
                            && session.read(|tree| page.allows(tree, sync, view, publisher))
                    }) {
                        // A delta could not be applied. The same single outstanding request
                        // and retry deadline serve a lost page and a new viewer.
                        pages.borrow_mut().lost(tab);
                    }
                }
                Control::Page { .. } => {
                    if !session.read(|tree| {
                        allowed_on_device(tree, sync, view, &workspace, publisher, may_publish)
                    }) {
                        tracing::debug!(
                            workspace,
                            device = %publisher,
                            "a member the workspace narrows to reading shares no window"
                        );
                        continue;
                    }
                    self.page_announced(session, sync, publisher, &workspace, &control);
                }
                Control::Ended { tab } => {
                    if self.share.get(&tab).is_some_and(|offer| {
                        offer.as_page && offer.workspace == workspace && offer.host == publisher
                    }) {
                        // A page that is still starting has no stream to end, but the viewer's
                        // request must end with this grant too.
                        self.unwatch(session, tab, &workspace);
                    } else if let Some(held) = self.received.get(&(from, tab))
                        && held.host == publisher
                        && held.workspace == workspace
                    {
                        self.end_tab(session, tab, WhyEnded::SenderStopped);
                        changed = true;
                    }
                }
            }
        }
        if changed {
            self.changed();
        }
    }

    /// Show the windows of other members this device shows, and let go of the ones that left the
    /// session.
    ///
    /// A shared window travels the workspace's live session, one track per window: its pictures
    /// (`tilo-video/1`) or, for a window whose app draws its page, its page (`tilo-page/1`,
    /// announced by its host). This device asks for exactly the tracks of the windows the session
    /// holds and watches, and the live session tells the hosting device to publish those, and only those,
    /// while it does. A picture's keyframe makes or remakes the tile it is decoded in; a page is
    /// drawn into the tile its announcement made ([`crate::page_track`]).
    fn follow_windows(&mut self, session: &DesktopHandle, sync: &Client) {
        let tree = session.read(Clone::clone);
        let wanted = tracks_to_show(
            &self.received,
            &self.watching,
            |tab| shown(&tree, self.pictured_in(tab)),
            |tab| self.share.get(&tab).is_some_and(|offer| offer.as_page),
        );
        if wanted != self.shown_tracks || !wanted.is_empty() {
            let live_sessions = crate::calls::live_sessions_of(sync);
            for (workspace, hosts) in &wanted {
                let Some(live_session) = live_sessions.get(workspace) else {
                    continue;
                };
                for (host, tracks) in hosts {
                    let tracks: Vec<Track> = tracks.iter().copied().collect();
                    sync.show_tracks(live_session.as_ref(), *host.as_bytes(), &tracks);
                }
            }
            // A device whose windows this session showed and no longer does stops publishing them.
            for (workspace, hosts) in &self.shown_tracks {
                let Some(live_session) = live_sessions.get(workspace) else {
                    continue;
                };
                for host in hosts.keys() {
                    if wanted
                        .get(workspace)
                        .is_none_or(|showing| !showing.contains_key(host))
                    {
                        sync.show_tracks(live_session.as_ref(), *host.as_bytes(), &[]);
                    }
                }
            }
            self.shown_tracks = wanted;
        }
        for (workspace, heard) in sync.take_window_objects() {
            let Ok(from) = EndpointId::from_bytes(&heard.sender) else {
                continue;
            };
            match heard.track {
                Track::Page(tab) => self.page_heard(session, &workspace, from, tab, &heard.body),
                Track::Window(tab, _) => {
                    self.picture_heard(session, &workspace, from, tab, &heard.body);
                }
                _ => {}
            }
        }
    }

    /// One picture of the window `tab` the device `from` shares in `workspace` : decoded in its
    /// tile, which its keyframe makes the first time and again when the stream starts over at
    /// another size, codec or colour.
    fn picture_heard(
        &mut self,
        session: &DesktopHandle,
        workspace: &str,
        from: EndpointId,
        tab: TabId,
        body: &[u8],
    ) {
        if self
            .watching
            .get(&(workspace.to_owned(), tab))
            .is_none_or(|watched| watched.host != from)
        {
            return;
        }
        let Ok(object) = tilo_failure::ignored!(
            "the live session opened only what its relay validated as a picture",
            VideoObject::decode(body)
        ) else {
            return;
        };
        let peer = neighbour_wire::peer_handle(from.as_bytes());
        let key = (peer, tab);
        // A window announced as its page takes no pictures: one sent before the page took its
        // share over, and carried here after, draws nothing over the page.
        if self.share.get(&tab).is_some_and(|offer| offer.as_page)
            || self.received.get(&key).is_some_and(|stream| stream.page)
        {
            return;
        }
        if object.keyframe {
            let place = self.pictured_in(tab);
            let start = session.read(|tree| picture_start(tree, peer, (tab, place), &object));
            let Some(start) = start else {
                tracing::debug!(tab, codec = ?object.codec, "a shared window's codec is not decoded here");
                return;
            };
            let same = self.received.get(&key).is_some_and(|stream| {
                let held = &stream.start;
                (held.codec.as_str(), held.width, held.height, held.bit_depth)
                    == (
                        start.codec.as_str(),
                        start.width,
                        start.height,
                        start.bit_depth,
                    )
            });
            if !same {
                if self
                    .received
                    .remove(&key)
                    .is_some_and(|stream| stream.shown)
                {
                    session.end_peer_surface(peer, tab, WhyEnded::Restarted);
                }
                let shown = session.show_peer_surface(&start).is_some();
                self.received.insert(
                    key,
                    Received {
                        tab,
                        host: from,
                        workspace: workspace.to_owned(),
                        shown,
                        start,
                        page: false,
                        pictured: false,
                        awaited: page::Awaited::Nothing,
                    },
                );
                self.changed();
            }
        }
        if self.received.contains_key(&key) {
            session.peer_surface_picture(peer, tab, object.sequence, &object.payload);
        }
    }

    /// Share the windows a session that exists only to be seen runs: a hosted browser environment
    /// nobody works at shares its windows with the workspace's members the moment they open, since
    /// the whole point of it is that they watch and drive it.
    fn share_environment_windows(&mut self, compositor: &Compositor, tree: &Layout) {
        if !self.share_by_default {
            return;
        }
        let Some(workspace) = tree
            .workspaces
            .iter()
            .map(|held| held.policy.workspace.clone())
            .find(|workspace| !workspace.is_empty())
        else {
            return;
        };
        // Several windows may belong to the same app. Only the tab's own surface
        // can identify its window, including when one of those windows is private.
        for shown in tree.tabs() {
            let TileContent::Foreign { app_id, surface_id } = &shown.tile else {
                continue;
            };
            let tab = shown.id;
            if self.hosted.contains_key(&tab)
                || self.pages.contains_key(&tab)
                || self.starting.iter().any(|start| start.tab == tab)
            {
                continue;
            }
            let Some(window) = compositor.shareable_window_of(*surface_id) else {
                continue;
            };
            self.queue(ShareCommand::Share {
                window,
                tab,
                app_id: app_id.clone(),
                workspace: workspace.clone(),
            });
        }
    }

    /// Show every stream whose window the session holds a tab for now, so its tile decodes it there: a
    /// stream that reached this device before the tab was made has waited for one.
    fn show_streams(&mut self, session: &DesktopHandle) {
        let share = &self.share;
        for ((peer, surface), stream) in &mut self.received {
            if stream.shown {
                continue;
            }
            // The tab that pictures the window may have been made, or made anew, since the stream
            // was announced.
            if let Some(share) = share.get(&stream.tab) {
                stream.start.tab = share.shown_in;
            }
            if session.show_peer_surface(&stream.start).is_some() {
                stream.shown = true;
            } else {
                tracing::debug!(
                    peer,
                    surface,
                    tab = stream.tab,
                    "a shared window waits for the tab it is shown in"
                );
            }
        }
    }

    /// Send back what the tiles ask of the devices that share their windows: a viewer's pointer and
    /// keys, and the keyframe request of a stream that lost a unit.
    fn send_outgoing(&self, session: &DesktopHandle, sync: &Client) {
        for control in session.take_peer_outgoing() {
            let surface = match &control {
                Control::Input { tab, .. } | Control::Keyframe { tab, .. } => *tab,
                _ => continue,
            };
            let Some(stream) = self
                .received
                .values()
                .find(|stream| stream.start.surface == surface)
            else {
                continue;
            };
            // Where the stream came from is where its input goes: the device hosting the window,
            // on its workspace's live session.
            let said = Said {
                to: *stream.host.as_bytes(),
                control,
            };
            sync.say(&stream.workspace, &[said]);
        }
    }

    /// The tab of this session that pictures the window its sharer shows in `tab`: the one the
    /// workspace's governance had it shown in, and `tab` itself for a window watched by hand.
    fn pictured_in(&self, tab: TabId) -> TabId {
        self.share.get(&tab).map_or(tab, |share| share.shown_in)
    }

    /// The tab a window's sharer shows it in, for the window this session pictures in `tab`.
    fn shared_as(&self, tab: TabId) -> TabId {
        self.share
            .iter()
            .find(|(_, share)| share.shown_in == tab)
            .map_or(tab, |(shared, _)| *shared)
    }

    /// The tile of the window its sharer shows in `tab` leaves the tab it stood in, which shows
    /// something else now: its stream is shown again where the session pictures the window
    /// ([`Self::show_streams`]).
    fn unmount(&mut self, session: &DesktopHandle, tab: TabId) {
        for ((peer, surface), stream) in &mut self.received {
            if stream.tab == tab && stream.shown {
                session.end_peer_surface(*peer, *surface, WhyEnded::TabGone);
                stream.shown = false;
            }
        }
    }

    /// The tile of the stream shown in `tab` goes, and its window's tab shows what this desktop
    /// holds for it again.
    fn end_tab(&mut self, session: &DesktopHandle, tab: TabId, why: WhyEnded) {
        let Some(key) = self
            .received
            .iter()
            .find(|(_, stream)| stream.tab == tab)
            .map(|(key, _)| *key)
        else {
            return;
        };
        self.received.remove(&key);
        session.end_peer_surface(key.0, key.1, why);
    }

    /// A member `peer` of `workspace` said which of this device's windows it shows: it views those,
    /// read only until the person lets it control them, and stops viewing the ones it no longer
    /// names.
    fn note_views(
        &mut self,
        sync: &Client,
        (peer, device): (PeerId, EndpointId),
        workspace: &str,
        views: &[View],
        (decode, software): (&[DecodeLimit], &[String]),
    ) -> bool {
        // The live session opened only what the share profile bounds; a window of no size is
        // nothing to stream.
        if views.iter().any(|view| view.width == 0 || view.height == 0) {
            return false;
        }
        let now = Instant::now();
        let mut changed = false;
        let name = viewer::name_of(sync, workspace, device);
        let named: HashSet<TabId> = views
            .iter()
            .map(|view| view.tab)
            .filter(|tab| self.shared_in_workspace(*tab, workspace))
            .collect();
        for tab in &named {
            if let Some(asked) = self.asked.get_mut(&(*tab, peer)) {
                asked.at = now;
                asked.device = device;
                asked.renewed = true;
                if asked.decode != decode || asked.software != software {
                    asked.decode = decode.to_vec();
                    asked.software = software.to_vec();
                    changed = true;
                }
                // What names it may be heard after it first asked.
                if asked.name != name {
                    asked.name.clone_from(&name);
                    changed = true;
                }
            } else {
                self.asked.insert(
                    (*tab, peer),
                    Asked {
                        device,
                        at: now,
                        renewed: true,
                        decode: decode.to_vec(),
                        software: software.to_vec(),
                        name: name.clone(),
                    },
                );
                changed = true;
            }
        }
        // A View replaces only this device's asks in this workspace. A shortened list (or an
        // empty one) is a deliberate departure, so remove page viewers immediately too.
        let left: Vec<TabId> = self
            .asked
            .iter()
            .filter_map(|(&(tab, viewer), asked)| {
                (viewer == peer
                    && asked.device == device
                    && !named.contains(&tab)
                    && self.shared_in_workspace(tab, workspace))
                .then_some(tab)
            })
            .collect();
        for tab in left {
            self.asked.remove(&(tab, peer));
            // The viewer already dropped this page. A later Ended could race a new watch.
            if let Some(page) = self.pages.get_mut(&tab) {
                page.announced.remove(&peer);
            }
            changed = true;
        }
        // A viewer that came or whose decoders changed has its stream encoded for what it takes.
        for tab in &named {
            if self
                .hosted
                .get(tab)
                .is_some_and(|hosted| hosted.receivers != self.receivers_for(*tab))
            {
                self.renegotiate.insert(*tab);
            }
        }
        // Each share streams to exactly the members that named it, and to no one else.
        for (tab, hosted) in &self.hosted {
            let desired: HashSet<PeerId> = self
                .asked
                .keys()
                .filter(|(asking, _)| asking == tab)
                .map(|(_, viewing)| *viewing)
                .collect();
            let before = hosted.share.viewer_ids();
            let read_only: HashSet<PeerId> = desired
                .iter()
                .copied()
                .filter(|peer| {
                    !self
                        .asked
                        .get(&(*tab, *peer))
                        .is_some_and(|asked| hosted.controlled.contains(&asked.device))
                })
                .collect();
            hosted.share.sync_viewers_read_only(&desired, &read_only);
            changed |= before != hosted.share.viewer_ids();
        }
        changed
    }

    fn shared_in_workspace(&self, tab: TabId, workspace: &str) -> bool {
        self.hosted
            .get(&tab)
            .is_some_and(|host| host.workspace == workspace)
            || self
                .pages
                .get(&tab)
                .is_some_and(|page| page.workspace == workspace)
            || self
                .starting
                .iter()
                .any(|start| start.tab == tab && start.page && start.workspace == workspace)
    }

    /// A member's input for the window of `surface` : it reaches the window only while that member
    /// views it, the share lets the member control it and the compositor's firewall lets remote
    /// input through at all.
    fn apply_input(
        &mut self,
        compositor: &mut Compositor,
        peer: PeerId,
        device: EndpointId,
        surface: SurfaceId,
        event: &SharedInput,
    ) {
        // A member acts in the window while it views it: one that stopped viewing is no longer
        // among the viewers this device names, and reaches nothing. Who acts is the endpoint its
        // ask was authenticated as, not the handle alone: another device whose key folds to the
        // same handle is no viewer, and one the person let control it is that endpoint. A
        // viewer's pointer is in the pixels of the pictures it is sent, which a viewer's decoder
        // may have made smaller than the window.
        let Some((window, size)) = self.hosted.get(&surface).and_then(|hosted| {
            may_act(
                &self.asked,
                hosted.open,
                &hosted.controlled,
                peer,
                device,
                surface,
            )
            .then(|| {
                let picture = hosted.share.picture();
                (hosted.window.clone(), (picture.width, picture.height))
            })
        }) else {
            return;
        };
        // The person's cut, their own hand on this machine, and a locked session hold a viewer back
        // like any input from another device.
        if let Some(refusal) = compositor.remote_input_refusal() {
            tracing::debug!(refusal, peer, "remote input refused");
            return;
        }
        let Some(seat) = self.seat_for(compositor, peer, surface, &window) else {
            return;
        };
        let delivered = match event {
            SharedInput::PointerMotion { x, y } => {
                match remote_point(compositor, &window, size, *x, *y) {
                    Some((x, y)) => compositor
                        .seat_input(seat, &InputEvent::PointerMotion { x, y })
                        .map(drop),
                    None => Ok(()),
                }
            }
            SharedInput::PointerButton { button, pressed } => compositor
                .seat_input(
                    seat,
                    &InputEvent::PointerButton {
                        button: *button,
                        pressed: *pressed,
                    },
                )
                .map(drop),
            SharedInput::PointerAxis { dx, dy } => compositor
                .seat_input(seat, &InputEvent::PointerAxis(Scroll::Pixels(*dx, *dy)))
                .map(drop),
            SharedInput::Key {
                keysym, pressed, ..
            } => compositor
                .seat_input(
                    seat,
                    &InputEvent::Key {
                        keycode: *keysym,
                        pressed: *pressed,
                    },
                )
                .map(drop),
            // What the viewer composed arrives as text, into the field the window has focused, as
            // this seat's own input method writes it.
            SharedInput::Text { text } => compositor.seat_text(seat, text).map(drop),
            // What the viewer pasted becomes this desktop's clipboard, so the window's own paste
            // reads it.
            SharedInput::ClipboardText { text } => {
                let offer = [
                    (
                        "text/plain;charset=utf-8".to_owned(),
                        text.clone().into_bytes(),
                    ),
                    ("text/plain".to_owned(), text.clone().into_bytes()),
                ]
                .into_iter()
                .collect();
                compositor.set_selection(Selection::Clipboard, offer)
            }
            // The viewer closed its view: the window is asked to close, as a person's close of its
            // tab does.
            SharedInput::Close => {
                compositor.seat_close_window(seat);
                Ok(())
            }
            // Where a viewer's pointer is and which surface it is on is the seat's own: it acts in
            // the window it watches, and no other.
            SharedInput::PointerEnter { .. }
            | SharedInput::PointerLeave { .. }
            | SharedInput::KeyboardFocus { .. } => Ok(()),
        };
        if let Err(error) = delivered {
            tracing::warn!(%error, "remote input did not reach the window");
        }
    }

    /// The seat `peer` acts at in the window of `surface` , opened the first time it controls it.
    fn seat_for(
        &mut self,
        compositor: &mut Compositor,
        peer: PeerId,
        surface: SurfaceId,
        window: &str,
    ) -> Option<tilo_compositor::Seat> {
        if let Some(seat) = self.seats.get(&(peer, surface))
            && compositor.seat_view(*seat).is_some()
        {
            return Some(*seat);
        }
        let seat = compositor.open_seat();
        if let Err(error) = compositor.seat_aim_window(seat, window) {
            tracing::warn!(%error, peer, "a viewer's seat found no window to act in");
            compositor.close_seat(seat);
            return None;
        }
        self.seats.insert((peer, surface), seat);
        Some(seat)
    }

    /// Close the seats of the members that stopped viewing the window they acted in: a seat is its
    /// member's hand in the window, and what it still held there is let go when the member is gone.
    fn close_left_seats(&mut self, compositor: &mut Compositor) {
        let left: Vec<(PeerId, SurfaceId)> = self
            .seats
            .keys()
            .filter(|(peer, surface)| !self.asked.contains_key(&(*surface, *peer)))
            .copied()
            .collect();
        for (peer, surface) in left {
            self.close_seats(compositor, surface, Some(peer));
        }
    }

    /// Close the seats acting in the window of `tab` : all of them, or the one `peer` acts at.
    fn close_seats(&mut self, compositor: &mut Compositor, tab: TabId, peer: Option<PeerId>) {
        let ended: Vec<tilo_compositor::Seat> = self
            .seats
            .iter()
            .filter(|((viewer, surface), _)| {
                *surface == tab && peer.is_none_or(|peer| *viewer == peer)
            })
            .map(|(_, seat)| *seat)
            .collect();
        if ended.is_empty() {
            return;
        }
        self.seats.retain(|(viewer, surface), _| {
            *surface != tab || peer.is_some_and(|peer| *viewer != peer)
        });
        for seat in ended {
            compositor.close_seat(seat);
        }
    }

    /// Stop naming the members this device stopped hearing say they view its windows. A viewer
    /// that went away, or stopped showing the window, says nothing: its last ask keeps it among
    /// the window's viewers for the view's expiry ([`ViewPeriods::expiry`]) and no longer, whether
    /// or not this device watches a window itself. The window's pictures are the live session's
    /// to stop: its track is published only while a member's session asks for it.
    fn end_silent_viewers(&mut self, now: Instant) {
        let expired: Vec<(TabId, PeerId)> = self
            .asked
            .iter()
            .filter(|(_, asked)| now.duration_since(asked.at) > self.view.expiry)
            .map(|(key, _)| *key)
            .collect();
        if expired.is_empty() {
            return;
        }
        for key in &expired {
            self.asked.remove(key);
        }
        for (tab, hosted) in &self.hosted {
            let desired: HashSet<PeerId> = self
                .asked
                .keys()
                .filter(|(asking, _)| asking == tab)
                .map(|(_, viewing)| *viewing)
                .collect();
            hosted.share.sync_viewers(&desired);
        }
        self.changed();
    }

    /// Say again which windows of which hosts this device shows, so their hosts keep streaming to
    /// it.
    fn ask_again(&mut self, compositor: &Compositor, sync: &Client, now: Instant) {
        /// What one host is asked for: the views of one workspace.
        struct Ask {
            host: EndpointId,
            workspace: String,
            views: Vec<TabId>,
            due: bool,
        }
        if self.watching.is_empty() && self.withdrawals.is_empty() {
            return;
        }
        let (width, height) = view_size(compositor);
        let (hardware, software) = local_decode();
        // Every window of one host in one workspace goes in a single ask: an ask says what this
        // device wants of that host, so one naming a single window would take back the others.
        let mut asks: Vec<Ask> = std::mem::take(&mut self.withdrawals)
            .into_iter()
            .map(|(workspace, host)| Ask {
                host,
                workspace,
                views: Vec::new(),
                due: true,
            })
            .collect();
        for ((workspace, tab), watched) in &self.watching {
            let due = now.saturating_duration_since(watched.asked_at) >= self.view.again;
            match asks
                .iter_mut()
                .find(|ask| ask.host == watched.host && &ask.workspace == workspace)
            {
                Some(ask) => {
                    ask.views.push(*tab);
                    ask.due |= due;
                }
                None => asks.push(Ask {
                    host: watched.host,
                    workspace: workspace.clone(),
                    views: vec![*tab],
                    due,
                }),
            }
        }
        for Ask {
            host,
            workspace,
            views,
            due,
        } in asks
        {
            if !due {
                continue;
            }
            let ask = Said {
                to: *host.as_bytes(),
                control: Control::View {
                    views: views
                        .iter()
                        .map(|tab| View {
                            tab: *tab,
                            width,
                            height,
                        })
                        .collect(),
                    hardware: hardware.clone(),
                    software: software.clone(),
                },
            };
            sync.say(&workspace, &[ask]);
            for tab in views {
                if let Some(watched) = self.watching.get_mut(&(workspace.clone(), tab)) {
                    watched.asked_at = now;
                }
            }
        }
    }

    /// Capture the shared windows a member's session shows that are due, and publish what they
    /// encoded on their workspace's live session. A window nobody shows is neither captured nor encoded,
    /// and a member that starts showing one starts at a keyframe.
    fn capture(&mut self, compositor: &mut Compositor, sync: &Client, now: Instant) {
        if !self.pages.is_empty() {
            self.announce_pages(sync);
        }
        if self.hosted.is_empty() {
            return;
        }
        let live_sessions = crate::calls::live_sessions_of(sync);
        // The windows each live session's members show, and those a viewer needs a keyframe of: one that
        // started showing it, or one whose group could not take another picture.
        let mut wanted = BTreeSet::new();
        let mut keyframes = BTreeSet::new();
        for (workspace, live_session) in &live_sessions {
            for tab in live_session.wanted_windows() {
                wanted.insert((workspace.clone(), tab));
            }
            for tab in live_session.take_window_keyframes() {
                keyframes.insert((workspace.clone(), tab));
            }
        }
        let tabs: Vec<TabId> = self.hosted.keys().copied().collect();
        for tab in tabs {
            let Some(hosted) = self.hosted.get_mut(&tab) else {
                continue;
            };
            let key = (hosted.workspace.clone(), tab);
            let Some(live_session) = live_sessions
                .get(&hosted.workspace)
                .filter(|_| wanted.contains(&key))
            else {
                hosted.shown = false;
                continue;
            };
            if !hosted.shown || keyframes.contains(&key) {
                // A still window sends its new viewer the keyframe it stands on; otherwise the next
                // frame is one, captured now.
                if let Some(state) = hosted.share.start_reader()
                    && let Err(error) =
                        send_picture(live_session.as_ref(), tab, &hosted.share, state)
                {
                    tracing::warn!(%error, tab, "a shared window's state keyframe did not go out");
                }
                hosted.captured_at = None;
            }
            hosted.shown = true;
            let rate = hosted.share.rate().max(1);
            let due = hosted.captured_at.is_none_or(|at| {
                now.duration_since(at) >= Duration::from_secs_f64(1.0 / f64::from(rate))
            });
            if due {
                let target = Target::window(hosted.window.clone());
                match compositor.read_back(&target) {
                    Ok(picture) => {
                        if (picture.width, picture.height) != hosted.share.dimensions() {
                            // The window was resized: its stream restarts at the size it shows now.
                            self.restart(tab);
                            continue;
                        }
                        hosted.share.deposit_captured_rgba(picture.rgba);
                        hosted.captured_at = Some(now);
                    }
                    // A locked or asleep screen sends nothing, and the share goes on when it wakes.
                    Err(error) => {
                        tilo_failure::ignored!(
                            "each pass captures the windows it can",
                            tracing::debug!(%error, window = %hosted.window, "a shared window is not captured this pass")
                        );
                    }
                }
            }
            for frame in hosted.share.pump(now) {
                let seq = frame.seq;
                if let Err(error) = send_picture(live_session.as_ref(), tab, &hosted.share, frame) {
                    // The window's group is past what one carries, or the picture past what an
                    // object does: the next frame starts it over at a keyframe.
                    tilo_failure::ignored!(
                        "the keyframe asked for here starts the viewers over",
                        tracing::debug!(%error, tab, "a shared window's picture did not go out")
                    );
                    hosted.share.request_keyframe(seq, now);
                }
            }
        }
    }

    /// Start `tab` 's share again, at the size its window shows now: its first picture is a keyframe
    /// of that size, which its viewers' tiles start over at. The restarted share starts on the next
    /// pass, as any share does.
    fn restart(&mut self, tab: TabId) {
        let Some(hosted) = self.hosted.remove(&tab) else {
            return;
        };
        self.starting.push(Starting {
            window: hosted.window,
            tab,
            app_id: hosted.app_id,
            workspace: hosted.workspace,
            waiting_for: String::new(),
            controlled: hosted.controlled,
            page: false,
        });
        self.changed();
    }
}

/// Whether the endpoint `device`, whose input names the member `peer`, may act in `surface`: it
/// views the window now, sending from the endpoint its ask was recorded from, and the person let
/// that endpoint control it (or the share is open to every member the workspace lets edit).
/// A handle is a fold of a device key, so it never decides this alone: two devices whose keys fold
/// alike are still two members, and only the endpoint that asked, as that endpoint, acts.
fn may_act(
    asked: &BTreeMap<(TabId, PeerId), Asked>,
    open: bool,
    controlled: &BTreeSet<EndpointId>,
    peer: PeerId,
    device: EndpointId,
    surface: SurfaceId,
) -> bool {
    (open || controlled.contains(&device))
        && asked
            .get(&(surface, peer))
            .is_some_and(|viewing| viewing.device == device)
}

/// The tracks this device shows of other members' windows, by workspace and the device hosting
/// them. A known page waits for its authenticated announcement. It never requests video,
/// even while waiting for the first page or reconnecting a stale watch.
fn tracks_to_show(
    received: &BTreeMap<(PeerId, SurfaceId), Received>,
    watching: &BTreeMap<(String, TabId), Watched>,
    on_shell: impl Fn(TabId) -> bool,
    as_page: impl Fn(TabId) -> bool,
) -> BTreeMap<String, BTreeMap<EndpointId, BTreeSet<Track>>> {
    let mut wanted: BTreeMap<String, BTreeMap<EndpointId, BTreeSet<Track>>> = BTreeMap::new();
    for ((workspace, tab), watched) in watching {
        if !on_shell(*tab) {
            continue;
        }
        let page = as_page(*tab);
        if page
            && !(watched.explicit
                && received
                    .get(&(neighbour_wire::peer_handle(watched.host.as_bytes()), *tab))
                    .is_some_and(|stream| {
                        stream.page
                            && stream.workspace == *workspace
                            && stream.tab == *tab
                            && stream.host == watched.host
                    }))
        {
            continue;
        }
        wanted
            .entry(workspace.clone())
            .or_default()
            .entry(watched.host)
            .or_default()
            .insert(if page {
                Track::Page(*tab)
            } else {
                Track::Window(*tab, Layer::High)
            });
    }
    wanted
}

/// Whether the members of `one` and of `other` decode the same, however many of each there are: a
/// stream is encoded for what its viewers take, so one that suits the first suits the second.
fn decode_alike(one: &[CodecCapabilities], other: &[CodecCapabilities]) -> bool {
    one.iter().all(|caps| other.contains(caps)) && other.iter().all(|caps| one.contains(caps))
}

/// Send one encoded picture of the window `tab` on `live_session`, as its share describes it.
fn send_picture(
    live_session: &dyn CaptureSession,
    tab: TabId,
    share: &SharedFlatpakSession,
    frame: EncodedFrame,
) -> Result<(), tilo_live::live_session::LiveError> {
    let picture = share.picture();
    let side = |side: u32| u16::try_from(side).unwrap_or(tilo_live::video::MAX_SIDE);
    let object = VideoObject {
        keyframe: frame.keyframe,
        hdr: picture.colorimetry.is_hdr(),
        codec: video_codec(picture.codec),
        layer: Layer::High,
        sequence: frame.seq,
        timestamp_us: share.captured_at_us(&frame),
        width: side(picture.width),
        height: side(picture.height),
        payload: frame.nalus,
    };
    live_session.send_window(tab, &object)
}

/// The `tilo-video/1` codec of a share's stream.
const fn video_codec(codec: StreamCodec) -> tilo_live::video::Codec {
    match codec {
        StreamCodec::H264 => tilo_live::video::Codec::H264,
        StreamCodec::HevcMain10 => tilo_live::video::Codec::HevcMain10,
        StreamCodec::Vp9 => tilo_live::video::Codec::Vp9,
        StreamCodec::Av1 => tilo_live::video::Codec::Av1,
    }
}

/// The stream the keyframe `object` starts of the window its sharer shows in `tab`, as the tile in
/// `place`, the tab of this session that pictures it, decodes it: `None` for a codec no decoder here
/// takes.
fn picture_start(
    tree: &Layout,
    peer: PeerId,
    (tab, place): (TabId, TabId),
    object: &VideoObject,
) -> Option<PeerStreamStart> {
    let codec = match object.codec {
        tilo_live::video::Codec::H264 => StreamCodec::H264,
        tilo_live::video::Codec::HevcMain10 => StreamCodec::HevcMain10,
        tilo_live::video::Codec::Vp9 => StreamCodec::Vp9,
        tilo_live::video::Codec::Av1 => StreamCodec::Av1,
        tilo_live::video::Codec::Vp8 => return None,
    };
    let (title, sharer) = tab_title(tree, place);
    let app_id = hosted_window(tree, place)
        .map(|(_, app_id)| app_id)
        .unwrap_or_default();
    let colorimetry = if object.hdr {
        neighbour_wire::colorimetry::Colorimetry::hdr10()
    } else {
        neighbour_wire::colorimetry::Colorimetry::sdr_bt709()
    };
    Some(PeerStreamStart {
        surface: tab,
        peer,
        width: u32::from(object.width),
        height: u32::from(object.height),
        codec: codec.wire_label().to_owned(),
        bit_depth: if object.hdr { 10 } else { 8 },
        colorimetry: Some(colorimetry),
        hdr: None,
        title: if title.trim().is_empty() {
            app_id.clone()
        } else {
            title
        },
        app_id,
        tab: place,
        sharer,
        // Whether the sender lets its viewer type is the sender's own rule, so this device offers
        // its pointer and keys and the sender decides whether they land.
        writable: true,
    })
}

/// The limits a viewer reported, by codec: codecs this build does not know and codecs without a
/// limit carry none.
fn decode_limits(decode: &[DecodeLimit]) -> BTreeMap<StreamCodec, (u32, u32)> {
    decode
        .iter()
        .filter_map(|entry| Some((StreamCodec::from_wire_label(&entry.codec)?, entry.max?)))
        .collect()
}

/// What this device decodes, as a viewer tells a host: its hardware decoders with the largest
/// picture each takes, and the codecs it decodes in software.
fn local_decode() -> (Vec<DecodeLimit>, Vec<String>) {
    let caps = media::realtime::local_capabilities();
    let hardware = caps
        .hardware_decode
        .iter()
        .take(MAX_DECODERS)
        .map(|codec| DecodeLimit {
            codec: codec.wire_label().to_owned(),
            max: caps.hardware_decode_max.get(codec).copied(),
        })
        .collect();
    let mut software = CodecCapabilities::labels(&caps.software_decode);
    software.truncate(MAX_DECODERS);
    (hardware, software)
}

/// The picture this device shows a window another member shares at: the largest monitor it has on,
/// within what the wire allows.
fn view_size(compositor: &Compositor) -> (u32, u32) {
    let side = |value: i32| {
        u32::try_from(value)
            .unwrap_or(MAX_VIEW_SIDE)
            .clamp(1, MAX_VIEW_SIDE)
    };
    compositor
        .outputs()
        .into_iter()
        .filter(|output| output.enabled)
        .filter_map(|output| output.rect)
        .map(|(_, _, width, height)| (side(width), side(height)))
        .max_by_key(|(width, height)| u64::from(*width).saturating_mul(u64::from(*height)))
        .unwrap_or((1920, 1080))
}

/// What the session calls the window shown in `tab` , and the device it says hosts it: empty when the
/// session shows no such tab.
fn tab_title(tree: &Layout, tab: TabId) -> (String, String) {
    shown_tab(tree, tab)
        .map(|shown| {
            let sharer = match &shown.tile {
                TileContent::HostedWindow { host_label, .. } => host_label.clone(),
                _ => String::new(),
            };
            (crate::app_names::tab_title(shown), sharer)
        })
        .unwrap_or_default()
}

/// Point every shared window's tile at the colour of the display it stands on, so its pictures are
/// prepared for that panel, and follow it when the window moves to another display.
fn land_displays(session: &DesktopHandle, displays: &crate::displays::Displays) {
    for tab in session.peer_surface_tabs() {
        let monitor = session.peer_surface_display(tab);
        session.set_peer_display(tab, displays.colour(monitor.as_deref()));
    }
}

/// The tab `tab` as the session shows it.
fn shown_tab(tree: &Layout, tab: TabId) -> Option<&Tab> {
    tree.workspaces
        .iter()
        .flat_map(|workspace| &workspace.strips)
        .flat_map(|strip| &strip.window_groups)
        .flat_map(|group| &group.tabs)
        .find(|shown| shown.id == tab)
}

/// The window of another device shown in `tab` : its host's key and app.
fn hosted_window(tree: &Layout, tab: TabId) -> Option<(String, String)> {
    shown_tab(tree, tab).and_then(|shown| match &shown.tile {
        TileContent::HostedWindow { host, app_id, .. } => Some((host.clone(), app_id.clone())),
        _ => None,
    })
}

/// A layout refresh may reuse an id for a different app, host or workspace.
fn hosted_for(tree: &Layout, place: TabId, shared: &Shared) -> bool {
    tree.workspaces
        .iter()
        .filter(|held| held.policy.workspace == shared.workspace)
        .flat_map(tilo_desktop_model::Workspace::tabs)
        .any(|tab| {
            tab.id == place
                && matches!(&tab.tile,
            TileContent::HostedWindow { host, app_id, .. }
                if device_key(host) == Some(shared.host) && *app_id == shared.app_id)
        })
}

/// Whether `place`, the tab that pictures the shared window `tab`, is one its share put on the
/// session, and goes with the share: a tab this device minted for it, or the group made for it under
/// its sharer's id ([`add_hosted_tab`]). A window the workspace's layout lists as running only on
/// its host stands in the group its host laid it in: it is the window, not a picture's place, and
/// taking it off this session would close it on every device.
fn placed_for_share(tree: &Layout, tab: TabId, place: TabId) -> bool {
    hosted_window(tree, place).is_some()
        && (place != tab
            || tree
                .workspaces
                .iter()
                .flat_map(|held| &held.strips)
                .flat_map(|strip| &strip.window_groups)
                .any(|group| group.id == place && group.tabs.iter().any(|shown| shown.id == place)))
}

/// The tab of `tree` that shows the window `shared` names as one running on its host already: the
/// tab its sharer shows it in, or a tab this device minted for it (under `salt`) that pictures no
/// other shared window (`claimed`), as a session laid out again when its session starts holds.
fn hosted_tab_of(
    tree: &Layout,
    shared: &Shared,
    salt: u16,
    claimed: &BTreeSet<TabId>,
) -> Option<TabId> {
    if hosted_for(tree, shared.tab, shared) {
        return Some(shared.tab);
    }
    let owner = hex::encode(shared.host.as_bytes());
    tree.workspaces
        .iter()
        .filter(|held| held.policy.workspace == shared.workspace)
        .flat_map(tilo_desktop_model::Workspace::tabs)
        .find(|tab| {
            peer_salt_of(tab.id) == salt
                && !claimed.contains(&tab.id)
                && matches!(
                    &tab.tile,
                    TileContent::HostedWindow { host, app_id, .. }
                        if *host == owner && *app_id == shared.app_id
                )
        })
        .map(|tab| tab.id)
}

/// Add the tab `place` to `tree` for the window `shared` names, as one running on its host, in a
/// group of its own at the end of its workspace's last strip. Answers whether that strip was made
/// for it.
fn add_hosted_tab(tree: &mut Layout, shared: &Shared, place: TabId) -> bool {
    let Some(held) = tree
        .workspaces
        .iter_mut()
        .find(|held| held.policy.workspace == shared.workspace)
    else {
        return false;
    };
    let label = shared.app_id.clone();
    let group = WindowGroup {
        id: place,
        tabs: vec![Tab {
            id: place,
            title: label.clone(),
            tile: TileContent::HostedWindow {
                app_id: shared.app_id.clone(),
                label,
                host: hex::encode(shared.host.as_bytes()),
                host_label: shared.host_label.clone(),
            },
            app_title: None,
            view: String::new(),
            pinned: false,
        }],
        active_tab: place,
        width: WindowWidth::Normal,
        maximized: false,
        focus_history: Vec::new(),
    };
    let strip = held.strips.is_empty();
    if strip {
        held.strips.push(Strip {
            id: StripId(place),
            name: String::new(),
            window_groups: Vec::new(),
        });
    }
    if let Some(last) = held.strips.last_mut() {
        last.window_groups.push(group);
    }
    strip
}

/// What a share of `tab` is of, once the session said what the ask left out. Whoever asks at the
/// session's actions names the tab and nothing else: the identifier a window is captured under is the
/// compositor's own, told only to the clients it trusts, so the session finds it from the window
/// the tab shows ([`window_shown`]). The app is that window's, and the workspace the one the tab
/// stands in. A caller that knows a compositor identifier cannot use it to substitute a page
/// for a different window's pictures. A page or protected app (`bound`) always needs its
/// actual tab and workspace, even in a request that supplies every field.
fn share_of(
    compositor: &Compositor,
    tree: &Layout,
    tab: TabId,
    window: String,
    app_id: String,
    workspace: String,
    mut bound: impl FnMut(&str) -> bool,
) -> Option<(String, String, String)> {
    if !(window.is_empty() || app_id.is_empty() || workspace.is_empty())
        && mapped_window(&tree.workspaces, tab).is_none()
        && !bound(&app_id)
    {
        // A picture-only client can name a window before it has a local tab. Verify the
        // app at the compositor before relying on what that client says about it.
        return compositor
            .shareable_windows()
            .into_iter()
            .any(|(id, app, _)| id == window && app.as_deref() == Some(app_id.as_str()))
            .then_some((window, app_id, workspace));
    }
    let Some((shown, shown_app, stands_in)) = window_shown(compositor, tree, tab) else {
        tracing::warn!(
            tab,
            "a tab that shows no window of this device shares nothing"
        );
        return None;
    };
    if (!window.is_empty() && window != shown)
        || (!app_id.is_empty() && app_id != shown_app)
        || (!workspace.is_empty() && workspace != stands_in && bound(&shown_app))
    {
        return None;
    }
    Some((
        shown,
        shown_app,
        if workspace.is_empty() {
            stands_in
        } else {
            workspace
        },
    ))
}

/// The window this device maps in `tab` : the identifier the compositor captures it under, the app
/// it belongs to and the workspace the tab stands in. `None` for a tab the session does not hold, one
/// that shows no window this compositor maps, or one in no workspace.
fn window_shown(
    compositor: &Compositor,
    tree: &Layout,
    tab: TabId,
) -> Option<(String, String, String)> {
    // The rule the session offers the share by, in the window's menu: the two never disagree about
    // which window is this device's to share.
    let mapped = mapped_window(&tree.workspaces, tab)?;
    Some((
        compositor.shareable_window_of(mapped.surface_id)?,
        mapped.app_id.to_owned(),
        mapped.workspace.to_owned(),
    ))
}

/// The device a window is hosted by, as the key that hosts it: what the desktop model names a
/// hosted window's device by.
fn device_key(host: &str) -> Option<EndpointId> {
    tilo_failure::ignored!(
        "a host that is no device key, or names no endpoint, hosts no window",
        hex::decode(host)
            .ok()
            .and_then(|bytes| <[u8; 32]>::try_from(bytes).ok())
            .and_then(|bytes| EndpointId::from_bytes(&bytes).ok())
    )
}

/// Whether the session shows the tab `tab` anywhere.
fn shown(tree: &Layout, tab: TabId) -> bool {
    shown_tab(tree, tab).is_some()
}

/// The workspaces as the device's daemon holds them, and the id it holds `workspace` under, when it holds the workspace's
/// governance: the one place a share of it is written, and read from. `None` for a workspace that
/// lives only on this session, and for a session that holds none.
fn governing<'a>(
    view: Option<&'a Arc<WorkspaceView>>,
    workspace: &str,
) -> Option<(&'a Arc<WorkspaceView>, tilo_desktop_model::WorkspaceId)> {
    let id = tilo_desktop_model::WorkspaceId::parse(workspace)?;
    view.filter(|view| view.holds(id)).map(|view| (view, id))
}

/// Put what `view` 's governance of `workspace` says is shared on the shell's copy of it, with
/// the rest of what the session takes from that governance ([`project`]): what this device just
/// wrote there is what its own session reads, in the pass that wrote it.
fn project_shares(session: &DesktopHandle, view: &WorkspaceView, workspace: &str) {
    let policy = match view.policy(workspace) {
        Ok(policy) => policy,
        Err(error) => {
            tracing::warn!(%error, workspace, "the workspace's shares cannot be read");
            return;
        }
    };
    let mut tree = session.read(Clone::clone);
    let mut changed = false;
    for held in tree
        .workspaces
        .iter_mut()
        .filter(|held| held.policy.workspace == workspace)
    {
        changed |= project(held, &policy);
    }
    if changed {
        session.replace_tree(tree);
    }
}

/// Whether `policy` shares a window that none of `owners` minted: one whose host this session has
/// not heard in the workspace.
fn shares_of_unheard(
    policy: &tilo_action_policy::WorkspacePolicy,
    owners: &BTreeMap<u16, String>,
) -> bool {
    policy
        .everyone
        .iter()
        .filter_map(|entry| window_of_node(&entry.scope))
        .any(|(_, tab)| !owners.contains_key(&peer_salt_of(tab)))
}

/// A device acts as the current, certified member behind its endpoint. The daemon's
/// member list verifies certificates and revocations for both member and keeper
/// devices. Presence cannot restore a revoked membership.
fn allowed_on_device(
    tree: &Layout,
    sync: &Client,
    view: Option<&Arc<WorkspaceView>>,
    workspace: &str,
    device: EndpointId,
    allowed: impl FnOnce(&tilo_action_policy::WorkspacePolicy, &str) -> bool,
) -> bool {
    if let Some(view) = view {
        let Some(id) = tilo_desktop_model::WorkspaceId::parse(workspace) else {
            return false;
        };
        return view
            .reading(id, |reading| {
                let Some(policy) = &reading.policy else {
                    return false;
                };
                let Some(member) = reading.members.member_of(device.as_bytes()) else {
                    return false;
                };
                !member.removed
                    && member
                        .id
                        .person_id()
                        .is_some_and(|person| allowed(policy, person))
            })
            .unwrap_or(false);
    }
    // A session-only workspace knows the person by the signed device certificate.
    let Some(person) = sync
        .workspace_device(workspace, device)
        .and_then(|heard| heard.user)
    else {
        return false;
    };
    tree.workspaces
        .iter()
        .find(|held| held.policy.workspace == workspace)
        .is_some_and(|held| allowed(&held.policy, &person))
}

/// A viewer's pointer, in this device's terms: the point on the picture it watches, in the layout
/// the window stands at.
#[allow(
    clippy::cast_possible_truncation,
    reason = "the wire carries input offsets as surface pixels, which are integers"
)]
fn remote_point(
    compositor: &Compositor,
    window: &str,
    size: (u32, u32),
    x: f64,
    y: f64,
) -> Option<(f64, f64)> {
    let (left, top, width, height) = compositor.shareable_window_rect(window)?;
    let scale_x = f64::from(width.max(1)) / f64::from(size.0.max(1));
    let scale_y = f64::from(height.max(1)) / f64::from(size.1.max(1));
    Some((f64::from(left) + x * scale_x, f64::from(top) + y * scale_y))
}

fn withheld(desktop: &DesktopHandle, tree: &Layout, tab: TabId, app: &str) -> bool {
    desktop.withholds_share(tab, app)
        || mapped_window(&tree.workspaces, tab)
            .is_some_and(|window| desktop.withholds_share(tab, window.app_id))
}

/// The session's resource: the shares as they stand, and the actions that change them.
pub(crate) struct WindowShareService {
    shares: Rc<RefCell<WindowShares>>,
    desktop: DesktopHandle,
    /// The revision the resource was last read at.
    seen: u64,
}

impl WindowShareService {
    pub(crate) const fn new(shares: Rc<RefCell<WindowShares>>, desktop: DesktopHandle) -> Self {
        Self {
            shares,
            desktop,
            seen: 0,
        }
    }
}

impl WindowShareService {
    /// Carry out the shares' action `action`, asked from the device `from` by its key, or from
    /// this one.
    fn invoke_from(
        &self,
        from: Option<String>,
        resource: &str,
        action: &str,
        arguments: &Map<String, Value>,
    ) -> Result<Started, ApiError> {
        if resource != SHARES_RESOURCE {
            return Err(ApiError::Unknown(ActionAddress::new(resource, action)));
        }
        let address = ActionAddress::new(resource, action);
        let encoded = tilo_actions::api::encode_json(&[shares_resource()], &address, arguments)?;
        let effect = ShareEffect::from_payload(&encoded.payload)
            .map_err(|error| ApiError::Failed(error.to_string()))?;
        let mut shares = self.shares.borrow_mut();
        match effect {
            ShareEffect::Open { program, workspace } => {
                shares.open(program.trim().to_owned(), workspace.trim().to_owned(), from)
            }
            ShareEffect::Close { tab } => shares.close_opened(tab_of_text(&tab)),
            effect => {
                if let Some(command) = command(&effect) {
                    if let ShareCommand::Share { tab, app_id, .. } = &command
                        && self
                            .desktop
                            .read(|tree| withheld(&self.desktop, tree, *tab, app_id))
                    {
                        return Err(ApiError::Unavailable {
                            code: "withheld".into(),
                            reason: t("session-window-share-protected"),
                        });
                    }
                    if let ShareCommand::Share { tab, workspace, .. } = &command
                        && self.desktop.read(|tree| {
                            let target = if workspace.is_empty() {
                                mapped_window(&tree.workspaces, *tab).map(|window| window.workspace)
                            } else {
                                Some(workspace.as_str())
                            };
                            target.is_some_and(|workspace| !shares.can_publish(tree, workspace))
                        })
                    {
                        return Err(ApiError::Unavailable {
                            code: "cannot_share".into(),
                            reason: t("session-window-share-permission"),
                        });
                    }
                    if let ShareCommand::Watch { tab, workspace } = &command
                        && self
                            .desktop
                            .read(|tree| shares.watch_target(tree, *tab, workspace))
                            .is_none()
                    {
                        return Err(ApiError::Unavailable {
                            code: "window_not_shared".into(),
                            reason: t("session-window-share-unavailable"),
                        });
                    }
                    if let ShareCommand::AllowInput { tab, on } = &command
                        && *on != Some(false)
                        && (shares.pages.contains_key(tab)
                            || shares
                                .starting
                                .iter()
                                .any(|start| start.tab == *tab && start.page))
                    {
                        return Err(ApiError::Unavailable {
                            code: "read_only_page".into(),
                            reason: t("session-window-share-page-read-only"),
                        });
                    }
                    shares.queue(command);
                }
                Ok(Started::Accepted)
            }
        }
    }
}

impl Service for WindowShareService {
    fn resources(&self) -> Vec<ResourceSpec> {
        vec![shares_resource()]
    }

    fn read(&self, resource: &str) -> Option<Value> {
        (resource == SHARES_RESOURCE).then(|| self.shares.borrow().reading())
    }

    fn invoke(
        &mut self,
        resource: &str,
        action: &str,
        arguments: &Map<String, Value>,
    ) -> Result<Started, ApiError> {
        if resource != SHARES_RESOURCE {
            return Err(ApiError::Unknown(ActionAddress::new(resource, action)));
        }
        self.invoke_from(None, resource, action, arguments)
    }

    /// A step of the shares taken by `invoker`: a program it opens is said to be opened from the
    /// device it asks from.
    fn invoke_for(
        &mut self,
        invoker: &tilo_actions::ActionInvoker,
        _workspace: &str,
        resource: &str,
        action: &str,
        arguments: &Map<String, Value>,
    ) -> Result<Started, ApiError> {
        let from = invoker.device.as_ref().map(|device| device.id.clone());
        self.invoke_from(from, resource, action, arguments)
    }

    fn poll(&mut self) -> bool {
        let revision = self.shares.borrow().revision;
        let changed = revision != self.seen;
        self.seen = revision;
        changed
    }
}

/// The window shares as the session publishes them, as a declared type.
#[derive(tilo_resource::Row)]
#[row(kind = "session", label = "Shared windows")]
pub struct WindowSharesRoot;

/// The command a share effect queues.
fn command(effect: &ShareEffect) -> Option<ShareCommand> {
    let text = |value: &Option<String>| value.clone().unwrap_or_default().trim().to_owned();
    Some(match effect {
        ShareEffect::Share {
            window,
            tab,
            app_id,
            workspace,
        } => ShareCommand::Share {
            window: text(window),
            tab: tab_of_text(tab),
            app_id: text(app_id),
            workspace: text(workspace),
        },
        ShareEffect::Stop { tab } => ShareCommand::Stop {
            tab: tab_of_text(tab),
        },
        ShareEffect::AllowRemoteInput { tab, on } => ShareCommand::AllowInput {
            tab: tab_of_text(tab),
            on: *on,
        },
        ShareEffect::Watch { tab, workspace } => ShareCommand::Watch {
            tab: tab_of_text(tab),
            workspace: workspace.trim().to_owned(),
        },
        ShareEffect::Unwatch { tab, workspace } => ShareCommand::Unwatch {
            tab: tab_of_text(tab),
            workspace: workspace.trim().to_owned(),
        },
        // Each is carried out where it is taken ([`WindowShareService::invoke_from`]): an open
        // answers once its window shows, and a close of a window nobody opened from elsewhere
        // is refused there.
        ShareEffect::Open { .. } | ShareEffect::Close { .. } => return None,
    })
}

/// The tab the window of `open` comes in, in the workspace `held` it opens in: one that was not
/// there before its launch, or, once the launch answered, a window of the program that showed
/// here already, which the launch brings forward.
fn tab_of_opening(
    held: &tilo_desktop_model::Workspace,
    open: &Opening,
    answered: bool,
) -> Option<TabId> {
    held.tabs()
        .map(|shown| shown.id)
        .find(|tab| !open.before.contains(tab))
        .or_else(|| {
            answered
                .then(|| {
                    held.tabs().find(|shown| {
                        matches!(
                            &shown.tile,
                            TileContent::Foreign { app_id, .. } if *app_id == open.program
                        )
                    })
                })
                .flatten()
                .map(|shown| shown.id)
        })
}

/// Who opened `open`: the device of the person's it was asked from, by what the workspace calls
/// it, or another of their devices when the workspace names none.
fn opener(sync: &Client, open: &Opening) -> String {
    open.from
        .as_deref()
        .and_then(|key| {
            sync.workspace_devices(&open.workspace)
                .into_iter()
                .find(|(device, _)| hex::encode(device.as_bytes()) == key)
                .map(|(_, label)| label)
        })
        .filter(|label| !label.is_empty())
        .unwrap_or_else(|| t("session-window-share-opened-elsewhere"))
}

/// Close the tab `tab` of the shell, and the window in it.
fn close_tab(session: &DesktopHandle, tab: TabId) {
    if let Err(error) = session.dispatch(
        tilo_session_core::desktop::navigation::LayoutEffect::CloseTab {
            tab: tab.to_string(),
        },
    ) {
        tracing::warn!(tab, %error, "a window opened from another device did not close");
    }
}

/// The tab a share names, by its decimal id.
fn tab_of_text(text: &str) -> TabId {
    tilo_failure::ignored!(
        "text that is no tab id names no tab",
        text.trim().parse().ok().unwrap_or(0)
    )
}

/// The window shares' resource and its actions.
fn shares_resource() -> ResourceSpec {
    tilo_resource::offer::<ShareEffect>(tilo_resource::typed_resource::<WindowSharesRoot>(
        SHARES_RESOURCE,
        t("session-window-share"),
    ))
}

mod elsewhere;
mod hosts;
mod lifetime;
mod menu;
mod page;
mod paged;
pub(crate) mod peer;
mod reading;
mod viewer;
pub(crate) use menu::{follow_asks, reading_for_menus};

#[cfg(all(test, target_os = "linux"))]
mod tests;

#[cfg(test)]
mod window_tracks {
    use super::*;

    const WORKSPACE: &str = "0b6a8f2c-3d4e-4f5a-8b9c-0d1e2f3a4b5c";
    const TAB: TabId = 0x5EED_0000_0000_0007;

    fn host(seed: u8) -> EndpointId {
        iroh::SecretKey::from_bytes(&[seed; 32]).public()
    }

    /// A window's page, as its host announces it.
    fn received(tab: TabId, host: EndpointId) -> Received {
        let page = Control::Page {
            tab,
            app_id: "so.tilo.browser".to_owned(),
            width: 800,
            height: 600,
        };
        Received {
            tab,
            host,
            workspace: WORKSPACE.to_owned(),
            shown: true,
            start: PeerStreamStart::announced(
                &page,
                neighbour_wire::peer_handle(&[9; 32]),
                "Laptop",
                "Browser",
                false,
            )
            .expect("a stream start"),
            page: true,
            pictured: false,
            awaited: page::Awaited::Nothing,
        }
    }

    fn watching() -> BTreeMap<(String, TabId), Watched> {
        let mut watching = BTreeMap::new();
        watching.insert(
            (WORKSPACE.to_owned(), TAB),
            Watched {
                host: host(5),
                explicit: true,
                last_page: None,
                asked_at: Instant::now(),
            },
        );
        watching
    }

    #[test]
    fn picture_input_stops_before_the_next_share_pass() {
        let mut shares = WindowShares::default();
        let tree = Layout::default();
        let mut pages = crate::page_track::PageTracks::default();
        let app = "test.viewer";
        assert!(shares.still_picture_input(&tree, &pages, TAB, app));
        assert!(!shares.still_picture_input(&tree, &pages, TAB, "so.tilo.browser"));
        pages.capable(TAB, WORKSPACE);
        assert!(!shares.still_picture_input(&tree, &pages, TAB, app));
        pages.closed(TAB);
        assert!(shares.still_picture_input(&tree, &pages, TAB, app));
        pages.engine_of(app);
        assert!(!shares.still_picture_input(&tree, &pages, TAB, app));

        let other = "test.other";
        for command in [
            ShareCommand::Stop { tab: TAB },
            ShareCommand::Close { tab: TAB },
            ShareCommand::AllowInput {
                tab: TAB,
                on: Some(false),
            },
            ShareCommand::AllowInput { tab: TAB, on: None },
        ] {
            let mut shares = WindowShares::default();
            shares.queue(command);
            assert!(!shares.still_picture_input(&tree, &pages, TAB, other));
            assert!(shares.still_picture_input(&tree, &pages, TAB + 1, other));
        }
    }

    #[test]
    fn a_handle_is_no_membership_and_the_allowed_endpoint_alone_acts() {
        let laptop = iroh::SecretKey::from_bytes(&[9; 32]).public();
        let phone = iroh::SecretKey::from_bytes(&[10; 32]).public();
        let peer = neighbour_wire::peer_handle(laptop.as_bytes());
        let mut asked = BTreeMap::new();
        asked.insert(
            (TAB, peer),
            Asked {
                device: laptop,
                at: Instant::now(),
                renewed: false,
                decode: Vec::new(),
                software: Vec::new(),
                name: "Laptop".to_owned(),
            },
        );

        assert!(may_act(
            &asked,
            false,
            &BTreeSet::from([laptop]),
            peer,
            laptop,
            TAB
        ));
        assert!(
            !may_act(&asked, false, &BTreeSet::from([laptop]), peer, phone, TAB),
            "another endpoint sending the same handle acts in nothing"
        );
        assert!(
            !may_act(&asked, false, &BTreeSet::new(), peer, laptop, TAB),
            "the person's allow is what lets a viewer control the window"
        );
        assert!(
            may_act(&asked, true, &BTreeSet::new(), peer, laptop, TAB),
            "an open share lets its viewer act"
        );
        assert!(!may_act(&asked, true, &BTreeSet::new(), peer, phone, TAB));
        assert!(
            !may_act(
                &BTreeMap::new(),
                false,
                &BTreeSet::from([laptop]),
                peer,
                laptop,
                TAB
            ),
            "a member that asked for nothing acts in nothing"
        );
    }

    tilo_test_env::scenario! {
        fn a_windows_track_is_asked_for_only_while_it_is_shown_or_watched;

        phase a_pages_tab_is_asked_for_while_the_shell_holds_it_and_watched;
        {
            let mut streams = BTreeMap::new();
            streams.insert(
                (neighbour_wire::peer_handle(host(5).as_bytes()), TAB),
                received(TAB, host(5)),
            );
            let wanted = tracks_to_show(&streams, &watching(), |tab| tab == TAB, |_| true);
            assert_eq!(
                wanted.get(WORKSPACE).and_then(|hosts| hosts.get(&host(5))),
                Some(&BTreeSet::from([Track::Page(TAB)])),
                "the live session is asked for that window's page"
            );
        }

        phase a_window_the_shell_stops_showing_or_watching_is_no_longer_asked_for;
        {
            let mut streams = BTreeMap::new();
            streams.insert(
                (neighbour_wire::peer_handle(host(5).as_bytes()), TAB),
                received(TAB, host(5)),
            );
            assert!(
                tracks_to_show(&streams, &watching(), |_| false, |_| true).is_empty(),
                "the tab left the session"
            );
            assert!(
                tracks_to_show(&streams, &BTreeMap::new(), |tab| tab == TAB, |_| true).is_empty(),
                "nothing watches that window here"
            );
        }

        phase a_page_waiting_for_its_announcement_never_asks_for_video;
        {
            assert!(tracks_to_show(&BTreeMap::new(), &watching(), |_| true, |_| true).is_empty());
            let mut streams = BTreeMap::new();
            let mut elsewhere = received(TAB, host(5));
            elsewhere.workspace = "other".into();
            streams.insert((neighbour_wire::peer_handle(host(5).as_bytes()), TAB), elsewhere);
            assert!(tracks_to_show(&streams, &watching(), |_| true, |_| true).is_empty());
        }

        phase a_watched_window_without_a_page_is_asked_for_by_its_pictures;
        {
            let wanted = tracks_to_show(&BTreeMap::new(), &watching(), |tab| tab == TAB, |_| false);
            assert_eq!(
                wanted.get(WORKSPACE).and_then(|hosts| hosts.get(&host(5))),
                Some(&BTreeSet::from([Track::Window(TAB, Layer::High)])),
                "the live session is asked for that window's pictures"
            );
        }
    }
}
