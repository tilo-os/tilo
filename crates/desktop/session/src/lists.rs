//! The apps search lists of this device: the Tilo apps installed here, the machine's own, and the
//! apps a person can get. Read on a worker of their own, and again whenever a directory they are
//! read from changes (an install, a desktop entry added, a registry's or Flathub's catalogue
//! refreshed, a block made), never on the session's thread.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

use tilo_broker_core::services::LaunchableApplication;
use tilo_desktop_search::providers::AppEntry;
use tilo_desktop_search::providers::catalogue::StoreCatalogue;
use tilo_desktop_search::providers::host_apps::HostApps;
use tilo_desktop_search::providers::host_apps::{HostAppEntry, HostAppKind};
use tilo_files::native::Watched;

use runtime_interface::tools::{
    AppEntry as ListedApp, AppKind as ListedKind, AppRemoval, MAX_LISTED_APPS,
};

/// The apps search lists, as last read.
#[derive(Clone, Default)]
pub struct AppLists {
    /// The Tilo apps installed here.
    pub applications: Vec<AppEntry>,
    /// What each of them is called, in every language its package names it in: the names a
    /// window names another app's changes by, sent with the workspace's people's names.
    pub named: Vec<collab_types::history::NamedApp>,
    /// The machine's own apps.
    pub host_apps: Vec<HostAppEntry>,
    /// Checked on the lists worker, never during a service read.
    pub flatpak_available: bool,
    /// The apps a person can get here: neither installed nor blocked.
    pub catalogue: Vec<app_catalogue::CatalogueEntry>,
    /// The icon file each installed app's signed manifest names, by package id: resolved here so a
    /// banner paints an app's artwork without reading its manifest on the letter's thread.
    pub icons: BTreeMap<String, PathBuf>,
    /// Every app that opens a kind of file or link here, and which kinds: what workspace settings
    /// offer as default openers.
    pub candidates: Vec<desktop_policy::AppCandidate>,
    /// What each installed app declared it may do on the action API under its own identity, by
    /// package id: the ceiling the broker admits an app's query and invoke against, never a grant.
    pub declared: BTreeMap<String, tilo_broker_core::access::AppActionAccess>,
    /// The resource kinds each installed app declares its records hold, by package id: what it
    /// may reach in its own node.
    pub resource_kinds: BTreeMap<String, Vec<String>>,
    /// The apps a service can ask this session to open, as the action API lists them: each app's
    /// name, the actions its signed manifest offers while it is not running, and the capabilities a
    /// grant is decided on. What decides the reach the device's settings app has of the settings
    /// document.
    pub launchable: Vec<LaunchableApplication>,
    /// The Tilo apps whose signed manifest declares `files.open`, by package id: the apps, beside
    /// Files, the tools service opens a file for and lists its kind's apps to.
    pub files_open: std::collections::BTreeSet<String>,
    /// The person's apps as Files lists them through the `tools` service,
    /// every kind in one list: the same apps as above, with where each came
    /// from and so the one way it leaves the list.
    pub tools: Vec<ListedApp>,
    /// Each installed package as one number, by package id: its version and where its manifest
    /// and payload lie, with when its manifest was written. It moves on an install or an update
    /// of that package and never on a reading that found it as it was: what a launch of the app
    /// decided ahead of an open is kept against.
    pub packages: BTreeMap<String, u64>,
}

impl AppLists {
    /// The installed packages as one number: it moves on an install, an update or a removal,
    /// and never on a reading that found the same packages.
    #[must_use]
    pub fn packages_mark(&self) -> u64 {
        use std::hash::{Hash as _, Hasher as _};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        self.packages.hash(&mut hasher);
        hasher.finish()
    }

    /// Read this device's lists: the installed Tilo apps, the machine's desktop entries, and the
    /// catalogue (the registries' listing as last accepted and Flathub's cached metadata) less what
    /// is here or blocked. Reads the disk only, never the network.
    #[allow(
        clippy::too_many_lines,
        reason = "one read of every list the search and the action API share"
    )]
    #[must_use]
    pub fn read() -> Self {
        let installed = app_catalogue::apps::read_from_env().unwrap_or_else(|error| {
            tracing::warn!(%error, "the installed apps are not read");
            Vec::new()
        });
        // The person's interface language, as every name read here is in it.
        let locales = crate::app_names::entry_locales();
        let applications = installed
            .iter()
            .filter(|app| app.has_gui)
            .map(|app| AppEntry {
                id: app.app_id.to_string(),
                // The name the person's interface language gives the app: a German machine lists
                // the app whose manifest says `[package.names] de = "Notizen"` as Notizen, and
                // every surface that names it — a tab, a start card, search — reads that name from
                // here.
                title: app.name_in(&locales).to_owned(),
                category: app.category.clone(),
            })
            .collect();
        let icons = installed
            .iter()
            .filter_map(|app| Some((app.app_id.to_string(), app.icon_path()?)))
            .collect();
        let named = named(&installed);
        let declared = declared(&installed);
        let resource_kinds = resource_kinds(&installed);
        let files_open = files_open(&installed);
        // The machine's entries through the memoised scan, which this read starts on the lists'
        // worker: a later ask for an entry's icon or name (`crate::app_icons::entry_icon`) finds it
        // read, or meets the read already under way rather than starting one. Read again here
        // before it is taken: a change in the entries wakes this worker and the scan's own one, and
        // this one is woken first, so the scan's last reading can be that same change not yet read.
        // What the session lists of the machine's apps is what is on the disk now.
        desktop_entry::cache::refresh();
        let scan = desktop_entry::cache::cached_scan(&locales);
        // An installed Tilo app may keep a desktop entry of its own, as its bundle does: that entry
        // is the same app, listed once.
        let tilo_apps =
            app_catalogue::Installed::from_ids(installed.iter().map(|app| app.app_id.to_string()));
        // The entries Tilo keeps for the person's downloaded programs are search's own source
        // (`providers::downloaded`): it lists them with what the registry knows of them (their
        // kind, and a file that went away), which a host app row says nothing of.
        let host_apps = machine_search_apps(&scan.entries, &tilo_apps);
        let candidates: Vec<desktop_policy::AppCandidate> = installed
            .iter()
            .map(|app| {
                desktop_policy::AppCandidate::package(
                    app.app_id.to_string(),
                    app.name_in(&locales).to_owned(),
                    &app.opens_extensions,
                    &app.opens_mime_types,
                    &app.opens_uri_schemes,
                    app.opens_secondary,
                )
            })
            .chain(
                scan.entries
                    .iter()
                    .filter(|entry| !entry.no_display && !entry.hidden)
                    .filter_map(|entry| {
                        desktop_policy::AppCandidate::host(
                            &entry.id,
                            entry.name.clone(),
                            &entry.mime_types,
                        )
                    }),
            )
            .collect();
        let present = app_catalogue::Installed::from_ids(
            installed
                .iter()
                .map(|app| app.app_id.to_string())
                .chain(scan.entries.iter().map(|entry| entry.id.clone())),
        );
        let catalogue = app_catalogue::Catalogue::from_sources(
            app_cli::last_accepted_offers()
                .iter()
                .map(app_catalogue::tilo::entry)
                .collect(),
            flathub_apps(),
        );
        let blocks = app_catalogue::BlockList::load();
        let catalogue = catalogue.offered(&present, &blocks).cloned().collect();
        let launchable = launchable(&installed, &scan.entries);
        let tools = listed_apps(&installed, &scan.entries, &icons);
        let packages = packages(&installed);
        Self {
            applications,
            named,
            host_apps,
            flatpak_available: package_actions::flatpak::Flatpak::from_env().available(),
            catalogue,
            icons,
            candidates,
            declared,
            resource_kinds,
            launchable,
            files_open,
            tools,
            packages,
        }
    }

    /// Whether the signed manifest of the Tilo app `app` declares `files.open`: it opens a file in
    /// the app that opens its kind, as Files opens one for the person.
    #[must_use]
    pub fn files_open(&self, app: &str) -> bool {
        self.files_open.contains(app)
    }

    /// Whether the Tilo app `app` is installed here: what the shell offers a card for, and what
    /// search lists under the app's own name.
    #[must_use]
    pub fn has_app(&self, app: &str) -> bool {
        self.applications.iter().any(|listed| listed.id == app)
    }

    /// The directories [`Self::read`] reads, whose entries change with what it would find.
    #[must_use]
    pub fn directories() -> Vec<PathBuf> {
        let mut directories = app_catalogue::apps::store_directories();
        directories.extend(desktop_entry::scan::application_dirs());
        directories.extend(app_cli::last_accepted_directories());
        directories.extend(app_catalogue::appstream::cache_directories());
        directories.extend(package_actions::flatpak::flathub_directory());
        directories.extend(app_catalogue::BlockList::directories());
        directories.dedup();
        directories
    }
}

/// Prefer localized `AppStream` details and icons. The smaller system summary
/// also covers machines still waiting for `AppStream` and apps built only for x86.
/// `Catalogue::from_sources` keeps the first entry for each application.
fn flathub_apps() -> Vec<app_catalogue::CatalogueEntry> {
    let mut entries = app_catalogue::appstream::load_cached("en");

    entries.extend(
        package_actions::flatpak::cached_flathub(None)
            .into_iter()
            .map(|app| app_catalogue::CatalogueEntry {
                id: app.id,
                name: app.name,
                source: app_catalogue::Source::Flathub {
                    remote: app_catalogue::appstream::FLATHUB_REMOTE.to_owned(),
                    installation: app_catalogue::Installation::System,
                },
                not_built_for_this_device: app.other_processor_only,
                other_names: Vec::new(),
                tagline: String::new(),
                description: String::new(),
                keywords: Vec::new(),
                category: None,
                icon_file: None,
                icon_url: None,
                resource_types: Vec::new(),
                actions: Vec::new(),
            }),
    );
    entries
}

/// The apps a service can ask this session to open: this device's packages,
/// then the machine's own entries no package answers for. Only the
/// capabilities a grant is decided on are read, and only for the app the
/// image could grant one to: the manifest is read for that app alone.
fn launchable(
    installed: &[app_catalogue::apps::InstalledApp],
    entries: &[desktop_entry::entry::DesktopEntry],
) -> Vec<LaunchableApplication> {
    let packages: std::collections::HashSet<String> = installed
        .iter()
        .map(|app| app.app_id.to_ascii_lowercase())
        .collect();
    installed
        .iter()
        .filter(|app| app.has_gui)
        .map(|app| LaunchableApplication {
            capabilities: if app.app_id.as_str() == tilo_app_id::apps::SETTINGS {
                app.declared_capabilities()
                    .into_iter()
                    .filter(|capability| capability == settings_store::workspace::SET_EVERY_SETTING)
                    .collect()
            } else {
                Vec::new()
            },
            package_id: app.app_id.to_string(),
            display_name: app.display_name.clone(),
            unconfined: false,
            offers: app.offers.clone(),
            surface: None,
        })
        .chain(
            entries
                .iter()
                .filter(|entry| !entry.no_display && !entry.hidden)
                .filter(|entry| !packages.contains(&entry.id.to_ascii_lowercase()))
                .map(|entry| LaunchableApplication {
                    capabilities: Vec::new(),
                    package_id: format!("{}{}", tilo_app_launch::launch::HOST_PREFIX, entry.id),
                    display_name: entry.name.clone(),
                    unconfined: true,
                    offers: Vec::new(),
                    surface: None,
                }),
        )
        .collect()
}

/// The person's apps as Files lists them, every kind in one list: the Tilo apps installed here,
/// then the machine's entries no package answers for. Where each came from says the one way it
/// leaves the list: a Tilo app the person added or a downloaded program is uninstalled, a Flatpak
/// of theirs with its data, and anything the system keeps is only taken off their apps.
fn listed_apps(
    installed: &[app_catalogue::apps::InstalledApp],
    entries: &[desktop_entry::entry::DesktopEntry],
    icons: &BTreeMap<String, PathBuf>,
) -> Vec<ListedApp> {
    // Which copy of each Tilo app runs: the system image's, the person's own,
    // or theirs rolled back below the image's.
    let from: std::collections::HashMap<String, String> = app_cli::installed_apps()
        .unwrap_or_else(|error| {
            tracing::warn!(%error, "the installed app registry is not read");
            Vec::new()
        })
        .into_iter()
        .map(|app| (app.package_id.to_ascii_lowercase(), app.from))
        .collect();
    let packages: std::collections::HashSet<String> = installed
        .iter()
        .map(|app| app.app_id.to_ascii_lowercase())
        .collect();
    let person_applications = tilo_paths::xdg::data_home().map(|home| home.join("applications"));
    let person_flatpaks = tilo_paths::xdg::data_home().map(|home| home.join("flatpak"));
    let mut listed: Vec<ListedApp> = installed
        .iter()
        .filter(|app| app.has_gui)
        .map(|app| {
            let added = from
                .get(&app.app_id.to_ascii_lowercase())
                .is_some_and(|from| from == "user");
            ListedApp {
                id: app.app_id.to_string(),
                name: app.display_name.clone(),
                package: Some(app.app_id.to_string()),
                icon: icons
                    .get(app.app_id.as_str())
                    .map(|icon| icon.display().to_string()),
                program: None,
                removal: if added {
                    AppRemoval::Uninstall
                } else {
                    AppRemoval::RemoveFromApps
                },
                kind: ListedKind::Tilo,
                size: None,
            }
        })
        .chain(
            entries
                .iter()
                .filter(|entry| !entry.no_display && !entry.hidden)
                .filter(|entry| !packages.contains(&entry.id.to_ascii_lowercase()))
                .map(|entry| {
                    let kind = entry.kind(person_applications.as_deref());
                    let of_person = person_flatpaks
                        .as_ref()
                        .is_some_and(|flatpaks| entry.path.starts_with(flatpaks));
                    let (kind, removal) = match kind {
                        desktop_entry::EntryKind::Flatpak if of_person => {
                            (ListedKind::Flatpak, AppRemoval::UninstallWithData)
                        }
                        // A Flatpak of the device's installation is uninstalled by whoever
                        // administers it; here it is taken off the person's apps.
                        desktop_entry::EntryKind::Flatpak => {
                            (ListedKind::Flatpak, AppRemoval::RemoveFromApps)
                        }
                        desktop_entry::EntryKind::AppImage => {
                            (ListedKind::AppImage, AppRemoval::Uninstall)
                        }
                        desktop_entry::EntryKind::Program if entry.downloaded.is_some() => {
                            (ListedKind::Program, AppRemoval::Uninstall)
                        }
                        desktop_entry::EntryKind::Program => {
                            (ListedKind::Program, AppRemoval::RemoveFromApps)
                        }
                        desktop_entry::EntryKind::System => {
                            (ListedKind::System, AppRemoval::RemoveFromApps)
                        }
                    };
                    ListedApp {
                        id: entry.id.clone(),
                        name: entry.name.clone(),
                        package: None,
                        icon: None,
                        program: entry
                            .downloaded
                            .as_ref()
                            .map(|program| program.program.display().to_string()),
                        removal,
                        kind,
                        size: None,
                    }
                }),
        )
        .filter(ListedApp::fits)
        .collect();
    listed.sort_by(|a, b| {
        a.name
            .to_lowercase()
            .cmp(&b.name.to_lowercase())
            .then_with(|| a.id.cmp(&b.id))
    });
    listed.truncate(MAX_LISTED_APPS);
    listed
}

/// Whether a desktop entry is one of the machine's own to list: it shows,
/// is not a program Tilo downloaded (search lists those itself), and is not
/// an installed Tilo app's own entry — that app is listed as itself.
fn machine_entry(
    entry: &desktop_entry::DesktopEntry,
    tilo_apps: &app_catalogue::Installed,
) -> bool {
    !entry.no_display
        && !entry.hidden
        && entry.downloaded.is_none()
        && !tilo_apps.contains(&entry.id)
}

/// The machine's apps, one row each. Entries that share an icon and whose names are another's
/// with words after it are that app's variants — `Foot Client` and `Foot Server` beside `Foot` —
/// and are listed once, as the app.
fn machine_apps<'a>(
    entries: &'a [desktop_entry::DesktopEntry],
    tilo_apps: &app_catalogue::Installed,
) -> Vec<&'a desktop_entry::DesktopEntry> {
    let entries: Vec<_> = entries
        .iter()
        .filter(|entry| machine_entry(entry, tilo_apps))
        .collect();
    let variant_of = |entry: &desktop_entry::DesktopEntry, app: &desktop_entry::DesktopEntry| {
        entry.icon.is_some()
            && entry.icon == app.icon
            && entry
                .name
                .to_lowercase()
                .strip_prefix(&app.name.to_lowercase())
                .is_some_and(|rest| rest.starts_with(' '))
    };
    entries
        .iter()
        .copied()
        .filter(|entry| !entries.iter().any(|app| variant_of(entry, app)))
        .collect()
}

/// The machine's own apps, as search lists them, each saying where the machine got it.
fn machine_search_apps(
    entries: &[desktop_entry::DesktopEntry],
    tilo_apps: &app_catalogue::Installed,
) -> Vec<HostAppEntry> {
    machine_apps(entries, tilo_apps)
        .into_iter()
        .map(|entry| HostAppEntry {
            desktop_id: entry.id.clone(),
            name: entry.name.clone(),
            generic_name: entry.generic_name.clone(),
            keywords: entry.keywords.clone(),
            category: entry.main_category().map(str::to_owned),
            kind: match entry.source {
                desktop_entry::EntrySource::Flatpak { .. } => HostAppKind::Flatpak,
                desktop_entry::EntrySource::Host => HostAppKind::System,
            },
        })
        .collect()
}

/// The apps whose signed manifest declares `files.open`, by package id.
fn files_open(
    installed: &[app_catalogue::apps::InstalledApp],
) -> std::collections::BTreeSet<String> {
    installed
        .iter()
        .filter(|app| app.declares_capability(tilo_app_package::manifest::FILES_OPEN))
        .map(|app| app.app_id.to_string())
        .collect()
}

/// What each installed app is called, in every language its package names it in: the names a
/// window names another app's changes by.
fn named(installed: &[app_catalogue::apps::InstalledApp]) -> Vec<collab_types::history::NamedApp> {
    installed
        .iter()
        .map(|app| collab_types::history::NamedApp {
            id: app.app_id.to_string(),
            name: app.display_name.clone(),
            names: app.localized_names.clone(),
        })
        .collect()
}

/// The resource kinds each installed app declares, by package id.
fn resource_kinds(
    installed: &[app_catalogue::apps::InstalledApp],
) -> BTreeMap<String, Vec<String>> {
    installed
        .iter()
        .map(|app| (app.app_id.to_string(), app.declared_resource_kinds()))
        .collect()
}

/// What [`AppLists::packages`] holds: each installed package as the daemon decides a launch of
/// it.
fn packages(installed: &[app_catalogue::apps::InstalledApp]) -> BTreeMap<String, u64> {
    use std::hash::{Hash as _, Hasher as _};
    installed
        .iter()
        .map(|app| {
            let written = std::fs::metadata(&app.manifest_path)
                .and_then(|metadata| metadata.modified())
                .ok();
            let mut hasher = std::collections::hash_map::DefaultHasher::new();
            (
                app.version.as_str(),
                &app.manifest_path,
                &app.payload_root,
                app.has_gui,
                written,
            )
                .hash(&mut hasher);
            (app.app_id.to_string(), hasher.finish())
        })
        .collect()
}

/// Each app's declared reach of the action API, from its signed manifest: the ceiling the broker
/// admits its calls against.
fn declared(
    installed: &[app_catalogue::apps::InstalledApp],
) -> BTreeMap<String, tilo_broker_core::access::AppActionAccess> {
    installed
        .iter()
        .map(|app| (app.app_id.to_string(), app.declared_actions()))
        .collect()
}

/// Where search takes the app lists from: lists fixed up front, or lists read again whenever their
/// directories change.
#[derive(Clone)]
pub struct Lists(Held);

#[derive(Clone)]
enum Held {
    /// Lists fixed up front, and the generation they were fixed at: fixed lists never change, so
    /// every clone of them keeps the number they were given.
    Fixed(Arc<AppLists>, u64),
    Followed(Watched<AppLists>),
}

/// The generation of the last [`Lists::fixed`]: one per process, so a fixed list is told from any
/// other even after an earlier one was freed and a new one landed at its address.
static FIXED_SERIAL: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

impl Default for Lists {
    fn default() -> Self {
        Self::fixed(AppLists::default())
    }
}

impl Lists {
    /// Lists that never change.
    #[must_use]
    pub fn fixed(lists: AppLists) -> Self {
        let serial = FIXED_SERIAL.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Self(Held::Fixed(Arc::new(lists), serial))
    }

    /// `read` on a worker named `name`, as it starts, and again after any
    /// change in `directories`. Starting never waits for the disk: until the
    /// first read lands the lists are empty, and whoever shows them hears of
    /// the change ([`Watched::on_change`]).
    ///
    /// # Errors
    /// A directory cannot be watched, or the worker cannot start.
    pub fn follow(
        name: &str,
        directories: Vec<PathBuf>,
        read: impl Fn() -> AppLists + Send + Sync + 'static,
    ) -> std::io::Result<Self> {
        Watched::start_unread(name, directories, AppLists::default(), read)
            .map(|watched| Self(Held::Followed(watched)))
    }

    /// This device's lists ([`AppLists::read`]), following their directories; read once when they
    /// cannot be watched.
    #[must_use]
    pub fn of_device() -> Self {
        let lists = Self::follow("tilo-search-lists", AppLists::directories(), AppLists::read)
            .unwrap_or_else(|error| {
                tracing::warn!(%error, "the app lists do not follow the device");
                Self::fixed(AppLists::read())
            });
        lists.on_change(|| tracing::debug!("the app lists were read again"));
        lists
    }

    /// The lists as last read. Never touches the disk: the same value until a change was read.
    pub(crate) fn latest(&self) -> Arc<AppLists> {
        match &self.0 {
            Held::Fixed(lists, _) => Arc::clone(lists),
            Held::Followed(watched) => watched.get(),
        }
    }

    /// The lists as last read, with the generation of the read that produced them: the two taken
    /// together, so a caller keys on a reading and the lists of that same reading.
    pub(crate) fn snapshot(&self) -> (u64, Arc<AppLists>) {
        match &self.0 {
            Held::Fixed(lists, serial) => (*serial, Arc::clone(lists)),
            Held::Followed(watched) => watched.snapshot(),
        }
    }

    /// Read the device's lists again on this thread, for a test that changed what the lists' read
    /// returns and must see the new reading (an install or a removal) without waiting on the file
    /// watcher. A device's session only ever reads them on their worker.
    #[cfg(test)]
    pub(crate) fn refresh(&self) {
        if let Held::Followed(watched) = &self.0 {
            watched.refresh();
        }
    }

    /// Run `listener` once each time the lists are read again: an app installed or removed here
    /// changes them, and what every window calls it. Lists that never change tell nobody.
    pub fn on_change(&self, listener: impl Fn() + Send + Sync + 'static) {
        if let Held::Followed(watched) = &self.0 {
            watched.on_change(listener);
        }
    }
}

impl tilo_session_search::apps::Apps for Lists {
    fn reading(&self) -> Arc<dyn tilo_session_search::apps::Reading> {
        let (generation, lists) = self.snapshot();
        Arc::new(Listed { lists, generation })
    }

    fn name(&self, id: &str) -> String {
        crate::app_names::app_name(id)
    }

    fn applications(&self) -> Vec<AppEntry> {
        self.latest().applications.clone()
    }

    fn host_apps(&self) -> Vec<HostAppEntry> {
        self.latest().host_apps.clone()
    }

    fn installed(&self, id: &str) -> bool {
        app_catalogue::apps::read_one_from_env(id).is_ok_and(|installed| installed.is_some())
    }
}

/// One reading of this device's lists, as search builds its sources from: the sources it keeps
/// until the worker reads another one. The generation is the read's own, not the value's address:
/// an installed or removed app is a new reading, even after the old one was freed.
struct Listed {
    lists: Arc<AppLists>,
    generation: u64,
}

impl tilo_session_search::apps::Reading for Listed {
    fn generation(&self) -> usize {
        usize::try_from(self.generation).unwrap_or(usize::MAX)
    }

    fn applications(&self) -> Vec<AppEntry> {
        self.lists.applications.clone()
    }

    fn host_apps(
        &self,
        preferences: &tilo_desktop_search::SearchPreferences,
    ) -> Option<tilo_desktop_search::Held> {
        Some(tilo_desktop_search::Held::new(HostApps::new(
            self.lists.host_apps.clone(),
            preferences,
        )))
    }

    fn catalogue(&self, workspace: &str) -> Option<tilo_desktop_search::Held> {
        Some(tilo_desktop_search::Held::new(StoreCatalogue::new(
            self.lists.catalogue.clone(),
            workspace,
        )))
    }

    fn offered(&self, workspace: &str) -> Vec<tilo_desktop_search::providers::PublishedActions> {
        self.lists
            .launchable
            .iter()
            .filter(|app| !app.unconfined && !app.offers.is_empty())
            .map(|app| tilo_desktop_search::providers::PublishedActions {
                app: app.package_id.clone(),
                workspace: workspace.to_owned(),
                actions: app.offers.iter().map(|offer| app.offered(offer)).collect(),
                types: BTreeMap::new(),
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(id: &str) -> desktop_entry::DesktopEntry {
        desktop_entry::entry::parse(
            "[Desktop Entry]\nType=Application\nName=Notes\nExec=notes\n",
            id,
            std::path::Path::new("/usr/share/applications/notes.desktop"),
            &[],
        )
        .expect("a desktop entry")
    }

    /// A device's store as its daemon fills it while a session reads it: one signed package at a
    /// time, each written beside the last and the registry naming them all replaced whole, as
    /// `Registry::save` does.
    struct Store {
        root: PathBuf,
        installed: Vec<(String, PathBuf, PathBuf)>,
    }

    impl Store {
        fn new(root: PathBuf) -> Self {
            std::fs::create_dir_all(&root).unwrap();
            let store = Self {
                root,
                installed: Vec::new(),
            };
            store.save();
            store
        }

        /// Install the package the app `name` is, under the id `so.tilo.<name in lowercase>`.
        fn install(&mut self, name: &str) {
            let id = format!("so.tilo.{}", name.to_lowercase());
            let meta = self.root.join("pkgs").join(format!("{id}.pkg"));
            let payload = self.root.join("pkgs").join(&id);
            for dir in [&meta, &payload, &payload.join("bin")] {
                std::fs::create_dir_all(dir).unwrap();
            }
            std::fs::write(
                meta.join("manifest.toml"),
                format!(
                    "[package]\nid = {id:?}\nname = {name:?}\nversion = \"1.0.0\"\n\
                     kind = \"app\"\n[publisher]\nidentity = \"\"\nsignature = \"\"\n\
                     [sandbox]\nnamespaces = []\nseccomp = \"tilo-default\"\n\
                     landlock = \"strict\"\n[sandbox.net]\nmode = \"off\"\n\
                     [entrypoint]\nbin = \"bin/app\"\ntype = \"gui\"\n"
                ),
            )
            .unwrap();
            self.installed
                .push((id, payload, meta.join("manifest.toml")));
            self.save();
        }

        /// Replace the registry with every install so far, atomically, as the store's own save
        /// does: a reader sees the registry before the install or after it, never halfway.
        fn save(&self) {
            use std::fmt::Write as _;
            let mut rows = String::new();
            for (id, payload, manifest) in &self.installed {
                writeln!(
                    rows,
                    "[[entry]]\nid = {id:?}\npayload_root = {:?}\nmanifest_path = {:?}\n",
                    payload.display(),
                    manifest.display(),
                )
                .expect("a registry row is written into a string");
            }
            tilo_files::native::atomic::write(&self.root.join("registry.toml"), rows.as_bytes())
                .unwrap();
        }

        /// This store copied to `target`, as a device's image is copied into its store, and the
        /// same installs read from there: each package's paths move with the tree.
        fn copied_to(&self, target: &std::path::Path) -> Self {
            copy_tree(&self.root, target);
            let moved =
                |path: &std::path::Path| target.join(path.strip_prefix(&self.root).unwrap());
            Self {
                root: target.to_path_buf(),
                installed: self
                    .installed
                    .iter()
                    .map(|(id, payload, manifest)| (id.clone(), moved(payload), moved(manifest)))
                    .collect(),
            }
        }
    }

    /// A device's daemon installs an app and the session's lists show it at once, however fast the
    /// installs come: dozens one after another, each read before the next lands, and the ones the
    /// machine itself gains (a desktop entry written into a watched applications directory) with
    /// them. A reading left behind is the bug this test found: the lists follow the store the
    /// daemon writes.
    #[test]
    fn every_install_lands_in_the_lists_at_once() {
        use std::time::{Duration, Instant};
        let home = tilo_test_env::TestHome::new().unwrap();
        let store = home.root().join("store");
        let system = home.root().join("system");
        let payloads = home.root().join("system-payloads");
        let data = home.data().to_owned();
        for dir in [&system, &payloads, &data.join("applications")] {
            std::fs::create_dir_all(dir).unwrap();
        }
        let mut home = home;
        home.env()
            .set("TILO_APPS_DATA_DIR", &store)
            .set("TILO_APPS_SYSTEM_DIR", &system)
            .set("TILO_APPS_SYSTEM_PAYLOAD_DIR", &payloads);
        let mut store = Store::new(store);
        let lists = Lists::follow(
            "tilo-search-lists-installs",
            AppLists::directories(),
            AppLists::read,
        )
        .unwrap();
        tilo_test_env::wait_until("the lists' first reading", || lists.snapshot().0 >= 1);

        // How long an install may take to show, on a loaded machine: not a reading left behind.
        let soon = Duration::from_secs(2);
        let names: Vec<String> = (0..40).map(|index| format!("App{index}")).collect();
        // One install at a time, as a person adds one app and sees it: each shows before the
        // next lands.
        let (waited, burst) = names.split_at(8);
        for (index, name) in waited.iter().enumerate() {
            store.install(name);
            let began = Instant::now();
            tilo_test_env::wait_for_within(
                format!("{name}'s install to show in the lists"),
                soon,
                || {
                    lists
                        .latest()
                        .applications
                        .iter()
                        .any(|app| app.title == *name)
                        .then_some(())
                },
            );
            assert!(
                began.elapsed() < soon,
                "the install of {name} (number {index}) took {:?} to show",
                began.elapsed()
            );
        }
        // Then dozens as fast as the store takes them, no wait between: every one is in the
        // reading that follows, none left out by a wake that came while a read was under way.
        for name in burst {
            store.install(name);
        }
        tilo_test_env::wait_for_within("the burst of installs to show in the lists", soon, || {
            let listed: std::collections::BTreeSet<String> = lists
                .latest()
                .applications
                .iter()
                .map(|app| app.title.clone())
                .collect();
            burst.iter().all(|name| listed.contains(name)).then_some(())
        });

        // The machine's own apps are followed the same way, an entry at a time.
        for name in ["Meld", "Diffmerge", "Text Editor"] {
            let id = format!("org.example.{}", name.replace(' ', ""));
            std::fs::write(
                data.join("applications").join(format!("{id}.desktop")),
                format!("[Desktop Entry]\nType=Application\nName={name}\nExec=/bin/true\n"),
            )
            .unwrap();
            tilo_test_env::wait_for_within(
                format!("{name}'s desktop entry to show in the lists"),
                soon,
                || {
                    lists
                        .latest()
                        .host_apps
                        .iter()
                        .any(|app| app.desktop_id == id)
                        .then_some(())
                },
            );
        }
    }

    /// A store root replaced under the session, as a machine's image is copied in whole, is
    /// followed: the lists read the store that took the old one's place, not the one that went.
    #[test]
    fn a_store_replaced_under_the_session_is_followed() {
        use std::time::Duration;
        let home = tilo_test_env::TestHome::new().unwrap();
        let store = home.root().join("store");
        let system = home.root().join("system");
        let payloads = home.root().join("system-payloads");
        for dir in [&system, &payloads] {
            std::fs::create_dir_all(dir).unwrap();
        }
        let mut home = home;
        home.env()
            .set("TILO_APPS_DATA_DIR", &store)
            .set("TILO_APPS_SYSTEM_DIR", &system)
            .set("TILO_APPS_SYSTEM_PAYLOAD_DIR", &payloads);
        let mut first = Store::new(store.clone());
        first.install("Notes");
        let lists = Lists::follow(
            "tilo-search-lists-replaced-store",
            AppLists::directories(),
            AppLists::read,
        )
        .unwrap();
        tilo_test_env::wait_for_within(
            "the first store's reading",
            Duration::from_secs(10),
            || {
                lists
                    .latest()
                    .applications
                    .iter()
                    .any(|app| app.title == "Notes")
                    .then_some(())
            },
        );

        // The store replaced whole, as a device's image is: the old directory goes, and another
        // takes its place with the apps the new image ships.
        let image = home.root().join("image");
        let mut shipped = Store::new(image);
        shipped.install("Notes");
        shipped.install("Tasks");
        std::fs::remove_dir_all(&store).unwrap();
        let mut live = shipped.copied_to(&store);

        tilo_test_env::wait_for_within(
            "the replaced store's apps to show in the lists",
            Duration::from_secs(10),
            || {
                lists
                    .latest()
                    .applications
                    .iter()
                    .any(|app| app.title == "Tasks")
                    .then_some(())
            },
        );
        // And the store that took its place is followed from then on, not only read once.
        live.install("Photos");
        tilo_test_env::wait_for_within(
            "an install into the replacement store to show",
            Duration::from_secs(10),
            || {
                lists
                    .latest()
                    .applications
                    .iter()
                    .any(|app| app.title == "Photos")
                    .then_some(())
            },
        );
    }

    /// `source`'s files under `target`, as a device's image is copied into its store.
    fn copy_tree(source: &std::path::Path, target: &std::path::Path) {
        std::fs::create_dir_all(target).unwrap();
        for entry in std::fs::read_dir(source).unwrap() {
            let entry = entry.unwrap();
            let to = target.join(entry.file_name());
            if entry.file_type().unwrap().is_dir() {
                copy_tree(&entry.path(), &to);
            } else {
                std::fs::copy(entry.path(), &to).unwrap();
            }
        }
    }

    tilo_test_env::scenario! {
        fn the_machines_apps_are_its_own_entries_each_listed_once;

        phase an_installed_tilo_apps_own_entry_is_not_one_of_the_machines;
        {
            let tilo_apps = app_catalogue::Installed::from_ids(["so.tilo.notes"]);
            // The app is listed as itself; the desktop entry its bundle keeps is the same app, so
            // search names it once.
            assert!(!machine_entry(&entry("so.tilo.notes"), &tilo_apps));
            // Any other app's entry is one of the machine's.
            assert!(machine_entry(&entry("org.gnome.notes"), &tilo_apps));
        }

        phase an_apps_variants_are_listed_once_as_the_app;
        {
            let parse = |id: &str, name: &str, icon: &str| {
                desktop_entry::entry::parse(
                    &format!(
                        "[Desktop Entry]\nType=Application\nName={name}\nIcon={icon}\nExec={id}\n"
                    ),
                    id,
                    std::path::Path::new("/usr/share/applications/x.desktop"),
                    &[],
                )
                .expect("a desktop entry")
            };
            let entries = [
                parse("foot", "Foot", "foot"),
                parse("footclient", "Foot Client", "foot"),
                parse("foot-server", "Foot Server", "foot"),
                parse(
                    "libreoffice-startcenter",
                    "LibreOffice",
                    "libreoffice-startcenter",
                ),
                parse(
                    "libreoffice-writer",
                    "LibreOffice Writer",
                    "libreoffice-writer",
                ),
                parse("footnotes", "Footnotes", "foot"),
            ];
            let listed: Vec<_> = machine_apps(&entries, &app_catalogue::Installed::from_ids([""; 0]))
                .into_iter()
                .map(|entry| entry.name.as_str())
                .collect();
            assert_eq!(
                listed,
                ["Foot", "LibreOffice", "LibreOffice Writer", "Footnotes"],
                "a variant shares the app's icon and extends its name; other apps stay"
            );
        }
    }

    /// The machine's own apps are named in the person's language, not in the machine's: on a German
    /// desktop with English chosen the list reads `Files` , and the same desktop with no language
    /// chosen reads `Dateien` .
    #[test]
    fn the_machines_apps_are_named_in_the_persons_language() {
        let home = tempfile::tempdir().unwrap();
        let data = home.path().join("data");
        let applications = data.join("applications");
        std::fs::create_dir_all(&applications).unwrap();
        std::fs::write(
            applications.join("org.example.Files.desktop"),
            "[Desktop Entry]\nType=Application\nName=Files\nName[de]=Dateien\n\
             Exec=/bin/true\n",
        )
        .unwrap();
        let mut env = tilo_test_env::ScopedEnv::new();
        env.set("HOME", home.path());
        env.set("XDG_DATA_HOME", &data);
        env.set("XDG_DATA_DIRS", &data);
        env.set("LANG", "de_DE.UTF-8");
        for unset in ["LC_ALL", "LC_MESSAGES", "LANGUAGE"] {
            env.remove(unset);
        }
        let listed = || {
            AppLists::read()
                .host_apps
                .iter()
                .find(|app| app.desktop_id == "org.example.Files")
                .map(|app| app.name.clone())
        };

        // The person chose English, on a German machine.
        let english = serde_json::json!({"appearance": {"language": "en-US"}})
            .as_object()
            .cloned()
            .unwrap_or_default();
        let chosen = settings_store::scoped_source(Some(std::sync::Arc::new(
            settings_store::HostDocument::new(english, |_| Ok(())),
        )));
        assert_eq!(
            listed().as_deref(),
            Some("Files"),
            "the person's language names the machine's apps"
        );
        drop(chosen);

        // Nothing chosen: the machine's locale is the default, not a second source that survives a
        // choice.
        let none = settings_store::scoped_source(Some(std::sync::Arc::new(
            settings_store::HostDocument::new(serde_json::Map::new(), |_| Ok(())),
        )));
        assert_eq!(
            listed().as_deref(),
            Some("Dateien"),
            "with no choice the device's own locale decides"
        );
        drop(none);
    }

    #[test]
    fn the_lists_arrive_from_their_worker() {
        let dir = tempfile::tempdir().unwrap();
        let lists = Lists::follow(
            "tilo-search-lists-test",
            vec![dir.path().to_owned()],
            || AppLists {
                applications: vec![AppEntry {
                    id: "so.tilo.notes".to_owned(),
                    title: "Notes".to_owned(),
                    category: None,
                }],
                ..AppLists::default()
            },
        )
        .unwrap();
        // The worker's own read is the one that counts: what this thread has asked for never does.
        tilo_test_env::wait_until("the lists' worker to read them", || {
            lists
                .latest()
                .applications
                .iter()
                .any(|app| app.id == "so.tilo.notes")
        });
    }

    /// An app installed or removed is a new reading, and the generation says so: a cache keyed on it
    /// (the shell's, the launcher's) sees the change. The generation is a rising count, not the
    /// reading's address, so it moves even when the new reading happens to land where the old one
    /// was — the case the old address key got wrong.
    #[test]
    fn an_install_or_a_removal_is_a_new_generation_and_reading() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let dir = tempfile::tempdir().unwrap();
        // What the store holds, as the worker reads it: Notes, then an install adds Tasks, then a
        // removal takes Notes away — a list that shrinks back onto the first reading's length.
        let store = std::sync::Arc::new(AtomicUsize::new(1));
        let read = {
            let store = std::sync::Arc::clone(&store);
            move || {
                let notes = AppEntry {
                    id: "so.tilo.notes".to_owned(),
                    title: "Notes".to_owned(),
                    category: None,
                };
                let tasks = AppEntry {
                    id: "so.tilo.tasks".to_owned(),
                    title: "Tasks".to_owned(),
                    category: None,
                };
                let applications = match store.load(Ordering::Acquire) {
                    1 => vec![notes],
                    2 => vec![notes, tasks],
                    _ => vec![tasks],
                };
                AppLists {
                    applications,
                    ..AppLists::default()
                }
            }
        };
        let lists = Lists::follow(
            "tilo-search-lists-generation",
            vec![dir.path().to_owned()],
            read,
        )
        .unwrap();
        tilo_test_env::wait_until("the first reading", || {
            lists
                .latest()
                .applications
                .iter()
                .any(|app| app.id == "so.tilo.notes")
        });
        let (first, _) = lists.snapshot();
        // Installing Tasks is a new reading, and the generation rises.
        store.store(2, Ordering::Release);
        lists.refresh();
        tilo_test_env::wait_until("Tasks to be listed after the install", || {
            lists
                .latest()
                .applications
                .iter()
                .any(|app| app.id == "so.tilo.tasks")
        });
        let (second, _) = lists.snapshot();
        assert!(
            second > first,
            "the install moved the generation: {first} then {second}"
        );
        // Removing Notes is another reading; the list is back to one app, but the generation still
        // rises — an address keyed on the value would have reused the first reading's.
        store.store(3, Ordering::Release);
        lists.refresh();
        tilo_test_env::wait_until("Notes to be gone after the removal", || {
            lists
                .latest()
                .applications
                .iter()
                .all(|app| app.id != "so.tilo.notes")
        });
        let (third, _) = lists.snapshot();
        assert!(
            third > second,
            "the removal moved the generation: {second} then {third}"
        );
    }

    /// A list fixed up front never changes: `Lists::fixed` gives each its own generation, so two
    /// fixed readings of one list are told apart.
    #[test]
    fn fixed_lists_have_their_own_generation() {
        let one = Lists::fixed(AppLists::default());
        let two = Lists::fixed(AppLists::default());
        assert_ne!(
            one.snapshot().0,
            two.snapshot().0,
            "two fixed lists are told apart, never the same number"
        );
    }
}
