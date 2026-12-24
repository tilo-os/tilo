//! This device's lists as resources of the session's: its windows, the tray, the agents at the
//! person's peer network and the styles, and inviting into a workspace. A shell's views read them, and
//! so does a script or an agent, through the API, by the same addresses. Only Settings reads
//! the codes the person hands to another device or workspace member.

use std::rc::Rc;
use std::sync::{Arc, Mutex};

use serde_json::{Map, Value};
use tilo_action_services::session_actions::INVITE_RESOURCE;
use tilo_actions::{ActionAddress, ApiError, ResourceSpec};
use tilo_clock::time::{Duration, Instant};
use tilo_desktop_model::{Layout, Workspace, WorkspaceId};
use tilo_lock::MutexRecover as _;
use tilo_service::{Service, Started, decode, offer, reading};
use tilo_session_core::desktop::host::chrome::ChromeIntent;
use tilo_session_core::desktop::host::contract::DesktopAsk;
use tilo_session_core::desktop::navigation::ChromeEffect;
use tilo_session_core::desktop::overlays::{Overlay, Overlays, Part, SwitcherScope};
use tilo_session_core::desktop::state::DesktopHandle;
use tilo_workspace_join::Role;

use crate::windows::{reaching, windows};
use tilo_session_client::followed_reading::FollowedReading as Followed;

/// What the device's lists are made from ([`DeviceLists::lists_key`]), one entry per resource: the
/// windows, the tray, the agents and the styles. An entry that moved is a reading that moved.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct ListsKey([(u64, u64, u64, bool); 11]);

/// The shell's windows, every workspace's: what the switcher, the dock and the launcher list.
pub(crate) const WINDOWS_RESOURCE: &str = "session:windows";
/// The running applications' tray items.
pub(crate) const TRAY_RESOURCE: &str = "session:tray";
/// The agents the person admitted at their MCP server.
pub(crate) const AGENTS_RESOURCE: &str = "session:agents";
/// The styles the device's installed packages offer, as the device's daemon publishes them in the
/// person's own workspace, with what failed in this session's shell marked on them.
pub(crate) const STYLES_RESOURCE: &str = tilo_workspace_service::styles::STYLES_APP;
/// The workspaces' folders on this computer, and whether what is put in them reached the server.
pub(crate) const FOLDERS_RESOURCE: &str = "session:folders";
/// The shell's open search: what is typed and the rows it found, as the launcher shows them.
pub(crate) const SEARCH_RESOURCE: &str = "session:search";
/// The empty shell's welcome cards, as the launcher offers them.
pub(crate) const LAUNCHPAD_RESOURCE: &str = "session:launchpad";
/// The notice the shell says in passing over the windows: what just happened, and what the person
/// can still do about it.
pub(crate) const NOTICE_RESOURCE: &str = "session:notice";
/// The picture the workspace in front shows behind its windows, as a view reads it.
pub(crate) const WALLPAPER_RESOURCE: &str = "session:wallpaper";

pub(crate) use tilo_device_surfaces::lists::{
    AgentsEffect, CloudFolder, Folder, Folders, Invite, InviteEffect, Launchpad, LaunchpadCard,
    Said, SaidAction, SaidEffect, Search, SearchGroup, SearchResult, ShippedWallpaper, Tray,
    TrayEffect, TrayItem, Wallpaper, WallpaperEffect,
};

/// The cloud storage mounts this computer's account service holds. One thread keeps them, so a
/// socket that stalls never holds the shell, and every session's reading reads the same list.
static CLOUD_MOUNTS: std::sync::OnceLock<Arc<Mutex<Vec<CloudFolder>>>> = std::sync::OnceLock::new();

/// Whether the cloud service answered its control socket yet: while it has not, a folder under
/// `~/Remote` is empty because nothing mounted it yet, never because the person keeps none.
static CLOUD_READY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// How long the cloud mounts are read again: an account signed in again, paused or gone shows
/// within this.
const CLOUD_READ_EVERY: std::time::Duration = std::time::Duration::from_secs(3);

/// The cloud storage accounts this computer mounts, as its account service last said.
pub(crate) fn cloud_mounts() -> Vec<CloudFolder> {
    let held = CLOUD_MOUNTS.get_or_init(|| {
        let reading: Arc<Mutex<Vec<CloudFolder>>> = Arc::default();
        let writing = Arc::clone(&reading);
        if let Err(error) = std::thread::Builder::new()
            .name("cloud-mounts".to_owned())
            .spawn(move || {
                loop {
                    let mounts = tilo_fs_client::cloud::default_socket()
                        .and_then(|socket| tilo_fs_client::cloud::CloudClient::connect(socket).ok())
                        .and_then(|mut client| client.mounts().ok());
                    if mounts.is_some() {
                        CLOUD_READY.store(true, std::sync::atomic::Ordering::Relaxed);
                    }
                    let folders: Vec<CloudFolder> = mounts
                        .as_deref()
                        .unwrap_or_default()
                        .iter()
                        .map(cloud_folder)
                        .collect();
                    if let Ok(mut held) = writing.lock() {
                        *held = folders;
                    }
                    std::thread::sleep(CLOUD_READ_EVERY);
                }
            })
        {
            tracing::warn!(%error, "the cloud mounts' reading thread did not start");
        }
        reading
    });
    held.lock().map(|held| held.clone()).unwrap_or_default()
}

/// Whether this computer's files service answered its control socket: `false` while the session
/// starts it, when the cloud folder's emptiness says nothing yet.
pub(crate) fn cloud_ready() -> bool {
    CLOUD_READY.load(std::sync::atomic::Ordering::Relaxed)
}

/// What the cloud mounts stood as, as one number: the lists move when an account, a place or a
/// health moved, or the service starts answering, so the shell reads them again.
fn cloud_revision(cloud: &[CloudFolder]) -> u64 {
    let mut hash = 14_695_981_039_346_656_037_u64;
    for folder in cloud {
        for part in [&folder.account, &folder.path, &folder.health] {
            for byte in part.bytes() {
                hash ^= u64::from(byte);
                hash = hash.wrapping_mul(1_099_511_628_211);
            }
        }
        hash ^= u64::from(folder.paused);
        hash = hash.wrapping_mul(1_099_511_628_211);
    }
    hash ^= u64::from(cloud_ready());
    hash = hash.wrapping_mul(1_099_511_628_211);
    hash
}

/// One mounted account as the reading lists it: where its folder stands and how its sync went.
fn cloud_folder(mount: &tilo_fs_client::cloud::CloudMount) -> CloudFolder {
    use tilo_fs_client::cloud::MountHealth;
    let health = if mount.paused {
        "paused"
    } else {
        match mount.health {
            Some(MountHealth::Healthy) => "in-sync",
            Some(MountHealth::Syncing) | None => "syncing",
            Some(MountHealth::Offline) => "offline",
            Some(MountHealth::NeedsAuthentication) => "sign-in",
            Some(MountHealth::Error) => "error",
        }
    };
    CloudFolder {
        account: mount.account.clone(),
        name: mount.mount_point.file_name().map_or_else(
            || mount.account.clone(),
            |name| name.to_string_lossy().into_owned(),
        ),
        path: mount.mount_point.to_string_lossy().into_owned(),
        health: health.to_owned(),
        paused: mount.paused,
    }
}

/// The glyph a welcome card shows: the app's own glyph where it opens one, and the shell's own for
/// inviting someone and catching up.
fn card_icon(card: tilo_session_core::desktop::launchpad::LaunchpadAction) -> String {
    match card.app_target() {
        Some((app, _)) => tilo_ui_base::icons::app_glyph(app, None).name().to_owned(),
        None if card.slug() == "invite" => tilo_ui_base::icons::Icon::UserPlus.name().to_owned(),
        None => tilo_ui_base::icons::Icon::History.name().to_owned(),
    }
}

/// The glyph a search kind's rows show: its kind's own, as the palette draws it.
fn kind_icon(kind: &str) -> String {
    use ui::search::system::{ResourceKind, icon_for_kind};
    let kind = match kind {
        "Actions" => ResourceKind::Action,
        "Apps" => ResourceKind::Application,
        "Notes" => ResourceKind::Note,
        "Records" => ResourceKind::Record,
        "Files" => ResourceKind::File,
        "Folders" => ResourceKind::Folder,
        "Creators" => ResourceKind::Creator,
        "Videos" => ResourceKind::Video,
        "Playlists" => ResourceKind::Playlist,
        "Tabs" => ResourceKind::Tab,
        "Window groups" => ResourceKind::WindowGroup,
        other => ResourceKind::Custom(other.to_owned()),
    };
    icon_for_kind(&kind).name().to_owned()
}

/// The surfaces the shell shows over its windows: the shell's own views.
/// What `show-surface` and `close-surface` open and close, whether the person asks on the
/// shell's surface or on the chrome's above it, so both open the one surface.
#[derive(Clone)]
pub(crate) struct Surfaces {
    /// The stack the panel's own app is placed in, with the shell's surface up.
    pub(crate) overlays: Overlays,
    /// The notifications the shell's own chrome counts and draws: where the one centre opens
    /// when the shell draws it, as the bar's bell opens it.
    pub(crate) notices: tilo_notifications_service::centre::DesktopNotifications,
    /// Whether the overview is the surface up, as the shell's own widgets fold behind it and as
    /// whoever asks for the shell's state reads it. It turns with the surface itself, so a person's
    /// press answers at once rather than a frame later.
    pub(crate) overview: Rc<std::cell::Cell<bool>>,
    /// The shell's desktop handle, read before opening the switcher so an empty walk never leaves
    /// the switcher up holding the keyboard.
    pub(crate) handle: DesktopHandle,
    /// Whether the emoji picker stands over the windows, as the shell's own view draws it. The
    /// shell that draws the screen owns its picker: the card is the shell's view, and the keys the
    /// person types into it are the shell's, so the session keeps where it is rather than the
    /// chrome's stack.
    pub(crate) emoji: Rc<std::cell::Cell<bool>>,
    /// Whether the About sheet stands over the windows, as the shell's own view draws it.
    pub(crate) about: Rc<std::cell::Cell<bool>>,
    /// Whether the power menu stands over the windows, as the shell's own view draws it: a popover
    /// under the bar's trailing end, which the session puts up from a chord, the panel's power
    /// button and its own published verb.
    pub(crate) power: Rc<std::cell::Cell<bool>>,
    /// Whose card the roster shows, by the person's presence key: empty for the roster itself, and
    /// `self` for the person at this device. Shared with the people resource the shell reads, so a
    /// press on a face asks for the card it draws.
    pub(crate) person: Rc<std::cell::RefCell<String>>,
}

/// The name the shell's own view gives the emoji picker, in what stands over the windows.
pub(crate) const EMOJI: &str = "emoji";
/// The name the shell's own view gives the About sheet, in what stands over the windows.
pub(crate) const ABOUT: &str = "about";
/// The name the shell's own view gives the power menu, in what stands over the windows.
pub(crate) const POWER: &str = "power";
/// The surface a held Super's key card makes the shell say it shows: a picture over the windows,
/// which takes no key.
pub(crate) const PEEK: &str = tilo_session_core::shell::PEEK_SURFACE;

impl Surfaces {
    /// The strips list's name in the stack: `show-strips` opens it and choosing a strip closes it.
    pub(crate) const STRIPS: &str = "strips";

    /// Show `surface` (`show-surface`): the one up closes, and any other opens.
    pub(crate) fn toggle(&self, surface: &str) {
        let was = self.overlays.here();
        self.caught_up();
        if surface == Self::STRIPS {
            if self.overlays.is_open(Part::Strips) {
                self.overlays.close(Part::Strips);
            } else {
                self.close_views();
                self.overlays.open(Part::Strips, None);
            }
            self.settled();
            return;
        }
        if surface == EMOJI {
            let opening = !self.emoji.get();
            self.close_views();
            self.emoji.set(opening);
            self.settled();
            return;
        }
        if surface == ABOUT {
            let opening = !self.about.get();
            self.close_views();
            self.about.set(opening);
            self.settled();
            return;
        }
        if surface == POWER {
            let opening = !self.power.get();
            self.close_views();
            self.set_power(opening);
            self.settled();
            return;
        }
        // Another surface opens: the shell's own views go down under it.
        self.emoji.set(false);
        self.about.set(false);
        self.set_power(false);
        if let Some(surface) = Overlay::named(surface) {
            if self.overlays.here() == surface {
                self.panel_closes();
                if surface == Overlay::Switcher {
                    self.overlays.forget_walk();
                }
                self.overlays.show(Overlay::Rest);
            } else {
                if surface == Overlay::Switcher
                    && crate::windows::switcher_walk_empty_in(
                        &self.handle,
                        SwitcherScope::Workspace,
                    )
                {
                    return;
                }
                self.panel_closes();
                self.reveal(was, surface);
            }
        } else {
            self.panel_closes();
        }
        self.clear_beside();
        self.settled();
    }

    /// Show the surface `name` names (`show-surface`), whether or not it is up.
    pub(crate) fn open(&self, name: &str) {
        let was = self.overlays.here();
        self.caught_up();
        if name == Self::STRIPS {
            self.close_views();
            self.overlays.open(Part::Strips, None);
            self.settled();
            return;
        }
        if name == EMOJI {
            self.close_views();
            self.emoji.set(true);
            self.settled();
            return;
        }
        if name == ABOUT {
            self.close_views();
            self.about.set(true);
            self.settled();
            return;
        }
        if name == POWER {
            self.close_views();
            self.set_power(true);
            self.settled();
            return;
        }
        // Another surface opens: the shell's own views go down under it.
        self.emoji.set(false);
        self.about.set(false);
        self.set_power(false);
        if let Some(surface) = Overlay::named(name) {
            if surface == Overlay::Switcher
                && crate::windows::switcher_walk_empty_in(&self.handle, SwitcherScope::Workspace)
            {
                if self.overlays.here() == Overlay::Switcher {
                    self.overlays.forget_walk();
                    self.overlays.show(Overlay::Rest);
                    self.settled();
                }
                return;
            }
            self.panel_closes();
            self.reveal(was, surface);
        } else {
            self.panel_closes();
        }
        self.clear_beside();
        self.settled();
    }

    /// Show the shell's surface `surface`, with what it carries of the person's search: the
    /// overview keeps the query only when they reached it from the launcher, so a search the
    /// launcher holds for its own next open never filters the windows the overview shows.
    fn reveal(&self, was: Overlay, surface: Overlay) {
        if surface == Overlay::Overview && was != Overlay::Overview && was != Overlay::Launcher {
            self.overlays.forget_spotlight();
        }
        self.overlays.show(surface);
    }

    /// Show the history on what the person opened lately of `app` or of `kind` (both empty for
    /// everything), whether or not it is up.
    pub(crate) fn history(&self, app: &str, kind: &str) {
        self.caught_up();
        self.panel_closes();
        self.overlays.history(app, kind);
        self.clear_beside();
        self.settled();
    }

    /// One surface at a time: the shell's own popovers go down under the shell's view of the surface
    /// just opened.
    fn clear_beside(&self) {
        if self.overlays.here() == Overlay::Rest {
            return;
        }
        self.clear_panel();
    }

    /// Take every popover of the shell's own down: a surface outside its stack is coming up instead.
    pub(crate) fn clear_panel(&self) {
        for part in Part::ALL {
            if part.stands_beside() {
                self.overlays.close(part);
            }
        }
    }

    /// One surface at a time: the shell's view goes down under the shell's own popover or the
    /// panel's app.
    pub(crate) fn clear_shell(&self) {
        self.caught_up();
        if self.overlays.here() == Overlay::Rest {
            return;
        }
        self.overlays.show(Overlay::Rest);
        self.settled();
    }

    /// Take the shell's own views down: the picker and the About sheet, and the surface and the
    /// popovers under them. One surface stands at a time, so opening another closes theirs.
    fn close_views(&self) {
        self.emoji.set(false);
        self.about.set(false);
        self.set_power(false);
        self.clear_shell();
        self.clear_panel();
    }

    /// Whether the shell's own view draws the emoji picker now.
    pub(crate) fn emoji_open(&self) -> bool {
        self.emoji.get()
    }

    /// Whether the shell's own view draws the About sheet now.
    pub(crate) fn about_open(&self) -> bool {
        self.about.get()
    }

    /// Put away what the shell shows over its windows, topmost first: the emoji picker, the About
    /// sheet, the strips list, or whichever surface the stack names. False when nothing stands over
    /// the windows. Escape answers here, so a key and the person's own press close the same way.
    pub(crate) fn close_top(&self) -> bool {
        if self.emoji.get() {
            self.emoji.set(false);
            return true;
        }
        if self.about.get() {
            self.about.set(false);
            return true;
        }
        if self.power.get() {
            self.set_power(false);
            return true;
        }
        if self.overlays.is_open(Part::Strips) {
            self.overlays.close(Part::Strips);
            return true;
        }
        if self.overlays.here() != Overlay::Rest {
            self.overlays.show(Overlay::Rest);
            self.settled();
            return true;
        }
        false
    }

    /// Whether the shell's own view draws the power menu now.
    pub(crate) fn power_open(&self) -> bool {
        self.power.get()
    }

    /// Put the power menu up or take it down: the flag the shell's reading draws from and the
    /// part of the stack Escape, a press outside and the keyboard answer are one state.
    pub(crate) fn set_power(&self, open: bool) {
        if self.power.get() == open {
            return;
        }
        self.power.set(open);
        if open {
            self.overlays.open(Part::Power, None);
        } else {
            self.overlays.close(Part::Power);
        }
    }

    /// Follow the stack with the shell's own power menu: a surface it closed (Escape, a press
    /// outside it, another surface coming up) is not one the shell still draws.
    pub(crate) fn settle_power(&self) {
        if self.power.get() && !self.overlays.is_open(Part::Power) {
            self.power.set(false);
            // The stack took it down and asked the widget that draws it to follow: the shell has,
            // and says so, so the part stands closed and may be opened again by a later press.
            self.overlays.close(Part::Power);
        }
    }

    /// Whether any of the shell's own popovers stands over the windows now.
    pub(crate) fn beside_up(&self) -> bool {
        Part::ALL
            .into_iter()
            .filter(|part| !Self::drawn_by_the_shell(*part))
            .any(|part| part.stands_beside() && self.overlays.is_open(part))
    }

    /// Whether the shell's own view draws `part` instead of the shell, so what the shell keeps in
    /// that part stands over nothing: the shell's launcher is the search under the shell's screen,
    /// as the quick settings are the shell's view of them. A popover nobody draws is not a surface
    /// the person is looking at, so it neither takes the shell's surface down nor keeps its keys.
    fn drawn_by_the_shell(part: Part) -> bool {
        part == Part::Search
    }

    /// Close `surface` (`close-surface`), when it is the one up.
    pub(crate) fn close(&self, surface: &str) {
        self.caught_up();
        if surface == Self::STRIPS {
            self.overlays.close(Part::Strips);
            self.settled();
            return;
        }
        if surface == EMOJI {
            self.emoji.set(false);
            return;
        }
        if surface == ABOUT {
            self.about.set(false);
            return;
        }
        if surface == POWER {
            self.set_power(false);
            self.settled();
            return;
        }
        if let Some(surface) = Overlay::named(surface) {
            self.overlays.hide(surface);
        }
        self.settled();
    }

    /// Close the panel when a surface of the shell's own opens: one surface stands at a time,
    /// so the centre is not opened behind the panel that asked for it.
    fn panel_closes(&self) {
        if self.overlays.is_open(Part::QuickSettings) {
            self.overlays.close(Part::QuickSettings);
        }
    }

    /// Read the overview as the flag has it before a surface turns: the shell's own chrome opens and
    /// closes it too (its action, its keys, Escape), and a press answers what the person sees.
    fn caught_up(&self) {
        let here = self.overlays.here() == Overlay::Overview;
        if self.overview.get() && !here {
            self.overlays.show(Overlay::Overview);
        } else if !self.overview.get() && here {
            self.overlays.show(Overlay::Rest);
        }
    }

    /// Keep the shell's reading of the overview in step with the surface just changed: the shell
    /// folds behind it and its state names it as up the moment the person's press opens it,
    /// instead of after the shell's next frame.
    fn settled(&self) {
        self.overview.set(self.overlays.here() == Overlay::Overview);
    }
}

/// The two results shown by the invite resource. They arrive after the
/// initiating press, sometimes after the confirmation sheet has closed.
#[derive(Default)]
struct Issued {
    revision: u64,
    ticket: Option<(Instant, zeroize::Zeroizing<String>)>,
    link: String,
}

impl Issued {
    /// The daemon decides whether a code can be spent. Retire the local copy
    /// from Settings too, including when nobody has used the device for a while.
    fn expire_ticket(&mut self) {
        if self
            .ticket
            .as_ref()
            .is_some_and(|(until, _)| tilo_clock::now() >= *until)
        {
            self.ticket = None;
            self.revision = self.revision.wrapping_add(1);
        }
    }

    fn revision(&mut self) -> u64 {
        self.expire_ticket();
        self.revision
    }

    /// Other apps use this resource to open links and show the pairing sheet.
    /// They need its address, but neither credential from a previous press in Settings.
    fn invite_for(&mut self, app: &str, workspace: String) -> Invite {
        let mut invite = Invite {
            workspace,
            ..Invite::default()
        };
        if app == tilo_app_id::apps::SETTINGS {
            self.expire_ticket();
            if let Some((_, code)) = &self.ticket {
                invite.ticket.clone_from(code);
            }
            invite.link.clone_from(&self.link);
        }
        invite
    }

    fn device_ticket(&mut self, answer: &Value, requested: Instant) -> Result<(), String> {
        let code = answer
            .get("ticket")
            .and_then(Value::as_str)
            .filter(|code| !code.is_empty())
            .ok_or("This computer did not return a device code")?;
        let lifetime = Duration::from_nanos(tilo_device_identity::login::TICKET_LIFETIME_NS);
        let until = requested
            .checked_add(lifetime)
            .ok_or("Cannot calculate when the device code expires")?;
        self.ticket = Some((until, zeroize::Zeroizing::new(code.to_owned())));
        self.revision = self.revision.wrapping_add(1);
        Ok(())
    }

    fn invitation(&mut self, link: &str) {
        link.clone_into(&mut self.link);
        self.revision = self.revision.wrapping_add(1);
    }
}

/// The shell as the session reads it. See the module docs.
pub(crate) struct DeviceLists {
    /// The pictures the workspaces show, as the person chose them.
    pub(crate) wallpapers: std::sync::Arc<crate::wallpapers::Wallpapers>,
    /// The content a chosen file's address names, kept on the device's one shelf.
    pub(crate) content: std::sync::Arc<crate::record_content::RecordContent>,
    pub(crate) handle: DesktopHandle,
    pub(crate) person: String,
    /// The surfaces the shell shows over its windows, and where they stand.
    pub(crate) surfaces: Surfaces,
    /// What is live now, as `device.live` reads it.
    pub(crate) live: Rc<crate::live_list::Sources>,
    /// The running applications' tray items, when their watcher serves: the bar shows them,
    /// and the person's clicks go back through it.
    pub(crate) tray: Option<std::sync::Arc<tilo_tray::Tray>>,
    /// The agents the person admitted at its MCP server: each works here as itself, and the bar
    /// shows it as its own presence.
    pub(crate) agent_sessions: std::sync::Arc<crate::agent_sessions::AgentSessions>,
    /// How the person's workspaces stand, as the device's daemon publishes them: an invitation is
    /// asked of the workspace through it, and the links out of it keep this device dialable.
    pub(crate) view: Option<std::sync::Arc<crate::workspace_view::WorkspaceView>>,
    /// What the shell asks the session for while it runs: opening the invite sheet, which is the
    /// session's own surface and not a layer the shell draws.
    pub(crate) asks:
        Rc<std::cell::RefCell<Vec<tilo_session_core::desktop::host::contract::DesktopAsk>>>,
    /// The styles the device's installed packages offer, as its daemon publishes them in the
    /// person's own workspace (shell.md §6): what the person's switch offers. It moves when a
    /// package is installed or taken away.
    pub(crate) styles: Followed<tilo_workspace_service::styles::StyleList>,
    /// The styles the shell this session runs offers, from its own package: what a session the
    /// device's daemon does not serve lists, so it still offers a layout to pick (`shell.md` §6,
    /// "Nothing can lock a person out"). Empty for a session the daemon serves, whose list is the
    /// daemon's.
    pub(crate) shell_styles: Rc<std::cell::RefCell<Vec<tilo_workspace_service::styles::Style>>>,
    /// The styles that failed in this session's shell, marked on what it shows of them.
    pub(crate) failed_styles: Rc<std::cell::RefCell<crate::styles::Failed>>,
    /// The style the person's record names, as the session last read it, and the revision of
    /// that reading: the styles reading publishes it, so the shell draws the person's style
    /// without reading the record its own screen is drawn from.
    pub(crate) chosen_style: Rc<std::cell::RefCell<(u64, String)>>,
    issued: Arc<Mutex<Issued>>,
    /// The workspaces' folders on this computer, as the device's daemon last said each stands.
    pub(crate) folders: Followed<tilo_workspace_service::files::FolderList>,
    /// The apps this device lists, whose generation says which welcome cards stand here.
    pub(crate) lists_source: crate::lists::Lists,
    /// What the lists were last published from.
    pub(crate) lists: Option<ListsKey>,
    /// The passing notice last published, so one appearing, changing or going is a reading that
    /// moved.
    pub(crate) notice_seen: Option<ui::window_toolbar::ToolbarNotice>,
    /// Where the folders each workspace's tree is projected at go, for the chosen files' table:
    /// a worker of its own reads the mount roots beside them and hands both to the table.
    pub(crate) chosen_mounts: Option<std::sync::mpsc::Sender<Vec<(String, std::path::PathBuf)>>>,
}

/// The pieces a session's shell is made of, once: the same agent sessions, surfaces and records
/// reach the shell's reading and every part of the shell.
pub(crate) struct Shared {
    pub(crate) agent_sessions: std::sync::Arc<crate::agent_sessions::AgentSessions>,
    pub(crate) handle: DesktopHandle,
    pub(crate) person: String,
    pub(crate) live: Rc<crate::live_list::Sources>,
    pub(crate) surfaces: Surfaces,
    pub(crate) tray: Option<std::sync::Arc<tilo_tray::Tray>>,
    pub(crate) view: Option<std::sync::Arc<crate::workspace_view::WorkspaceView>>,
    pub(crate) asks:
        Rc<std::cell::RefCell<Vec<tilo_session_core::desktop::host::contract::DesktopAsk>>>,
    pub(crate) folders: Followed<tilo_workspace_service::files::FolderList>,
    pub(crate) styles: Followed<tilo_workspace_service::styles::StyleList>,
    /// The styles the shell this session runs offers, filled once the shell's package is read.
    pub(crate) shell_styles: Rc<std::cell::RefCell<Vec<tilo_workspace_service::styles::Style>>>,
    /// The style the person's record names, as the session last read it, with the revision of
    /// that reading ([`Shell::follow_chosen_style`]): what the styles reading publishes and what
    /// a failed read of the record never drops.
    pub(crate) chosen_style: Rc<std::cell::RefCell<(u64, String)>>,
    pub(crate) lists: crate::lists::Lists,
    /// The pictures the workspaces show, as the person chose them: what the shell's wallpaper is.
    pub(crate) wallpapers: std::sync::Arc<crate::wallpapers::Wallpapers>,
    /// The content a chosen file's address names, kept on the device's one shelf.
    pub(crate) content: std::sync::Arc<crate::record_content::RecordContent>,
    /// The files the person chose for apps outside any workspace: the table a choice's node is
    /// read against where the workspaces stand.
    pub(crate) chosen: Option<std::sync::Arc<tilo_dialogs::chosen::ChosenTable>>,
}

/// A factory making the session's shell: called once for the shell's own service and once for the
/// shell, each a view of the same agent sessions, surfaces, records and styles.
pub(crate) fn device_lists_from(shared: Shared) -> impl Fn() -> DeviceLists {
    let failed_styles = Rc::new(std::cell::RefCell::new(crate::styles::Failed::default()));
    let issued = Arc::new(Mutex::new(Issued::default()));
    let chosen_mounts = shared.chosen.clone().and_then(chosen_mounts);
    move || DeviceLists {
        agent_sessions: std::sync::Arc::clone(&shared.agent_sessions),
        handle: shared.handle.clone(),
        person: shared.person.clone(),
        live: Rc::clone(&shared.live),
        surfaces: shared.surfaces.clone(),
        tray: shared.tray.clone(),
        view: shared.view.clone(),
        asks: Rc::clone(&shared.asks),
        styles: shared.styles.clone(),
        shell_styles: Rc::clone(&shared.shell_styles),
        failed_styles: Rc::clone(&failed_styles),
        chosen_style: Rc::clone(&shared.chosen_style),
        issued: Arc::clone(&issued),
        folders: shared.folders.clone(),
        lists_source: shared.lists.clone(),
        wallpapers: std::sync::Arc::clone(&shared.wallpapers),
        content: std::sync::Arc::clone(&shared.content),
        chosen_mounts: chosen_mounts.clone(),
        lists: None,
        notice_seen: None,
    }
}

/// The worker that tells `chosen` where the person's workspaces stand: the folders each tree is
/// projected at, as the loop sends them, with the roots the mount's `.workspaces/<id>` layout
/// stands under, which it reads itself. Looking for a mount root is a path walk, which waits on
/// the disk and never runs on the session's loop. Each reading goes in the order it was sent,
/// and one that came behind a newer one is skipped. `None` when no worker could start: no choice
/// then names its node, which the error says.
fn chosen_mounts(
    chosen: std::sync::Arc<tilo_dialogs::chosen::ChosenTable>,
) -> Option<std::sync::mpsc::Sender<Vec<(String, std::path::PathBuf)>>> {
    let (sends, projected) = std::sync::mpsc::channel::<Vec<(String, std::path::PathBuf)>>();
    let started = std::thread::Builder::new()
        .name("chosen-mounts".into())
        .spawn(move || {
            while let Ok(mut latest) = projected.recv() {
                while let Ok(newer) = projected.try_recv() {
                    latest = newer;
                }
                chosen.set_mounts(tilo_dialogs::chosen::Mounts {
                    projected: latest,
                    layout: tilo_app_launch::downloaded::workspace_roots(),
                });
            }
        });
    match started {
        Ok(_) => Some(sends),
        Err(error) => {
            tracing::error!(%error, "the files people chose name no node of a workspace: the worker that reads where the workspaces stand did not start");
            None
        }
    }
}

/// The styles `offered` with the styles the shell this session runs offers beside them: the
/// device's list from its daemon, and the layout's own styles from the package the shell draws,
/// each style listed once. A session the device's daemon does not serve — a headless one — has no
/// list to follow, and still offers the layout's own styles, so nothing locks a person out of
/// them (`shell.md` §6).
fn with_shell_styles(
    mut offered: Vec<tilo_workspace_service::styles::Style>,
    shell: &[tilo_workspace_service::styles::Style],
) -> Vec<tilo_workspace_service::styles::Style> {
    for style in shell {
        if !offered.iter().any(|held| held.style == style.style) {
            offered.push(style.clone());
        }
    }
    offered
}

impl DeviceLists {
    /// Make the picture a chosen file holds this workspace's wallpaper: kept where the shell
    /// reads a picture of the person's own, and chosen in the appearance the person's devices
    /// read.
    fn use_picture(&self, url: &str) -> Result<Started, ApiError> {
        let hash = wallpaper_hash(url)
            .ok_or_else(|| ApiError::InvalidArguments(crate::i18n::t("wallpaper-not-a-picture")))?;
        let workspace = self
            .handle
            .read(|tree| {
                tree.active_workspace()
                    .map(|workspace| workspace.id().to_string())
            })
            .ok_or_else(|| ApiError::Unavailable {
                code: "no_workspace".to_owned(),
                reason: "There is no workspace in front".to_owned(),
            })?;
        let bytes =
            self.content
                .read_put(&workspace, hash)
                .ok_or_else(|| ApiError::Unavailable {
                    code: "picture_not_here".to_owned(),
                    reason: "The picture has not reached this device yet".to_owned(),
                })?;
        tilo_wallpapers::keep_custom_picture(&bytes).map_err(|error| {
            ApiError::InvalidArguments(format!("the picture is not kept: {error}"))
        })?;
        settings_store::appearance::WALLPAPER
            .set(Some(tilo_wallpapers::CUSTOM.to_owned()))
            .map_err(|error| ApiError::InvalidArguments(error.to_string()))?;
        Ok(Started::Done(tilo_actions::ActionOutput::default()))
    }

    /// What the lists are made from, without making them.
    fn lists_key(&self) -> ListsKey {
        ListsKey([
            (
                self.handle.revision(),
                // Which apps stopped answering is the compositor's: it changes without the tree.
                self.handle.unresponsive_revision(),
                self.surfaces.overlays.revision(),
                self.surfaces.overlays.revealed(tilo_clock::now()),
            ),
            // A window's shape is the compositor's too: a resize changes the place a view
            // picturing it takes, without the tree moving.
            (
                self.handle.window_sizes_revision(),
                self.handle.other_screens_revision(),
                0,
                false,
            ),
            (
                self.tray.as_ref().map_or(0, |tray| tray.revision()),
                // Each item's badge is its app's unread count: an arrival or a change of the
                // person's badge policy is a tray reading that moved.
                self.surfaces.notices.revision(),
                0,
                false,
            ),
            (self.agent_sessions.revision(), 0, 0, false),
            (
                self.styles.revision(),
                self.failed_styles.borrow().revision,
                0,
                false,
            ),
            // The style the person's record names: the shell draws it, so a change of it is a
            // reading that moved.
            (self.chosen_style.borrow().0, 0, 0, false),
            (
                self.folders.revision(),
                cloud_revision(&cloud_mounts()),
                0,
                false,
            ),
            (self.issued.lock_recover().revision(), 0, 0, false),
            (self.handle.search_revision(), 0, 0, false),
            (self.lists_source.snapshot().0, 0, 0, false),
            {
                let (rows, board, playing) = self.live.revision();
                (rows, board, playing, false)
            },
        ])
    }

    /// The reading of one of the lists, by its resource.
    fn list(&self, app: &str, resource: &str) -> Option<Value> {
        match resource {
            WINDOWS_RESOURCE => Some(reading(&crate::windows::Windows {
                all: self
                    .handle
                    .read(|tree| self.windows_reaching(tree, tilo_clock::now())),
                displays: self.handle.read(crate::windows::displays),
                other_screens: crate::windows::other_screens(&self.handle, app),
            })),
            TRAY_RESOURCE => Some(reading(&Tray {
                items: self.tray_items(),
            })),
            AGENTS_RESOURCE => Some(reading(&crate::agent_sessions::Agents {
                sessions: self.agent_sessions.readings(),
            })),
            STYLES_RESOURCE => Some(reading(&tilo_workspace_service::styles::StyleList {
                offered: with_shell_styles(
                    self.failed_styles
                        .borrow()
                        .marked(self.styles.get().offered),
                    &self.shell_styles.borrow(),
                ),
                current: self.chosen_style.borrow().1.clone(),
            })),
            FOLDERS_RESOURCE => {
                let folders: Vec<Folder> = self
                    .folders
                    .get()
                    .folders
                    .into_iter()
                    .map(Folder::from)
                    .collect();
                // The chosen files' table reads a choice's node against where the person's
                // workspaces stand: the folder each tree is projected at here, and the roots the
                // mount's `.workspaces/<id>` layout stands under. A choice names a node only when
                // its path lies under one of these, never because a folder is called
                // `.workspaces`.
                if let Some(chosen_mounts) = &self.chosen_mounts {
                    // The worker is gone only with the session: nothing is left to tell.
                    let _ = chosen_mounts.send(
                        folders
                            .iter()
                            .filter(|folder| !folder.path.is_empty())
                            .map(|folder| {
                                (
                                    folder.workspace.clone(),
                                    std::path::PathBuf::from(&folder.path),
                                )
                            })
                            .collect(),
                    );
                }
                Some(reading(&Folders {
                    folders,
                    cloud: cloud_mounts(),
                    cloud_ready: cloud_ready(),
                }))
            }
            SEARCH_RESOURCE => Some(reading(&self.search())),
            WALLPAPER_RESOURCE => Some(reading(&self.wallpaper())),
            LAUNCHPAD_RESOURCE => Some(reading(&Launchpad {
                cards: crate::host_actions::cards(&self.lists_source)
                    .into_iter()
                    .map(|card| LaunchpadCard {
                        slug: card.slug().to_owned(),
                        label: card.label(),
                        icon: card_icon(card),
                    })
                    .collect(),
            })),
            NOTICE_RESOURCE => Some(reading(&self.said())),
            crate::live_list::RESOURCE => Some(reading(&self.live.read())),
            INVITE_RESOURCE => {
                let workspace = self.handle.read(|tree| {
                    tree.active_workspace()
                        .map(|workspace| workspace.id().to_string())
                        .unwrap_or_default()
                });
                let invite = self.issued.lock_recover().invite_for(app, workspace);
                Some(reading(&invite))
            }
            _ => None,
        }
    }

    /// The shell's open search, as the launcher lists it: the rows the search found and what it
    /// says about them.
    fn search(&self) -> Search {
        let open = self.handle.search_open();
        let (query, rows) = self.handle.search_rows();
        // The rows come ranked, kind by kind; a kind the ranking split (two availabilities) is
        // listed once, its rows kept in the order they came.
        let mut groups: Vec<SearchGroup> = Vec::new();
        for (at, row) in rows.into_iter().enumerate() {
            let index = i64::try_from(at).unwrap_or(i64::MAX);
            let result = SearchResult {
                icon: row.icon,
                resource: row.resource,
                index,
                key: row.key,
                title: row.title,
                subtitle: row.subtitle.unwrap_or_default(),
                facts: row.facts,
            };
            match groups.iter_mut().find(|group| group.kind == row.kind) {
                Some(group) => group.rows.push(result),
                None => groups.push(SearchGroup {
                    icon: kind_icon(&row.kind),
                    kind: row.kind,
                    rows: vec![result],
                }),
            }
        }
        let (found_kinds, chosen_kinds) = if open {
            self.handle.search_kinds()
        } else {
            (Vec::new(), Vec::new())
        };
        Search {
            query,
            open,
            scope: if open {
                self.handle.search_scope().unwrap_or_default()
            } else {
                String::new()
            },
            searching: open && self.handle.search_searching(),
            expecting: open && self.handle.search_expecting(),
            kinds: found_kinds,
            chosen: chosen_kinds,
            selected: if open {
                self.handle.search_selected_key().unwrap_or_default()
            } else {
                String::new()
            },
            groups,
        }
    }

    /// The picture the workspace in front shows behind its windows, by the name the person's
    /// choice gives it.
    fn wallpaper(&self) -> Wallpaper {
        let active = self.handle.read(|tree| {
            tree.active_workspace()
                .map(|workspace| workspace.id().to_string())
        });
        let picture = active
            .as_deref()
            .and_then(|workspace| self.wallpapers.value(workspace))
            .unwrap_or_default();
        Wallpaper {
            picture,
            shipped: tilo_wallpapers::default_wallpaper()
                .map_or_else(String::new, |wallpaper| wallpaper.id.clone()),
            catalogue: shipped_wallpapers().to_vec(),
        }
    }

    /// The passing notice the shell says over the windows now, as the reading spells it: empty
    /// while nothing just happened.
    fn said(&self) -> Said {
        self.handle
            .notice()
            .borrow()
            .get()
            .map(|notice| Said {
                text: notice.text.clone(),
                kind: serde_json::to_value(notice.kind)
                    .ok()
                    .and_then(|kind| kind.as_str().map(str::to_owned))
                    .unwrap_or_default(),
                actions: notice
                    .actions
                    .iter()
                    .map(|action| SaidAction {
                        id: action.id.clone(),
                        name: action.name.clone(),
                        icon: action.icon.clone(),
                    })
                    .collect(),
            })
            .unwrap_or_default()
    }

    /// When the shell has something to draw that it has not drawn yet, without a frame in between:
    /// the instant the switcher's panel comes up while Alt is held on it.
    pub(crate) fn next_deadline(&self) -> Option<tilo_clock::time::Instant> {
        self.surfaces.overlays.deadline(tilo_clock::now())
    }

    /// The shell's windows, with the one the switcher's walk has reached marked focused while its
    /// panel shows: the tile its walk chose is the one lifted. A quick flick shows no panel, so it
    /// lifts nothing either.
    fn windows_reaching(
        &self,
        tree: &Layout,
        now: tilo_clock::time::Instant,
    ) -> Vec<crate::windows::Window> {
        let mut windows = windows(tree, &self.handle);
        // The app as people know it, never the id: a window is named by what it shows, and its
        // `app_title` is a person's own name for the window, not its app's name.
        for window in &mut windows {
            window.origin_app = crate::app_names::app_name(&window.app_key);
        }
        if self.surfaces.overlays.revealed(now)
            && let Some(at) = reaching(&self.surfaces.overlays, &windows, tree.active)
        {
            for (index, window) in windows.iter_mut().enumerate() {
                window.focused = index == at;
            }
        }
        windows
    }

    /// The running applications' tray items, in the order they registered: each's key, the app's
    /// own words for it, whether choosing it opens a menu rather than its window, and the app's
    /// own unread count. An item the protocol asks to hide (`Passive`) is left out, as the bar
    /// draws none of it.
    fn tray_items(&self) -> Vec<TrayItem> {
        self.tray.as_ref().map_or_else(Vec::new, |tray| {
            tray.snapshot()
                .into_iter()
                .filter(|item| item.status != tilo_tray::ItemStatus::Passive)
                .map(|item| {
                    let badge = item
                        .address
                        .owner_app
                        .as_deref()
                        .map_or(0, |app| i64::from(self.surfaces.notices.app_badge(app)));
                    TrayItem {
                        key: item.key,
                        title: if item.title.trim().is_empty() {
                            item.id
                        } else {
                            item.title
                        },
                        menu: item.item_is_menu,
                        badge,
                        attention: item.status == tilo_tray::ItemStatus::NeedsAttention,
                        menu_entries: item
                            .menu
                            .into_iter()
                            .map(|entry| tilo_device_surfaces::lists::TrayMenuEntry {
                                entry_id: i64::from(entry.id),
                                label: entry.label,
                                enabled: entry.enabled,
                                toggled: entry.toggled,
                            })
                            .collect(),
                    }
                })
                .collect()
        })
    }
}

impl DeviceLists {
    /// The id of the shell's workspace `key`, or of the workspace in front when the caller names
    /// none.
    fn workspace_id(&self, workspace: Option<&str>) -> Result<WorkspaceId, ApiError> {
        let workspace_id = self.handle.read(|tree| {
            let workspace = match workspace {
                Some(key) => tree
                    .workspaces
                    .iter()
                    .find(|candidate| candidate.id().to_string() == key),
                None => tree.active_workspace(),
            };
            workspace.map(Workspace::id)
        });
        workspace_id.ok_or_else(|| match workspace {
            Some(key) => {
                ApiError::InvalidArguments(format!("there is no workspace {key} on this device"))
            }
            None => ApiError::Failed("no workspace is in front".to_owned()),
        })
    }

    /// The invitations into a workspace this device's person made that are still redeemable, as the
    /// workspace's host lists them: its id in hex, the part it grants, whom it is addressed to, how
    /// it names them and when it lapses. The same list says whether a link is out, which keeps
    /// this device dialable ([`crate::workspace_view::WorkspaceView::invitations_open`]).
    fn invitations(&self, workspace: Option<&str>) -> Result<Started, ApiError> {
        let view = self.view()?;
        let workspace_id = self.workspace_id(workspace)?;
        let asked = view
            .ask_holder(
                workspace_id,
                tilo_workspace_service::workspaces::INVITATIONS,
                serde_json::Map::new(),
            )
            .ok_or_else(no_holder)?;
        Ok(answered_by_service(asked, Ok))
    }

    /// Cancel one of them, from the device that issued it: the link admits nobody from now on.
    fn cancel_invitation(
        &self,
        invite: &str,
        workspace: Option<&str>,
    ) -> Result<Started, ApiError> {
        let view = self.view()?;
        let workspace_id = self.workspace_id(workspace)?;
        let mut arguments = serde_json::Map::new();
        arguments.insert("invite".to_owned(), invite.into());
        let asked = view
            .ask_holder(
                workspace_id,
                tilo_workspace_service::workspaces::CANCEL_INVITATION,
                arguments,
            )
            .ok_or_else(no_holder)?;
        Ok(answered_by_service(asked, Ok))
    }

    /// Hand out a link into a workspace, made by this device's own person: the invitation the shell
    /// lists from now on, in the text another device joins with.
    fn issue_invitation(
        &self,
        role: Option<&str>,
        invitee_name: Option<String>,
        recipient: Option<&str>,
        expires_in_seconds: Option<u64>,
        workspace: Option<&str>,
    ) -> Result<Started, ApiError> {
        let view = self.view()?;
        let workspace_id = self.workspace_id(workspace)?;
        // A workspace whose governance this device reads, and which does not let this person
        // invite, is refused for that reason, before it reaches anywhere: what an app shares is
        // what its person may hand out, and a member who may not invite learns which part of the
        // ask they lack. A workspace still being taken in has no part to read here yet; the ask
        // waits for its holder, which judges the invitation once the part is held.
        if view.invite_refused(&workspace_id.to_string()) {
            return Err(ApiError::Failed(
                "the person's part in this workspace may not invite".to_owned(),
            ));
        }
        let (role, makes_administrator) = match role {
            None => (Role::Editor, false),
            // An administrator joins as an Editor and is made one by the
            // invitation's own grant, which only someone who may make
            // administrators can issue.
            Some("administrator") => (Role::Editor, true),
            Some(name) => (
                Role::parse(name)
                    .filter(|role| role.assignable())
                    .ok_or_else(|| {
                        ApiError::InvalidArguments(format!("`{name}` is no part of a workspace"))
                    })?,
                false,
            ),
        };
        let recipient = recipient
            .map(|person| {
                let not_a_key = || {
                    ApiError::InvalidArguments(format!(
                        "`{person}` is not a person's key, 64 hex characters"
                    ))
                };
                let key = hex::decode(person).map_err(|_| not_a_key())?;
                <[u8; 32]>::try_from(key.as_slice()).map_err(|_| not_a_key())
            })
            .transpose()?;
        let invitee_name = match (invitee_name, recipient) {
            (None, Some(recipient)) => view.name_of(&workspace_id.to_string(), recipient),
            (name, _) => name,
        };
        let expires_in = expires_in_seconds.unwrap_or(DEFAULT_INVITE_SECONDS);
        let mut arguments = serde_json::Map::new();
        let place = if makes_administrator {
            "administrator"
        } else {
            role.key()
        };
        arguments.insert("role".to_owned(), place.into());
        arguments.insert("expires_in_seconds".to_owned(), expires_in.into());
        if let Some(name) = &invitee_name {
            arguments.insert("invitee_name".to_owned(), name.clone().into());
        }
        if let Some(recipient) = recipient {
            arguments.insert("recipient".to_owned(), hex::encode(recipient).into());
        }
        let asked = view
            .ask_holder(
                workspace_id,
                tilo_actions::remote::WORKSPACE_INVITE,
                arguments,
            )
            .ok_or_else(no_holder)?;
        let role = role.key();
        let kept = std::sync::Arc::clone(&self.issued);
        Ok(answered_by_service(asked, move |issued| {
            let signed = issued
                .get("invitation")
                .and_then(Value::as_str)
                .map(hex::decode)
                .transpose()
                .map_err(|_| "the workspace's holder sent an invalid invitation".to_owned())?
                .ok_or("the workspace's holder answered no invitation")?;
            // Older holders do not serve the compact lookup, so use the signed link they can admit.
            let link = issued
                .get("native_link")
                .and_then(Value::as_str)
                .map_or_else(
                    || tilo_workspace_join::native_invitation_link(&signed),
                    str::to_owned,
                );
            kept.lock_recover().invitation(&link);
            Ok(serde_json::json!({
                "invite": issued.get("invite"),
                "link": link,
                "invitation": tilo_workspace_join::encode_invitation_text(&signed),
                "role": role,
                "administrator": makes_administrator,
                "expires_at_ns": issued.get("expires_at_ns"),
            }))
        }))
    }

    /// What an invitation verb answers, when `effect` is one of them: the links that still work,
    /// one made, or one taken back.
    fn invitation(&self, effect: &InviteEffect) -> Option<Result<Started, ApiError>> {
        match effect {
            InviteEffect::Invitations { workspace } => Some(self.invitations(workspace.as_deref())),
            InviteEffect::IssueInvitation {
                role,
                invitee_name,
                recipient,
                expires_in_seconds,
                workspace,
            } => Some(self.issue_invitation(
                role.as_deref(),
                invitee_name.clone(),
                recipient.as_deref(),
                *expires_in_seconds,
                workspace.as_deref(),
            )),
            InviteEffect::CancelInvitation { invite, workspace } => {
                Some(self.cancel_invitation(invite, workspace.as_deref()))
            }
            _ => None,
        }
    }

    /// The person's workspaces as the device's daemon keeps them: a workspace is asked through
    /// it, and a session that reaches no daemon asks none.
    fn view(&self) -> Result<&std::sync::Arc<crate::workspace_view::WorkspaceView>, ApiError> {
        self.view.as_ref().ok_or_else(|| {
            ApiError::Failed("this session reaches no daemon keeping its workspaces".to_owned())
        })
    }
}

impl DeviceLists {
    /// Print the one-use code a new computer of the person's joins them with, as the device's
    /// daemon issues it, and keep it for the invite reading Settings' devices page shows: the
    /// page copies it, and a machine of theirs without anyone at it takes it as `tilo.ticket`.
    fn issue_device_ticket(&self) -> Result<Started, ApiError> {
        let requested = tilo_clock::now();
        let asked = self.view()?.ask_device_ticket(self.workspace_id(None)?);
        let kept = Arc::clone(&self.issued);
        Ok(answered_by_service(asked, move |answer| {
            // The code belongs in the Settings reading only, never in an
            // action receipt that can be forwarded to a different caller.
            kept.lock_recover().device_ticket(&answer, requested)?;
            Ok(Value::Null)
        }))
    }
}

/// Every picture the image ships, with the thumbnail a picker shows: read once, as the image's
/// files do not change under a running session.
fn shipped_wallpapers() -> &'static [ShippedWallpaper] {
    static SHIPPED: std::sync::OnceLock<Vec<ShippedWallpaper>> = std::sync::OnceLock::new();
    SHIPPED.get_or_init(|| {
        tilo_wallpapers::all()
            .iter()
            .map(|wallpaper| ShippedWallpaper {
                id: wallpaper.id.clone(),
                title: wallpaper.title.clone(),
                author: wallpaper.author.clone(),
                license: wallpaper.license.clone(),
                license_url: wallpaper.license_url.clone(),
                tone: match wallpaper.tone {
                    tilo_wallpapers::Tone::Light => "light",
                    tilo_wallpapers::Tone::Mid => "mid",
                    tilo_wallpapers::Tone::Dark => "dark",
                }
                .to_owned(),
                thumbnail: thumbnail_address(wallpaper),
            })
            .collect()
    })
}

/// `wallpaper`'s thumbnail, as a view loads it: the installed file's bytes carried in a `data:`
/// address, empty unless the file is the one the catalogue names.
fn thumbnail_address(wallpaper: &tilo_wallpapers::Wallpaper) -> String {
    use base64::Engine as _;
    use sha2::Digest as _;
    let Some(path) = wallpaper.thumbnail_path() else {
        return String::new();
    };
    let Ok(bytes) = std::fs::read(&path) else {
        return String::new();
    };
    if hex::encode(sha2::Sha256::digest(&bytes)) != wallpaper.thumbnail.sha256 {
        return String::new();
    }
    format!(
        "data:image/webp;base64,{}",
        base64::engine::general_purpose::STANDARD.encode(&bytes)
    )
}

/// What an invitation verb answers when this device reaches none of the workspace's holders: its
/// invitations are made, listed and taken back only there.
fn no_holder() -> ApiError {
    ApiError::Failed("this device reaches no holder of the workspace".to_owned())
}

impl DeviceLists {
    /// Open the invite sheet on a workspace: the workspace comes to the front, and the sheet the
    /// bar's button opens is shown on it, through the session, which holds the surface.
    fn show_invite(&self, workspace: Option<&str>) -> Result<Started, ApiError> {
        let workspace = match workspace {
            Some(key) => key.to_owned(),
            None => self
                .handle
                .read(|tree| {
                    tree.active_workspace()
                        .map(|active| active.id().to_string())
                })
                .ok_or_else(|| ApiError::Failed("no workspace is in front".to_owned()))?,
        };
        let known = self.handle.read(|tree| {
            tree.workspaces
                .iter()
                .any(|candidate| candidate.id().to_string() == workspace)
        });
        if !known {
            return Err(ApiError::InvalidArguments(format!(
                "there is no workspace {workspace} on this device"
            )));
        }
        let active = self.handle.read(|tree| {
            tree.active_workspace()
                .map(|active| active.id().to_string())
        });
        if active.as_deref() != Some(workspace.as_str()) {
            self.handle
                .dispatch(ChromeEffect::SwitchWorkspace {
                    workspace: Some(workspace),
                    delta: None,
                })
                .map_err(ApiError::Failed)?;
        }
        self.asks
            .borrow_mut()
            .push(DesktopAsk::Intent(ChromeIntent::Invite));
        Ok(Started::Done(tilo_actions::ActionOutput::default()))
    }
}

/// A pending invitation as listing invitations reports it, in the workspace host's own words: a
/// client that lists them from a host reads the same fields.
/// What this device's own workspace service answered `asked`, as `shape` puts it.
fn answered_by_service(
    asked: tilo_session_client::engine::ServiceAnswer,
    shape: impl FnOnce(Value) -> Result<Value, String> + Send + 'static,
) -> Started {
    Started::Later(crate::landing::off_loop(async move {
        let value = asked
            .await
            .map_err(|failure| failure.message)
            .and_then(shape)
            .map_err(ApiError::Failed)?;
        Ok(tilo_actions::ActionOutput {
            value: Some(value),
            resources: Vec::new(),
        })
    }))
}

/// How long an invitation the shell hands out without being told otherwise works for: an hour, as a
/// person's invitation does.
const DEFAULT_INVITE_SECONDS: u64 = 3_600;

impl DeviceLists {
    /// Open or close the running application's tray item `key`, as a press on its icon does: its
    /// window, or its menu when the item is one.
    fn open_tray_item(&self, key: &str) -> Result<Started, ApiError> {
        let Some(tray) = &self.tray else {
            return Err(ApiError::Failed(
                "no tray is served: the press reaches no application".to_owned(),
            ));
        };
        let Some(item) = tray.snapshot().into_iter().find(|item| item.key == key) else {
            return Err(ApiError::InvalidArguments(format!(
                "there is no tray item {key}"
            )));
        };
        let request = if item.item_is_menu {
            tilo_tray::TrayRequest::ContextMenu { x: 0, y: 0 }
        } else {
            tilo_tray::TrayRequest::Activate { x: 0, y: 0 }
        };
        tray.request_or_else(key, request, |_| {})
            .map_err(ApiError::Failed)?;
        Ok(Started::Done(tilo_actions::ActionOutput::default()))
    }

    /// Ask the running application's tray item `key` to show its own context menu.
    fn context_menu_tray_item(&self, key: &str) -> Result<Started, ApiError> {
        let Some(tray) = &self.tray else {
            return Err(ApiError::Failed(
                "no tray is served: the press reaches no application".to_owned(),
            ));
        };
        tray.request_or_else(
            key,
            tilo_tray::TrayRequest::ContextMenu { x: 0, y: 0 },
            |_| {},
        )
        .map_err(ApiError::Failed)?;
        Ok(Started::Done(tilo_actions::ActionOutput::default()))
    }

    /// Choose one `com.canonical.dbusmenu` entry `id` of the running application's tray item `key`.
    fn choose_tray_menu(&self, key: &str, id: i64) -> Result<Started, ApiError> {
        let Some(tray) = &self.tray else {
            return Err(ApiError::Failed(
                "no tray is served: the press reaches no application".to_owned(),
            ));
        };
        let entry_id = i32::try_from(id).map_err(|_| {
            ApiError::InvalidArguments(format!("tray menu entry id {id} out of range"))
        })?;
        tray.request_or_else(key, tilo_tray::TrayRequest::Menu { id: entry_id }, |_| {})
            .map_err(ApiError::Failed)?;
        Ok(Started::Done(tilo_actions::ActionOutput::default()))
    }
}

impl DeviceLists {
    /// Carry out `effect` of the inviting resource.
    fn invite(&self, effect: &InviteEffect) -> Result<Started, ApiError> {
        if let Some(answer) = self.invitation(effect) {
            return answer;
        }
        match effect {
            InviteEffect::ShowInvite { workspace } => {
                return self.show_invite(workspace.as_deref());
            }
            InviteEffect::ShowPairDevice => self
                .asks
                .borrow_mut()
                .push(DesktopAsk::Intent(ChromeIntent::PairDevice)),
            // The code a new computer of the person's joins with: the daemon issues it, and
            // Settings' devices page shows it and copies it.
            InviteEffect::IssueDeviceTicket => return self.issue_device_ticket(),
            InviteEffect::ShowConnect => self
                .handle
                .choose_host_action(tilo_action_services::session_actions::CONNECT_AGENT),
            // A link opens where the shell's own open lands: the app that keeps what it names
            // shows it, on the desktop this session runs.
            InviteEffect::OpenLink { link } => self
                .asks
                .borrow_mut()
                .push(DesktopAsk::OpenLink(link.clone())),
            _ => {}
        }
        Ok(Started::Done(tilo_actions::ActionOutput::default()))
    }
}

/// The inviting resource as the session serves it: the links into a workspace, the invite
/// sheet, connecting an agent or a computer, adding a device, and opening a link. A shell reads it
/// as `so.tilo.device`'s `invite`, and a package that shows a link calls [`InviteEffect::OpenLink`]
/// on it.
#[must_use]
pub(crate) fn invite_resource() -> ResourceSpec {
    offer::<InviteEffect>(
        tilo_resource::LiveRow::typed::<InviteRoot>(
            INVITE_RESOURCE,
            crate::i18n::t("session-invite"),
        )
        .into_resource(),
    )
}

/// The session's own lists as it publishes them: what each is to search and read, under the
/// session's kind.
#[derive(tilo_resource::Row)]
#[row(kind = "session", label = "Windows")]
pub(crate) struct WindowsList;

#[derive(tilo_resource::Row)]
#[row(kind = "session", label = "Tray", effects = TrayEffect)]
pub(crate) struct TrayRoot;

#[derive(tilo_resource::Row)]
#[row(kind = "session", label = "Agents", effects = AgentsEffect)]
pub(crate) struct AgentsRoot;

#[derive(tilo_resource::Row)]
#[row(kind = "session", label = "Invite", effects = InviteEffect)]
pub(crate) struct InviteRoot;

#[derive(tilo_resource::Row)]
#[row(kind = "session", label = "Styles")]
pub(crate) struct StylesRoot;

#[derive(tilo_resource::Row)]
#[row(kind = "session", label = "Folders")]
pub(crate) struct FoldersRoot;

#[derive(tilo_resource::Row)]
#[row(kind = "session", label = "Search")]
pub(crate) struct SearchRoot;

#[derive(tilo_resource::Row)]
#[row(kind = "session", label = "Launchpad")]
pub(crate) struct LaunchpadRoot;

#[derive(tilo_resource::Row)]
#[row(kind = "session", label = "Wallpaper", effects = WallpaperEffect)]
pub(crate) struct WallpaperRoot;

#[derive(tilo_resource::Row)]
#[row(kind = "session", label = "Notice", effects = SaidEffect)]
pub(crate) struct SaidRoot;

#[derive(tilo_resource::Row)]
#[row(kind = "session", label = "Live", effects = crate::live_list::LiveEffect)]
pub(crate) struct LiveRoot;

impl Service for DeviceLists {
    fn resources(&self) -> Vec<ResourceSpec> {
        vec![
            tilo_resource::LiveRow::typed::<WindowsList>(
                WINDOWS_RESOURCE,
                crate::i18n::t("session-windows"),
            )
            .into_resource(),
            offer::<TrayEffect>(
                tilo_resource::LiveRow::typed::<TrayRoot>(
                    TRAY_RESOURCE,
                    crate::i18n::t("session-tray"),
                )
                .into_resource(),
            ),
            offer::<AgentsEffect>(
                tilo_resource::LiveRow::typed::<AgentsRoot>(
                    AGENTS_RESOURCE,
                    crate::i18n::t("session-agents"),
                )
                .into_resource(),
            ),
            invite_resource(),
            tilo_resource::LiveRow::typed::<StylesRoot>(
                STYLES_RESOURCE,
                crate::i18n::t("session-styles"),
            )
            .into_resource(),
            tilo_resource::LiveRow::typed::<FoldersRoot>(
                FOLDERS_RESOURCE,
                crate::i18n::t("session-folders"),
            )
            .into_resource(),
            tilo_resource::LiveRow::typed::<SearchRoot>(
                SEARCH_RESOURCE,
                crate::i18n::t("session-search"),
            )
            .into_resource(),
            tilo_resource::LiveRow::typed::<LaunchpadRoot>(
                LAUNCHPAD_RESOURCE,
                crate::i18n::t("session-launchpad"),
            )
            .into_resource(),
            offer::<WallpaperEffect>(
                tilo_resource::LiveRow::typed::<WallpaperRoot>(
                    WALLPAPER_RESOURCE,
                    crate::i18n::t("session-wallpaper"),
                )
                .into_resource(),
            ),
            offer::<SaidEffect>(
                tilo_resource::LiveRow::typed::<SaidRoot>(
                    NOTICE_RESOURCE,
                    crate::i18n::t("session-notice"),
                )
                .into_resource(),
            ),
            offer::<crate::live_list::LiveEffect>(
                tilo_resource::LiveRow::typed::<LiveRoot>(
                    crate::live_list::RESOURCE,
                    crate::i18n::t("session-live"),
                )
                .into_resource(),
            ),
        ]
    }

    fn read(&self, resource: &str) -> Option<Value> {
        self.list("", resource)
    }

    fn read_for(&self, app: &str, _workspace: &str, resource: &str) -> Option<Value> {
        self.list(app, resource)
    }

    fn poll(&mut self) -> bool {
        let now = self.lists_key();
        let notice = self.handle.notice().borrow().get().cloned();
        if self.lists.as_ref() == Some(&now) && self.notice_seen == notice {
            return false;
        }
        self.lists = Some(now);
        self.notice_seen = notice;
        true
    }

    /// Wake for the switcher, a passing notice or the expiry of a Settings code.
    fn wakes_in(&self) -> Option<std::time::Duration> {
        let soonest = [
            self.next_deadline(),
            self.handle.notice().borrow().deadline(),
            self.issued
                .lock_recover()
                .ticket
                .as_ref()
                .map(|(until, _)| *until),
        ]
        .into_iter()
        .flatten()
        .min();
        soonest.map(|at| at.saturating_duration_since(tilo_clock::now()))
    }

    fn invoke(
        &mut self,
        resource: &str,
        action: &str,
        arguments: &Map<String, Value>,
    ) -> Result<Started, ApiError> {
        match resource {
            crate::live_list::RESOURCE => {
                let effect = decode::<crate::live_list::LiveEffect>(
                    &self.resources(),
                    resource,
                    action,
                    arguments,
                )?;
                self.live.act(effect)
            }
            TRAY_RESOURCE => {
                match decode::<TrayEffect>(&self.resources(), resource, action, arguments)? {
                    TrayEffect::OpenTrayItem { key } => self.open_tray_item(&key),
                    TrayEffect::ContextMenuTrayItem { key } => self.context_menu_tray_item(&key),
                    TrayEffect::ChooseTrayMenu { key, entry_id } => {
                        self.choose_tray_menu(&key, entry_id)
                    }
                }
            }
            AGENTS_RESOURCE => {
                let effect =
                    decode::<AgentsEffect>(&self.resources(), resource, action, arguments)?;
                match effect {
                    AgentsEffect::StopAgent { agent } => {
                        if !self
                            .agent_sessions
                            .stop(&tilo_member_types::AgentSessionId::new(agent.clone()))
                        {
                            return Err(ApiError::InvalidArguments(format!(
                                "no agent session {agent} works here"
                            )));
                        }
                        Ok(Started::Done(tilo_actions::ActionOutput::default()))
                    }
                }
            }
            INVITE_RESOURCE => {
                let effect =
                    decode::<InviteEffect>(&self.resources(), resource, action, arguments)?;
                self.invite(&effect)
            }
            WALLPAPER_RESOURCE => {
                let effect =
                    decode::<WallpaperEffect>(&self.resources(), resource, action, arguments)?;
                match effect {
                    WallpaperEffect::UsePicture { url } => self.use_picture(&url),
                }
            }
            NOTICE_RESOURCE => {
                let effect = decode::<SaidEffect>(&self.resources(), resource, action, arguments)?;
                match effect {
                    SaidEffect::PressNotice { action } => {
                        if !self.handle.press_notice(&action) {
                            return Err(ApiError::InvalidArguments(format!(
                                "the notice offers no {action}"
                            )));
                        }
                    }
                    SaidEffect::Hide => {
                        self.handle.notice().borrow_mut().dismiss();
                    }
                }
                Ok(Started::Done(tilo_actions::ActionOutput::default()))
            }
            _ => Err(ApiError::Unknown(ActionAddress::new(resource, action))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_settings_reads_the_issued_device_code_and_invitation_link() {
        let mut issued = Issued::default();
        issued
            .device_ticket(&serde_json::json!({"ticket": "one-use"}), tilo_clock::now())
            .expect("a device code");
        issued.invitation("private-link");
        for app in [
            "",
            "so.tilo.files",
            "so.tilo.migrate",
            "so.tilo.settings.other",
        ] {
            let invite = issued.invite_for(app, "home".into());
            assert_eq!(invite.workspace, "home");
            assert!(invite.ticket.is_empty() && invite.link.is_empty());
        }
        let invite = issued.invite_for(tilo_app_id::apps::SETTINGS, "home".into());
        assert_eq!(invite.ticket, "one-use");
        assert_eq!(invite.link, "private-link");
    }

    #[test]
    fn replacing_a_device_code_restarts_its_lifetime_without_losing_the_workspace_link() {
        let mut issued = Issued::default();
        let mut clock = tilo_clock::testing::MonotonicHold::hold(tilo_clock::now());
        let settings = tilo_app_id::apps::SETTINGS;
        let minute = Duration::from_secs(60);
        issued.invitation("private-link");
        issued
            .device_ticket(&serde_json::json!({"ticket": "first"}), clock.now())
            .unwrap();
        clock.advance(minute);
        issued
            .device_ticket(&serde_json::json!({"ticket": "second"}), clock.now())
            .unwrap();
        let before = issued.revision();
        clock.advance(9 * minute);
        assert_eq!(issued.invite_for(settings, "home".into()).ticket, "second");
        clock.advance(minute);
        assert_ne!(issued.revision(), before);
        let invite = issued.invite_for(settings, "home".into());
        assert!(invite.ticket.is_empty());
        assert_eq!(invite.link, "private-link");
    }

    /// A window whose app stopped answering says so in the reading every view of the shell reads,
    /// and only for that window.
    #[test]
    fn a_window_whose_app_stopped_answering_says_so_in_the_reading() {
        let mut minter = tilo_desktop_model::IdMinter::new(5);
        let tab = tilo_desktop_model::Tab {
            id: minter.mint(),
            title: "Notes".to_owned(),
            tile: tilo_desktop_model::TileContent::Foreign {
                app_id: "so.tilo.notes".to_owned(),
                surface_id: 77,
            },
            app_title: None,
            view: String::new(),
            pinned: false,
        };
        let tree = tilo_session_core::desktop::seed_tree(
            &mut minter,
            WorkspaceId::new(),
            "Shell",
            vec![tab],
        );
        let handle = DesktopHandle::new(tree.clone(), 5);
        assert!(!windows(&tree, &handle)[0].not_responding);
        assert!(handle.set_unresponsive_windows(vec![77]));
        assert!(windows(&tree, &handle)[0].not_responding);
        // Another window's silence is not this one's.
        assert!(handle.set_unresponsive_windows(vec![78]));
        assert!(!windows(&tree, &handle)[0].not_responding);
    }

    /// A window's state is read from the desktop's own sources: a window whose surface has not
    /// come is starting, one whose app asked for the person waits for them, those at it are its
    /// presence, and a bar that says its document changed marks it.
    #[test]
    fn a_windows_state_is_read_from_the_desktops_sources() {
        fn foreign(
            minter: &mut tilo_desktop_model::IdMinter,
            surface: u64,
            title: &str,
        ) -> tilo_desktop_model::Tab {
            tilo_desktop_model::Tab {
                id: minter.mint(),
                title: title.to_owned(),
                tile: tilo_desktop_model::TileContent::Foreign {
                    app_id: "so.tilo.notes".to_owned(),
                    surface_id: surface,
                },
                app_title: None,
                view: String::new(),
                pinned: false,
            }
        }
        let mut minter = tilo_desktop_model::IdMinter::new(5);
        let first = foreign(&mut minter, 9, "Notes");
        let second = foreign(&mut minter, 10, "Mail");
        let tree = tilo_session_core::desktop::seed_tree(
            &mut minter,
            WorkspaceId::new(),
            "Shell",
            vec![first, second],
        );
        let handle = DesktopHandle::new(tree.clone(), 5);
        let read = windows(&tree, &handle);
        assert!(
            read[0].busy,
            "a window whose surface has not come yet is still starting"
        );
        assert!(!read[0].attention);
        assert!(!read[0].modified);
        assert!(read[0].presence.is_empty());

        // Its surface maps: it is no longer starting.
        assert!(handle.set_window_sizes(vec![(9, (640, 480))]));
        assert!(!windows(&tree, &handle)[0].busy);

        // Its app asked for the person: the window behind the one they look at wears it.
        let behind_at = read
            .iter()
            .position(|window| !window.focused)
            .expect("a window behind the one in front");
        let behind: u64 = read[behind_at].key.parse().expect("a tab id");
        assert!(handle.ask_attention(behind));
        assert!(windows(&tree, &handle)[behind_at].attention);

        // Someone else is at it now.
        handle.set_pointer_faces(std::collections::HashMap::from([(
            behind,
            vec![("Bo".to_owned(), "#3366cc".to_owned())],
        )]));
        let read = windows(&tree, &handle);
        assert_eq!(read[behind_at].presence.len(), 1, "one person is one face");
        assert_eq!(read[behind_at].presence[0].name, "Bo");
        assert_eq!(read[behind_at].presence[0].colour, "#3366cc");

        // Its document has changes it has not saved, as its bar declares.
        handle.declare_bar(
            behind,
            1,
            Some(ui::window_toolbar::WindowToolbar {
                modified: true,
                ..ui::window_toolbar::WindowToolbar::default()
            }),
        );
        handle.follow_bars();
        assert!(windows(&tree, &handle)[behind_at].modified);
    }

    fn surfaces() -> Surfaces {
        Surfaces {
            overlays: Overlays::new(),
            notices: tilo_notifications_service::centre::DesktopNotifications::default(),
            overview: Rc::new(std::cell::Cell::new(false)),
            handle: DesktopHandle::new(Layout::default(), 1),
            emoji: Rc::new(std::cell::Cell::new(false)),
            about: Rc::new(std::cell::Cell::new(false)),
            power: Rc::new(std::cell::Cell::new(false)),
            person: Rc::default(),
        }
    }

    #[test]
    fn the_overview_turns_the_shells_reading_with_the_surface() {
        let surfaces = surfaces();
        assert!(!surfaces.overview.get());
        surfaces.toggle(Overlay::Overview.name());
        assert!(surfaces.overview.get(), "the overview is up");
        surfaces.toggle(Overlay::Overview.name());
        assert!(!surfaces.overview.get(), "a second press closes it");
        surfaces.open(Overlay::Overview.name());
        assert!(surfaces.overview.get());
        surfaces.open(Overlay::Centre.name());
        assert!(!surfaces.overview.get(), "another surface replaces it");
        surfaces.open(Overlay::Overview.name());
        surfaces.close(Overlay::Centre.name());
        assert!(surfaces.overview.get(), "closing another surface leaves it");
        surfaces.close(Overlay::Overview.name());
        assert!(!surfaces.overview.get());
    }

    /// The shell's chrome opens and closes the overview itself as well: a press then reads the
    /// overview as it is, and closing another surface leaves it up.
    #[test]
    fn the_surfaces_read_the_overview_the_chrome_opened() {
        let surfaces = surfaces();
        surfaces.overview.set(true);
        surfaces.close(Overlay::Launcher.name());
        assert!(surfaces.overview.get(), "closing another surface leaves it");
        surfaces.toggle(Overlay::Overview.name());
        assert!(!surfaces.overview.get(), "a press closes the one up");
        surfaces.toggle(Overlay::Overview.name());
        surfaces.overview.set(false);
        surfaces.toggle(Overlay::Overview.name());
        assert!(
            surfaces.overview.get(),
            "a press opens the one Escape closed"
        );
    }

    #[test]
    fn a_surface_of_the_shells_own_closes_the_panel_that_asked_for_it() {
        let surfaces = surfaces();
        surfaces.open(crate::quick_settings::SURFACE);
        surfaces.open(Overlay::Centre.name());
        assert_eq!(surfaces.overlays.here(), Overlay::Centre);
    }

    /// The shell draws the one centre the bar's bell counts: a press on it opens the shell's own,
    /// and asks no other chrome for one.
    #[test]
    fn the_shells_own_centre_is_opened_where_the_shell_draws_it() {
        let screen = surfaces();
        screen.toggle(Overlay::Centre.name());
        assert_eq!(screen.overlays.here(), Overlay::Centre);
        assert_eq!(screen.notices.take_centre_ask(), None);
    }

    #[test]
    fn a_shell_draws_the_quick_settings_it_shows() {
        let surfaces = surfaces();
        surfaces.toggle(crate::quick_settings::SURFACE);
        assert_eq!(surfaces.overlays.here(), Overlay::QuickSettings);
        assert!(!surfaces.overlays.is_open(Part::QuickSettings));
        surfaces.close(crate::quick_settings::SURFACE);
        assert_eq!(surfaces.overlays.here(), Overlay::Rest);
    }
}

#[cfg(test)]
mod cloud_mounts_tests {
    use super::*;

    fn mount(
        health: Option<tilo_fs_client::cloud::MountHealth>,
        paused: bool,
    ) -> tilo_fs_client::cloud::CloudMount {
        tilo_fs_client::cloud::CloudMount {
            account: "acct-1".to_owned(),
            mount_point: std::path::PathBuf::from("/home/ada/Remote/Drive"),
            health,
            paused,
            capabilities: tilo_fs_client::cloud::CloudCapabilities::default(),
            signed_in: true,
        }
    }

    /// A mounted account reads as the folder a person opens, with the health they act on, and a
    /// health that moves moves the lists.
    #[test]
    fn a_cloud_mount_reads_as_its_folder_and_health() {
        let folder = cloud_folder(&mount(
            Some(tilo_fs_client::cloud::MountHealth::NeedsAuthentication),
            false,
        ));
        assert_eq!(folder.account, "acct-1");
        assert_eq!(folder.name, "Drive");
        assert_eq!(folder.path, "/home/ada/Remote/Drive");
        assert_eq!(folder.health, "sign-in");
        assert_ne!(
            cloud_revision(std::slice::from_ref(&folder)),
            cloud_revision(&[])
        );
        assert_ne!(
            cloud_revision(&[folder]),
            cloud_revision(&[cloud_folder(&mount(
                Some(tilo_fs_client::cloud::MountHealth::Healthy),
                false,
            ))])
        );
        assert_eq!(
            cloud_folder(&mount(
                Some(tilo_fs_client::cloud::MountHealth::Healthy),
                true
            ))
            .health,
            "paused"
        );
    }
}

/// The content a wallpaper url names (`tilo-blob://<reference>`), or nothing for a url that is
/// not a file's.
fn wallpaper_hash(url: &str) -> Option<&str> {
    let hash = url.strip_prefix(tilo_content_types::BLOB_SCHEME)?;
    (!hash.is_empty()).then_some(hash)
}

#[cfg(test)]
mod wallpaper_tests {
    use super::*;

    /// A picture a chooser gave is named by the content address it carries, and anything else is
    /// no picture.
    #[test]
    fn a_wallpaper_url_names_the_content_it_carries() {
        assert_eq!(
            wallpaper_hash(&format!("tilo-blob://{}", "b".repeat(64))),
            Some("bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb")
        );
        assert_eq!(wallpaper_hash("tilo-blob://"), None);
        assert_eq!(wallpaper_hash("https://example.com/a.png"), None);
    }
}
