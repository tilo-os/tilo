//! The device's shared windows as it publishes them: which of its windows it shares with its
//! workspaces, and the windows of the workspaces' members it shows, with the verbs that share a
//! window, stop it, let a member control it and watch another member's.

use tilo_resource::Effect;

/// The shares as a view of another language reads them (`device.shares`): which of this device's
/// windows it shares with its workspaces — whether anything of each goes out, how many ask to see
/// it and whether they may control it — and the windows of its workspaces it shows.
#[derive(tilo_resource::JsonSchema)]
#[allow(dead_code, reason = "read by the schema it describes, never in Rust")]
pub struct SharedWindows {
    /// The windows this device shares.
    sharing: Vec<SharedWindow>,
    /// The windows this device was asked to share that are still starting.
    starting: Vec<StartingWindow>,
    /// The windows shared with this device, including those it has not chosen to watch.
    available: Vec<AvailableWindow>,
    /// The windows of other members this device shows.
    watching: Vec<WatchedWindow>,
    /// Where a remote window runs and why it may not be here.
    hosted: Vec<HostedWindow>,
}

/// A local window whose share can be stopped before its first frame.
#[derive(tilo_resource::JsonSchema)]
#[allow(dead_code, reason = "read by the schema it describes, never in Rust")]
struct StartingWindow {
    tab: String,
    app_id: String,
    workspace: String,
    awaits_page: bool,
    waiting_for: String,
}

/// A shared window in the workspace, before or while this device watches it.
#[derive(tilo_resource::JsonSchema)]
#[allow(dead_code, reason = "read by the schema it describes, never in Rust")]
struct AvailableWindow {
    /// Its tab on the sharing device.
    tab: String,
    workspace: String,
    /// Its tab on this device, where the person can watch and leave.
    shown_in: String,
    /// This is a read-only live page.
    as_page: bool,
}

/// A window the layout lists here and its device runs elsewhere.
#[derive(tilo_resource::JsonSchema)]
#[allow(dead_code, reason = "read by the schema it describes, never in Rust")]
struct HostedWindow {
    tab: String,
    workspace: String,
    state: String,
    waiting_for: String,
}

/// One window this device shares with a workspace.
#[derive(tilo_resource::JsonSchema)]
#[allow(dead_code, reason = "read by the schema it describes, never in Rust")]
struct SharedWindow {
    /// The tab this device shows the window in, by its decimal id.
    tab: String,
    /// What the workspace calls it: the app's own name for the window.
    app_id: String,
    /// The workspace it is shared in, by its key.
    workspace: String,
    /// The members viewing it may control it.
    input_allowed: bool,
    /// This is a read-only live page.
    as_page: bool,
    /// It goes out now: a member's shell asks the live session for it.
    streaming: bool,
    /// What its pictures wait for, while they wait: the workspace's live session, its app's page or
    /// its first frame. Empty while they can flow.
    waiting_for: String,
    /// The devices showing it.
    viewers: Vec<ShareViewer>,
    /// The device of the person's it was opened from, by what the workspace calls it, when it was
    /// opened from another one: what the window says beside the way to close it. Empty for a
    /// window opened here.
    opened_from: String,
}

/// One device showing a shared window.
#[derive(tilo_resource::JsonSchema)]
#[allow(dead_code, reason = "read by the schema it describes, never in Rust")]
struct ShareViewer {
    /// The device's opaque handle. Like tab IDs, it can use all 64 bits.
    peer: String,
    /// The person let it control the window.
    can_control: bool,
}

/// A window of another member's this device shows.
#[derive(tilo_resource::JsonSchema)]
#[allow(dead_code, reason = "read by the schema it describes, never in Rust")]
struct WatchedWindow {
    /// The tab this device shows it in.
    tab: String,
    /// The workspace it is shared in.
    workspace: String,
    /// The device sharing it.
    host: String,
    /// The tab that pictures it.
    shown_in: String,
    /// This is a read-only live page.
    as_page: bool,
    /// The viewer holds a complete frame.
    pictured: bool,
    /// What its picture waits for, while it waits.
    waiting_for: String,
}

/// The window shares as a view of another language reads them (`device.shares`), with the verbs
/// that share a window, stop it, let a member control it, and watch another member's.
#[must_use]
pub fn shares_surface() -> tilo_resource::surface::Surface {
    tilo_resource::surface::reading_surface::<SharedWindows, ShareEffect>(
        "shares",
        "Shared windows",
    )
}

/// What a person asks of the shares, declared once: share a window with the workspace, stop it,
/// let the members viewing it control it, show another member's window, stop showing it.
#[derive(Clone, Debug, PartialEq, Effect)]
#[effect(
    operation = "tilo.session.window-share",
    catalogue = "../session-core/locales"
)]
pub enum ShareEffect {
    /// Share a window with the workspace
    #[effect(kind = "undoable", label = "session-window-share-share")]
    Share {
        /// The window, by the identifier its app may be captured by; left out for the window the
        /// tab shows
        #[param(
            "The window, by the identifier its app may be captured by; left out for the window \
             the tab shows"
        )]
        window: Option<String>,
        /// The tab this device shows the window in
        #[param("The tab this device shows the window in")]
        tab: String,
        /// The app the window belongs to; left out for the shown window's app
        #[param("The app the window belongs to; left out for the shown window's app")]
        app_id: Option<String>,
        /// The workspace in which it is shared; left out for the one the tab stands in
        #[param("The workspace in which it is shared; left out for the one the tab stands in")]
        workspace: Option<String>,
    },
    /// Stop sharing the window
    #[effect(kind = "undoable", label = "session-window-share-stop")]
    Stop {
        /// The tab this device shows the window in
        #[param("The tab this device shows the window in")]
        tab: String,
    },
    /// Let the workspace control the window
    #[effect(kind = "undoable", label = "session-window-share-allow-input")]
    AllowRemoteInput {
        /// The tab this device shows the window in
        #[param("The tab this device shows the window in")]
        tab: String,
        /// Whether they may control it; left out to toggle
        #[param("Whether they may control it; left out to toggle")]
        on: Option<bool>,
    },
    /// Show another member's shared window
    #[effect(kind = "undoable", label = "session-window-share-watch")]
    Watch {
        /// The tab this device shows the window in
        #[param("The tab this device shows the window in")]
        tab: String,
        /// The workspace in which it is shared
        #[param("The workspace in which it is shared")]
        workspace: String,
    },
    /// Stop showing it
    #[effect(kind = "undoable", label = "session-window-share-unwatch")]
    Unwatch {
        /// The tab this device shows the window in
        #[param("The tab this device shows the window in")]
        tab: String,
        /// The workspace in which it is shared
        #[param("The workspace in which it is shared")]
        workspace: String,
    },
    /// Open one of this device's programs in a window shared with a workspace: answered with the
    /// window once it shows
    // Outside: it starts a program on this device, which no Undo stops.
    #[effect(kind = "outside", label = "session-window-share-open")]
    Open {
        /// The program, by the id this device lists it under
        #[param("The program, by the id this device lists it under")]
        program: String,
        /// The workspace its window opens in and is shared with
        #[param("The workspace its window opens in and is shared with")]
        workspace: String,
    },
    /// Close a window opened from another device: its share ends with it
    // Outside: it ends the program's window, which no Undo brings back.
    #[effect(kind = "outside", label = "session-window-share-close")]
    Close {
        /// The tab this device shows the window in
        #[param("The tab this device shows the window in")]
        tab: String,
    },
}
