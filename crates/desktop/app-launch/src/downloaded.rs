//! The programs the person downloaded, and the entry Tilo keeps for each:
//! the app they run as, and the offer to add one that has no entry yet.
//!
//! A downloaded `AppImage`, tarball program or loose binary names itself to
//! no application directory, so until something writes an entry for it no
//! menu or search lists it. When one of its windows names itself, the
//! compositor's side of this hands the window over ([`Handle::opened`]) and
//! everything after that runs on this service's worker, never on the
//! compositor's loop: reading `/proc` for the process, deciding whether its
//! file is a download ([`desktop_entry::downloaded::classify`]), reading an
//! `AppImage`'s image or the program's folder for its name and artwork, and
//! writing the entry.
//!
//! What it does with what it found:
//! - an app that already has an entry, now run from another file (a new
//!   version, a second download), gets its entry pointed at that file, so it
//!   never has two entries;
//! - an app with no entry becomes an [`Offer`]: search shows it and the app
//!   sheet asks once whether to add it. Nothing here adds an app by itself,
//!   and a file the person said no to is not asked about again;
//! - an entry whose file went missing reads as such (`present: false`, and
//!   the app offers [`DownloadedAppAction::Locate`]), and follows the file
//!   where Tilo's filesystem moved it, else starts another copy still there.
//!
//! The entries are ordinary desktop entries ([`Store`]), so everything that
//! reads the machine's applications — search, the launcher, an app's open
//! dialog — sees them like any other host application, and starts them the
//! same `host:` way.

mod effects;

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fmt;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use desktop_entry::DesktopEntry;
use desktop_entry::downloaded::{
    self, DownloadedProgram, Identity, ProcessFacts, Program, ProgramKind, Store, WindowFacts,
};
use serde_json::{Map, Value};
use tilo_action_services::downloaded_apps as wire;
use tilo_actions::{ActionAddress, ApiError, ResourceSpec};
use tilo_lock::MutexRecover as _;
use tilo_resource::Effect as _;
use tilo_service::{Jobs, Service, Started, Wake, Worker, decode, offer, reading};

pub use effects::{DownloadedAppAction, DownloadedAppsAction};

/// The `Name[xx]` candidates of the person's interface language: what an entry
/// read or written here is named in, so a German machine with English chosen
/// keeps English names.
fn locales() -> Vec<String> {
    desktop_entry::locale::language_candidates(tilo_ui_base::i18n::preferred_language().as_deref())
}

/// The resource every app and offer of the person's is read from.
pub const RESOURCE: &str = wire::RESOURCE;
/// The kind of [`RESOURCE`].
pub const KIND: &str = "so.tilo.downloaded-apps";
/// The kind of one app's resource, [`wire::app`].
pub const APP_KIND: &str = "so.tilo.downloaded-app";

/// The resource every app and offer of the person's is read from.
#[derive(tilo_resource::Row)]
#[row(kind = "so.tilo.downloaded-apps", label = "Downloaded apps")]
pub struct DownloadedApps;

/// One downloaded app's resource, whose actions are
/// [`DownloadedAppAction`]'s.
#[derive(tilo_resource::Row)]
#[row(kind = "so.tilo.downloaded-app", label = "Downloaded app")]
pub struct DownloadedApp;

/// Where a program an `AppImage` is moved into goes: a folder in the
/// person's home they can see in their files.
const APPLICATIONS: &str = "Applications";

/// How many of its failures the registry keeps in its reading: far more than
/// a person sees at once, and bounded all the same.
const KEPT_FAILURES: usize = 16;

/// A window that named itself, as the compositor tells the session about it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ObservedWindow {
    /// The compositor's id for the window.
    pub id: u64,
    /// The Wayland app id (an X11 program's class).
    pub app_id: String,
    /// The process that opened it, when the compositor knows it.
    pub pid: Option<u32>,
    /// The icon the window set for itself, when it set one.
    pub artwork: Option<WindowArtwork>,
}

/// A window's own icon, as it came from the compositor: the program's fallback
/// artwork for the entry it would get.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WindowArtwork {
    /// A theme icon name, or an absolute icon path, the window named.
    Named(String),
    /// The pixels the window handed over, premultiplied RGBA (`width *
    /// height * 4` bytes), one offer of the sizes it made.
    Pixels {
        width: u32,
        height: u32,
        rgba: Arc<Vec<u8>>,
    },
}

impl ObservedWindow {
    /// Whether the window names its program at all: one that has not said
    /// (`anon-…`) names nothing to look up.
    #[must_use]
    fn names_itself(&self) -> bool {
        let app_id = self.app_id.trim();
        !app_id.is_empty() && !app_id.starts_with("anon-")
    }
}

/// The window's own icon as an entry names it: the theme's file for a name,
/// the pixels as a PNG. The fallback artwork of the entry its program would
/// get, so a program that brings no image of its own is still not a blank
/// square. Reads the disk for a name, so it runs on the worker.
fn window_icon(artwork: Option<&WindowArtwork>) -> Option<downloaded::Icon> {
    match artwork? {
        WindowArtwork::Named(name) => {
            let file = desktop_entry::icon_theme::lookup(name, 256, 1)?;
            downloaded::Icon::sniff(std::fs::read(file.path).ok()?)
        }
        WindowArtwork::Pixels {
            width,
            height,
            rgba,
        } => {
            let straight = straight_alpha(rgba);
            downloaded::Icon::sniff(
                tilo_ui_base::png::encode_rgba8(*width, *height, &straight).ok()?,
            )
        }
    }
}

/// `rgba` with each pixel's colour no longer multiplied by its alpha, which is
/// how a PNG holds it.
fn straight_alpha(rgba: &[u8]) -> Vec<u8> {
    let mut straight = rgba.to_vec();
    for pixel in straight.chunks_exact_mut(4) {
        let Some(alpha) = pixel.get(3).copied().map(u16::from) else {
            continue;
        };
        if alpha == 0 {
            continue;
        }
        for channel in pixel.iter_mut().take(3) {
            let colour = u16::from(*channel)
                .saturating_mul(255)
                .checked_div(alpha)
                .unwrap_or(0);
            *channel = u8::try_from(colour.min(255)).unwrap_or(u8::MAX);
        }
    }
    straight
}

/// A program running now that has no entry: what adding it would add.
#[derive(Clone, Debug)]
struct Offer {
    program: Program,
    identity: Identity,
    /// The artwork its entry would name, kept beside the person's apps until
    /// they answer.
    artwork: Option<String>,
    /// Whether the person already said not to add this file.
    declined: bool,
    /// The windows of the program open now: the offer goes when the last
    /// one does.
    windows: BTreeSet<u64>,
}

/// What the registry knows, behind one lock: cheap to read, so a reading
/// never waits on a disk call.
#[derive(Default)]
struct State {
    /// The person's downloaded apps, as the last scan read them.
    apps: Vec<wire::DownloadedApp>,
    /// The programs running now with no entry, by the file that starts
    /// them.
    offers: BTreeMap<PathBuf, Offer>,
    /// The windows it heard about, and the process each runs.
    windows: HashMap<u64, u32>,
    /// How many windows each process has open: a program opening ten
    /// windows is one program to look at.
    open: HashMap<u32, usize>,
    /// The processes it already looked at.
    looked: HashSet<u32>,
    /// The scan generation [`Self::apps`] was read at.
    scan: Option<u64>,
    /// The entries whose file was missing at the last scan: only one that
    /// has just gone missing is followed.
    missing: HashSet<String>,
    /// How many of its actions failed: the count each failure is tagged
    /// with, so a reader says each one once.
    attempts: u64,
    /// What its actions could not do, oldest first, for the person: the last
    /// [`KEPT_FAILURES`], so a person who keeps trying cannot grow it without
    /// end.
    failures: Vec<wire::DownloadedFailure>,
}

impl State {
    /// The reading, as the resource serves it.
    fn reading(&self) -> wire::DownloadedApps {
        wire::DownloadedApps {
            apps: self.apps.clone(),
            offers: self
                .offers
                .values()
                .map(|offer| wire::DownloadedOffer {
                    file: offer.program.path.display().to_string(),
                    name: offer.identity.name.clone(),
                    kind: kind(offer.program.kind),
                    artwork: offer.artwork.clone(),
                    declined: offer.declined,
                })
                .collect(),
            failures: self.failures.clone(),
        }
    }
}

/// What every job runs over: the store the entries live in, the person's
/// home, and what the last look found.
struct Core {
    /// `None` where there is no data directory to keep apps in: nothing is
    /// offered or added then.
    store: Option<Store>,
    home: Option<PathBuf>,
    state: Mutex<State>,
}

/// Where the registry is driven from: the service, and the windows the
/// compositor hands over from its own loop.
#[derive(Clone)]
pub struct Handle {
    core: Arc<Core>,
    jobs: Jobs<Core, bool>,
}

impl fmt::Debug for Handle {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.debug_struct("Handle").finish_non_exhaustive()
    }
}

impl Handle {
    /// A window named itself: look at the process behind it, on the worker.
    pub fn opened(&self, window: ObservedWindow) {
        if !window.names_itself() {
            return;
        }
        self.jobs.run(move |core| core.opened(&window, None));
    }

    /// A window named itself and its process is `facts`, already read: what
    /// a test drives, and what a caller that had to read `/proc` anyway
    /// passes on.
    pub fn observed(&self, window: ObservedWindow, facts: ProcessFacts) {
        if !window.names_itself() {
            return;
        }
        self.jobs.run(move |core| core.opened(&window, Some(facts)));
    }

    /// The window is gone: an offer waits for the program's last one.
    pub fn closed(&self, id: u64) {
        self.jobs.run(move |core| core.closed(id));
    }

    /// Read the entries again, on the worker: an entry this session wrote,
    /// or the machine's applications changing under it.
    pub fn refresh(&self) {
        self.core
            .mark(desktop_entry::cache::cached_scan_generation());
        self.jobs.run(Core::rebuild);
    }

    /// Add the program at `file` to the person's apps, moving an `AppImage`
    /// into their Applications folder first when they asked for that.
    pub fn add(&self, file: PathBuf, move_to_applications: bool) {
        self.jobs
            .run(move |core| core.add(&file, move_to_applications));
    }

    /// Do not add the program at `file`, and do not ask about it again.
    pub fn decline(&self, file: PathBuf) {
        self.jobs.run(move |core| core.decline(&file));
    }

    /// Point the entry `desktop_id` at `path`, the file the person found.
    pub fn locate(&self, desktop_id: String, path: PathBuf) {
        self.jobs.run(move |core| core.locate(&desktop_id, &path));
    }

    /// Take the entry `desktop_id` off the person's apps.
    pub fn remove(&self, desktop_id: String) {
        self.jobs.run(move |core| core.remove(&desktop_id));
    }

    /// Move every copy of the app `desktop_id` to the trash, then take the
    /// entry off.
    pub fn uninstall(&self, desktop_id: String) {
        self.jobs.run(move |core| core.uninstall(&desktop_id));
    }

    /// The apps the person has, and the programs running with no entry yet.
    #[must_use]
    pub fn reading(&self) -> wire::DownloadedApps {
        self.core.state.lock_recover().reading()
    }
}

/// The programs the person downloaded, published as one resource the search
/// and the app sheets read.
///
/// Dropping it stops the worker every look and write ran on.
pub struct Downloaded {
    handle: Handle,
    worker: Worker<Core, bool>,
}

impl fmt::Debug for Downloaded {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.debug_struct("Downloaded").finish_non_exhaustive()
    }
}

impl Downloaded {
    /// The registry over the apps this session's person has. `wake` is
    /// called when a look or a write lands, so the frame that shows it is
    /// drawn without waiting for the loop's next pass.
    ///
    /// # Errors
    /// The worker did not start.
    pub fn start(wake: Option<Wake>) -> io::Result<Self> {
        let core = Arc::new(Core {
            store: Store::for_session(),
            home: tilo_paths::home(),
            state: Mutex::new(State::default()),
        });
        // The apps the person already has, and the entries whose file went
        // missing while no session ran: read once here, so the first frame
        // shows them.
        core.rebuild();
        let worker = Worker::spawn("tilo-downloaded-apps", Arc::clone(&core), wake)?;
        let handle = Handle {
            core,
            jobs: worker.jobs(),
        };
        Ok(Self { handle, worker })
    }

    /// Where to follow windows and queue the person's answers.
    #[must_use]
    pub fn handle(&self) -> Handle {
        self.handle.clone()
    }
}

impl Core {
    /// Record `window`, and look at its program unless this process was
    /// looked at already. Returns whether anything a reader sees changed.
    fn opened(&self, window: &ObservedWindow, facts: Option<ProcessFacts>) -> bool {
        let Some(pid) = window.pid else {
            return false;
        };
        let look = {
            let mut state = self.state.lock_recover();
            if let Some(previous) = state.windows.insert(window.id, pid)
                && previous != pid
                && let Some(open) = state.open.get_mut(&previous)
            {
                *open = open.saturating_sub(1);
            }
            let open = state.open.entry(pid).or_default();
            *open = open.saturating_add(1);
            state.looked.insert(pid)
        };
        if !look {
            return false;
        }
        let Some(facts) = facts.or_else(|| downloaded::process_facts(pid)) else {
            return false;
        };
        self.look(window, &facts)
    }

    /// What the program behind `window` is, and what to do about it.
    #[expect(
        clippy::significant_drop_tightening,
        reason = "the offer and the window it came from are recorded in one hold, so the same program opened twice makes one offer"
    )]
    fn look(&self, window: &ObservedWindow, facts: &ProcessFacts) -> bool {
        let (Some(store), Some(home)) = (&self.store, &self.home) else {
            return false;
        };
        let Some(program) = downloaded::classify(facts, home) else {
            return false;
        };
        // An app of the machine's own that names this window — an installed
        // one, a hand-written entry — is already in the person's list.
        if installed(&window.app_id) {
            return false;
        }
        // A copy only its window names joins the entry another copy of the
        // same program has.
        let identity = store.identify(
            &program,
            &WindowFacts {
                app_id: window.app_id.clone(),
                icon: window_icon(window.artwork.as_ref()),
            },
            &locales(),
        );
        match store.update_location(&identity, &program) {
            Ok(Some(desktop_id)) => {
                tracing::info!(
                    %desktop_id,
                    program = %program.path.display(),
                    "a downloaded app now runs from another file"
                );
                desktop_entry::cache::refresh();
                return self.rebuild();
            }
            Ok(None) if store.lookup(&identity.key).is_some() => return false,
            Ok(None) => {}
            Err(error) => {
                tracing::warn!(%error, "could not point a downloaded app's entry at its file");
                return false;
            }
        }
        // The artwork its entry would have, kept where the entry will name
        // it; a file the person said no to is offered all the same, marked.
        let artwork = store
            .keep_icon(&identity)
            .ok()
            .flatten()
            .map(|path| path.display().to_string());
        let declined = store.declined(&program.path);
        let mut state = self.state.lock_recover();
        let fresh = !state.offers.contains_key(&program.path);
        let offer = state
            .offers
            .entry(program.path.clone())
            .or_insert_with(|| Offer {
                program,
                identity,
                artwork,
                declined,
                windows: BTreeSet::new(),
            });
        offer.windows.insert(window.id);
        fresh
    }

    /// The window is gone, and the offer with it once the program's last one
    /// is.
    fn closed(&self, id: u64) -> bool {
        let mut state = self.state.lock_recover();
        let Some(pid) = state.windows.remove(&id) else {
            return false;
        };
        if let Some(open) = state.open.get_mut(&pid) {
            *open = open.saturating_sub(1);
            if *open == 0 {
                state.open.remove(&pid);
                state.looked.remove(&pid);
            }
        }
        let mut changed = false;
        for offer in state.offers.values_mut() {
            if offer.windows.remove(&id) {
                changed = true;
            }
        }
        if changed {
            let before = state.offers.len();
            state.offers.retain(|_, offer| !offer.windows.is_empty());
            changed = state.offers.len() != before;
        }
        changed
    }

    /// Read the entries again: the apps the person has, and the files that
    /// went missing since the last scan.
    #[expect(
        clippy::significant_drop_tightening,
        reason = "the read apps and the missing ones are saved in one hold, and the files are followed after it"
    )]
    fn rebuild(&self) -> bool {
        let (generation, scan) = desktop_entry::cache::cached_scan_snapshot(&locales());
        let apps: Vec<wire::DownloadedApp> = scan.entries.iter().filter_map(app).collect();
        let missing: HashSet<String> = scan
            .entries
            .iter()
            .filter(|entry| {
                entry
                    .downloaded
                    .as_ref()
                    .is_some_and(|downloaded| !downloaded.present)
            })
            .map(|entry| entry.id.clone())
            .collect();
        let (changed, follow) = {
            let mut state = self.state.lock_recover();
            let changed = state.apps != apps;
            state.apps = apps;
            state.scan = Some(generation);
            let follow: Vec<(String, Option<[u8; 16]>)> = missing
                .iter()
                .filter(|desktop_id| !state.missing.contains(*desktop_id))
                .filter_map(|desktop_id| {
                    let downloaded = scan.find(desktop_id)?.downloaded.as_ref()?;
                    (downloaded.record().is_some() || !downloaded.locations.is_empty())
                        .then(|| (desktop_id.clone(), downloaded.record()))
                })
                .collect();
            state.missing = missing;
            (changed, follow)
        };
        for (desktop_id, record) in follow {
            self.follow(&desktop_id, record);
        }
        changed
    }

    /// The entry `desktop_id`'s file is gone: point it at the file where
    /// Tilo's filesystem moved it, else start another copy still there.
    fn follow(&self, desktop_id: &str, record: Option<[u8; 16]>) -> bool {
        let Some(store) = &self.store else {
            return false;
        };
        let moved = record
            .and_then(workspace_resource)
            .filter(|path| std::fs::metadata(path).is_ok_and(|meta| meta.is_file()));
        let changed = match moved {
            Some(path) => store.locate(desktop_id, &path, &locales()).is_ok(),
            None => match store.fall_back(desktop_id, &locales()) {
                Ok(copy) => copy.is_some(),
                Err(error) => {
                    tracing::warn!(%desktop_id, %error, "could not follow a downloaded app's file");
                    false
                }
            },
        };
        if changed {
            desktop_entry::cache::refresh();
        }
        changed
    }

    /// Add the program `file` to the person's apps.
    fn add(&self, file: &Path, move_to_applications: bool) -> bool {
        let (Some(store), Some(home)) = (&self.store, &self.home) else {
            return false;
        };
        let offer = {
            let state = self.state.lock_recover();
            state
                .offers
                .get(file)
                .map(|offer| (offer.program.clone(), offer.identity.clone()))
        };
        let Some((mut program, identity)) = offer else {
            let named = file_name(file);
            return self.failed(
                wire::DownloadedDoing::Add,
                &file.display().to_string(),
                &named,
                "the program is not running any more".to_owned(),
            );
        };
        // Only an `AppImage` is one self-contained file; anything else may
        // need the files beside it and stays where it is.
        if move_to_applications && program.kind == ProgramKind::AppImage {
            let folder = home.join(APPLICATIONS);
            match downloaded::move_into(&program.path, &folder) {
                Ok(moved) => program.path = moved,
                Err(error) => {
                    return self.failed(
                        wire::DownloadedDoing::Add,
                        &file.display().to_string(),
                        &identity.name,
                        error.to_string(),
                    );
                }
            }
        }
        match store.add(&identity, &program) {
            Ok(desktop_id) => tracing::info!(
                %desktop_id,
                program = %program.path.display(),
                "added a downloaded app"
            ),
            Err(error) => {
                return self.failed(
                    wire::DownloadedDoing::Add,
                    &file.display().to_string(),
                    &identity.name,
                    error.to_string(),
                );
            }
        }
        self.state.lock_recover().offers.remove(file);
        desktop_entry::cache::refresh();
        self.rebuild()
    }

    /// Remember that the person said no to the program `file`. The offer
    /// stays, so search can add it later; nothing asks again.
    fn decline(&self, file: &Path) -> bool {
        let Some(store) = &self.store else {
            return false;
        };
        let some_offer = {
            let state = self.state.lock_recover();
            state.offers.get(file).map(|offer| offer.identity.clone())
        };
        let Some(identity) = some_offer else {
            return false;
        };
        if let Err(error) = store.decline(file) {
            tracing::warn!(%error, file = %file.display(), "could not remember a declined downloaded app");
        }
        if let Err(error) = store.discard_icon(&identity) {
            tracing::warn!(%error, "could not discard a declined downloaded app's artwork");
        }
        let mut state = self.state.lock_recover();
        match state.offers.get_mut(file) {
            Some(offer) if !offer.declined => {
                offer.declined = true;
                offer.artwork = None;
                true
            }
            _ => false,
        }
    }

    /// Point the entry `desktop_id` at `path`.
    fn locate(&self, desktop_id: &str, path: &Path) -> bool {
        let Some(store) = &self.store else {
            return false;
        };
        if let Err(error) = store.locate(desktop_id, path, &locales()) {
            let name = self.name_of(desktop_id);
            return self.failed(
                wire::DownloadedDoing::Locate,
                desktop_id,
                &name,
                error.to_string(),
            );
        }
        desktop_entry::cache::refresh();
        self.rebuild()
    }

    /// Take the entry `desktop_id` off the person's apps; its file stays.
    fn remove(&self, desktop_id: &str) -> bool {
        let Some(store) = &self.store else {
            return false;
        };
        if let Err(error) = store.remove(desktop_id) {
            let name = self.name_of(desktop_id);
            return self.failed(
                wire::DownloadedDoing::Remove,
                desktop_id,
                &name,
                error.to_string(),
            );
        }
        desktop_entry::cache::refresh();
        self.rebuild()
    }

    /// Move every copy of the app `desktop_id` to the trash, then take the
    /// entry off.
    fn uninstall(&self, desktop_id: &str) -> bool {
        let Some(store) = &self.store else {
            return false;
        };
        let name = self.name_of(desktop_id);
        let Some(recorded) = store.entry(desktop_id) else {
            return self.failed(
                wire::DownloadedDoing::Uninstall,
                desktop_id,
                &name,
                "it is not in the person's apps any more".to_owned(),
            );
        };
        // Every copy goes: a leftover one would bring the app back by
        // running it, and all of them can be restored from the trash.
        for copy in std::iter::once(recorded.program).chain(recorded.locations) {
            if std::fs::symlink_metadata(&copy).is_err() {
                continue;
            }
            if let Err(detail) = host_fs::trash::trash(&copy) {
                return self.failed(wire::DownloadedDoing::Uninstall, desktop_id, &name, detail);
            }
        }
        if let Err(error) = store.remove(desktop_id) {
            return self.failed(
                wire::DownloadedDoing::Uninstall,
                desktop_id,
                &name,
                error.to_string(),
            );
        }
        desktop_entry::cache::refresh();
        self.rebuild()
    }

    /// The name the person knows the app `desktop_id` by, as the last read
    /// listed it; its id when they have not got it any more.
    fn name_of(&self, desktop_id: &str) -> String {
        self.state
            .lock_recover()
            .apps
            .iter()
            .find(|app| app.desktop_id == desktop_id)
            .map_or_else(|| desktop_id.to_owned(), |app| app.name.clone())
    }

    /// Record that the registry could not do `doing` to `subject` (which the
    /// person calls `name`), so the person is told instead of their action
    /// quietly doing nothing. The reading changed.
    fn failed(
        &self,
        doing: wire::DownloadedDoing,
        subject: &str,
        name: &str,
        detail: String,
    ) -> bool {
        tracing::warn!(%detail, subject, "could not do what the person asked of a downloaded app");
        let mut state = self.state.lock_recover();
        state.attempts = state.attempts.wrapping_add(1);
        let attempt = state.attempts;
        if state.failures.len() == KEPT_FAILURES {
            state.failures.remove(0);
        }
        state.failures.push(wire::DownloadedFailure {
            attempt,
            doing,
            subject: subject.to_owned(),
            name: name.to_owned(),
            detail,
        });
        true
    }

    /// Note that the apps were read at `generation`, before the worker reads
    /// them: a second call before the read lands asks for nothing again.
    fn mark(&self, generation: u64) {
        self.state.lock_recover().scan = Some(generation);
    }
}

impl Service for Downloaded {
    fn resources(&self) -> Vec<ResourceSpec> {
        let apps = self.handle.core.state.lock_recover().apps.clone();
        let apps: Vec<ResourceSpec> = apps
            .iter()
            .map(|app| {
                let mut resource = tilo_resource::typed_resource::<DownloadedApp>(
                    wire::app(&app.desktop_id),
                    app.name.clone(),
                )
                .with_presentation(presentation(app));
                // Locate is how a file that is gone is found again; an app
                // that starts is not the one to point somewhere else.
                let actions = [
                    (!app.present)
                        .then(|| DownloadedAppAction::spec(wire::LOCATE))
                        .flatten(),
                    DownloadedAppAction::spec(wire::REMOVE),
                    DownloadedAppAction::spec(wire::UNINSTALL),
                ];
                for spec in actions.into_iter().flatten() {
                    resource = resource.with_action(spec);
                }
                resource
            })
            .collect();
        vec![
            offer::<DownloadedAppsAction>(tilo_resource::typed_resource::<DownloadedApps>(
                RESOURCE,
                crate::i18n::name(KIND, "Downloaded apps"),
            ))
            .with_children(apps),
        ]
    }

    fn read(&self, resource: &str) -> Option<Value> {
        let now = self.handle.reading();
        if resource == RESOURCE {
            return Some(reading(&now));
        }
        let desktop_id = resource.strip_prefix(wire::APP_PREFIX)?;
        let app = now
            .apps
            .into_iter()
            .find(|app| app.desktop_id == desktop_id)?;
        Some(reading(&app))
    }

    fn invoke(
        &mut self,
        resource: &str,
        action: &str,
        arguments: &Map<String, Value>,
    ) -> Result<Started, ApiError> {
        let published = self.resources();
        if resource == RESOURCE {
            let effect = decode::<DownloadedAppsAction>(&published, resource, action, arguments)?;
            match effect {
                DownloadedAppsAction::Add {
                    file,
                    move_to_applications,
                } => self
                    .handle
                    .add(PathBuf::from(file), move_to_applications.unwrap_or(false)),
                DownloadedAppsAction::Decline { file } => self.handle.decline(PathBuf::from(file)),
            }
            return Ok(Started::Accepted);
        }
        let Some(desktop_id) = resource.strip_prefix(wire::APP_PREFIX) else {
            return Err(ApiError::Unknown(ActionAddress::new(resource, action)));
        };
        let desktop_id = desktop_id.to_owned();
        let effect = decode::<DownloadedAppAction>(&published, resource, action, arguments)?;
        match effect {
            DownloadedAppAction::Locate { path } => {
                self.handle.locate(desktop_id, PathBuf::from(path));
            }
            DownloadedAppAction::Remove => self.handle.remove(desktop_id),
            DownloadedAppAction::Uninstall => self.handle.uninstall(desktop_id),
        }
        Ok(Started::Accepted)
    }

    fn poll(&mut self) -> bool {
        let mut changed = false;
        for landed in self.worker.landed() {
            changed |= landed;
        }
        // The scan moves on its own: an app installed, a program's file
        // deleted or put back.
        let generation = desktop_entry::cache::cached_scan_generation();
        if self
            .handle
            .core
            .state
            .lock_recover()
            .scan
            .is_none_or(|read| read != generation)
        {
            self.handle.refresh();
            changed = true;
        }
        changed
    }

    fn settle(&mut self) {
        let _ = self.worker.settle();
    }
}

/// One app, as a person reads it in a list or a result: what it is, where its
/// file is, and one line about it.
fn presentation(app: &wire::DownloadedApp) -> tilo_actions::ResourcePresentation {
    tilo_actions::ResourcePresentation {
        detail: Some(app.file.clone()),
        badge: Some(kind_label(app.kind).to_owned()),
        preview: app.comment.clone(),
    }
}

/// What a person calls the program at `file` before anything named it: the
/// file's own name.
fn file_name(file: &Path) -> String {
    file.file_name().map_or_else(
        || file.display().to_string(),
        |name| name.to_string_lossy().into_owned(),
    )
}

/// What a person calls a [`wire::DownloadedKind`].
#[must_use]
pub fn kind_label(kind: wire::DownloadedKind) -> &'static str {
    match kind {
        wire::DownloadedKind::AppImage => "AppImage",
        wire::DownloadedKind::Program => "Program",
    }
}

/// The wire's kind for `kind`.
fn kind(kind: ProgramKind) -> wire::DownloadedKind {
    match kind {
        ProgramKind::AppImage => wire::DownloadedKind::AppImage,
        ProgramKind::Program => wire::DownloadedKind::Program,
    }
}

/// Whether an entry of the machine's own names the window `app_id`.
fn installed(app_id: &str) -> bool {
    desktop_entry::cache::cached_scan(&locales())
        .entries
        .iter()
        .any(|entry| {
            entry.downloaded.is_none()
                && entry
                    .window_identities()
                    .iter()
                    .any(|identity| identity.eq_ignore_ascii_case(app_id))
        })
}

/// The app `entry` is, when it is one of a downloaded program.
fn app(entry: &DesktopEntry) -> Option<wire::DownloadedApp> {
    let downloaded = entry.downloaded.as_ref()?;
    Some(wire::DownloadedApp {
        desktop_id: entry.id.clone(),
        name: entry.name.clone(),
        kind: kind(downloaded.kind),
        file: downloaded.program.display().to_string(),
        copies: copies(downloaded),
        present: downloaded.present,
        artwork: entry.icon.clone(),
        comment: entry.comment.clone(),
        launch: format!("{}{}", crate::launch::HOST_PREFIX, entry.id),
    })
}

fn copies(downloaded: &DownloadedProgram) -> Vec<String> {
    downloaded
        .copies()
        .iter()
        .map(|copy| copy.display().to_string())
        .collect()
}

/// Where the record `record` is now, under the workspace mounts this device has: the mount's
/// exact record index, one bounded read. A file or a folder: what a grant names.
pub fn workspace_resource(record: [u8; 16]) -> Option<PathBuf> {
    workspace_node(record).map(|(host, _)| host)
}

/// The record `record` as the workspace's own reading names it: where it stands on this device's
/// mounts, and its path in the workspace's tree — the one address every view of the tree names
/// the node by (`Plans/trip.md`), never the host path the mount gives it.
pub fn workspace_node(record: [u8; 16]) -> Option<(PathBuf, String)> {
    let id = uuid::Uuid::from_bytes(record);
    // What the tree path is joined by: one step per component, never the mount's own path.
    for root in workspace_roots() {
        let name = format!(
            "{}{id}",
            fs_protocol::projection::DOCUMENT_INDEX_BY_ID_XATTR_PREFIX
        );
        let Some(bytes) = host_fs::attributes::get(&root, name).ok().flatten() else {
            continue;
        };
        if bytes.len() > fs_protocol::projection::MAX_DOCUMENT_INDEX_PAGE_BYTES {
            continue;
        }
        let Ok(exact) = fs_protocol::projection::DocumentIndexExactV2::from_json(&bytes) else {
            continue;
        };
        if exact.schema_version != fs_protocol::projection::DOCUMENT_INDEX_V2_VERSION
            || !fs_protocol::projection::valid_document_index_revision(&exact.revision)
            || exact.record.document_id.0 != id
        {
            continue;
        }
        let relative = exact.record.path.strip_prefix('/')?;
        let path = Path::new(relative);
        if path
            .components()
            .any(|part| !matches!(part, std::path::Component::Normal(_)))
        {
            continue;
        }
        return Some((root.join(path), relative.to_owned()));
    }
    None
}

/// The mounts Tilo's filesystem serves records on: `TILO_WORKSPACE_ROOTS`
/// where a test or another image mounts them elsewhere, else
/// `/var/workspace` when this device has it.
pub fn workspace_roots() -> Vec<PathBuf> {
    if let Some(value) = std::env::var_os("TILO_WORKSPACE_ROOTS") {
        return std::env::split_paths(&value)
            .filter(|path| !path.as_os_str().is_empty() && path.exists())
            .collect();
    }
    let root = PathBuf::from("/var/workspace");
    root.exists().then_some(root).into_iter().collect()
}
