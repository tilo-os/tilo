//! Chromium helper transport, independent of native CEF build dependencies.
#![allow(
    clippy::disallowed_methods,
    reason = "native host runner: the Chromium helper process is supervised by threads"
)]
mod audio;
mod damage;
mod downloads;
mod extension_notification;
mod extension_omnibox;
mod extension_permissions;
mod extension_sign_in;
mod file_chooser;
mod frame_memory;
mod http_auth;
mod menus;
mod page_clipboard;
mod protocol;
pub mod runtime;
mod service_session_probe;
mod shared;
mod sign_in_record;
mod text_field;
pub use service_session_probe::service_session_capability;
pub use shared::serve_shared_until_idle;
pub use sign_in_record::SignInRecord;

use std::collections::{HashMap, VecDeque};
use std::io::BufReader;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, Ordering};
use std::sync::mpsc::sync_channel;
use std::sync::{Arc, Condvar, Mutex, Weak};
use std::time::Instant;
use tilo_clock::time::Duration;

use super::{
    FrameSlot, KeyInput, MouseButton, NavigationCommand, WebViewCommand, WebViewEngine,
    WebViewEvent,
};
use menus::{MENU_ROWS, decode_context_items, decode_extension_menu};
use serde_json::{Value, json};
use tilo_actions::remote::MAX_REMOTE_WAIT_MS;
use tilo_lock::MutexRecover as _;

/// How long the engine holds a page's departure for an answer: the longest it
/// lets one wait (`crates/engines/chromium-host/chromium/src/departures.h`). Browser answers
/// within it ([`crate::HeldRequest`]), and a person asked on another
/// device needs the time to get to it.
const HOLD_WAIT_MS: u64 = 600_000;

const MAX_OWNED_NAVIGATIONS: usize = 32;
const FIRST_POPUP: u32 = 1 << 30;
/// Longest address a page can have: Chromium's own limit (`url::kMaxURLChars`), in bytes.
const MAX_PAGE_URL: usize = 2 * 1024 * 1024;
/// Longest download address kept with its download, in bytes.
const MAX_DOWNLOAD_URL: usize = 8192;

#[derive(Default)]
struct NavigationRequests {
    last_id: u32,
    pending: HashMap<u32, String>,
}

/// Whether the host reports the document's size, and what this tab asked and told it:
/// told once the host said it can, so an older host never sees the command.
#[derive(Default)]
struct DocumentSizeReports {
    can: AtomicBool,
    /// 0 never asked, 1 off, 2 on.
    asked: AtomicU8,
    told: AtomicU8,
}

/// How an install, a turning on or off, or a removal came out: the extension it was about, and
/// what the engine read, in its own words and as the kind of failure.
struct ExtensionOutcome {
    extension: Option<super::extensions::Extension>,
    ok: bool,
    kind: &'static str,
    message: String,
}

impl ExtensionOutcome {
    fn failed(kind: &'static str, message: impl Into<String>) -> Self {
        Self {
            extension: None,
            ok: false,
            kind,
            message: message.into(),
        }
    }

    fn of(extension: super::extensions::Extension) -> Self {
        Self {
            extension: Some(extension),
            ok: true,
            kind: "",
            message: String::new(),
        }
    }

    fn of_error(error: super::extensions::ExtensionError) -> Self {
        let kind = error.kind();
        Self::failed(kind, error.to_string())
    }

    fn into_event(self, request_id: u32) -> WebViewEvent {
        WebViewEvent::ExtensionOutcome {
            request_id,
            ok: self.ok,
            kind: self.kind.to_owned(),
            message: self.message,
            id: self
                .extension
                .map(|extension| extension.id)
                .unwrap_or_default(),
        }
    }
}

/// The folder the extensions stand in, or why there is none.
fn extension_root() -> Result<PathBuf, String> {
    super::extensions::extensions_dir().ok_or_else(|| "this device keeps no extensions".to_owned())
}

/// Install the package the person chose, as its bytes: unpack it under its own identifier. A
/// plain zip is accepted unsigned, as a CRX3 package is after its proofs verify.
fn install_extension(bytes: &[u8]) -> ExtensionOutcome {
    let root = match extension_root() {
        Ok(root) => root,
        Err(why) => return ExtensionOutcome::failed("no-place", why),
    };
    match super::extensions::install(bytes, &root, None) {
        Ok(extension) => ExtensionOutcome::of(extension),
        Err(error) => ExtensionOutcome::of_error(error),
    }
}

/// Install the Chrome Web Store's item `said`, asking the store for its package.
#[cfg(not(target_arch = "wasm32"))]
fn install_store(said: &str, chromium_version: &str) -> ExtensionOutcome {
    let root = match extension_root() {
        Ok(root) => root,
        Err(why) => return ExtensionOutcome::failed("no-place", why),
    };
    let fetch = |id: &str, installed: Option<&str>| {
        super::extensions::web_store::fetch(id, installed, chromium_version)
    };
    match super::extensions::add(said, &root, &fetch) {
        Ok(extension) => ExtensionOutcome::of(extension),
        Err(error) => ExtensionOutcome::of_error(error),
    }
}

/// The version the store is told this browser is: the host's own when it said it.
fn store_browser_version(shared: &Shared) -> String {
    let said = shared.chromium_version.lock_recover().clone();
    if said.is_empty() {
        #[cfg(not(target_arch = "wasm32"))]
        {
            super::extensions::web_store::FALLBACK_CHROMIUM_VERSION.to_owned()
        }
        #[cfg(target_arch = "wasm32")]
        {
            String::new()
        }
    } else {
        said
    }
}

/// Make the running engine match what the person turned on, without restarting the window:
/// forget `extension` if Chromium holds it, and load it again when it is on. Only a package
/// signed for an identifier is named this way; Chromium names an unsigned one itself.
fn live_extension(
    queue: &CommandQueue,
    shared: &Shared,
    tab: u32,
    extension: &super::extensions::Extension,
    enabled: bool,
) {
    use super::extensions::crx;
    if !crx::is_extension_id(&extension.id) {
        return;
    }
    devtools_extension(
        queue,
        shared,
        tab,
        "Extensions.uninstall",
        json!({"id": extension.id}),
    );
    if !enabled {
        return;
    }
    announce_extension(queue, tab, extension);
    devtools_extension(
        queue,
        shared,
        tab,
        "Extensions.loadUnpacked",
        json!({"path": extension.path.to_string_lossy()}),
    );
}

/// One of the engine's own calls on the host's DevTools pipe (extension_management): the
/// replies are logged and go no further, since nothing a page asked for depends on them.
fn devtools_extension(
    queue: &CommandQueue,
    shared: &Shared,
    tab: u32,
    method: &str,
    params: Value,
) {
    // High and rising, away from the app's own DevTools request ids, so a reply never answers
    // a page's call.
    let request_id =
        (1 << 30) + (shared.extension_requests.fetch_add(1, Ordering::AcqRel) & ((1 << 30) - 1));
    let command = json!({"op":"devtools_call","tab":tab,"request_id":request_id,"method":method,"params":params});
    if let Err(error) = queue.push(command) {
        tracing::warn!(%error, method, "an extension's live change did not reach Chromium");
    }
}

/// Tell the host what a live-loaded extension may do, from the manifest it installed: without
/// it the extension would run with none of its own APIs.
fn announce_extension(queue: &CommandQueue, tab: u32, extension: &super::extensions::Extension) {
    let Some(access) = super::extensions::access_of(&extension.path) else {
        tracing::warn!(id = %extension.id, "a live-loaded extension's manifest could not be read");
        return;
    };
    let mut command = json!({
        "op":"extension_access",
        "tab":tab,
        "id":extension.id,
        "permissions":access.permissions,
        "hosts":access.hosts,
        "scriptable":access.scriptable,
        "framed":access.framed,
    });
    if let Some(commands) = access.commands {
        command["commands"] = commands;
    }
    if let Err(error) = queue.push(command) {
        tracing::warn!(%error, "an extension's access did not reach Chromium");
    }
}

/// The inventory event: what is installed and which of it is on, as [`WebViewCommand::
/// ExtensionList`](super::WebViewCommand::ExtensionList) answers it.
fn list_extensions(shared: &Shared, request_id: u32) {
    let (installed, message) = match super::extensions::extensions_dir() {
        Some(root) => (
            super::extensions::installed(&root)
                .into_iter()
                .map(|(extension, enabled)| super::ExtensionEntry::of(extension, enabled))
                .collect(),
            String::new(),
        ),
        None => (Vec::new(), "this device keeps no extensions".to_owned()),
    };
    shared.event(WebViewEvent::ExtensionList {
        request_id,
        installed,
        message,
    });
}

/// Ask the store for newer versions of the store extensions installed here and install them,
/// then say what came of it and what is installed now.
fn check_updates(shared: &Shared, queue: &CommandQueue, tab: u32, request_id: u32, version: &str) {
    // The extensions and the store that serves them belong to the process that runs them: a
    // page keeps none and reaches none, so it answers without reading a directory.
    #[cfg(target_arch = "wasm32")]
    {
        let _ = (queue, tab, version);
        shared.event(WebViewEvent::ExtensionUpdates {
            request_id,
            checked: 0,
            updated: Vec::new(),
            failed: vec!["this device keeps no extensions".to_owned()],
        });
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let Some(root) = super::extensions::extensions_dir() else {
            shared.event(WebViewEvent::ExtensionUpdates {
                request_id,
                checked: 0,
                updated: Vec::new(),
                failed: vec!["this device keeps no extensions".to_owned()],
            });
            return;
        };
        let fetch = |id: &str, installed: Option<&str>| {
            super::extensions::web_store::fetch(id, installed, version)
        };
        let updates = super::extensions::check_updates(&root, &fetch);
        for update in &updates.updated {
            let enabled = super::extensions::is_approved(&update.extension);
            live_extension(queue, shared, tab, &update.extension, enabled);
        }
        shared.event(WebViewEvent::ExtensionUpdates {
            request_id,
            checked: u32::try_from(updates.checked).unwrap_or(u32::MAX),
            updated: updates
                .updated
                .into_iter()
                .map(|update| super::ExtensionUpdate {
                    id: update.extension.id,
                    name: update.extension.name,
                    from: update.from,
                    version: update.extension.version,
                })
                .collect(),
            failed: updates.failed,
        });
        list_extensions(shared, request_id);
    }
}

/// Turn the installed extension `id` on or off.
fn enable_extension(id: &str, enabled: bool) -> ExtensionOutcome {
    let root = match extension_root() {
        Ok(root) => root,
        Err(why) => return ExtensionOutcome::failed("no-place", why),
    };
    let Some((extension, _)) = super::extensions::installed(&root)
        .into_iter()
        .find(|(extension, _)| extension.id == id)
    else {
        return ExtensionOutcome::failed("unknown", format!("no extension {id} is installed"));
    };
    match super::extensions::set_approved(&extension, enabled) {
        Ok(()) => ExtensionOutcome::of(extension),
        Err(error) => ExtensionOutcome::of_error(error),
    }
}

/// Forget the installed extension `id`.
fn remove_extension(id: &str) -> ExtensionOutcome {
    let root = match extension_root() {
        Ok(root) => root,
        Err(why) => return ExtensionOutcome::failed("no-place", why),
    };
    let forgotten = super::extensions::installed(&root)
        .into_iter()
        .find(|(extension, _)| extension.id == id)
        .map(|(extension, _)| extension);
    match super::extensions::remove(&root, id) {
        Ok(()) => match forgotten {
            Some(extension) => ExtensionOutcome::of(extension),
            None => ExtensionOutcome::failed("unknown", format!("no extension {id} is installed")),
        },
        Err(error) => ExtensionOutcome::of_error(error),
    }
}

#[derive(Default)]
struct Shared {
    audio: audio::PageAudio,
    document_size: DocumentSizeReports,
    downloads: downloads::Transfers,
    popups_can: AtomicBool,
    popups_asked: AtomicBool,
    popups_told: AtomicBool,
    dialogs_can: AtomicBool,
    dialogs_asked: AtomicBool,
    dialogs_told: AtomicBool,
    choosers_can: AtomicBool,
    choosers_asked: AtomicBool,
    choosers_told: AtomicBool,
    auth_can: AtomicBool,
    auth_asked: AtomicBool,
    auth_told: AtomicBool,
    holds_asked: AtomicBool,
    holds_told: AtomicBool,
    clipboard: page_clipboard::Sharing,
    popups: Mutex<VecDeque<super::Popup>>,
    unadopted: Mutex<HashMap<u32, Arc<Shared>>>,
    selection_text: AtomicBool,
    /// The host sends `page_resource` and `page_changed` of its own accord
    /// (`page_events`).
    page_events: AtomicBool,
    text_input: Mutex<super::text_input::Transactions>,
    native_edit_history: AtomicBool,
    guarded_edit_history: AtomicBool,
    native_caret_text_input: AtomicBool,
    composition: AtomicBool,
    text_field: Mutex<Option<super::TextField>>,
    open_tabs: Mutex<VecDeque<(String, bool)>>,
    cursor: Mutex<Option<winit::window::CursorIcon>>,
    frames: FrameSlot,
    frame_store: Mutex<damage::FrameStore>,
    frame_asked: AtomicBool,
    events: Mutex<VecDeque<WebViewEvent>>,
    waker: Mutex<Option<Arc<dyn Fn() + Send + Sync>>>,
    uri: Mutex<String>,
    /// The Chromium version the host said it is, empty until it says: the Web Store's update
    /// service is asked for a package of the browser it runs in.
    chromium_version: Mutex<String>,
    /// The next request id the engine's own extension commands use on the host's DevTools pipe,
    /// above the app's own: a reply answers its own call and never a page's.
    extension_requests: AtomicU32,
    navigations: Mutex<NavigationRequests>,
    navigation_commands: Mutex<()>,
    /// Whether the tab has shown a document. A page ask that arrives before it — a navigation
    /// still starting, a tab Chromium is still making — waits for it instead of being answered
    /// "no document" for a page that is on its way.
    document: AtomicBool,
    /// The page asks held until [`Self::document`] shows, oldest first, each with the moment it
    /// was asked: one that waits too long is answered as the page that has not shown yet.
    held_pages: Mutex<Vec<HeldPage>>,
    stopping: AtomicBool,
    failed: AtomicBool,
    failure_reported: (Mutex<bool>, std::sync::Condvar),
    supervisor_bell: SupervisorBell,
    /// How often the host's supervisor has looked at it: once at start and once per
    /// change, never on a timer while the host runs.
    supervisor_checks: AtomicU32,
    #[cfg(test)]
    supervisor_untimed_waits: AtomicU32,
    /// The kernel's id for the supervisor's thread, so a test watches this host's
    /// supervisor and not another engine's of the same name.
    #[cfg(test)]
    supervisor_thread: std::sync::OnceLock<u32>,
    remote: Option<Arc<shared::Outbox>>,
}

/// How long a page ask waits for its tab's first document: half of the longest a caller holds a
/// waiting answer for ([`tilo_actions::remote::MAX_REMOTE_WAIT`]), the other half being the
/// call's way in — the app's turn, its window's next frame — and its answer's way back. One
/// still waiting then is answered as the page that has not shown, never left waiting for good. A
/// hold as long as the caller's own wait is never delivered to it: the caller stops waiting
/// first and is answered the invocation's admission receipt, as though nothing were on its way.
const HELD_PAGE_WAIT_AT_PACE: Duration = Duration::from_millis(MAX_REMOTE_WAIT_MS as u64 / 2);
#[cfg(not(test))]
const HELD_PAGE_WAIT: Duration = HELD_PAGE_WAIT_AT_PACE;
#[cfg(test)]
const HELD_PAGE_WAIT: Duration = Duration::from_millis(300);

/// What a page ask held past [`HELD_PAGE_WAIT`] is answered: the page is coming, and a reader
/// that asks again once it shows reads it.
const HELD_PAGE_FAILURE: &str =
    "The page is still opening and has not shown yet: read it again once it shows.";

/// A page ask held until its tab's first document commits: the command as it would go to the
/// host, with the tab it is for, and when it was asked.
struct HeldPage {
    request_id: u32,
    command: Value,
    since: Instant,
}

impl Shared {
    /// Hold `command`, the page ask `request_id`, until this tab's first document commits.
    fn hold_page(&self, request_id: u32, command: Value) {
        self.held_pages.lock_recover().push(HeldPage {
            request_id,
            command,
            since: Instant::now(),
        });
    }

    /// Stop holding `request_id`'s page ask: whoever asked gave up.
    fn release_held(&self, request_id: u32) {
        self.held_pages
            .lock_recover()
            .retain(|page| page.request_id != request_id);
    }

    fn wake(&self) {
        let waker = self.waker.lock().ok().and_then(|slot| slot.clone());
        if let Some(waker) = waker
            && std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| waker())).is_err()
        {
            tracing::error!("Chromium UI wake callback panicked");
        }
    }

    fn admit_navigation(&self, request_id: u32, uri: String) -> Result<(), String> {
        let mut owners = self
            .navigations
            .lock()
            .map_err(|_| "Navigation owners unavailable")?;
        let events = self
            .events
            .lock()
            .map_err(|_| "Navigation outcomes unavailable")?;
        if self.failed.load(Ordering::Acquire) || self.stopping.load(Ordering::Acquire) {
            return Err("Chromium is unavailable".into());
        }
        if request_id <= owners.last_id {
            return Err("Navigation request IDs must increase without reuse".into());
        }
        let completed = events
            .iter()
            .filter(|event| matches!(event, WebViewEvent::NavigationOutcome { .. }))
            .count();
        if owners.pending.len() + completed >= MAX_OWNED_NAVIGATIONS {
            return Err("Navigation outcome capacity reached".into());
        }
        owners.last_id = request_id;
        owners.pending.insert(request_id, uri);
        Ok(())
    }

    fn cancel_navigation(&self, request_id: u32) {
        let mut owners = self.navigations.lock_recover();
        owners.pending.remove(&request_id);
        let mut events = self.events.lock_recover();
        events.retain(|event| !matches!(event, WebViewEvent::NavigationOutcome { request_id: id, .. } if *id == request_id));
    }

    fn fail_navigations(&self, message: &str) {
        let pending: Vec<_> = self
            .navigations
            .lock_recover()
            .pending
            .iter()
            .map(|(&id, uri)| (id, uri.clone()))
            .collect();
        for (request_id, uri) in pending {
            self.event(WebViewEvent::NavigationOutcome {
                request_id,
                uri,
                error: Some(message.into()),
            });
        }
    }

    fn complete_navigation(&self, event: WebViewEvent) {
        let WebViewEvent::NavigationOutcome { request_id, .. } = &event else {
            return;
        };
        let mut owners = self.navigations.lock_recover();
        if owners.pending.remove(request_id).is_none() {
            return;
        }
        let mut events = self.events.lock_recover();
        if events.len() >= 512 {
            if let Some(index) = events.iter().position(|event| {
                !matches!(
                    event,
                    WebViewEvent::NavigationOutcome { .. }
                        | WebViewEvent::LoadFinished
                        | WebViewEvent::LoadFinishedAt { .. }
                        | WebViewEvent::LoadFailed { .. }
                )
            }) {
                events.remove(index);
            }
        }
        events.push_back(event);
        drop(events);
        drop(owners);
        self.wake();
    }

    fn event(&self, mut event: WebViewEvent) {
        self.downloads.receive(&mut event);
        if matches!(event, WebViewEvent::NavigationOutcome { .. }) {
            self.complete_navigation(event);
            return;
        }
        if matches!(event, WebViewEvent::TabClosed | WebViewEvent::TabDetached) {
            self.stop();
        }
        if matches!(
            event,
            WebViewEvent::RendererTerminated | WebViewEvent::TabClosed | WebViewEvent::TabDetached
        ) {
            self.text_input.lock_recover().unavailable();
        }
        if matches!(event, WebViewEvent::TabClosed | WebViewEvent::TabDetached) {
            self.fail_navigations("The native browser document became unavailable");
        }

        if let WebViewEvent::UriChanged(uri) = &event
            && let Ok(mut current) = self.uri.lock()
        {
            current.clone_from(uri);
        }
        // The tab has a document from the first of these on: a page ask held for one may go.
        if matches!(
            &event,
            WebViewEvent::UriChanged(_)
                | WebViewEvent::TitleChanged(_)
                | WebViewEvent::LoadProgress(_)
                | WebViewEvent::HistoryChanged { .. }
                | WebViewEvent::LoadFinished
                | WebViewEvent::LoadFinishedAt { .. }
        ) {
            self.document.store(true, Ordering::Release);
        }
        if let Ok(mut events) = self.events.lock() {
            let state = |value: &WebViewEvent| {
                matches!(
                    value,
                    WebViewEvent::UriChanged(_)
                        | WebViewEvent::TitleChanged(_)
                        | WebViewEvent::FaviconChanged { .. }
                        | WebViewEvent::AudioMutedChanged(_)
                        | WebViewEvent::MediaPlayingChanged { .. }
                        | WebViewEvent::FullscreenChanged(_)
                        | WebViewEvent::LoadProgress(_)
                        | WebViewEvent::HistoryChanged { .. }
                )
            };
            if let WebViewEvent::DownloadUpdated { id, .. } = &event {
                events.retain(
                    |old| !matches!(old, WebViewEvent::DownloadUpdated { id: old_id, .. } if old_id == id),
                );
            } else if state(&event) {
                events.retain(|old| std::mem::discriminant(old) != std::mem::discriminant(&event));
            } else if matches!(
                &event,
                WebViewEvent::LoadFinished
                    | WebViewEvent::LoadFinishedAt { .. }
                    | WebViewEvent::LoadFailed { .. }
            ) {
                events.retain(|old| {
                    !matches!(
                        old,
                        WebViewEvent::LoadFinished
                            | WebViewEvent::LoadFinishedAt { .. }
                            | WebViewEvent::LoadFailed { .. }
                    )
                });
            }
            if events.len() >= 512
                && let Some(index) = events.iter().position(|old| {
                    !matches!(
                        old,
                        WebViewEvent::LoadFinished
                            | WebViewEvent::LoadFinishedAt { .. }
                            | WebViewEvent::LoadFailed { .. }
                            | WebViewEvent::NavigationOutcome { .. }
                    )
                })
            {
                events.remove(index);
            }
            events.push_back(event);
        }
        self.wake();
    }

    fn stop(&self) {
        self.downloads.close();
        self.stopping.store(true, Ordering::Release);
        self.supervisor_bell.ring();
    }

    fn fail(&self, message: String) {
        if !self.stopping.load(Ordering::Acquire) && !self.failed.swap(true, Ordering::AcqRel) {
            self.fail_navigations(&message);
            self.text_input.lock_recover().unavailable();
            let uri = self.uri.lock().map(|uri| uri.clone()).unwrap_or_default();
            self.event(WebViewEvent::LoadFailed {
                uri,
                error: message,
            });
            let (reported, queued) = &self.failure_reported;
            *reported.lock_recover() = true;
            queued.notify_all();
            self.supervisor_bell.ring();
        }
    }

    /// Whether the host failed, waiting for the failure's report to be queued when
    /// another thread is still making it: the reader (at EOF or bad output) and the
    /// supervisor (at the exit) can both see the same failure, and the supervisor must
    /// not reap the host before its failure is reported. The report never waits on the
    /// supervisor, so this wait is bounded by the reporting thread's own work.
    fn failure_reported(&self) -> bool {
        if !self.failed.load(Ordering::Acquire) {
            return false;
        }
        let (reported, queued) = &self.failure_reported;
        let mut done = reported.lock_recover();
        while !*done {
            done = queued
                .wait(done)
                .unwrap_or_else(std::sync::PoisonError::into_inner);
        }
        true
    }
}

/// A real Chromium process. Initialization errors are returned to the caller; this type
/// never creates a simulated engine or weakens Chromium's sandbox.
pub struct ChromiumEngine {
    tx: Arc<CommandQueue>,
    shared: Arc<Shared>,
    runtime: Arc<Runtime>,
    tab: u32,
}

type Routes = Arc<Mutex<HashMap<u32, Weak<Shared>>>>;
/// A private window's disposable root is a temp directory named with this prefix that
/// holds [`PRIVATE_ROOT_MARKER`] reading [`PRIVATE_ROOT_MARKER_CONTENT`]; only such a
/// root is ever removed.
pub const PRIVATE_ROOT_PREFIX: &str = "tilo-browser-private-";
pub const PRIVATE_ROOT_MARKER: &str = ".tilo-private-root-v1";
pub const PRIVATE_ROOT_MARKER_CONTENT: &str = "tilo-browser-owned-private-root-v1\n";
/// The engine helper's pid, written once it runs inside the root.
pub const PRIVATE_ROOT_HELPER: &str = ".tilo-private-helper-pid";
/// Writers hold this file shared and cleanup holds it exclusive.
pub const PRIVATE_ROOT_LOCK: &str = ".tilo-private-root.lock";

struct PrivateRootCleanup(Option<PathBuf>);
impl PrivateRootCleanup {
    fn disarm(&mut self) {
        self.0 = None;
    }
}
impl Drop for PrivateRootCleanup {
    fn drop(&mut self) {
        if let Some(root) = self.0.take() {
            cleanup_private_root(&root);
        }
    }
}

/// Whether `root` is a private window root Browser allocated: a real directory with the
/// prefix and an intact marker, never a symlink.
pub fn is_owned_private_root(root: &Path) -> bool {
    std::fs::symlink_metadata(root)
        .is_ok_and(|metadata| metadata.is_dir() && !metadata.file_type().is_symlink())
        && root
            .file_name()
            .and_then(std::ffi::OsStr::to_str)
            .is_some_and(|name| name.starts_with(PRIVATE_ROOT_PREFIX))
        && std::fs::symlink_metadata(root.join(PRIVATE_ROOT_MARKER)).is_ok_and(|metadata| {
            metadata.is_file() && !metadata.file_type().is_symlink() && metadata.len() <= 64
        })
        && std::fs::read_to_string(root.join(PRIVATE_ROOT_MARKER))
            .is_ok_and(|value| value == PRIVATE_ROOT_MARKER_CONTENT)
}

/// Allocate a private window's disposable root: a fresh directory under the device's
/// temporary directory, named with [`PRIVATE_ROOT_PREFIX`] and holding the marker that
/// makes it one a Browser owns and may remove, and the lock a cleanup takes. The engine
/// started on it removes it once its child has exited; a caller that never starts one
/// releases it with [`release_private_root`].
///
/// # Errors
///
/// Why no root was made (the temporary directory is not writable, or an entry by the
/// name already exists).
pub fn allocate_private_root() -> Result<PathBuf, String> {
    let root = std::env::temp_dir().join(format!("{PRIVATE_ROOT_PREFIX}{}", uuid::Uuid::new_v4()));
    let made = || std::io::Error::other("a private window root could not be made");
    std::fs::create_dir(&root).map_err(|error| format!("{}: {error}", made()))?;
    let private = |path: &Path| -> std::io::Result<()> {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
        }
        #[cfg(not(unix))]
        let _ = path;
        Ok(())
    };
    let written = (|| -> std::io::Result<()> {
        std::fs::write(root.join(PRIVATE_ROOT_MARKER), PRIVATE_ROOT_MARKER_CONTENT)?;
        private(&root.join(PRIVATE_ROOT_MARKER))?;
        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(root.join(PRIVATE_ROOT_LOCK))?;
        private(&root.join(PRIVATE_ROOT_LOCK))
    })();
    if let Err(error) = written {
        // Nothing was started on it, and the marker may be what is missing: drop the
        // directory by the name this call made, never by a path it read.
        let _ = std::fs::remove_dir_all(&root);
        return Err(format!("a private window root could not be made: {error}"));
    }
    Ok(root)
}

/// Remove a private window's disposable root that no engine will use, if it is one
/// Browser owns.
pub fn release_private_root(root: &Path) {
    if is_owned_private_root(root) {
        cleanup_private_root(root);
    }
}

fn cleanup_private_root(root: &Path) {
    #[cfg(unix)]
    let _lock = {
        match std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(root.join(PRIVATE_ROOT_LOCK))
        {
            Ok(file) => {
                let Ok(lock) = advisory_lock::FileLock::exclusive(file) else {
                    tracing::warn!(path = %root.display(), "Could not lock private browser root for cleanup");
                    return;
                };
                Some(lock)
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            Err(error) => {
                tracing::warn!(%error, path = %root.display(), "Could not open private browser root lock");
                return;
            }
        }
    };
    if is_owned_private_root(root)
        && let Err(error) = std::fs::remove_dir_all(root)
        && error.kind() != std::io::ErrorKind::NotFound
    {
        tracing::warn!(%error, path = %root.display(), "Could not remove private browser root");
    }
}

fn record_private_helper(root: &Path, pid: u32) -> std::io::Result<()> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    std::io::Write::write_all(
        &mut options.open(root.join(PRIVATE_ROOT_HELPER))?,
        pid.to_string().as_bytes(),
    )
}

/// The profile the person's Browser windows browse in: `TILO_CHROMIUM_PROFILE`, or Browser's
/// own under the person's data directory.
#[must_use]
pub fn browsing_profile() -> Option<PathBuf> {
    std::env::var_os("TILO_CHROMIUM_PROFILE")
        .map(PathBuf::from)
        .or_else(|| tilo_paths::data_dir().map(|path| path.join("tilo-browser/chromium")))
}

struct Runtime {
    tx: Arc<CommandQueue>,
    process: Arc<Shared>,
    supervisor: Mutex<Option<std::thread::JoinHandle<()>>>,
    routes: Routes,
    next_tab: AtomicU32,
    download_events: Arc<Mutex<VecDeque<WebViewEvent>>>,
    server: Arc<std::sync::OnceLock<Arc<shared::Server>>>,
    link: Option<shared::ClientLink>,
    service_session: Option<String>,
    exited: Arc<AtomicBool>,
}
impl Runtime {
    fn admit_tab(&self, shared: &Arc<Shared>, announce: impl FnOnce(u32)) -> Result<u32, String> {
        let mut routes = self.routes.lock().map_err(|_| "Tab routes unavailable")?;
        if routes.len() >= 32 {
            return Err("At most 32 tabs can be open".into());
        }
        let tab = self.next_tab.fetch_add(1, Ordering::Relaxed);
        if tab > i32::MAX as u32 {
            return Err("Tab identity exhausted".into());
        }
        routes.insert(tab, Arc::downgrade(shared));
        if let Err(error) = self.tx.push(json!({"op":"create_tab","tab":tab})) {
            routes.remove(&tab);
            return Err(error.into());
        }
        announce(tab);
        drop(routes);
        Ok(tab)
    }
}
impl Drop for Runtime {
    fn drop(&mut self) {
        self.process.stop();
        if self.link.is_some() {
            self.tx.close();
            return;
        }
        if let Some(server) = self.server.get() {
            server.stop();
        }
        let _ = self.tx.push(json!({"op":"shutdown"}));
        self.tx.close();
        if let Some(supervisor) = self.supervisor.lock_recover().take()
            && supervisor.thread().id() != std::thread::current().id()
        {
            let _ = supervisor.join();
        }
    }
}
fn queue_download_event(queue: &Mutex<VecDeque<WebViewEvent>>, event: WebViewEvent) {
    let mut events = queue.lock_recover();
    if let WebViewEvent::DownloadUpdated { id, .. } = &event {
        events.retain(
            |old| !matches!(old, WebViewEvent::DownloadUpdated { id: old_id, .. } if old_id == id),
        );
    } else if matches!(event, WebViewEvent::DownloadRuntime { .. }) {
        events.retain(|old| !matches!(old, WebViewEvent::DownloadRuntime { .. }));
    }
    if events.len() >= 256 {
        events.pop_front();
    }
    events.push_back(event);
}

fn fail_routes(routes: &Routes, message: &str) {
    let endpoints: Vec<_> = routes
        .lock_recover()
        .values()
        .filter_map(Weak::upgrade)
        .collect();
    for shared in endpoints {
        shared.fail(message.to_owned());
    }
}
fn route(routes: &Routes, id: u32) -> Option<Arc<Shared>> {
    routes.lock().ok()?.get(&id)?.upgrade()
}
/// A client tab's frame goes on to its process as the host sent it; only a frame drawn
/// here is converted.
fn deliver_frame(routes: &Routes, tab: u32, frame: protocol::WireFrame) {
    if let Some(shared) = route(routes, tab) {
        shared.frame_asked.store(false, Ordering::Relaxed);
        if let Some(outbox) = &shared.remote {
            outbox.frame(tab, frame);
            return;
        }
        present_frame(&shared, tab, frame.into_frame(tab));
    }
}

/// What changed of a tab's frame goes on to a client tab's process as the host sent it,
/// and is applied to the tab's frame here otherwise.
fn deliver_damage(routes: &Routes, tab: u32, damage: damage::WireDamage, tx: &CommandQueue) {
    let Some(shared) = route(routes, tab) else {
        return;
    };
    let delivered = match &shared.remote {
        Some(outbox) => outbox.damage(tab, damage),
        None => present_damage(&shared, tab, damage),
    };
    if !delivered && !shared.frame_asked.swap(true, Ordering::Relaxed) {
        let _ = tx.push(json!({"op":"resend_frame","tab":tab}));
    }
}

/// Makes `frame` the tab's newest and wakes the view, unless it shows exactly what the
/// tab already has.
fn present_frame(shared: &Shared, tab: u32, mut frame: super::Frame) {
    // Comparing a full-resolution frame may scan tens of megabytes. The UI takes the
    // slot's lock while handling input and drawing; the store's is this thread's alone.
    let changed = shared.frame_store.lock_recover().replace(&mut frame);
    if let Ok(mut slot) = shared.frames.lock() {
        if !changed && let Some(current) = slot.as_ref() {
            super::frame_trace::unchanged(tab, frame.trace_id, current.trace_id);
            return;
        }
        *slot = Some(frame);
    }
    shared.wake();
}

fn present_damage(shared: &Shared, tab: u32, damage: damage::WireDamage) -> bool {
    let mut store = shared.frame_store.lock_recover();
    let frame = match store.apply(tab, damage) {
        damage::Applied::Missing => return false,
        damage::Applied::Changed(frame) => frame,
        damage::Applied::Unchanged => {
            let cleared = shared.frames.lock().is_ok_and(|slot| slot.is_none());
            match store.frame(None) {
                Some(frame) if cleared => frame,
                _ => return true,
            }
        }
    };
    drop(store);
    if let Ok(mut slot) = shared.frames.lock() {
        *slot = Some(frame);
    }
    shared.wake();
    true
}

/// Error-only surface used when the engine is not installed or cannot start. It never
/// renders a page and answers navigation with its message, which is written for the
/// person using the app.
pub struct UnavailableEngine {
    message: String,
    shared: Shared,
}

impl UnavailableEngine {
    pub fn new(message: String) -> Arc<Self> {
        Arc::new(Self {
            message,
            shared: Shared {
                downloads: downloads::Transfers::default(),
                audio: audio::PageAudio::default(),
                text_input: Mutex::default(),
                native_edit_history: AtomicBool::new(false),
                guarded_edit_history: AtomicBool::new(false),
                native_caret_text_input: AtomicBool::new(false),
                composition: AtomicBool::new(false),
                text_field: Mutex::default(),
                document_size: DocumentSizeReports::default(),
                selection_text: AtomicBool::new(false),
                page_events: AtomicBool::new(false),
                open_tabs: Mutex::default(),
                popups_can: AtomicBool::default(),
                popups_asked: AtomicBool::default(),
                popups_told: AtomicBool::default(),
                dialogs_can: AtomicBool::default(),
                dialogs_asked: AtomicBool::default(),
                dialogs_told: AtomicBool::default(),
                choosers_can: AtomicBool::default(),
                choosers_asked: AtomicBool::default(),
                choosers_told: AtomicBool::default(),
                auth_can: AtomicBool::default(),
                auth_asked: AtomicBool::default(),
                auth_told: AtomicBool::default(),
                holds_asked: AtomicBool::default(),
                holds_told: AtomicBool::default(),
                clipboard: page_clipboard::Sharing::default(),
                popups: Mutex::default(),
                unadopted: Mutex::default(),
                cursor: Mutex::default(),
                frames: Arc::new(Mutex::new(None)),
                frame_store: Mutex::default(),
                frame_asked: AtomicBool::new(false),
                events: Mutex::new(VecDeque::new()),
                waker: Mutex::new(None),
                uri: Mutex::new(String::new()),
                chromium_version: Mutex::new(String::new()),
                extension_requests: AtomicU32::new(0),
                navigations: Mutex::default(),
                navigation_commands: Mutex::default(),
                document: AtomicBool::new(false),
                held_pages: Mutex::default(),
                stopping: AtomicBool::new(false),
                failed: AtomicBool::new(false),
                failure_reported: (Mutex::new(false), std::sync::Condvar::new()),
                supervisor_bell: SupervisorBell::default(),
                supervisor_checks: AtomicU32::new(0),
                #[cfg(test)]
                supervisor_untimed_waits: AtomicU32::new(0),
                #[cfg(test)]
                supervisor_thread: std::sync::OnceLock::new(),
                remote: None,
            },
        })
    }
}

impl WebViewEngine for UnavailableEngine {
    fn navigate_owned(&self, _request_id: u32, _command: NavigationCommand) -> Result<(), String> {
        Err(self.message.clone())
    }
    fn send(&self, command: WebViewCommand) {
        match command {
            WebViewCommand::Navigate(uri) => self.shared.event(WebViewEvent::LoadFailed {
                uri,
                error: self.message.clone(),
            }),
            WebViewCommand::Page { request_id, .. } => {
                self.shared.event(WebViewEvent::PageResult {
                    request_id,
                    result: Err(super::PageFailure::new("unavailable", self.message.clone())),
                })
            }
            WebViewCommand::PaintCapture { request_id } => {
                self.shared.event(WebViewEvent::PaintSnapshot {
                    request_id,
                    snapshot: None,
                });
            }
            WebViewCommand::PaintResource { request_id, .. } => {
                self.shared.event(WebViewEvent::PaintResource {
                    request_id,
                    bytes: None,
                });
            }
            WebViewCommand::PaintShown { request_id, .. } => {
                self.shared.event(WebViewEvent::PaintShown {
                    request_id,
                    shown: None,
                    classes: Vec::new(),
                    settled: true,
                });
            }
            _ => {}
        }
    }
    fn frames(&self) -> FrameSlot {
        self.shared.frames.clone()
    }
    fn drain_events(&self) -> Vec<WebViewEvent> {
        self.shared
            .events
            .lock()
            .map(|mut events| events.drain(..).collect())
            .unwrap_or_default()
    }
    fn set_waker(&self, waker: Box<dyn Fn() + Send + Sync>) {
        if let Ok(mut slot) = self.shared.waker.lock() {
            *slot = Some(Arc::from(waker));
        }
    }
}

fn host_path() -> Result<PathBuf, String> {
    runtime::locate().map_err(|missing| {
        tracing::warn!(hint = %missing.developer_hint(), "Chromium engine runtime missing");
        runtime::NOT_INSTALLED_MESSAGE.to_owned()
    })
}

/// Every thread the Chromium transport runs is named and spawned here.
fn spawn_named(
    name: &str,
    work: impl FnOnce() + Send + 'static,
) -> std::io::Result<std::thread::JoinHandle<()>> {
    std::thread::Builder::new().name(name.into()).spawn(work)
}

/// The profile directory, created and canonicalized: the host requires an absolute
/// profile, and every process must name one profile identically.
fn prepare_profile(profile: &Path) -> Result<PathBuf, String> {
    std::fs::create_dir_all(profile).map_err(|error| format!("Chromium profile: {error}"))?;
    profile.canonicalize().map_err(|error| error.to_string())
}

fn spawn_command_writer(
    stdin: std::process::ChildStdin,
    rx: Arc<CommandQueue>,
    writer_shared: Arc<Shared>,
    writer_routes: Routes,
) -> std::io::Result<std::thread::JoinHandle<()>> {
    spawn_named("chromium-commands", move || {
        let mut writer = stdin;
        while let Some(mut command) = rx.pop() {
            let result = protocol::write_json(&mut writer, &command);
            wipe_service_wire(&mut command);
            wipe_released(&mut command);
            if let Err(error) = result {
                writer_shared.fail(format!("Chromium command channel closed: {error}"));
                fail_routes(
                    &writer_routes,
                    &format!("Chromium command channel closed: {error}"),
                );
                break;
            }
        }
    })
}

struct HostOutput {
    stdout: std::process::ChildStdout,
    memory: Option<frame_memory::FrameMemory>,
}

fn spawn_frame_reader(
    output: HostOutput,
    reader_shared: Arc<Shared>,
    reader_routes: Routes,
    download_events: Arc<Mutex<VecDeque<WebViewEvent>>>,
    ready_tx: std::sync::mpsc::SyncSender<()>,
    hub: Arc<shared::Hub>,
    tx: Arc<CommandQueue>,
) -> std::io::Result<std::thread::JoinHandle<()>> {
    spawn_named("chromium-frames", move || {
        let HostOutput { stdout, memory } = output;
        let mut reader = BufReader::new(stdout);
        loop {
            match protocol::read_packet(&mut reader) {
                Ok(Some(protocol::Packet::Frame(frame))) => {
                    deliver_frame(&reader_routes, 1, frame);
                }
                Ok(Some(protocol::Packet::TabFrame(tab, frame))) => {
                    deliver_frame(&reader_routes, tab, frame);
                }
                Ok(Some(protocol::Packet::TabDamage(tab, damage))) => {
                    deliver_damage(&reader_routes, tab, damage, &tx);
                }
                Ok(Some(protocol::Packet::SharedFrame(notice))) => {
                    let delivered = memory.as_ref().map_or_else(
                        || Err(std::io::Error::other("no frame memory was handed over")),
                        |memory| frame_memory::deliver(&reader_routes, memory, &notice),
                    );
                    if let Err(error) = delivered {
                        reader_shared.fail(format!("Invalid Chromium output: {error}"));
                        break;
                    }
                }
                Ok(Some(protocol::Packet::Json(value))) => {
                    if let Err(error) =
                        route_native_event(&value, &reader_routes, &download_events, &ready_tx)
                    {
                        reader_shared.fail(format!("Invalid Chromium event: {error}"));
                        break;
                    }
                    if matches!(
                        value.get("event").and_then(Value::as_str),
                        Some("download_runtime" | "ready")
                    ) {
                        hub.broadcast(&value);
                    }
                }
                Ok(None) => {
                    reader_shared.fail("Chromium engine disconnected".into());
                    break;
                }
                Err(error) => {
                    reader_shared.fail(format!("Invalid Chromium output: {error}"));
                    break;
                }
            }
        }
        queue_download_event(
            &download_events,
            WebViewEvent::DownloadRuntime {
                admitted: 0,
                detached: 0,
                accepting: false,
                error: "Chromium engine disconnected".into(),
            },
        );
        fail_routes(&reader_routes, "Chromium engine disconnected");
        hub.close_all();
    })
}

fn take_supervisor_child(slot: &Mutex<Option<std::process::Child>>) -> Option<std::process::Child> {
    slot.lock_recover().take()
}

fn supervise_child(
    mut child: std::process::Child,
    supervisor_shared: &Shared,
    supervisor_queue: &CommandQueue,
    supervisor_private_root: Option<&Path>,
) -> bool {
    #[cfg(test)]
    if let Ok(tid) = tilo_test_env::idle::current_thread_id() {
        let _ = supervisor_shared.supervisor_thread.set(tid);
    }
    let (watch, bell) = tilo_process::child::ExitWatch::new(&child);
    supervisor_shared.supervisor_bell.hang(bell);
    let mut shutdown_started = None;
    let exited = loop {
        supervisor_shared
            .supervisor_checks
            .fetch_add(1, Ordering::Relaxed);
        match child.try_wait() {
            Ok(Some(_)) => {
                supervisor_shared.fail("Chromium engine exited".into());
                supervisor_shared.failure_reported();
                break true;
            }
            Err(error) => {
                supervisor_shared.fail(format!("Chromium process status: {error}"));
                let _ = child.kill();
                break child.wait().is_ok();
            }
            Ok(None) => {}
        }
        if supervisor_shared.failure_reported() {
            supervisor_queue.close();
            let _ = child.kill();
            break child.wait().is_ok();
        }
        let mut deadline = None;
        if supervisor_shared.stopping.load(Ordering::Acquire) {
            let began = shutdown_started.get_or_insert_with(tilo_clock::now);
            let Some(left) = HOST_SHUTDOWN_GRACE.checked_sub(began.elapsed()) else {
                let _ = child.kill();
                break child.wait().is_ok();
            };
            deadline = Some(left);
        }
        #[cfg(test)]
        if deadline.is_none() {
            supervisor_shared
                .supervisor_untimed_waits
                .fetch_add(1, Ordering::Release);
        }
        watch.wait(deadline);
    };
    supervisor_queue.close();
    if exited && let Some(root) = supervisor_private_root {
        cleanup_private_root(root);
    }
    exited
}

const HOST_SHUTDOWN_GRACE: Duration = Duration::from_secs(35);

#[derive(Default)]
struct SupervisorBell(Mutex<Option<tilo_process::child::Bell>>);

impl SupervisorBell {
    fn ring(&self) {
        if let Some(bell) = self.0.lock_recover().as_ref() {
            bell.ring();
        }
    }

    fn hang(&self, bell: tilo_process::child::Bell) {
        *self.0.lock_recover() = Some(bell);
    }
}

fn validated_extension_paths(extensions: &[PathBuf]) -> Result<Vec<String>, String> {
    if extensions.len() > 100 {
        return Err("Too many approved extensions".into());
    }
    extensions
        .iter()
        .map(|path| {
            let path = path.canonicalize().map_err(|error| error.to_string())?;
            let value = path.to_str().ok_or("Invalid extension path")?;
            if value.contains(',') || value.len() > 4096 {
                return Err("Unsupported extension path".into());
            }
            Ok(value.to_owned())
        })
        .collect::<Result<Vec<String>, String>>()
}

use browser_continuity_core::engine_host::command as host_command;

#[cfg(all(test, target_os = "linux"))]
mod engine_exclusion_tests;

fn host_audio_switches(governed: bool) -> &'static [&'static str] {
    if governed {
        &["--tilo-audio-bridge"]
    } else {
        &[]
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HostMode<'a> {
    Browsing,
    ServiceSession(&'a str),
    /// Sealed documents (a mail): pages never navigate; a followed link is a new-tab
    /// request for the embedder.
    SealedDocuments,
}

impl HostMode<'_> {
    fn alone(self) -> bool {
        !matches!(self, Self::Browsing)
    }

    fn service_session(self) -> Option<String> {
        match self {
            Self::ServiceSession(session) => Some(session.to_owned()),
            Self::Browsing | Self::SealedDocuments => None,
        }
    }
}

fn launch_host(
    host: &Path,
    profile: &Path,
    downloads: &Path,
    extensions: &[String],
    private_root: Option<&Path>,
    mode: HostMode<'_>,
    claim: Option<&shared::Claim>,
) -> Result<(std::process::Child, Option<frame_memory::FrameMemory>), String> {
    let mut command =
        host_command(host).map_err(|error| format!("Could not confine Chromium: {error}"))?;
    if let Some(claim) = claim {
        claim.hold_with(&mut command);
    }
    let mut memory = frame_memory::FrameMemory::create()
        .inspect_err(|error| tracing::warn!(%error, "Chromium frame memory unavailable"))
        .ok();
    if let Some(memory) = &memory {
        memory.hand_to(&mut command);
    }
    command.args(host_audio_switches(media::audio_output::is_governed()));
    command.arg("--tilo-frame-damage");
    if private_root.is_some() {
        command.arg("--private");
    }
    match mode {
        HostMode::ServiceSession(session) => {
            command.arg(format!("--service-session={session}"));
        }
        HostMode::SealedDocuments => {
            command.arg("--tilo-sealed-documents");
        }
        HostMode::Browsing => {}
    }
    if !extensions.is_empty() {
        command.arg(format!("--load-extension={}", extensions.join(",")));
    }
    let mut child = command
        .arg(format!("--profile={}", profile.display()))
        .arg(format!("--downloads={}", downloads.display()))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .map_err(|error| format!("Could not start Chromium at {}: {error}", host.display()))?;
    if let Some(memory) = &mut memory {
        memory.spawned();
    }
    if let Some(root) = private_root
        && let Err(error) = record_private_helper(root, child.id())
    {
        let _ = child.kill();
        let _ = child.wait();
        return Err(format!(
            "Could not record private Chromium process: {error}"
        ));
    }
    Ok((child, memory))
}

struct Starter {
    child: Arc<Mutex<Option<std::process::Child>>>,
    ready: std::sync::mpsc::Receiver<()>,
    claim: Option<shared::Claim>,
    runtime: Weak<Runtime>,
    published: Arc<std::sync::OnceLock<Arc<shared::Server>>>,
    hub: Arc<shared::Hub>,
    shared: Arc<Shared>,
    queue: Arc<CommandQueue>,
    private_root: Option<PathBuf>,
    exited: Arc<AtomicBool>,
}

impl Starter {
    fn run(self) {
        let Some(mut child) = take_supervisor_child(&self.child) else {
            self.shared
                .fail("Chromium supervisor lost process ownership".into());
            self.queue.close();
            return;
        };
        let served = self
            .claim
            .as_ref()
            .map(|claim| claim.serve(self.runtime.clone(), &self.published, &self.hub))
            .transpose();
        let server = served.as_ref().ok().cloned().flatten();
        let started = served.and_then(|_| {
            self.ready
                .recv_timeout(Duration::from_secs(20))
                .map_err(|error| format!("Chromium did not initialize: {error}"))
        });
        if let Err(error) = started {
            self.shared.fail(error);
            self.queue.close();
            let _ = child.kill();
            let exited = child.wait().is_ok();
            self.exited.store(exited, Ordering::Release);
            if exited && let Some(root) = &self.private_root {
                cleanup_private_root(root);
            }
        } else {
            // A window's start is when installed store extensions ask the store whether a
            // newer package exists; a private window keeps nothing and asks nothing.
            if self.private_root.is_none() {
                start_extension_updates(&self.shared, &self.queue);
            }
            let exited = supervise_child(
                child,
                &self.shared,
                &self.queue,
                self.private_root.as_deref(),
            );
            self.exited.store(exited, Ordering::Release);
        }
        let Some(claim) = self.claim else {
            return;
        };
        if self.exited.load(Ordering::Acquire) {
            claim.release_after_exit(server.as_ref());
        } else {
            claim.keep_while_host_may_run();
        }
    }
}

/// Ask the store for newer versions of the installed extensions, once per process, when the
/// first engine's host is ready: a new version is there for the next window and is loaded into
/// this one.
fn start_extension_updates(shared: &Arc<Shared>, queue: &Arc<CommandQueue>) {
    static CHECKED: AtomicBool = AtomicBool::new(false);
    if CHECKED.swap(true, Ordering::AcqRel) {
        return;
    }
    if super::extensions::extensions_dir()
        .is_none_or(|root| super::extensions::installed(&root).is_empty())
    {
        return;
    }
    let shared = shared.clone();
    let queue = queue.clone();
    let version = store_browser_version(shared.as_ref());
    let spawned = spawn_named("chromium-extension-updates", move || {
        check_updates(&shared, &queue, 1, 0, &version);
    });
    if let Err(error) = spawned {
        tracing::warn!(%error, "the installed extensions were not checked for updates");
    }
}

fn valid_context_menu(value: &Value) -> bool {
    valid_id(value)
        && value["link"].as_str().is_some_and(|s| s.len() <= 8192)
        && ["x", "y"].iter().all(|k| {
            value[*k]
                .as_f64()
                .is_some_and(|v| v.is_finite() && v.abs() < 100_000.0)
        })
        && decode_context_items(&value["items"], 1, &mut { MENU_ROWS }).is_some()
}

impl ChromiumEngine {
    /// Start the packaged runtime and persistent local profile. Returns an error if the
    /// runtime/profile cannot be located or prepared, or the host cannot be started. A
    /// host that starts but never becomes ready fails the page later, as a
    /// [`WebViewEvent::LoadFailed`].
    pub fn new() -> Result<Arc<Self>, String> {
        Self::new_with_extensions(&[])
    }

    /// Returns an error for invalid extensions, unavailable runtime/profile, or a helper
    /// that cannot be started.
    pub fn new_with_extensions(extensions: &[PathBuf]) -> Result<Arc<Self>, String> {
        let profile = browsing_profile().ok_or("Cannot locate Chromium profile directory")?;
        Self::with_host_extensions(
            &host_path()?,
            &profile,
            extensions,
            None,
            HostMode::Browsing,
        )
    }

    /// Returns an error if the private root is not owned, the runtime is missing, or the
    /// helper cannot be started.
    pub fn new_private(root: &Path) -> Result<Arc<Self>, String> {
        match host_path() {
            Ok(host) => Self::with_private_host(&host, root),
            Err(error) => {
                cleanup_private_root(root);
                Err(error)
            }
        }
    }

    /// Explicit profile with the packaged helper and approved extensions.
    pub fn with_profile_extensions(
        profile: &Path,
        extensions: &[PathBuf],
    ) -> Result<Arc<Self>, String> {
        Self::with_host_extensions(&host_path()?, profile, extensions, None, HostMode::Browsing)
    }

    /// Explicit runtime/profile paths for packaging and isolated live tests. Returns an
    /// error if the profile cannot be prepared or the helper cannot start.
    pub fn with_host(host: &Path, profile: &Path) -> Result<Arc<Self>, String> {
        Self::with_host_extensions(host, profile, &[], None, HostMode::Browsing)
    }

    /// Start an incognito helper whose complete installation root is removed by the
    /// process supervisor only after the native child has exited. Returns an error if the
    /// private root is not owned, the profile cannot be prepared, or the helper cannot
    /// start.
    pub fn with_private_host(host: &Path, root: &Path) -> Result<Arc<Self>, String> {
        if !is_owned_private_root(root) {
            return Err("Private Chromium root is not owned by Browser".into());
        }
        Self::with_host_extensions(
            host,
            &root.join("chromium"),
            &[],
            Some(root.to_owned()),
            HostMode::Browsing,
        )
    }

    /// A dedicated persistent profile for one explicitly consented service session. The
    /// caller owns a private, identity-bound profile directory; this never changes the
    /// normal Browser profile or accepts an unbound import.
    pub fn with_service_session(profile: &Path, session_id: &str) -> Result<Arc<Self>, String> {
        if !browser_continuity_core::sessions::valid_id(session_id) {
            return Err("Selected website session is unavailable".into());
        }
        Self::with_host_extensions(
            &host_path()?,
            profile,
            &[],
            None,
            HostMode::ServiceSession(session_id),
        )
    }

    /// A host for sealed documents over `profile`, its own: a page never navigates, a
    /// followed link comes back as a new-tab request
    /// ([`super::WebViewEngine::take_new_tab_requests`]), and the address under the
    /// pointer as [`super::WebViewEvent::LinkHovered`]. Returns an error if the runtime
    /// is missing, the profile cannot be prepared, or the host cannot start.
    pub fn sealed_documents(profile: &Path) -> Result<Arc<Self>, String> {
        Self::with_host_extensions(&host_path()?, profile, &[], None, HostMode::SealedDocuments)
    }

    /// Admit private credentials only to the exact dedicated session host, and the person's
    /// own sign-ins of every site ([`Service::Web`]) only to a browsing profile's host: never
    /// a private one, which the host itself refuses too.
    ///
    /// [`Service::Web`]: browser_continuity_core::sessions::Service::Web
    pub fn import_service_session(
        &self,
        request: super::ServiceSessionRequest,
    ) -> Result<(), String> {
        let admitted = if request.session.service == browser_continuity_core::sessions::Service::Web
        {
            self.runtime.service_session.is_none()
        } else {
            self.runtime.service_session.as_deref() == Some(request.session.session_id.as_str())
        };
        if !admitted || self.runtime.link.is_some() || self.tab != 1 || !request.valid() {
            return Err("Selected website session cannot be imported into this profile".into());
        }
        let mut command = request
            .encode()
            .ok_or("Selected website session is unavailable")?;
        command["tab"] = json!(self.tab);
        self.tx.push(command).map_err(str::to_owned)
    }

    /// Stop this dedicated service host and confirm its actual child was reaped.
    /// Unrelated shared/default Browser hosts are never eligible for this operation.
    pub fn shutdown_service_session(&self) -> Result<(), String> {
        if self.runtime.service_session.is_none() || self.runtime.link.is_some() {
            return Err("This engine does not own a selected service profile".into());
        }
        self.runtime.process.stop();
        let _ = self.tx.push(json!({"op":"shutdown"}));
        self.tx.close();
        if let Some(supervisor) = self
            .runtime
            .supervisor
            .lock()
            .map_err(|_| "Engine process ownership unavailable")?
            .take()
        {
            supervisor
                .join()
                .map_err(|_| "Engine shutdown could not be confirmed")?;
        }
        if !self.runtime.exited.load(Ordering::Acquire) {
            return Err("Engine shutdown could not be confirmed".into());
        }
        Ok(())
    }

    fn with_host_extensions(
        host: &Path,
        profile: &Path,
        extensions: &[PathBuf],
        private_root: Option<PathBuf>,
        mode: HostMode<'_>,
    ) -> Result<Arc<Self>, String> {
        let extensions = validated_extension_paths(extensions)?;
        let mut cleanup_on_error = PrivateRootCleanup(private_root.clone());
        let profile = &prepare_profile(profile)?;
        let downloads = downloads::Transfers::for_profile(profile);
        let claim = if mode.alone() {
            None
        } else {
            match shared::claim(profile)? {
                shared::Role::Owner(claim) => Some(claim),
                shared::Role::Alone => None,
                shared::Role::Client(stream) => {
                    cleanup_on_error.disarm();
                    return shared::connect(stream, downloads);
                }
                shared::Role::Busy(error) => {
                    cleanup_on_error.disarm();
                    return Err(error);
                }
            }
        };
        let (mut child, memory) = launch_host(
            host,
            profile,
            downloads.directory(),
            &extensions,
            private_root.as_deref(),
            mode,
            claim.as_ref(),
        )?;
        let Some(stdin) = child.stdin.take() else {
            let _ = child.kill();
            let _ = child.wait();
            return Err("Chromium stdin unavailable".into());
        };
        let Some(stdout) = child.stdout.take() else {
            let _ = child.kill();
            let _ = child.wait();
            return Err("Chromium stdout unavailable".into());
        };
        let shared = Arc::new(Shared {
            downloads,
            ..Shared::default()
        });
        let tx = Arc::new(CommandQueue::default());
        let routes: Routes = Arc::new(Mutex::new(HashMap::from([(1, Arc::downgrade(&shared))])));
        let download_events = Arc::new(Mutex::new(VecDeque::new()));
        let runtime = Arc::new(Runtime {
            tx: tx.clone(),
            process: shared.clone(),
            supervisor: Mutex::new(None),
            routes: routes.clone(),
            next_tab: AtomicU32::new(2),
            download_events: download_events.clone(),
            server: Arc::default(),
            link: None,
            service_session: mode.service_session(),
            exited: Arc::new(AtomicBool::new(false)),
        });
        let hub = Arc::new(shared::Hub::default());
        let rx = tx.clone();
        let (ready_tx, ready_rx) = sync_channel(1);
        let writer_shared = shared.clone();
        let writer_routes = routes.clone();
        if let Err(error) = spawn_command_writer(stdin, rx, writer_shared, writer_routes) {
            tx.close();
            let _ = child.kill();
            let _ = child.wait();
            return Err(error.to_string());
        }
        let reader_shared = shared.clone();
        let reader_routes = routes;
        if let Err(error) = spawn_frame_reader(
            HostOutput { stdout, memory },
            reader_shared,
            reader_routes,
            download_events,
            ready_tx,
            hub.clone(),
            tx.clone(),
        ) {
            tx.close();
            let _ = child.kill();
            let _ = child.wait();
            return Err(error.to_string());
        }
        // The host takes a second or more to initialize, longer on a loaded machine. Its
        // window does not wait for it: commands queue until the host reads them, and the
        // profile socket, the host's readiness and its supervision follow on a thread of
        // their own.
        let child = Arc::new(Mutex::new(Some(child)));
        let wait_for_private_cleanup =
            private_root.is_some() || matches!(mode, HostMode::ServiceSession(_));
        let starter = Starter {
            child: child.clone(),
            ready: ready_rx,
            claim,
            runtime: Arc::downgrade(&runtime),
            published: runtime.server.clone(),
            hub,
            shared: shared.clone(),
            queue: tx.clone(),
            private_root: private_root.clone(),
            exited: runtime.exited.clone(),
        };
        let supervisor = match spawn_named("chromium-supervisor", move || starter.run()) {
            Ok(supervisor) => supervisor,
            Err(error) => {
                if let Some(mut child) = take_supervisor_child(&child) {
                    let _ = child.kill();
                    let _ = child.wait();
                }
                tx.close();
                return Err(format!("Chromium supervisor: {error}"));
            }
        };
        if wait_for_private_cleanup {
            *runtime.supervisor.lock_recover() = Some(supervisor);
        }
        cleanup_on_error.disarm();
        Ok(Arc::new(Self {
            tx,
            shared,
            runtime,
            tab: 1,
        }))
    }
}

impl ChromiumEngine {
    /// Let the page asks that waited for this tab's document go once it has one, and answer the
    /// ones that waited too long as the page that has not shown yet.
    fn flush_held_pages(&self) {
        let document = self.shared.document.load(Ordering::Acquire);
        let mut answered = Vec::new();
        {
            let mut held = self.shared.held_pages.lock_recover();
            let mut keep = Vec::with_capacity(held.len());
            for page in held.drain(..) {
                if document {
                    if let Err(error) = self.tx.push(page.command) {
                        answered.push((
                            page.request_id,
                            format!("The page request was not queued: {error}"),
                        ));
                    }
                } else if page.since.elapsed() >= HELD_PAGE_WAIT {
                    answered.push((page.request_id, HELD_PAGE_FAILURE.to_owned()));
                } else {
                    keep.push(page);
                }
            }
            *held = keep;
        }
        for (request_id, message) in answered {
            self.shared.event(WebViewEvent::PageResult {
                request_id,
                result: Err(super::PageFailure::new("unavailable", message)),
            });
        }
    }
    fn tell_popups(&self) {
        let shared = &self.shared;
        if !shared.popups_asked.load(Ordering::Acquire)
            || !shared.popups_can.load(Ordering::Acquire)
            || shared.popups_told.swap(true, Ordering::AcqRel)
        {
            return;
        }
        if self
            .tx
            .push(json!({"op":"popups","tab":self.tab,"enabled":true}))
            .is_err()
        {
            shared.popups_told.store(false, Ordering::Release);
        }
    }

    fn tell_dialogs(&self) {
        let shared = &self.shared;
        if !shared.dialogs_asked.load(Ordering::Acquire)
            || !shared.dialogs_can.load(Ordering::Acquire)
            || shared.dialogs_told.swap(true, Ordering::AcqRel)
        {
            return;
        }
        if self
            .tx
            .push(json!({"op":"js_dialogs","tab":self.tab,"enabled":true}))
            .is_err()
        {
            shared.dialogs_told.store(false, Ordering::Release);
        }
    }

    fn tell_holds(&self) {
        let shared = &self.shared;
        if !shared.holds_asked.load(Ordering::Acquire)
            || shared.holds_told.swap(true, Ordering::AcqRel)
        {
            return;
        }
        if self
            .tx
            .push(json!({"op":"hold_departures","tab":self.tab,"wait_ms":HOLD_WAIT_MS}))
            .is_err()
        {
            shared.holds_told.store(false, Ordering::Release);
        }
    }

    fn tell_clipboard(&self) {
        (self.shared.clipboard).tell(|mut command| {
            command["tab"] = json!(self.tab);
            self.tx.push(command).is_ok()
        });
    }

    fn tell_document_size(&self) {
        let reports = &self.shared.document_size;
        let asked = reports.asked.load(Ordering::Acquire);
        if asked == 0
            || !reports.can.load(Ordering::Acquire)
            || reports.told.swap(asked, Ordering::AcqRel) == asked
        {
            return;
        }
        if self
            .tx
            .push(json!({"op":"document_size","tab":self.tab,"enabled":asked == 2}))
            .is_err()
        {
            reports.told.store(0, Ordering::Release);
        }
    }
}

impl WebViewEngine for ChromiumEngine {
    fn cursor(&self) -> Option<winit::window::CursorIcon> {
        *self.shared.cursor.lock_recover()
    }

    fn supports_composition(&self) -> bool {
        self.supports_text_input() && self.shared.composition.load(Ordering::Acquire)
    }

    fn text_field(&self) -> Option<super::TextField> {
        *self.shared.text_field.lock_recover()
    }

    fn handle_undo_request(&self, request: crate::UndoRequest) -> bool {
        if !self.supports_text_input() || !self.shared.native_edit_history.load(Ordering::Acquire) {
            return false;
        }
        let direction = match request {
            crate::UndoRequest::Undo => "undo",
            crate::UndoRequest::Redo => "redo",
        };
        self.tx
            .push(json!({"op":"edit_history","tab":self.tab,"direction":direction}))
            .is_ok()
    }

    fn measures_document(&self) -> bool {
        self.shared.document_size.can.load(Ordering::Acquire)
    }

    fn tells_page_events(&self) -> bool {
        self.shared.page_events.load(Ordering::Acquire)
    }

    fn supports_guarded_edit_history(&self) -> bool {
        self.supports_text_input() && self.shared.guarded_edit_history.load(Ordering::Acquire)
    }

    fn supports_text_input(&self) -> bool {
        !self.shared.failed.load(Ordering::Acquire) && !self.shared.stopping.load(Ordering::Acquire)
    }

    fn text_input(
        &self,
        request: super::text_input::Request,
    ) -> Option<super::text_input::Receipt> {
        if self.shared.failed.load(Ordering::Acquire)
            || self.shared.stopping.load(Ordering::Acquire)
        {
            return None;
        }
        let (receipt, mut value) = self.shared.text_input.lock().ok()?.admit(request)?;
        value["tab"] = json!(self.tab);
        if value["action"] == "prepare_text_input"
            && self.shared.native_caret_text_input.load(Ordering::Acquire)
        {
            value["native_caret"] = json!(true);
        }
        if self.tx.push(value).is_err() {
            receipt.complete(Err(super::text_input::Failure::Rejected));
        }
        Some(receipt)
    }

    fn navigate_owned(&self, request_id: u32, command: NavigationCommand) -> Result<(), String> {
        if !super::navigation_request_id(request_id) || !command.valid() {
            return Err("Invalid owned navigation request".into());
        }
        // Serialize reservation+enqueue with cancellation; neither waits for CEF work,
        // only the bounded command queue insertion.
        let _ordering = self
            .shared
            .navigation_commands
            .lock()
            .map_err(|_| "Navigation command ordering unavailable")?;
        let uri = match &command {
            NavigationCommand::Navigate { url } => url.clone(),
            _ => self
                .shared
                .uri
                .lock()
                .map(|uri| uri.clone())
                .unwrap_or_default(),
        };
        self.shared.admit_navigation(request_id, uri)?;
        let Some(mut wire) = encode_command(WebViewCommand::ScopedNavigation {
            request_id,
            command,
        }) else {
            self.shared.cancel_navigation(request_id);
            return Err("Invalid internal owned navigation command".into());
        };
        wire["tab"] = json!(self.tab);
        if let Err(error) = self.tx.push(wire) {
            self.shared.cancel_navigation(request_id);
            return Err(format!("Navigation was not queued: {error}"));
        }
        Ok(())
    }
    fn create_tab(&self) -> Result<super::SharedEngine, String> {
        let waker = self
            .shared
            .waker
            .lock()
            .map_err(|_| "Tab wake callback unavailable")?
            .clone();
        let shared = Arc::new(Shared {
            waker: Mutex::new(waker),
            downloads: self.shared.downloads.another_tab(),
            ..Shared::default()
        });
        let tab = match &self.runtime.link {
            Some(link) => link.create_tab(&self.tx, shared.clone())?,
            None => self.runtime.admit_tab(&shared, |_| {})?,
        };
        Ok(Arc::new(Self {
            tx: self.tx.clone(),
            shared,
            runtime: self.runtime.clone(),
            tab,
        }))
    }
    fn set_modifiers(&self, modifiers: super::KeyModifiers) {
        let _ = self.tx.push(json!({"op":"modifiers","tab":self.tab,"ctrl":modifiers.ctrl,"shift":modifiers.shift,"alt":modifiers.alt,"meta":modifiers.meta}));
    }
    fn set_visible(&self, visible: bool) {
        let _ = self
            .tx
            .push(json!({"op":"visibility","tab":self.tab,"visible":visible}));
        // A newly composed WebView needs the retained page pixels immediately.
    }
    fn take_new_tab_requests(&self) -> Vec<(String, bool)> {
        self.shared.open_tabs.lock_recover().drain(..).collect()
    }

    fn accept_popups(&self) {
        self.shared.popups_asked.store(true, Ordering::Release);
        self.tell_popups();
    }

    fn accept_page_dialogs(&self) {
        self.shared.dialogs_asked.store(true, Ordering::Release);
        self.tell_dialogs();
    }

    fn accept_file_choosers(&self) {
        self.shared.choosers_asked.store(true, Ordering::Release);
        self.tell_file_choosers();
    }

    fn accept_http_auth(&self) {
        self.shared.auth_asked.store(true, Ordering::Release);
        self.tell_http_auth();
    }

    fn hold_departures(&self) {
        self.shared.holds_asked.store(true, Ordering::Release);
        self.tell_holds();
    }

    fn share_clipboard(&self) {
        self.shared.clipboard.asked.store(true, Ordering::Release);
        self.tell_clipboard();
    }

    fn take_popups(&self) -> Vec<super::Popup> {
        self.shared.popups.lock_recover().drain(..).collect()
    }

    fn adopt_popup(&self, popup: u32) -> Result<super::SharedEngine, String> {
        let shared = self
            .shared
            .unadopted
            .lock_recover()
            .remove(&popup)
            .ok_or("The popup is no longer open")?;
        Ok(Arc::new(Self {
            tx: self.tx.clone(),
            shared,
            runtime: self.runtime.clone(),
            tab: popup,
        }))
    }

    fn supports_native_filtering(&self) -> bool {
        true
    }

    fn send(&self, command: WebViewCommand) {
        // The extensions this device keeps are the engine's own files, not the host's: they are
        // read, unpacked and turned on here, and Chromium loads what is on at its next start.
        match command {
            WebViewCommand::ExtensionList { request_id } => {
                list_extensions(&self.shared, request_id);
                return;
            }
            WebViewCommand::ExtensionInstall { request_id, bytes } => {
                let outcome = install_extension(&bytes);
                // Installing is not turning it on, so the running engine has nothing to load:
                // the person turns it on, and that loads it where it stands.
                self.shared.event(outcome.into_event(request_id));
                return;
            }
            // The store's package comes over the network: fetched and unpacked on a thread of
            // its own, so a slow store never holds up the page.
            #[cfg(not(target_arch = "wasm32"))]
            WebViewCommand::ExtensionInstallStore { request_id, item } => {
                let shared = self.shared.clone();
                let queue = self.tx.clone();
                let tab = self.tab;
                let version = store_browser_version(&self.shared);
                let spawned = spawn_named("chromium-extension-store", move || {
                    let outcome = install_store(&item, &version);
                    if let Some(extension) = &outcome.extension {
                        // A store install is a turned-on one, as in Chrome.
                        live_extension(&queue, &shared, tab, extension, true);
                    }
                    shared.event(outcome.into_event(request_id));
                    list_extensions(&shared, request_id);
                });
                if let Err(error) = spawned {
                    self.shared.event(
                        ExtensionOutcome::failed("not-saved", error.to_string())
                            .into_event(request_id),
                    );
                }
                return;
            }
            #[cfg(target_arch = "wasm32")]
            WebViewCommand::ExtensionInstallStore { request_id, .. } => {
                self.shared.event(
                    ExtensionOutcome::failed("no-place", "this build has no Chrome Web Store")
                        .into_event(request_id),
                );
                return;
            }
            WebViewCommand::ExtensionUpdateCheck { request_id } => {
                let shared = self.shared.clone();
                let queue = self.tx.clone();
                let tab = self.tab;
                let version = store_browser_version(&self.shared);
                let spawned = spawn_named("chromium-extension-updates", move || {
                    check_updates(&shared, &queue, tab, request_id, &version);
                });
                if let Err(error) = spawned {
                    self.shared.event(WebViewEvent::ExtensionUpdates {
                        request_id,
                        checked: 0,
                        updated: Vec::new(),
                        failed: vec![error.to_string()],
                    });
                }
                return;
            }
            WebViewCommand::ExtensionEnable {
                request_id,
                id,
                enabled,
            } => {
                let outcome = enable_extension(&id, enabled);
                if let Some(extension) = &outcome.extension {
                    live_extension(&self.tx, &self.shared, self.tab, extension, enabled);
                }
                self.shared.event(outcome.into_event(request_id));
                return;
            }
            WebViewCommand::ExtensionRemove { request_id, id } => {
                let outcome = remove_extension(&id);
                if let Some(extension) = &outcome.extension {
                    live_extension(&self.tx, &self.shared, self.tab, extension, false);
                }
                self.shared.event(outcome.into_event(request_id));
                return;
            }
            WebViewCommand::ImportServiceSession(request) => {
                let reply = super::ServiceSessionReply {
                    request_id: request.request_id,
                    session_id: request.session.session_id.clone(),
                    service: request.session.service,
                    imported: false,
                    cookie_count: 0,
                    origin_storage_count: 0,
                };
                if self.import_service_session(request).is_err() {
                    self.shared.event(WebViewEvent::ServiceSessionResult(reply));
                }
                return;
            }
            WebViewCommand::ScopedNavigation {
                request_id,
                command,
            } => {
                if let Err(error) = self.navigate_owned(request_id, command) {
                    tracing::error!(request_id, %error, "Owned navigation was not admitted; use navigate_owned to observe refusal");
                }
                return;
            }
            WebViewCommand::CopySelection { request_id } => {
                if self.shared.selection_text.load(Ordering::Acquire) {
                    let _ = self.tx.push(
                        json!({"op":"selection_text","tab":self.tab,"request_id":request_id}),
                    );
                }
                return;
            }
            WebViewCommand::ReportDocumentSize(enabled) => {
                self.shared
                    .document_size
                    .asked
                    .store(if enabled { 2 } else { 1 }, Ordering::Release);
                self.tell_document_size();
                return;
            }
            WebViewCommand::CancelPage { request_id } => {
                // Held until the document showed, or already asked: a cancelled ask is none.
                self.shared.release_held(request_id);
            }
            WebViewCommand::CancelScopedNavigation { request_id } => {
                let _ordering = self.shared.navigation_commands.lock_recover();
                self.shared.cancel_navigation(request_id);
                let error = if super::navigation_request_id(request_id) {
                    self.tx.push(json!({"op":"cancel_navigation","tab":self.tab,"request_id":request_id})).err()
                } else {
                    None
                };
                // Failure wakes arbitrary callers, which may enqueue another command.
                drop(_ordering);
                if let Some(error) = error {
                    self.shared
                        .fail(format!("Navigation cancellation was not queued: {error}"));
                }
                return;
            }
            _ => {}
        }
        let navigation = match &command {
            WebViewCommand::Navigate(uri) => Some(uri.clone()),
            _ => None,
        };
        if let WebViewCommand::RequestMediaElement { request_id }
        | WebViewCommand::RequestMediaElementById { request_id, .. } = command
        {
            self.shared
                .event(WebViewEvent::MediaElementUnavailable { request_id });
            return;
        }
        if !command_within_limits(&command) {
            if let WebViewCommand::Page { request_id, .. } = command {
                self.shared.event(WebViewEvent::PageResult {
                    request_id,
                    result: Err(super::PageFailure::new(
                        "invalid_request",
                        "The page request is malformed or exceeds its limits.",
                    )),
                });
                return;
            }
            tracing::error!("Rejected oversized Chromium command");
            if let Some(uri) = navigation {
                self.shared.event(WebViewEvent::LoadFailed {
                    uri,
                    error: "Navigation URL exceeds the supported size".into(),
                });
            }
            return;
        }
        let page_request = match &command {
            WebViewCommand::Page { request_id, .. } => Some(*request_id),
            _ => None,
        };
        let print_request = match &command {
            WebViewCommand::PrintToPdf { request_id } => Some(*request_id),
            _ => None,
        };
        if let Some(mut command) = encode_command(command) {
            let Some(fields) = command.as_object_mut() else {
                self.shared.fail("Invalid internal Chromium command".into());
                return;
            };
            fields.insert("tab".into(), json!(self.tab));
            // A page asked before its tab has a document — a navigation still starting, a tab
            // Chromium is still making — waits for the document instead of being answered "no
            // document" for the page that is on its way.
            if let Some(request_id) = page_request
                && !self.shared.document.load(Ordering::Acquire)
                && !self.shared.failed.load(Ordering::Acquire)
            {
                self.shared.hold_page(request_id, command);
                return;
            }
            if let Err(error) = self.tx.push(command) {
                if let Some(request_id) = page_request {
                    self.shared.event(WebViewEvent::PageResult {
                        request_id,
                        result: Err(super::PageFailure::new(
                            "unavailable",
                            format!("The page request was not queued: {error}"),
                        )),
                    });
                    return;
                }
                if let Some(request_id) = print_request {
                    self.shared.event(WebViewEvent::PrintResult {
                        request_id,
                        ok: false,
                        path: String::new(),
                        name: String::new(),
                        message: format!("The page could not be printed: {error}"),
                    });
                    return;
                }
                // A prior helper error describes its previous URL.
                if navigation.is_none() && self.shared.failed.load(Ordering::Acquire) {
                    return;
                }
                tracing::error!(%error, "Chromium command rejected");
                if let Some(uri) = navigation {
                    self.shared.event(WebViewEvent::LoadFailed {
                        uri,
                        error: format!("Navigation was not queued: {error}"),
                    });
                }
            } else if let Some(uri) = navigation
                && let Ok(mut current) = self.shared.uri.lock()
            {
                *current = uri;
            }
        }
    }

    fn frames(&self) -> FrameSlot {
        self.shared.frames.clone()
    }

    fn drain_events(&self) -> Vec<WebViewEvent> {
        self.flush_held_pages();
        self.tell_document_size();
        self.tell_popups();
        self.tell_dialogs();
        self.tell_file_choosers();
        self.tell_http_auth();
        self.tell_clipboard();
        self.shared
            .events
            .lock()
            .map(|mut events| events.drain(..).collect())
            .unwrap_or_default()
    }

    fn request_close(&self) -> bool {
        if self
            .tx
            .push(json!({"op":"try_close_tab","tab":self.tab}))
            .is_err()
        {
            self.shared.event(WebViewEvent::TabCloseBlocked);
        }
        false
    }

    fn drain_download_events(&self) -> Vec<WebViewEvent> {
        self.runtime
            .download_events
            .lock()
            .map(|mut events| events.drain(..).collect())
            .unwrap_or_default()
    }

    fn take_completed_download(&self, id: u32) -> std::io::Result<std::fs::File> {
        self.shared.downloads.take(id)
    }

    fn set_waker(&self, waker: Box<dyn Fn() + Send + Sync>) {
        if let Ok(mut slot) = self.shared.waker.lock() {
            *slot = Some(Arc::from(waker));
        }
        self.shared.wake();
    }
}

impl Drop for ChromiumEngine {
    fn drop(&mut self) {
        // The runtime can outlive its first tab and still hold its Shared.
        self.shared.downloads.close();
        let retire = {
            let mut routes = self.runtime.routes.lock_recover();
            if let Some(route) = routes.get_mut(&self.tab) {
                *route = Weak::new();
                true
            } else {
                false
            }
        };
        if retire {
            let _ = self.tx.push(json!({"op":"close_tab","tab":self.tab}));
        }
    }
}

fn route_native_event(
    value: &Value,
    routes: &Routes,
    download_events: &Mutex<VecDeque<WebViewEvent>>,
    ready_tx: &std::sync::mpsc::SyncSender<()>,
) -> Result<(), &'static str> {
    validate_event(value)?;
    let event_name = value
        .get("event")
        .and_then(Value::as_str)
        .ok_or("missing event name")?;
    if event_name == "ready" {
        tracing::info!(cef = ?value.get("cef_version"), chromium = ?value.get("chromium_version"), "Chromium engine ready (CPU frame transport)");
        let _ = ready_tx.try_send(());
    }
    // Prompts and progress go through the owning tab's route below. In particular, a
    // different window must never drain or answer another page's download. An older
    // engine can report an unscoped download. Leave it on the runtime queue rather
    // than assigning the file to whichever tab happens to be first.
    if event_name == "download_runtime"
        || (matches!(event_name, "download_prompt" | "download") && value.get("tab").is_none())
    {
        if let Some(event) = decode_event(value) {
            let endpoints: Vec<_> = routes
                .lock()
                .map_err(|_| "Tab routes unavailable")?
                .values()
                .filter_map(Weak::upgrade)
                .collect();
            queue_download_event(download_events, event);
            for endpoint in endpoints {
                endpoint.wake();
            }
        }
        return Ok(());
    }
    let tab = u32::try_from(value.get("tab").and_then(Value::as_u64).unwrap_or(1))
        .map_err(|_| "Invalid tab ID")?;
    let retires_route = matches!(event_name, "closed" | "tab_detached" | "tab_create_failed");
    let endpoint = {
        let mut routes = routes.lock().map_err(|_| "Tab routes unavailable")?;
        if retires_route {
            routes.remove(&tab).and_then(|route| route.upgrade())
        } else {
            routes.get(&tab).and_then(Weak::upgrade)
        }
    };
    if let Some(shared) = endpoint {
        if matches!(event_name, "ready" | "tab_ready") {
            if let Some(version) = value.get("chromium_version").and_then(Value::as_str) {
                version.clone_into(&mut shared.chromium_version.lock_recover());
            }
            shared.native_caret_text_input.store(
                value["native_caret_text_input"].as_bool() == Some(true),
                Ordering::Release,
            );
            shared.composition.store(
                value["ime_composition"].as_bool() == Some(true),
                Ordering::Release,
            );
            shared.guarded_edit_history.store(
                value["guarded_edit_history"].as_bool() == Some(true),
                Ordering::Release,
            );
            shared.native_edit_history.store(
                value["native_edit_history"].as_bool() == Some(true),
                Ordering::Release,
            );
            shared.document_size.can.store(
                value["document_size"].as_bool() == Some(true),
                Ordering::Release,
            );
            shared
                .popups_can
                .store(value["popups"].as_bool() == Some(true), Ordering::Release);
            shared.dialogs_can.store(
                value["js_dialogs"].as_bool() == Some(true),
                Ordering::Release,
            );
            shared.choosers_can.store(
                value["file_choosers"].as_bool() == Some(true),
                Ordering::Release,
            );
            shared.auth_can.store(
                value["http_auth"].as_bool() == Some(true),
                Ordering::Release,
            );
            shared.selection_text.store(
                value["selection_text"].as_bool() == Some(true),
                Ordering::Release,
            );
            shared.page_events.store(
                value["page_events"].as_bool() == Some(true),
                Ordering::Release,
            );
            (shared.clipboard.can).store(value["page_clipboard"] == true, Ordering::Release);
        }
        if event_name == "popup"
            && let Some(popup) = value["popup"]
                .as_u64()
                .and_then(|id| u32::try_from(id).ok())
        {
            if shared.remote.is_some() {
                routes
                    .lock()
                    .map_err(|_| "Tab routes unavailable")?
                    .insert(popup, Arc::downgrade(&shared));
            } else {
                open_popup(&shared, popup, value, routes)?;
                return Ok(());
            }
        }
        if let Some(outbox) = &shared.remote {
            outbox.event(value.clone());
            return Ok(());
        }
        if event_name == "open_tab"
            && let Some(url) = value.get("url").and_then(Value::as_str)
        {
            let mut requests = shared
                .open_tabs
                .lock()
                .map_err(|_| "New tab requests unavailable")?;
            if requests.len() < 32 {
                requests.push_back((
                    url.into(),
                    value
                        .get("background")
                        .and_then(Value::as_bool)
                        .unwrap_or(false),
                ));
            }
            drop(requests);
            shared.wake();
        }
        if matches!(event_name, "audio_start" | "audio" | "audio_stop") {
            shared.audio.event(event_name, value);
            return Ok(());
        }
        if matches!(event_name, "text_field" | "ime_composition_bounds") {
            text_field::update(&shared.text_field, event_name, value);
            shared.wake();
            return Ok(());
        }
        if event_name == "cursor" {
            *shared.cursor.lock_recover() = value["cursor"]
                .as_str()
                .and_then(|name| name.parse().ok())
                .filter(|icon| *icon != winit::window::CursorIcon::Default);
            return Ok(());
        }
        if matches!(event_name, "closed" | "tab_detached") {
            shared.audio.stop();
        }
        if event_name == "text_input_result" {
            shared.text_input.lock_recover().reply(value);
            shared.wake();
            return Ok(());
        }
        if let Some(event) = decode_event(value) {
            shared.event(event);
        }
    }

    Ok(())
}

// CEF emits byte counts and document counters as JSON doubles.
fn wire_u64(value: &Value) -> Option<u64> {
    if let Some(integer) = value.as_u64() {
        return Some(integer);
    }
    let number = value.as_f64()?;
    // u64::MAX rounds up to 2^64 in f64; the upper bound must be exclusive.
    if !number.is_finite()
        || !(0.0..18_446_744_073_709_551_616.0).contains(&number)
        || number.fract() != 0.0
    {
        return None;
    }
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "finite integral value is checked in the exclusive u64 range above"
    )]
    let integer = number as u64;
    Some(integer)
}

fn valid_id(value: &Value) -> bool {
    value["id"]
        .as_u64()
        .is_some_and(|id| id > 0 && i32::try_from(id).is_ok())
}

fn decode_favicon(value: &Value) -> Option<WebViewEvent> {
    let width = u32::try_from(value["width"].as_u64()?).ok()?;
    let height = u32::try_from(value["height"].as_u64()?).ok()?;
    let png = decode_base64_bounded(value["png"].as_str()?, 256 * 1024)?;
    if width == 0 || height == 0 || width > 64 || height > 64 || png.len() > 256 * 1024 {
        return None;
    }
    Some(WebViewEvent::FaviconChanged {
        page_url: value["page_url"].as_str()?.into(),
        width,
        height,
        png: Arc::new(png),
    })
}

/// A popup `opener`'s page opened: routed to an endpoint of its own at once, which waits
/// to be adopted. One the app never adopts closes with its opener.
fn open_popup(
    opener: &Arc<Shared>,
    popup: u32,
    value: &Value,
    routes: &Routes,
) -> Result<(), &'static str> {
    let mut routes = routes.lock().map_err(|_| "Tab routes unavailable")?;
    let mut unadopted = opener.unadopted.lock_recover();
    unadopted.retain(|id, shared| {
        routes
            .get(id)
            .and_then(Weak::upgrade)
            .is_some_and(|route| Arc::ptr_eq(&route, shared))
    });
    if unadopted.len() >= 8 {
        return Ok(());
    }
    let shared = Arc::new(Shared {
        waker: Mutex::new(opener.waker.lock_recover().clone()),
        downloads: opener.downloads.another_tab(),
        ..Shared::default()
    });
    routes.insert(popup, Arc::downgrade(&shared));
    drop(routes);
    unadopted.insert(popup, shared);
    drop(unadopted);
    let size = |key: &str| u32::try_from(value[key].as_u64().unwrap_or(0)).unwrap_or(0);
    opener.popups.lock_recover().push_back(super::Popup {
        id: popup,
        url: value["url"].as_str().unwrap_or_default().into(),
        width: size("width"),
        height: size("height"),
    });
    opener.wake();
    Ok(())
}

/// An extension's id as Chromium makes it: 32 letters `a` to `p`.
fn extension_id(id: &str) -> bool {
    id.len() == 32 && id.bytes().all(|byte| (b'a'..=b'p').contains(&byte))
}

fn command_within_limits(command: &WebViewCommand) -> bool {
    match command {
        WebViewCommand::ScopedNavigation {
            request_id,
            command,
        } => super::navigation_request_id(*request_id) && command.valid(),
        WebViewCommand::CancelScopedNavigation { request_id } => {
            super::navigation_request_id(*request_id)
        }
        WebViewCommand::Credentials(request) => request.valid(),
        WebViewCommand::ImportServiceSession(request) => request.valid(),
        WebViewCommand::SetSiteExceptions(origins) => {
            origins.len() <= 1024 && origins.iter().all(|s| !s.is_empty() && s.len() <= 8192)
        }
        WebViewCommand::DevTools {
            request_id,
            method,
            params,
            session,
        } => {
            *request_id > 0
                && i32::try_from(*request_id).is_ok()
                && method.len() <= 128
                && params.is_object()
                && params.to_string().len() <= 64 * 1024
                && session.as_ref().is_none_or(|session| session.len() <= 128)
        }
        WebViewCommand::RequestSiteStatus { request_id, origin } => {
            *request_id > 0
                && i32::try_from(*request_id).is_ok()
                && !origin.is_empty()
                && origin.len() <= 8192
        }
        WebViewCommand::SiteAction {
            request_id,
            origin,
            generation,
            action,
        } => {
            *request_id > 0
                && i32::try_from(*request_id).is_ok()
                && !origin.is_empty()
                && origin.len() <= 8192
                && *generation > 0
                && *generation <= 9_007_199_254_740_991
                && matches!(
                    action.as_str(),
                    "clear" | "revoke" | "reset" | "enable" | "disable" | "reload"
                )
        }
        WebViewCommand::ContextMenuAction { id, command } => {
            *id > 0 && i32::try_from(*id).is_ok() && i32::try_from(*command).is_ok()
        }
        WebViewCommand::Find { id, text, .. } => {
            *id > 0 && i32::try_from(*id).is_ok() && text.len() <= 4096
        }
        WebViewCommand::AnswerPageDialog { id, text, .. } => {
            *id > 0
                && i32::try_from(*id).is_ok()
                && text
                    .as_ref()
                    .is_none_or(|text| text.len() <= super::MAX_PAGE_DIALOG_ANSWER)
        }
        WebViewCommand::AnswerFileChooser { id, paths } => {
            *id > 0 && i32::try_from(*id).is_ok() && super::file_chooser::answers(paths)
        }
        WebViewCommand::AnswerHttpAuth { .. } => http_auth::within_limits(command),
        WebViewCommand::SetZoomLevel(level) => level.is_finite() && (-5.0..=9.0).contains(level),
        // A cancel names the page request it stops, by the id that request
        // was sent under.
        WebViewCommand::RequestNavigationHistory { request_id, .. }
        | WebViewCommand::ExtensionUpdateCheck { request_id }
        | WebViewCommand::PaintCapture { request_id }
        | WebViewCommand::CancelPage { request_id } => {
            *request_id > 0 && i32::try_from(*request_id).is_ok()
        }
        WebViewCommand::NavigateToHistoryEntry { request_id, id } => {
            *request_id > 0
                && i32::try_from(*request_id).is_ok()
                && *id > 0
                && i32::try_from(*id).is_ok()
        }
        WebViewCommand::RequestMediaElementById { element_id, .. } => element_id.len() <= 256,
        WebViewCommand::Page {
            request_id,
            request,
            // An actor is bounded by how it is made ([`super::PageActor`]).
            actor: _,
        } => *request_id > 0 && i32::try_from(*request_id).is_ok() && request.valid(),
        WebViewCommand::PaintResource { request_id, url } => {
            *request_id > 0
                && i32::try_from(*request_id).is_ok()
                && !url.is_empty()
                && url.len() <= 1 << 20
        }
        WebViewCommand::PaintShown {
            request_id,
            nodes,
            families,
        } => {
            *request_id > 0
                && i32::try_from(*request_id).is_ok()
                && !(nodes.is_empty() && families.is_empty())
                && nodes.len() <= crate::MAX_SHOWN_FIELDS
                && nodes
                    .iter()
                    .all(|node| *node > 0 && i32::try_from(*node).is_ok())
                && families.len() <= crate::MAX_SHOWN_FAMILIES
                && families
                    .iter()
                    .all(|family| !family.is_empty() && family.len() <= crate::MAX_FAMILY_LIST)
        }
        WebViewCommand::ExtensionAccess {
            id,
            permissions,
            hosts,
            scriptable,
            framed,
            token,
            commands,
        } => {
            extension_id(id)
                && token
                    .as_ref()
                    .is_none_or(|token| (32..=128).contains(&token.len()))
                && [permissions, hosts, scriptable, framed]
                    .iter()
                    .all(|list| list.len() <= 512 && list.iter().all(|entry| entry.len() <= 2048))
                && commands.as_ref().is_none_or(|commands| {
                    commands.is_object() && commands.to_string().len() <= 64 * 1024
                })
        }
        WebViewCommand::ExtensionGrants {
            id,
            optional,
            granted,
        } => {
            extension_id(id)
                && [optional, granted].iter().all(|set| {
                    [&set.permissions, &set.origins].iter().all(|list| {
                        list.len() <= 512 && list.iter().all(|entry| entry.len() <= 2048)
                    })
                })
        }
        WebViewCommand::ExtensionPermissionDecision { request, .. } => {
            *request > 0 && i32::try_from(*request).is_ok()
        }
        WebViewCommand::ExtensionInstall { request_id, bytes } => {
            *request_id > 0
                && i32::try_from(*request_id).is_ok()
                && !bytes.is_empty()
                && bytes.len() <= 256 * 1024 * 1024
        }
        WebViewCommand::ExtensionInstallStore { request_id, item } => {
            *request_id > 0
                && i32::try_from(*request_id).is_ok()
                && !item.is_empty()
                && item.len() <= 8192
        }
        WebViewCommand::ExtensionForget { id }
        | WebViewCommand::ExtensionIdentity { id }
        | WebViewCommand::ExtensionClick { id }
        | WebViewCommand::ExtensionOpenSidePanel { id }
        | WebViewCommand::ExtensionSidePanelPage { id } => extension_id(id),
        WebViewCommand::ExtensionMenuChoice { id, key } => {
            extension_id(id) && !key.is_empty() && key.len() <= 1024
        }
        WebViewCommand::ExtensionPanel { action } => action.as_deref().is_none_or(extension_id),
        WebViewCommand::ExtensionNotificationChosen {
            id,
            notification,
            button,
        } => {
            extension_id(id) && notification.len() <= 500 && button.is_none_or(|button| button < 2)
        }
        WebViewCommand::ExtensionSignInPanel { id, flow } => {
            extension_id(id) && *flow > 0 && i32::try_from(*flow).is_ok()
        }
        WebViewCommand::ExtensionOmnibox { id, input } => {
            extension_id(id) && extension_omnibox::within_limits(input)
        }
        WebViewCommand::PermissionDecision { id, .. }
        | WebViewCommand::PermissionDismissed { id }
        | WebViewCommand::AnswerDeparture { id, .. }
        | WebViewCommand::SaveDownload { id }
        | WebViewCommand::AnswerDownload { id, .. } => *id > 0 && i32::try_from(*id).is_ok(),
        WebViewCommand::CancelDownload { id } => id.parse::<i32>().is_ok_and(|id| id > 0),
        WebViewCommand::Navigate(url) => url.len() <= 65536,
        WebViewCommand::StartDownload { uri } | WebViewCommand::RequestDownload { uri, .. } => {
            uri.len() <= 8192
                && url::Url::parse(uri).ok().is_some_and(|url| {
                    matches!(url.scheme(), "http" | "https") && url.host().is_some()
                })
        }
        WebViewCommand::Key { .. }
        | WebViewCommand::ImeComposition { .. }
        | WebViewCommand::ImeCommit(_) => text_field::within_limits(command),
        WebViewCommand::ExtensionCommandKey {
            key: KeyInput::Character(text),
            ..
        } => text.len() <= 16,
        WebViewCommand::SetUserScripts(scripts) | WebViewCommand::SetBlockingScripts(scripts) => {
            scripts.len() <= 1024
                && scripts
                    .iter()
                    .try_fold(0usize, |n, s| n.checked_add(s.len()))
                    .is_some_and(|n| n <= 4 * 1024 * 1024)
        }
        WebViewCommand::SetNativeFilterRules { rules, .. } => rules.len() <= 32 * 1024 * 1024,
        _ => true,
    }
}

fn wipe_service_wire(value: &mut Value) {
    if value.get("op").and_then(Value::as_str) != Some("service_session_import") {
        return;
    }
    for field in ["cookies", "origin_storage"] {
        if let Some(entries) = value.get_mut(field).and_then(Value::as_array_mut) {
            for entry in entries {
                if let Some(Value::String(secret)) = entry.get_mut("value") {
                    zeroize::Zeroize::zeroize(secret);
                }
            }
        }
    }
}

/// A page command that carries a text released for one site holds that text until it is
/// written to the engine: it is wiped then, not left to the allocator.
fn wipe_released(value: &mut Value) {
    crate::credentials::wipe(value);
    if value.get("op").and_then(Value::as_str) != Some("page") || value.get("at").is_none() {
        return;
    }
    if let Some(Value::String(text)) = value.get_mut("text") {
        zeroize::Zeroize::zeroize(text);
    }
}

#[derive(Default)]
struct CommandQueue {
    state: Mutex<(VecDeque<(Value, usize)>, usize, bool)>,
    ready: Condvar,
}
impl CommandQueue {
    fn push(&self, mut value: Value) -> Result<(), &'static str> {
        let result = self.push_owned(&mut value);
        wipe_service_wire(&mut value);
        wipe_released(&mut value);
        result
    }
    fn push_owned(&self, value: &mut Value) -> Result<(), &'static str> {
        let encoded = match wire_frame::wire_json_len(&value) {
            usize::MAX => return Err("encoding failed"),
            bytes if bytes >= protocol::MAX_PACKET as usize => return Err("command too large"),
            bytes => bytes,
        };
        let mut state = self.state.lock().map_err(|_| {
            self.ready.notify_all();
            "command channel poisoned"
        })?;
        if state.2 {
            return Err("command channel closed");
        }
        let op = value.get("op").and_then(Value::as_str).unwrap_or("");
        if matches!(op, "mouse_move" | "resize" | "focus")
            && state.0.back().is_some_and(|(last, _)| {
                last.get("op").and_then(Value::as_str) == Some(op)
                    && last.get("tab") == value.get("tab")
            })
            && let Some((_, bytes)) = state.0.pop_back()
        {
            state.1 = state
                .1
                .checked_sub(bytes)
                .ok_or("invalid command byte count")?;
        }
        let input = matches!(
            op,
            "mouse_move" | "mouse_button" | "key" | "scroll" | "resize" | "focus"
        );
        let (items, bytes) = if input {
            (4096, 95 * 1024 * 1024)
        } else {
            (4160, 96 * 1024 * 1024)
        };
        if state.0.len() >= items || state.1.saturating_add(encoded) > bytes {
            // Input saturation is not a navigation failure. The caller logs the rejected
            // operation; protocol/lifecycle errors have their own path.
            return Err("command queue capacity reached");
        }
        state.1 = state
            .1
            .checked_add(encoded)
            .ok_or("command byte count overflow")?;
        state.0.push_back((std::mem::take(value), encoded));
        drop(state);
        self.ready.notify_one();
        Ok(())
    }
    fn pop(&self) -> Option<Value> {
        let mut state = self.state.lock().ok()?;
        loop {
            if let Some((value, bytes)) = state.0.pop_front() {
                state.1 = state.1.checked_sub(bytes)?;
                drop(state);
                return Some(value);
            }
            if state.2 {
                return None;
            }
            state = self.ready.wait(state).ok()?;
        }
    }
    fn close(&self) {
        self.state.lock_recover().2 = true;
        self.ready.notify_all();
    }
}

impl Drop for CommandQueue {
    fn drop(&mut self) {
        let state = self
            .state
            .get_mut()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        for (command, _) in &mut state.0 {
            wipe_service_wire(command);
        }
    }
}

fn decode_event(value: &Value) -> Option<WebViewEvent> {
    Some(match value["event"].as_str()? {
        "credential_result" => {
            WebViewEvent::CredentialResult(super::CredentialReply::decode(value)?)
        }
        "service_session_result" => {
            WebViewEvent::ServiceSessionResult(super::ServiceSessionReply::decode(value)?)
        }
        "closed" => WebViewEvent::TabClosed,
        "tab_detached" => WebViewEvent::TabDetached,
        "close_blocked" => WebViewEvent::TabCloseBlocked,
        "site_status" | "site_result" => decode_site_event(value, value["event"].as_str()?)?,
        "extension_action"
        | "extension_open_popup"
        | "extension_execute_action"
        | "extension_notification"
        | "extension_sign_in"
        | "extension_omnibox_suggestions"
        | "extension_omnibox_default"
        | "extension_side_panel" => decode_extension_event(value)?,
        "extension_permission_request" | "extension_permissions" => {
            extension_permissions::decode(value)?
        }
        "extension_permission_closed" => WebViewEvent::ExtensionPermissionClosed {
            request: value["request"]
                .as_u64()
                .filter(|request| *request > 0)
                .and_then(|request| u32::try_from(request).ok())?,
        },
        "extension_action_reset" => WebViewEvent::ExtensionActionReset,
        "extension_shortcuts" => {
            WebViewEvent::ExtensionShortcuts(decode_extension_shortcuts(value)?)
        }
        "extension_download_open" => WebViewEvent::ExtensionDownloadOpen {
            id: u32::try_from(value["id"].as_u64()?).ok()?,
            reveal: value["reveal"].as_bool()?,
        },
        "devtools_result" => WebViewEvent::DevToolsResult {
            request_id: u32::try_from(value["request_id"].as_u64()?).ok()?,
            ok: value["ok"].as_bool()?,
            body: value["body"].as_str()?.into(),
        },
        "context_closed" => WebViewEvent::ContextMenuClosed {
            id: u32::try_from(value["id"].as_u64()?).ok()?,
        },
        "js_dialog" => WebViewEvent::PageDialog(decode_page_dialog(value)?),
        "js_dialog_closed" => WebViewEvent::PageDialogClosed {
            id: u32::try_from(value["id"].as_u64()?).ok()?,
        },
        "file_chooser" => WebViewEvent::FileChooser(file_chooser::decode(value)?),
        "file_chooser_closed" => WebViewEvent::FileChooserClosed {
            id: u32::try_from(value["id"].as_u64()?).ok()?,
        },
        "http_auth" | "http_auth_closed" => http_auth::event(value)?,
        "held" => WebViewEvent::HeldRequest(super::hold::HeldRequest {
            id: u32::try_from(value["id"].as_u64()?).ok()?,
            kind: super::hold::HeldKind::parse(value["kind"].as_str()?)?,
            method: value["method"].as_str().unwrap_or_default().into(),
            origin: value["origin"].as_str().unwrap_or_default().into(),
            capture: value["png"]
                .as_str()
                .and_then(|png| decode_base64_bounded(png, super::hold::MAX_HELD_CAPTURE))
                .map(Arc::new),
        }),
        "held_closed" => WebViewEvent::HeldRequestClosed {
            id: u32::try_from(value["id"].as_u64()?).ok()?,
        },
        "context_menu" => WebViewEvent::ContextMenu {
            id: u32::try_from(value["id"].as_u64()?).ok()?,
            x: value["x"].as_f64()?,
            y: value["y"].as_f64()?,
            link: value["link"].as_str()?.into(),
            items: decode_context_items(&value["items"], 1, &mut { MENU_ROWS })?,
        },
        "extension_menu" => decode_extension_menu(value)?,
        "find_result" => WebViewEvent::FindResult {
            id: u32::try_from(value["id"].as_u64()?).ok()?,
            count: i32::try_from(value["count"].as_i64()?).ok()?,
            active: i32::try_from(value["active"].as_i64()?).ok()?,
            final_update: value["final"].as_bool()?,
        },
        "zoom" => WebViewEvent::ZoomChanged(value["level"].as_f64()?),
        "fullscreen" => WebViewEvent::FullscreenChanged(value["fullscreen"].as_bool()?),
        "renderer_terminated" => WebViewEvent::RendererTerminated,
        "uri" => WebViewEvent::UriChanged(value["url"].as_str()?.into()),
        "title" => WebViewEvent::TitleChanged(value["title"].as_str()?.into()),
        "favicon" => decode_favicon(value)?,
        "audio_muted" => WebViewEvent::AudioMutedChanged(value["muted"].as_bool()?),
        "media_state" => WebViewEvent::MediaPlayingChanged {
            page_url: value["page_url"].as_str()?.into(),
            document_generation: value["document_generation"].as_u64()?,
            playing: value["playing"].as_bool()?,
        },
        "progress" => WebViewEvent::LoadProgress(value["progress"].as_f64()?.clamp(0.0, 1.0)),
        "permission_prompt" => WebViewEvent::PermissionRequested {
            id: u32::try_from(value["id"].as_u64()?).ok()?,
            origin: value["origin"].as_str()?.into(),
            permissions: value["permissions"].as_str()?.into(),
        },
        "permission_closed" => WebViewEvent::PermissionClosed {
            id: u32::try_from(value["id"].as_u64()?).ok()?,
        },
        "print_result" => WebViewEvent::PrintResult {
            request_id: u32::try_from(value["request_id"].as_u64()?).ok()?,
            ok: value["ok"].as_bool()?,
            path: value["path"].as_str()?.into(),
            name: value["name"].as_str()?.into(),
            message: value["message"].as_str()?.into(),
        },
        "download_request" => WebViewEvent::DownloadRequest {
            id: u32::try_from(value["id"].as_u64()?).ok()?,
            url: value["url"].as_str()?.into(),
            name: value["name"].as_str()?.into(),
            referrer: value["referrer"].as_str()?.into(),
            cookies: value["cookies"].as_str()?.into(),
            user_agent: value["user_agent"].as_str()?.into(),
            again: value["again"].as_bool()?,
        },
        "download_prompt" => WebViewEvent::NativeDownloadRequested {
            id: u32::try_from(value["id"].as_u64()?).ok()?,
            url: value["url"].as_str()?.into(),
            name: value["name"].as_str()?.into(),
        },
        "download" => WebViewEvent::DownloadUpdated {
            id: u32::try_from(value["id"].as_u64()?).ok()?,
            state: value["state"].as_str()?.into(),
            path: value["path"].as_str()?.into(),
            name: value["name"].as_str()?.into(),
            url: value["url"]
                .as_str()
                .filter(|url| url.len() <= MAX_DOWNLOAD_URL)
                .unwrap_or_default()
                .into(),
            retryable: value["retryable"].as_bool()?
                && value["url"]
                    .as_str()
                    .is_some_and(|url| url.len() <= MAX_DOWNLOAD_URL),
            received: wire_u64(&value["received"])?,
            total: wire_u64(&value["total"])?,
            error: value["error"].as_str()?.into(),
            extension: value["extension"].as_bool()?,
            approved: value["approved"].as_bool().unwrap_or_default(),
        },
        "download_runtime" => WebViewEvent::DownloadRuntime {
            admitted: u32::try_from(value["admitted"].as_u64()?).ok()?,
            detached: u32::try_from(value["detached"].as_u64()?).ok()?,
            accepting: value["accepting"].as_bool()?,
            error: value["error"].as_str()?.into(),
        },
        "navigation_history" => WebViewEvent::NavigationHistory {
            request_id: u32::try_from(value["request_id"].as_u64()?).ok()?,
            direction: super::NavigationDirection::from_wire(value["direction"].as_str())?,
            entries: value["entries"]
                .as_array()?
                .iter()
                .map(|entry| {
                    Some(super::NavigationEntry {
                        id: u32::try_from(entry["id"].as_u64()?).ok()?,
                        url: entry["url"].as_str()?.into(),
                        title: entry["title"].as_str()?.into(),
                    })
                })
                .collect::<Option<Vec<_>>>()?,
        },
        "navigation_outcome" => {
            validate_event(value).ok()?;
            WebViewEvent::NavigationOutcome {
                request_id: u32::try_from(value["request_id"].as_u64()?).ok()?,
                uri: value["url"].as_str()?.into(),
                error: value.get("error").and_then(Value::as_str).map(String::from),
            }
        }
        "loaded" => WebViewEvent::LoadFinishedAt {
            uri: value.get("url")?.as_str()?.to_owned(),
        },
        "history" => WebViewEvent::HistoryChanged {
            can_go_back: value["back"].as_bool()?,
            can_go_forward: value["forward"].as_bool()?,
        },
        "page_result" => {
            let (request_id, result) = super::page::decode_result(value)?;
            WebViewEvent::PageResult { request_id, result }
        }
        "page_resource" => {
            let (seq, entry) = super::page::decode_resource_event(value)?;
            WebViewEvent::PageResource { seq, entry }
        }
        "page_changed" => WebViewEvent::PageChanged(super::page::decode_changed_event(value)?),
        "clipboard" | "clipboard_read" => page_clipboard::decode(value)?,
        "selection_text" => WebViewEvent::SelectionText {
            request_id: u32::try_from(value["request_id"].as_u64()?).ok()?,
            text: value["text"].as_str()?.into(),
        },
        "link_status" => WebViewEvent::LinkHovered(value["url"].as_str()?.into()),
        "find_selection" => WebViewEvent::FindSelection {
            id: u32::try_from(value["id"].as_u64()?).ok()?,
            x: value["x"].as_f64()?,
            y: value["y"].as_f64()?,
            width: value["width"].as_f64()?,
            height: value["height"].as_f64()?,
        },
        "document_size" => WebViewEvent::DocumentSize {
            width: value["width"].as_f64()?,
            height: value["height"].as_f64()?,
            scroll_y: value["scroll_y"].as_f64()?,
        },
        "paint_snapshot" => WebViewEvent::PaintSnapshot {
            request_id: u32::try_from(value["request_id"].as_u64()?).ok()?,
            snapshot: value["ok"]
                .as_bool()?
                .then(|| value["snapshot"].as_str().map(str::to_owned))
                .flatten(),
        },
        "paint_shown" => WebViewEvent::PaintShown {
            request_id: u32::try_from(value["request_id"].as_u64()?).ok()?,
            shown: value["ok"]
                .as_bool()?
                .then(|| {
                    Some(
                        value["fields"]
                            .as_array()?
                            .iter()
                            .filter_map(|field| {
                                Some((field["node"].as_u64()?, field["text"].as_str()?.to_owned()))
                            })
                            .collect(),
                    )
                })
                .flatten(),
            classes: value["faces"]
                .as_array()
                .map(|faces| {
                    faces
                        .iter()
                        .map(|face| face.as_str().unwrap_or_default().to_owned())
                        .collect()
                })
                .unwrap_or_default(),
            settled: value["settled"].as_bool().unwrap_or(true),
        },
        "paint_resource" => WebViewEvent::PaintResource {
            request_id: u32::try_from(value["request_id"].as_u64()?).ok()?,
            bytes: value["ok"]
                .as_bool()?
                .then(|| {
                    let content = value["content"].as_str()?;
                    if value["base64"].as_bool().unwrap_or(false) {
                        use base64::Engine as _;
                        base64::engine::general_purpose::STANDARD
                            .decode(content)
                            .ok()
                    } else {
                        Some(content.as_bytes().to_vec())
                    }
                })
                .flatten(),
        },
        "error" => {
            let message = value["message"].as_str()?;
            let Some(uri) = value["url"].as_str() else {
                tracing::warn!(message, "Chromium engine error");
                return None;
            };
            WebViewEvent::LoadFailed {
                uri: uri.into(),
                error: message.into(),
            }
        }
        _ => return None,
    })
}

fn decode_base64_bounded(input: &str, limit: usize) -> Option<Vec<u8>> {
    use base64::Engine as _;
    // Bound allocation before decoding; retain the exact decoded byte cap too.
    let encoded_limit = limit.div_ceil(3).checked_mul(4)?;
    if input.len() > encoded_limit {
        return None;
    }
    let output = base64::engine::general_purpose::STANDARD
        .decode(input)
        .ok()?;
    (output.len() <= limit).then_some(output)
}

fn encode_command(command: WebViewCommand) -> Option<Value> {
    Some(match command {
        // What this device keeps installed is the engine's own files: the inventory never
        // reaches the host.
        WebViewCommand::ExtensionList { .. }
        | WebViewCommand::ExtensionInstall { .. }
        | WebViewCommand::ExtensionInstallStore { .. }
        | WebViewCommand::ExtensionUpdateCheck { .. }
        | WebViewCommand::ExtensionEnable { .. }
        | WebViewCommand::ExtensionRemove { .. }
        | WebViewCommand::SetDownloadDestination { .. }
        | WebViewCommand::SetContentFilter(_)
        | WebViewCommand::SetContentFilters { .. }
        | WebViewCommand::RequestMediaElement { .. }
        | WebViewCommand::RequestMediaElementById { .. } => return None,
        WebViewCommand::Credentials(request) => request.encode()?,
        WebViewCommand::ImportServiceSession(request) => request.encode()?,
        WebViewCommand::Navigate(url) => json!({"op":"navigate","url":url}),
        WebViewCommand::ScopedNavigation {
            request_id,
            command,
        } => {
            let mut fields = match command {
                NavigationCommand::Navigate { url } => json!({"command":"navigate","url":url}),
                NavigationCommand::Back => json!({"command":"back"}),
                NavigationCommand::Forward => json!({"command":"forward"}),
                NavigationCommand::Reload => json!({"command":"reload"}),
                NavigationCommand::HistoryEntry {
                    history_request_id,
                    id,
                } => {
                    json!({"command":"history_entry","history_request_id":history_request_id,"id":id})
                }
            };
            fields["op"] = json!("scoped_navigation");
            fields["request_id"] = json!(request_id);
            fields
        }
        WebViewCommand::CancelScopedNavigation { request_id } => {
            json!({"op":"cancel_navigation","request_id":request_id})
        }
        WebViewCommand::RequestNavigationHistory {
            request_id,
            direction,
        } => {
            json!({"op":"navigation_history","request_id":request_id,"direction":direction.as_str()})
        }
        WebViewCommand::NavigateToHistoryEntry { request_id, id } => {
            json!({"op":"history_entry","request_id":request_id,"id":id})
        }
        WebViewCommand::GoBack => json!({"op":"back"}),
        WebViewCommand::GoForward => json!({"op":"forward"}),
        WebViewCommand::Reload => json!({"op":"reload"}),
        WebViewCommand::StopLoading => json!({"op":"stop"}),
        WebViewCommand::ExitFullscreen => json!({"op":"exit_fullscreen"}),
        WebViewCommand::SetAudioMuted(muted) => json!({"op":"audio_muted","muted":muted}),
        WebViewCommand::Resize {
            width,
            height,
            scale_factor,
        } => json!({"op":"resize","width":width,"height":height,"scale_factor":scale_factor}),
        WebViewCommand::SetFocused(focused) => json!({"op":"focus","focused":focused}),
        WebViewCommand::MouseMove { x, y } => json!({"op":"mouse_move","x":x,"y":y}),
        WebViewCommand::MouseButton { button, down, x, y } => {
            json!({"op":"mouse_button","button":match button {MouseButton::Left=>"left",MouseButton::Middle=>"middle",MouseButton::Right=>"right"},"down":down,"x":x,"y":y})
        }
        WebViewCommand::Scroll { dx, dy, x, y } => {
            json!({"op":"scroll","dx":dx,"dy":dy,"x":x,"y":y})
        }
        command @ (WebViewCommand::Key { .. }
        | WebViewCommand::ImeComposition { .. }
        | WebViewCommand::ImeCommit(_)
        | WebViewCommand::ImeCancel
        | WebViewCommand::ImeFinish) => text_field::input_command(command),
        WebViewCommand::SetBlockingScripts(scripts) => {
            json!({"op":"blocking_scripts","scripts": &*scripts})
        }
        WebViewCommand::SetUserScripts(scripts) => json!({"op":"scripts","scripts": &*scripts}),
        WebViewCommand::SetSiteExceptions(origins) => {
            json!({"op":"site_exceptions","origins":origins})
        }
        WebViewCommand::ExtensionAccess {
            id,
            permissions,
            hosts,
            scriptable,
            framed,
            token,
            commands,
        } => {
            let mut command = json!({"op":"extension_access","id":id,
                "permissions":permissions,"hosts":hosts,"scriptable":scriptable,
                "framed":framed});
            if let Some(token) = token {
                command["token"] = json!(token);
            }
            if let Some(commands) = commands {
                command["commands"] = commands;
            }
            command
        }
        WebViewCommand::ExtensionGrants {
            id,
            optional,
            granted,
        } => {
            let set = |set: &super::ExtensionPermissionSet| json!({"permissions":set.permissions,"hosts":set.origins});
            json!({"op":"extension_grants","id":id,"optional":set(&optional),"granted":set(&granted)})
        }
        WebViewCommand::ExtensionPermissionDecision { request, allow } => {
            json!({"op":"extension_permission_decision","request":request,"allow":allow})
        }
        WebViewCommand::ExtensionForget { id } => json!({"op":"extension_forget","id":id}),
        WebViewCommand::ExtensionIdentity { id } => json!({"op":"extension_identity","id":id}),
        WebViewCommand::ExtensionPanel { action } => match action {
            Some(id) => json!({"op":"extension_panel","action":id}),
            None => json!({"op":"extension_panel"}),
        },
        WebViewCommand::ExtensionClick { id } => json!({"op":"extension_click","id":id}),
        WebViewCommand::ExtensionMenuChoice { id, key } => {
            json!({"op":"extension_menu_action","id":id,"key":key})
        }
        WebViewCommand::ExtensionNotificationChosen {
            id,
            notification,
            button,
        } => match button {
            Some(button) => json!({"op":"extension_notification_chosen","id":id,
                "notification":notification,"button":button}),
            None => {
                json!({"op":"extension_notification_chosen","id":id,"notification":notification})
            }
        },
        WebViewCommand::ExtensionSignInPanel { id, flow } => {
            json!({"op":"extension_sign_in_panel","id":id,"flow":flow})
        }
        WebViewCommand::ExtensionOmnibox { id, input } => extension_omnibox::encode(&id, input),
        WebViewCommand::ExtensionOpenSidePanel { id } => {
            json!({"op":"extension_side_panel","id":id})
        }
        WebViewCommand::ExtensionSidePanelPage { id } => {
            json!({"op":"extension_panel","side_panel":id})
        }
        WebViewCommand::ExtensionCommandKey { key, modifiers } => {
            let key = match key {
                KeyInput::Character(value) => value,
                KeyInput::Named(named) => format!("{named:?}"),
            };
            json!({"op":"extension_command_key","key":key,"ctrl":modifiers.ctrl,"shift":modifiers.shift,"alt":modifiers.alt,"meta":modifiers.meta})
        }
        WebViewCommand::DevTools {
            request_id,
            method,
            params,
            session,
        } => {
            let mut command = json!({"op":"devtools_call","request_id":request_id,"method":method,"params":params});
            if let Some(session) = session {
                command["session"] = json!(session);
            }
            command
        }
        WebViewCommand::RequestSiteStatus { request_id, origin } => {
            json!({"op":"site_status","request_id":request_id,"origin":origin})
        }
        WebViewCommand::SiteAction {
            request_id,
            origin,
            generation,
            action,
        } => {
            json!({"op":"site_action","request_id":request_id,"origin":origin,"generation":generation,"action":action})
        }
        WebViewCommand::ClearWebsiteData => json!({"op":"clear_data"}),
        WebViewCommand::SetClearOnExit(enabled) => json!({"op":"clear_on_exit","enabled":enabled}),
        WebViewCommand::ShowDeveloperTools => json!({"op":"devtools"}),
        WebViewCommand::PermissionDecision { id, allow } => {
            json!({"op":"permission_decision","id":id,"allow":allow})
        }
        WebViewCommand::PermissionDismissed { id } => {
            json!({"op":"permission_decision","id":id,"allow":false,"dismiss":true})
        }
        WebViewCommand::AnswerDownload { id, leaving } => leaving.wire("download_answer", id),
        WebViewCommand::SaveDownload { id } => {
            json!({"op":"download_answer","id":id,"allow":true,"save_in_chromium":true})
        }
        WebViewCommand::CancelDownload { id } => {
            json!({"op":"download_cancel","id":id.parse::<i32>().ok().filter(|id| *id > 0)?})
        }
        WebViewCommand::Find {
            id,
            text,
            forward,
            next,
        } => json!({"op":"find","id":id,"text":text,"forward":forward,"next":next}),
        WebViewCommand::ContextMenuAction { id, command } => {
            json!({"op":"context_action","id":id,"command":command})
        }
        WebViewCommand::AnswerPageDialog { id, accept, text } => match text {
            Some(text) => json!({"op":"js_dialog_reply","id":id,"accept":accept,"text":text}),
            None => json!({"op":"js_dialog_reply","id":id,"accept":accept}),
        },
        WebViewCommand::AnswerFileChooser { id, paths } => {
            json!({"op":"file_chooser_reply","id":id,"paths":paths})
        }
        command @ WebViewCommand::AnswerHttpAuth { .. } => http_auth::encode(&command)?,
        WebViewCommand::AnswerDeparture { id, leaving } => leaving.wire("departure_answer", id),
        WebViewCommand::StopFinding => json!({"op":"stop_find"}),
        WebViewCommand::SetZoomLevel(level) => json!({"op":"zoom","level":level}),
        WebViewCommand::ReportDocumentSize(enabled) => {
            json!({"op":"document_size","enabled":enabled})
        }
        WebViewCommand::CopySelection { request_id } => {
            json!({"op":"selection_text","request_id":request_id})
        }
        WebViewCommand::AnswerClipboardRead { request_id, text } => {
            page_clipboard::answer(request_id, text.as_deref())?
        }
        WebViewCommand::SetNativeFilterRules { rules, enabled } => {
            json!({"op":"filter_rules","rules":&*rules,"enabled":enabled})
        }
        WebViewCommand::Page {
            request_id,
            actor,
            request,
        } => super::page::encode_request(request_id, actor.as_ref(), &request),
        WebViewCommand::CancelPage { request_id } => {
            json!({ "op": "page_cancel", "request_id": request_id })
        }
        WebViewCommand::PaintCapture { request_id } => json!({
            "op": "paint_capture",
            "request_id": request_id,
            "styles": tilo_paint_stream::snapshot::COMPUTED_STYLES,
        }),
        WebViewCommand::PaintResource { request_id, url } => {
            json!({"op":"paint_resource","request_id":request_id,"url":url})
        }
        // A capture that names fields: an engine that knows the ask says what they show,
        // and one that predates it reads a capture and answers with a snapshot.
        WebViewCommand::PaintShown {
            request_id,
            nodes,
            families,
        } => json!({
            "op": "paint_capture",
            "request_id": request_id,
            "styles": tilo_paint_stream::snapshot::COMPUTED_STYLES,
            "shown": nodes,
            "faces": families,
        }),
        WebViewCommand::StartDownload { uri } => json!({"op":"download_start","url":uri}),
        WebViewCommand::RequestDownload { id, uri } => {
            json!({"op":"download_request","id":id,"url":uri})
        }
        WebViewCommand::PrintToPdf { request_id } => {
            json!({"op":"print_pdf","request_id":request_id})
        }
    })
}

mod event_decoding;
use event_decoding::{
    decode_extension_event, decode_extension_shortcuts, decode_page_dialog, decode_site_event,
    validate_event,
};
#[cfg(test)]
mod extension_tests;
#[cfg(test)]
mod file_chooser_tests;
#[cfg(test)]
mod frame_tests;
#[cfg(test)]
mod http_auth_tests;
#[cfg(test)]
mod popup_tests;
#[cfg(test)]
mod shared_tests;
#[cfg(test)]
mod tests;
