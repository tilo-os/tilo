//! The phone's device off the window's thread: the daemon's API is reached over a socket and a
//! login goes out to another device, which the window must never wait on (Android ends an app
//! whose window stops answering). The window asks; the worker answers into [`Seen`], which the
//! phone's origin hands the shell's view as its readings.

use std::collections::HashMap;
use std::path::Path;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, SyncSender};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use tilo_person_services::person_telling;
use tilo_process_services::notify::Notifier;
use tilo_runtime::in_process::{App, Device, Devices, FileWatch, PersonActions};

use crate::notifications::Notices;
use crate::unified_push;

/// How long the worker waits for an ask before reading the device again: a login another device
/// approved, a workspace joined there, an app installed, all reach the phone within it.
const READ_AGAIN: Duration = Duration::from_secs(2);

/// How long a file provider's ask waits for its answer: a change of the workspace waits for the
/// devices that keep it to take it, and one that took longest still answers here.
const ANSWER_WITHIN: Duration = Duration::from_secs(90);

/// How long after the last look at a folder the watch of its workspace ends: nobody shows one.
const WATCHING_FOR: Duration = Duration::from_secs(60);

/// What the phone's view, or a file provider outside it, asks of its device.
pub enum Ask {
    /// Sign in with a ticket another of the person's devices printed.
    LogIn(String),
    /// Start a new person on this device.
    Found,
    /// Show the apps of this workspace.
    Workspace(String),
    /// Work on the daemon that another thread waits on, answered where the daemon lives: what a
    /// file provider asks when Android calls it, off the view's own loop.
    Files(Box<dyn FnOnce(&mut Device) + Send>),
    /// The folders `workspace` holds whose entries moved: what a file provider shows of them is
    /// out of date.
    FilesChanged {
        workspace: String,
        folders: Vec<String>,
    },
}

/// What the worker last read of the device, and how often it changed: the origin writes it
/// into the view's readings when it moved.
#[derive(Clone, Debug, Default)]
pub struct Seen {
    pub generation: u64,
    pub devices: Devices,
    /// The workspace the phone is in, and its apps: the one the person picked, else their own.
    /// `None` before anyone signed in.
    pub workspace: Option<String>,
    /// Whether the person picked that workspace on this phone since it started.
    pub picked: bool,
    pub apps: Vec<App>,
    /// Why the last ask failed, in the words the person reads.
    pub refused: Option<String>,
    /// Why this device runs none of a workspace's apps, in the words the person reads: what its
    /// Apps page says above them.
    pub apps_refused: Option<String>,
}

/// The worker's side the window holds: where it asks, and what it reads.
#[derive(Clone)]
pub struct Worker {
    asks: Sender<Ask>,
    seen: Arc<Mutex<Seen>>,
    /// What a tap on a notification asked the view to open, taken on its next frame.
    open: Arc<Mutex<Option<(String, String)>>>,
    /// The workspaces a file provider shows, watched while it does.
    watches: Arc<Held>,
}

/// Mount on this process's daemon what the `tilo-runtime` program mounts on its own, once, and
/// the phone's own notifications as the wakeups an app's moment is armed with: an alarm set for
/// this phone rings from the platform when the phone is offline or the app asleep.
fn mount() {
    static MOUNTED: std::sync::Once = std::sync::Once::new();
    MOUNTED.call_once(|| {
        tilo_runtime::device::capabilities::mount(capabilities(
            tilo_process_services::process::current().notifications,
        ));
    });
}

/// What the phone mounts on its daemon: the program's own, and `alarms`, the notifications the
/// moments its apps land on this phone are armed with.
#[must_use]
pub fn capabilities(
    alarms: Arc<dyn tilo_process_services::notify::Notifier>,
) -> tilo_runtime::device::capabilities::Capabilities {
    tilo_runtime::device::capabilities::Capabilities {
        alarms: Some(alarms),
        ..tilo_daemon::capabilities()
    }
}

impl Worker {
    /// Start the device's daemon on `profile` and the thread that serves the phone's asks; what
    /// the person is told is shown through `notifier`, and `wake` wakes the window when what it
    /// shows moved. `runs_apps` is whether this device can run a workspace's apps, or why not.
    ///
    /// # Errors
    /// The daemon did not start.
    pub fn start(
        profile: &Path,
        notifier: Arc<dyn Notifier>,
        runs_apps: Result<(), String>,
        wake: impl Fn() + Send + Sync + 'static,
    ) -> anyhow::Result<Self> {
        let wake: Arc<dyn Fn() + Send + Sync> = Arc::new(wake);
        mount();
        let device = Device::start(profile)?;
        let (asks, asked) = std::sync::mpsc::channel();
        let seen = Arc::new(Mutex::new(Seen {
            // A person's identity has the device, so what the view reads is theirs from its
            // first frame: while their workspaces are read it shows what it showed last, never
            // the sign-in page they are past.
            devices: Devices {
                signed_in: Device::signed_in(),
                ..Devices::default()
            },
            apps_refused: runs_apps.err(),
            ..Seen::default()
        }));
        let open = Arc::new(Mutex::new(None));
        let watches = Arc::new(Held::default());
        let serving = Arc::clone(&seen);
        let opened = Arc::clone(&open);
        let watching = Arc::clone(&watches);
        // What the person was told is read from the workspace's host, which can be away for as
        // long as a dial waits: that wait is the telling thread's, never the one that answers
        // the window's asks and reads its workspaces.
        let (looks, looked) = std::sync::mpsc::sync_channel(1);
        let telling = Arc::clone(&open);
        let woken = Arc::clone(&wake);
        std::thread::Builder::new()
            .name("tilo-phone-told".into())
            .spawn(move || tell(&looked, &telling, notifier.as_ref(), woken.as_ref()))?;
        std::thread::Builder::new()
            .name("tilo-phone".into())
            .spawn(move || {
                serve(
                    device,
                    &asked,
                    &looks,
                    &serving,
                    &opened,
                    &watching,
                    wake.as_ref(),
                );
            })?;
        Ok(Self {
            asks,
            seen,
            open,
            watches,
        })
    }

    /// What a tap on one of the phone's notifications asked to open, once, by the window
    /// `joined` to the workspace it opens in: one of another waits for the window joined there.
    pub fn take_open(&self, joined: Option<&str>) -> Option<String> {
        let mut open = self.open.lock().unwrap_or_else(PoisonError::into_inner);
        if open
            .as_ref()
            .is_some_and(|(there, _)| Some(there.as_str()) != joined)
        {
            return None;
        }
        open.take().map(|(_, app)| app)
    }

    /// Ask the device for `ask`; the answer arrives as what [`Self::seen`] reads.
    pub fn ask(&self, ask: Ask) {
        // The worker ends only with the process; an ask after that has no one to answer it.
        let _ = self.asks.send(ask);
    }

    /// The worker's side a file provider holds: its asks run on the thread that keeps the
    /// daemon.
    #[must_use]
    pub fn files(&self) -> Files {
        Files {
            asks: self.asks.clone(),
            watches: Arc::clone(&self.watches),
        }
    }

    /// What the worker last read.
    #[must_use]
    pub fn seen(&self) -> Seen {
        self.seen
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

/// A file provider's side of the phone's device: each ask runs on the thread that keeps the
/// daemon, and this waits for its answer. A person signs in and their workspaces arrive there,
/// so a provider started before both sees them as soon as the view does.
#[derive(Clone)]
pub struct Files {
    asks: Sender<Ask>,
    watches: Arc<Held>,
}

impl Files {
    /// Do `work` with the device, on the thread that keeps it, and answer what it answered.
    ///
    /// # Errors
    /// The phone's daemon is not running, or it ended before it answered.
    pub fn ask<T: Send + 'static>(
        &self,
        work: impl FnOnce(&mut Device) -> T + Send + 'static,
    ) -> Result<T, String> {
        let (answer, answered) = std::sync::mpsc::channel();
        self.asks
            .send(Ask::Files(Box::new(move |device| {
                let _ = answer.send(work(device));
            })))
            .map_err(|_| "the phone's daemon is not running".to_owned())?;
        answered
            .recv_timeout(ANSWER_WITHIN)
            .map_err(|_| "the phone's daemon did not answer in time".to_owned())
    }

    /// Watch `workspace`'s files while a file provider shows a folder of it: the folders whose
    /// entries move are told to the provider, from the thread that keeps the daemon. A
    /// workspace already watched has the look noted, so a folder shown again starts no second
    /// watch.
    ///
    /// # Errors
    /// The phone's daemon is not running, the workspace is not one it holds, or its tree does
    /// not open.
    pub fn watch(&self, workspace: &str) -> Result<(), String> {
        let watches = Arc::clone(&self.watches);
        let moved = self.asks.clone();
        let chosen = workspace.to_owned();
        self.ask(move |device| {
            {
                let mut held = watches.0.lock().unwrap_or_else(PoisonError::into_inner);
                if let Some(watch) = held.get_mut(&chosen) {
                    watch.looked = Instant::now();
                    return Ok(());
                }
            }
            let told = moved;
            let changed_in = chosen.clone();
            // The watch is started with no lock held: opening the workspace's tree takes a while
            // and a cursor closing meanwhile has no reason to wait for it.
            let files = crate::workspace_files::watch(device, &chosen, move |folders| {
                // The worker tells the provider, on the thread Java's calls already run on; an
                // ask after the worker ended has no one to answer it.
                let _ = told.send(Ask::FilesChanged {
                    workspace: changed_in.clone(),
                    folders,
                });
            })?;
            let _ = watches
                .0
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .insert(
                    chosen,
                    Watch {
                        files,
                        looked: Instant::now(),
                    },
                );
            Ok(())
        })?
    }

    /// Nothing shows a folder of `workspace` any more: its watch ends.
    pub fn unwatch(&self, workspace: &str) {
        let _ = self
            .watches
            .0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(workspace);
    }
}

/// The workspaces a file provider shows, watched while it does: one watch per workspace, and
/// when the system last asked for a folder of it.
#[derive(Default)]
struct Held(Mutex<HashMap<String, Watch>>);

/// One workspace's watch, and when a folder of it was last shown.
struct Watch {
    #[allow(dead_code, reason = "held for its drop, which ends the watch")]
    files: FileWatch,
    looked: Instant,
}

/// What the telling thread looks at: the person's log in `workspace`, through `actions`, with the
/// workspaces the phone holds (`devices`), where a tapped thing may open.
struct Look {
    actions: PersonActions,
    workspace: String,
    devices: Devices,
}

/// Read what the person was told at each look the worker hands over, show what moved, and answer
/// a tap on one of the phone's notifications: what it is about opens through `open`, which the
/// worker and then the window take.
fn tell(
    looked: &Receiver<Look>,
    open: &Mutex<Option<(String, String)>>,
    notifier: &dyn Notifier,
    wake: &dyn Fn(),
) {
    let mut watching = Notices::default();
    while let Ok(look) = looked.recv() {
        register(&look.actions, &look.workspace, &mut watching);
        if let Err(error) = watching.catch_up(&look.actions, &look.workspace, notifier) {
            tracing::debug!(%error, "what the person was told is not read");
        }
        // A tap written by the Android side (`TiloPush`) is taken here, once: a start after it
        // neither answers it again nor waits on the host for it.
        let tap_file = unified_push::tap_file();
        let Some(link) = read_file(tap_file.as_deref()) else {
            continue;
        };
        if let Some(file) = &tap_file {
            let _ = std::fs::remove_file(file);
        }
        // What a tapped thing is about opens in its own workspace where the phone holds it, else
        // in the one the phone is in.
        if let Some((there, app)) = tap(&look.actions, &look.workspace, &watching, &link) {
            let there = there
                .filter(|there| crate::holds(&look.devices, there))
                .unwrap_or(look.workspace);
            *open.lock().unwrap_or_else(PoisonError::into_inner) = Some((there, app));
            wake();
        }
    }
}

/// What a failed sign-in or start says, kept for the view's banner and said in the log too: a
/// person reads the banner, and whoever reads the device's log reads the same why.
fn said_refusal(result: anyhow::Result<()>, what: &str) -> Option<String> {
    result.err().map(|error| {
        let why = format!("{error:#}");
        tracing::warn!(refused = %why, "{what}");
        why
    })
}

fn serve(
    mut device: Device,
    asked: &Receiver<Ask>,
    looks: &SyncSender<Look>,
    seen: &Mutex<Seen>,
    open: &Mutex<Option<(String, String)>>,
    watches: &Held,
    wake: &dyn Fn(),
) {
    // The workspace the person picked in the shell's view, while they have picked one.
    let mut picked: Option<String> = None;
    // The workspace of the tap the phone last moved to, while the window has not taken it.
    let mut followed: Option<String> = None;
    // Why the person's last sign-in or start was refused: said until they ask again, not only
    // until the next reading of the device, which would take the banner away before it is read.
    let mut told: Option<String> = None;
    loop {
        // Nothing has shown a folder of a workspace for a while: its watch ends. A cursor the
        // system never closes leaves no other word that the folder went away.
        watches
            .0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .retain(|_, watch| watch.looked.elapsed() < WATCHING_FOR);
        // What the device reads is written before any ask is answered: a hand-over that waits
        // on a host that is away never stands in front of the person's workspaces in the view.
        let mut refused = told.clone();
        let devices = device.devices().unwrap_or_else(|error| {
            refused.get_or_insert_with(|| format!("{error:#}"));
            // A phone someone signed in to stays theirs while its workspaces are not listed: it
            // shows what it showed last and why, never the sign-in page.
            let shown = seen.lock().unwrap_or_else(PoisonError::into_inner);
            Devices {
                signed_in: Device::signed_in(),
                ..shown.devices.clone()
            }
        });
        // A tapped thing opens in its own workspace, which the phone moves to as the person's
        // pick moves it, until the window joined there takes it.
        let tapped = open
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
            .map(|(there, _)| there.clone());
        if tapped != followed {
            if let Some(there) = tapped
                .as_ref()
                .filter(|there| crate::holds(&devices, there))
            {
                picked = Some(there.clone());
            }
            followed = tapped;
        }
        // Before the person picks one, the phone is in their own workspace.
        let workspace = picked.clone().or_else(|| devices.own.clone());
        if let Some(chosen) = workspace.as_deref().filter(|_| devices.signed_in) {
            // A look the telling thread is still busy with is not asked again.
            match device.person_actions() {
                Ok(actions) => {
                    let _ = looks.try_send(Look {
                        actions,
                        workspace: chosen.to_owned(),
                        devices: devices.clone(),
                    });
                }
                Err(error) => tracing::debug!(%error, "what the person was told is not read"),
            }
        }
        let was_picked = picked.is_some() && devices.signed_in;
        let apps = match &workspace {
            Some(workspace) if devices.signed_in => {
                device.apps(workspace).unwrap_or_else(|error| {
                    refused.get_or_insert_with(|| format!("{error:#}"));
                    Vec::new()
                })
            }
            _ => Vec::new(),
        };
        let mut now = seen.lock().unwrap_or_else(PoisonError::into_inner);
        let moved = now.devices != devices
            || now.workspace != workspace
            || now.picked != was_picked
            || now.apps != apps
            || now.refused != refused;
        if moved {
            *now = Seen {
                generation: now.generation.wrapping_add(1),
                devices,
                workspace: workspace.clone(),
                picked: was_picked,
                apps,
                refused,
                apps_refused: now.apps_refused.take(),
            };
        }
        // The view reads what was seen on every frame: the wait for the next ask, and a sign-in
        // it runs, never hold it.
        drop(now);
        if moved {
            wake();
        }
        match asked.recv_timeout(READ_AGAIN) {
            Ok(Ask::LogIn(ticket)) => {
                told = said_refusal(
                    device.log_in(&ticket, &label()),
                    "the phone's sign-in was refused",
                );
            }
            Ok(Ask::Found) => {
                told = said_refusal(device.found(), "the phone could not start its person");
            }
            Ok(Ask::Workspace(chosen)) => picked = Some(chosen),
            // A file provider's ask is answered here and changes nothing the view shows.
            Ok(Ask::Files(work)) => work(&mut device),
            // A workspace's files moved where this phone holds them: the provider showing its
            // folders tells the system, which reads them again.
            Ok(Ask::FilesChanged { workspace, folders }) => {
                crate::files_changed(&workspace, &folders);
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }
    if let Err(error) = device.stop() {
        tracing::error!(%error, "the device daemon did not stop cleanly");
    }
}

/// Hand this device's push endpoint to the host, once it is one no address was handed over with:
/// the `UnifiedPush` distributor leaves it where the app's Android half writes it, and a tap or a
/// push elsewhere uses the same key.
fn register(device: &PersonActions, workspace: &str, watching: &mut Notices) {
    let (Some(path), Some(data)) = (unified_push::endpoint_file(), tilo_paths::data_dir()) else {
        return;
    };
    let Some(endpoint) = read_file(Some(&path)) else {
        return;
    };
    let Ok(mut key) = unified_push::Key::load_or_create(&data) else {
        tracing::warn!("the phone's push key could not be read or made");
        return;
    };
    if key.endpoint == endpoint {
        if let Ok(auth) = key.auth_bytes() {
            watching.holding(auth);
        }
        return;
    }
    let (p256dh, auth) = key.handed_over();
    match device.register_web_push_address(workspace, &endpoint, &p256dh, &auth) {
        Ok(_) => {
            key.endpoint.clone_from(&endpoint);
            if let Err(error) = key.save(&data) {
                tracing::warn!(%error, "the phone's push endpoint is not written down");
            }
            if let Ok(auth) = key.auth_bytes() {
                watching.holding(auth);
            }
            tracing::info!("the phone's push endpoint is handed to the workspace's host");
        }
        Err(error) => {
            tracing::debug!(%error, "the phone's push endpoint is not taken yet");
        }
    }
}

/// The person tapped one of the phone's notifications: the thing it is about is acknowledged as
/// the button says. Answers what it opens: the app of what the thing is about, and the workspace
/// that is in where it names one.
fn tap(
    device: &PersonActions,
    workspace: &str,
    watching: &Notices,
    link: &str,
) -> Option<(Option<String>, String)> {
    let tap = watching.tapped(link)?;
    let by = tap
        .action
        .clone()
        .unwrap_or_else(|| person_telling::BY_OPENED.to_owned());
    if let Err(error) = device.acknowledge_told(workspace, &tap.told, &label(), &by) {
        tracing::debug!(%error, "a thing tapped is not acknowledged");
    }
    let about = watching
        .about_of(&tap.told)
        .filter(|about| !about.app.is_empty())?;
    let there = Some(about.workspace.clone()).filter(|there| !there.is_empty());
    Some((there, about.app.clone()))
}

/// What the file at `path` says, trimmed; none where there is no file or it is empty.
fn read_file(path: Option<&Path>) -> Option<String> {
    let text = std::fs::read_to_string(path?).ok()?;
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_owned())
}

/// What the person's other devices call this one: the phone's model, as Android names it.
fn label() -> String {
    std::env::var("TILO_DEVICE_LABEL").unwrap_or_else(|_| "Phone".to_owned())
}
