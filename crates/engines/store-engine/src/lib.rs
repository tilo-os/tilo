#![cfg(unix)]

//! The App Store's device work, answered for `so.tilo.store` by name: what its sources offer, what
//! this computer has of it, and the changes a person asks for. The app keeps the records; this
//! reads the device and changes it, and every answer is JSON the app reads into its own records.
//!
//! Everything that changes what a workspace runs is the workspace's own action, carried out by
//! this computer's daemon (`app_cli::device`): a version is named on the workspace's tree and
//! every device follows it. The workspace reads its registries and installed versions, even
//! when the app itself cannot reach the registry or the device's package files.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tilolang_engine::{JobOp, JobSink, Needs, Provider};

/// The one app this device answers engine work for.
pub const APP: &str = "so.tilo.store";

/// Registers the App Store's engine with the session.
pub fn register() {
    tilolang_engine::register(APP, Arc::new(Store));
}

/// The App Store's engine.
pub struct Store;

impl Provider for Store {
    fn call(&self, op: &str, input: &str) -> Result<String, String> {
        call(op, input)
    }

    fn jobs(&self) -> &'static [JobOp] {
        // Every change reads the sources' catalogues and fetches what it installs.
        const JOBS: &[JobOp] = &[
            JobOp::new("catalogue", Needs::NETWORK),
            JobOp::new("install", Needs::NETWORK),
            JobOp::new("update", Needs::NETWORK),
            JobOp::new("install-runtime", Needs::NETWORK),
            JobOp::new("uninstall", Needs::NETWORK),
            JobOp::new("pin", Needs::NETWORK),
            JobOp::new("unpin", Needs::NETWORK),
            JobOp::new("update-all", Needs::NETWORK),
            JobOp::new("remote-add", Needs::NETWORK),
            JobOp::new("remote-enable", Needs::NETWORK),
            JobOp::new("remote-remove", Needs::NETWORK),
            JobOp::new("browse", Needs::NETWORK),
            JobOp::new("prepare-report", Needs::NETWORK),
            JobOp::new("report-status", Needs::NETWORK),
            JobOp::new("add-bot", Needs::NETWORK),
            JobOp::new("submit-report", Needs::NETWORK),
            JobOp::new("appeal", Needs::NETWORK),
        ];
        JOBS
    }

    fn start(&self, job: &str, op: &str, input: &str, moved: JobSink) -> Result<(), String> {
        jobs::start(job, op, input, None, moved)
    }

    fn start_asked(
        &self,
        job: &str,
        op: &str,
        input: &str,
        asked: Option<tilolang_engine::Asked<'_>>,
        _caller: tilolang_engine::Caller,
        moved: JobSink,
    ) -> Result<(), String> {
        let asked = asked.map(|asked| (asked.workspace, asked.invocation));
        jobs::start(job, op, input, asked, moved)
    }

    fn cancel(&self, job: &str) -> bool {
        jobs::cancel(job)
    }
}

fn reads<T: for<'de> Deserialize<'de>>(input: &str) -> Result<T, String> {
    serde_json::from_str(input).map_err(|error| format!("the request does not read: {error}"))
}

fn writes<T: Serialize>(answer: &T) -> Result<String, String> {
    serde_json::to_string(answer).map_err(|error| format!("the answer does not write: {error}"))
}

/// One record as the JSON text an item holds: how a list of the app's records travels.
fn record<T: Serialize>(value: &T) -> Result<String, String> {
    writes(value)
}

// what the sources offer

/// One app as the app reads it: the catalogue's own record.
#[allow(
    clippy::struct_excessive_bools,
    reason = "each flag is one fact a source states about an app: runnable, pinned, fetched, \
              a bot, awaiting its developer, updatable; a state machine would invent relations \
              between them the sources do not have"
)]
#[derive(Clone, Debug, Default, Serialize)]
struct Item {
    identity: String,
    name: String,
    summary: String,
    description: String,
    developer: String,
    license: String,
    categories: Vec<String>,
    icon: String,
    screenshots: Vec<String>,
    homepage: String,
    source_code: String,
    origin: String,
    registry: String,
    branch: String,
    user_managed: bool,
    trust: String,
    /// Each version as its own JSON text: a tilolang package reads a list of its own records
    /// one item at a time, never out of one JSON text.
    versions: Vec<String>,
    available: String,
    installed: String,
    pinned: bool,
    fetched: String,
    runnable: bool,
    processors: String,
    awaiting_developer: bool,
    featured: i64,
    updated: String,
    publisher: String,
    /// The short fingerprint of the publisher's key, as a person compares it by eye.
    key: String,
    digest: String,
    bot: bool,
    bot_triggers: Vec<String>,
    bot_apps: Vec<String>,
    bot_connectors: Vec<String>,
    bot_appearance: bool,
    runtime: String,
    updatable: bool,
    trouble: String,
    /// The languages its source says it is written in.
    supported_languages: Vec<String>,
}

#[allow(
    clippy::struct_field_names,
    reason = "a version's own number is `version`, as every source and the app call it"
)]
#[derive(Clone, Debug, Default, Serialize)]
struct Version {
    version: String,
    released: String,
    root: String,
    surface: String,
    size: u64,
    runtime: String,
    download: String,
}

#[derive(Clone, Debug, Default, Serialize)]
struct CatalogueAnswer {
    items: Vec<String>,
    remotes: Vec<String>,
    status: String,
    trouble: String,
    flatpak: bool,
    flatpak_trouble: String,
    unanswered: Vec<String>,
    expired: Vec<String>,
}

/// The catalogue the app reads: the last read, or a fresh one. The app starts a read as a job and
/// then asks for its answer, which is the same one the job kept.
fn catalogue(force: bool) -> Result<String, String> {
    let workspace = tilo_action_line::continues_now().map(|call| call.workspace);
    if !force
        && let Ok(kept) = cache().lock()
        && let Some((owner, text)) = kept.as_ref()
        && owner == &workspace
    {
        return Ok(text.clone());
    }
    let answer = read_catalogue()?;
    let text = writes(&answer)?;
    if let Ok(mut kept) = cache().lock() {
        *kept = Some((workspace, text.clone()));
    }
    Ok(text)
}

type CachedCatalogue = (Option<String>, String);

fn cache() -> &'static Mutex<Option<CachedCatalogue>> {
    static CACHE: OnceLock<Mutex<Option<CachedCatalogue>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(None))
}

fn read_catalogue() -> Result<CatalogueAnswer, String> {
    let mut answer = CatalogueAnswer {
        status: "Store refreshed.".to_owned(),
        flatpak: false,
        ..CatalogueAnswer::default()
    };
    let mut items = Vec::new();
    let mut seen: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();

    // What a person's own list hides, and what this device's administrator or their workspace
    // hides, is hidden everywhere in the Store.
    let blocks = registry_types::BlockList::load();

    let installed = installed_rows()?;
    let listing = offers()?;
    for unreachable in &listing.unreachable {
        answer.unanswered.push(unreachable.name.clone());
    }
    // Each source's own order is the order it wants its apps seen in, so a row's place there is
    // what the catalogue's front page features.
    let mut offered_by: std::collections::BTreeMap<&str, i64> = std::collections::BTreeMap::new();
    for offer in &listing.apps {
        if blocks.is_blocked(&offer.package_id) {
            continue;
        }
        let place = offered_by.entry(offer.registry.as_str()).or_insert(0);
        *place = place.saturating_add(1);
        let place = *place;
        seen.insert(offer.package_id.clone());
        items.push(record(&tilo_item(offer, &installed, place))?);
    }
    // A directory bot has no version to fetch on this computer: adding it saves its program as
    // the person's shortcut, which the workspace's host runs for them.
    for bot in &listing.bots {
        if blocks.is_blocked(&bot.package_id) || !seen.insert(bot.package_id.clone()) {
            continue;
        }
        items.push(record(&tilo_bot_item(bot))?);
    }

    let flatpak = app_cli::flatpak::Flatpak::from_env();
    let status = match flatpak.status() {
        Ok(status) => status,
        Err(error) => {
            answer.flatpak_trouble = error;
            app_cli::flatpak::Status::default()
        }
    };
    answer.flatpak = status.available;
    // Flathub's own catalogue, as this device's Flatpak cache lists it: what a person installs
    // from outside the Tilo registry, offered with the version the remote has now so an app the
    // device runs says whether it may update.
    if status.available
        && status
            .remotes
            .iter()
            .any(|remote| remote.name == FLATHUB_REMOTE && !remote.disabled)
    {
        match flatpak.catalogue(FLATHUB_REMOTE) {
            Ok(rows) => {
                for offer in flatpak_offers(&rows) {
                    if blocks.is_blocked(&offer.app) || !seen.insert(offer.app.clone()) {
                        continue;
                    }
                    items.push(record(&flathub_item(&offer, &installed))?);
                }
                for app in app_cli::flatpak::cached_flathub(Some(&rows)) {
                    if blocks.is_blocked(&app.id)
                        || installed.version.contains_key(&app.id)
                        || !seen.insert(app.id.clone())
                    {
                        continue;
                    }
                    items.push(record(&unavailable_item(app))?);
                }
            }
            Err(error) => answer.unanswered.push(format!("Flathub: {error}")),
        }
    }
    for remote in &status.remotes {
        answer.remotes.push(record(&remote_item(remote))?);
    }
    // A Flatpak this computer runs that no source lists is still one a person may open or remove.
    for app in &status.installed {
        if blocks.is_blocked(&app.app) || !seen.insert(app.app.clone()) {
            continue;
        }
        items.push(record(&installed_flatpak_item(app))?);
    }

    answer.items = items;
    Ok(answer)
}

#[derive(Default)]
struct Installed {
    flatpak: bool,
    version: BTreeMap<String, String>,
    pinned: BTreeMap<String, bool>,
}

/// The remote Flathub is configured as on a device: its own catalogue of apps.
const FLATHUB_REMOTE: &str = "flathub";

fn offers() -> Result<app_cli::Offered, String> {
    if tilo_action_line::own_line().is_none() {
        return Ok(app_cli::offered());
    }
    let listing = app_cli::device::Daemon::reach()?
        .workspace("workspace/apps#offers", &json!({"catalogue": true}))?;
    serde_json::from_value(listing).map_err(|error| format!("Reading the catalogue: {error}"))
}

fn installed_rows() -> Result<Installed, String> {
    let mut rows = Installed::default();
    if tilo_action_line::own_line().is_some() {
        #[derive(Deserialize)]
        struct Listing {
            apps: Vec<Release>,
        }
        #[derive(Deserialize)]
        struct Release {
            app: String,
            version: String,
            pinned: bool,
        }
        let listing =
            app_cli::device::Daemon::reach()?.workspace("workspace/apps#installed", &json!({}))?;
        let listing: Listing = serde_json::from_value(listing)
            .map_err(|error| format!("Reading installed apps: {error}"))?;
        for release in listing.apps {
            rows.version.insert(release.app.clone(), release.version);
            rows.pinned.insert(release.app, release.pinned);
        }
    } else if let Ok(listed) = package_store::list_installed() {
        for entry in listed {
            rows.version.insert(entry.id.clone(), entry.version.clone());
            rows.pinned.insert(entry.id, entry.pinned);
        }
    }
    // A Flatpak this computer runs is installed here too: what Flathub's catalogue offers reads
    // beside the version the device has, so it says it is installed and whether it may update.
    if let Ok(listed) = app_cli::flatpak::Flatpak::from_env().installed() {
        rows.flatpak = true;
        for app in listed {
            rows.version.entry(app.app).or_insert(app.version);
        }
    }
    Ok(rows)
}

/// The row for `offer`, which its source lists `featured`-th (1 first): a source offers its apps
/// in the order it wants them shown, so that place is what its front page features.
fn tilo_item(offer: &app_cli::CatalogueApp, installed: &Installed, featured: i64) -> Item {
    let version = offer.version.clone();
    let installed_version = installed
        .version
        .get(&offer.package_id)
        .cloned()
        .unwrap_or_default();
    let pinned = installed
        .pinned
        .get(&offer.package_id)
        .copied()
        .unwrap_or(false);
    let icon = offer
        .images
        .iter()
        .find(|image| image.kind == registry_types::RegistryImageKind::Icon)
        .map(|image| image.url.clone())
        .unwrap_or_default();
    let screenshots = offer
        .images
        .iter()
        .filter(|image| image.kind == registry_types::RegistryImageKind::Screenshot)
        .map(|image| image.url.clone())
        .collect();
    let runnable = offer.architecture.is_empty()
        || offer.architecture == std::env::consts::ARCH
        || offer.architecture == "noarch";
    let updatable = !installed_version.is_empty() && version_greater(&version, &installed_version);
    Item {
        identity: offer.package_id.clone(),
        name: offer.display_name.clone(),
        summary: if offer.tagline.is_empty() {
            offer.description.clone()
        } else {
            offer.tagline.clone()
        },
        description: offer.description.clone(),
        developer: if offer.package_id.starts_with("so.tilo.") {
            "Tilo".to_owned()
        } else {
            String::new()
        },
        license: String::new(),
        key: String::new(),
        categories: offer.category.iter().cloned().collect(),
        icon,
        screenshots,
        homepage: String::new(),
        source_code: String::new(),
        origin: "tilo".to_owned(),
        registry: offer.registry.clone(),
        branch: "stable".to_owned(),
        user_managed: true,
        trust: "publisher_signed".to_owned(),
        versions: vec![
            record(&Version {
                version: version.clone(),
                released: String::new(),
                root: offer.tapp_root_hash_hex.clone(),
                surface: offer.tapp_surface_hex.clone(),
                size: offer.tapp_size_bytes,
                runtime: offer.runtime.clone().unwrap_or_default(),
                download: offer.download_url.clone(),
            })
            .unwrap_or_default(),
        ],
        available: version,
        fetched: installed_version.clone(),
        installed: installed_version,
        pinned,
        runnable,
        processors: offer.architecture.clone(),
        awaiting_developer: false,
        featured,
        updated: String::new(),
        publisher: offer.publisher_pubkey_hex.clone(),
        digest: offer.tapp_blake3_hex.clone(),
        bot: false,
        bot_triggers: Vec::new(),
        bot_apps: Vec::new(),
        bot_connectors: Vec::new(),
        bot_appearance: false,
        runtime: offer.runtime.clone().unwrap_or_default(),
        updatable,
        trouble: if runnable {
            String::new()
        } else {
            format!(
                "Not available for this computer: built for {}.",
                offer.architecture
            )
        },
        supported_languages: offer.supported_languages.clone(),
    }
}

/// One directory bot as the Store reads it: what its program does, what it reaches, and whether
/// it may post under other names. There is no version to fetch on this computer: adding it saves
/// the program as the person's shortcut.
fn tilo_bot_item(bot: &app_cli::bots::CatalogueBot) -> Item {
    Item {
        identity: bot.package_id.clone(),
        name: bot.name.clone(),
        summary: if bot.tagline.is_empty() {
            bot.description.clone()
        } else {
            bot.tagline.clone()
        },
        description: bot.description.clone(),
        developer: if bot.package_id.starts_with("so.tilo.") {
            "Tilo".to_owned()
        } else {
            String::new()
        },
        icon: bot.icon_url.clone().unwrap_or_default(),
        origin: "tilo".to_owned(),
        registry: bot.registry_name.clone(),
        branch: "stable".to_owned(),
        user_managed: true,
        trust: "publisher_signed".to_owned(),
        versions: vec![
            record(&Version {
                version: bot.version.clone(),
                ..Version::default()
            })
            .unwrap_or_default(),
        ],
        available: bot.version.clone(),
        runnable: true,
        publisher: bot.publisher_pubkey_hex.clone(),
        bot: true,
        bot_triggers: bot.artifact.requires.triggers.clone(),
        bot_apps: bot.artifact.requires.apps.clone(),
        bot_connectors: bot
            .artifact
            .requires
            .connectors
            .iter()
            .map(|connector| connector.package_id.clone())
            .collect(),
        bot_appearance: bot.artifact.requires.appearance,
        ..Item::default()
    }
}

fn installed_flatpak_item(app: &app_cli::flatpak::Installed) -> Item {
    Item {
        identity: app.app.clone(),
        name: app.app.clone(),
        summary: "Installed Flatpak. Catalogue details are unavailable.".to_owned(),
        description: String::new(),
        origin: "flathub".to_owned(),
        registry: "Flathub".to_owned(),
        branch: app.branch.clone(),
        trust: "flathub".to_owned(),
        versions: vec![
            record(&Version {
                version: app.version.clone(),
                ..Version::default()
            })
            .unwrap_or_default(),
        ],
        available: app.version.clone(),
        installed: app.version.clone(),
        fetched: app.version.clone(),
        runnable: true,
        user_managed: true,
        updatable: false,
        trouble: String::new(),
        ..Item::default()
    }
}

fn unavailable_item(app: app_cli::flatpak::FlathubApp) -> Item {
    Item {
        identity: app.id,
        trouble: format!(
            "Not available for this computer: {} is only built for x86_64.",
            app.name
        ),
        name: app.name,
        origin: "flathub".to_owned(),
        registry: "Flathub".to_owned(),
        processors: "x86_64".to_owned(),
        runnable: false,
        ..Item::default()
    }
}

/// A link may arrive before the first catalogue job finishes. Read only the
/// requested offer from the last completed refresh. Never fetch while opening a link.
fn cached_flathub_item(id: &str, installed: &Installed, rows: &str) -> Option<Item> {
    if let Some(row) = rows
        .lines()
        .find(|row| row.split_once('\t').is_some_and(|(app, _)| app == id))
    {
        return flatpak_offers(row)
            .first()
            .map(|offer| flathub_item(offer, installed));
    }
    if installed.version.contains_key(id) {
        return None;
    }
    app_cli::flatpak::cached_flathub(Some(rows))
        .into_iter()
        .find(|app| app.id == id)
        .map(unavailable_item)
}

/// One app Flathub offers, as `flatpak remote-ls` lists it: the application, what it is called,
/// what it does, the version offered and the branch.
struct FlatpakOffer {
    app: String,
    name: String,
    description: String,
    version: String,
    branch: String,
}

/// The rows `flatpak remote-ls` answers, one app each: tab-separated, one line an app.
fn flatpak_offers(listing: &str) -> Vec<FlatpakOffer> {
    listing
        .lines()
        .filter_map(|line| {
            let mut columns = line.split('\t');
            let app = columns.next()?.trim().to_owned();
            let name = columns.next().unwrap_or_default().trim().to_owned();
            let description = columns.next().unwrap_or_default().trim().to_owned();
            let version = columns.next().unwrap_or_default().trim().to_owned();
            let branch = columns.next().unwrap_or_default().trim().to_owned();
            if app.is_empty() || branch.is_empty() {
                return None;
            }
            Some(FlatpakOffer {
                name: if name.is_empty() { app.clone() } else { name },
                description,
                version,
                branch,
                app,
            })
        })
        .collect()
}

/// One app Flathub offers, as the Store reads it: the version it has now beside the one the
/// device runs, and whether that one is older.
fn flathub_item(offer: &FlatpakOffer, installed: &Installed) -> Item {
    let installed_version = installed
        .version
        .get(&offer.app)
        .cloned()
        .unwrap_or_default();
    let updatable =
        !installed_version.is_empty() && version_greater(&offer.version, &installed_version);
    Item {
        identity: offer.app.clone(),
        name: offer.name.clone(),
        summary: offer.description.clone(),
        description: offer.description.clone(),
        origin: "flathub".to_owned(),
        registry: "Flathub".to_owned(),
        branch: offer.branch.clone(),
        trust: "flathub".to_owned(),
        versions: vec![
            record(&Version {
                version: offer.version.clone(),
                ..Version::default()
            })
            .unwrap_or_default(),
        ],
        available: offer.version.clone(),
        installed: installed_version.clone(),
        fetched: installed_version,
        runnable: true,
        user_managed: true,
        updatable,
        trouble: String::new(),
        ..Item::default()
    }
}

fn remote_item(remote: &app_cli::flatpak::Remote) -> Item {
    Item {
        identity: remote.name.clone(),
        name: if remote.title.is_empty() {
            remote.name.clone()
        } else {
            remote.title.clone()
        },
        homepage: remote.url.clone(),
        origin: "remote".to_owned(),
        registry: "device".to_owned(),
        branch: if remote.disabled { "off" } else { "on" }.to_owned(),
        available: String::new(),
        user_managed: false,
        trust: "configured_remote".to_owned(),
        runnable: true,
        updatable: false,
        trouble: String::new(),
        ..Item::default()
    }
}

// one app, and a page

/// One app as it stands now: `null` when no source offers it.
fn one(input: &str) -> Result<String, String> {
    #[derive(Deserialize)]
    struct Ask {
        identity: String,
        #[serde(default)]
        flathub: bool,
        #[serde(default)]
        x86_only: bool,
    }
    let ask: Ask = reads(input)?;
    require_app_id(&ask.identity)?;
    let blocks = registry_types::BlockList::load();
    if blocks.is_blocked(&ask.identity) {
        return writes(&json!({ "item": Value::Null }));
    }
    // Search can open a public review without a person's invocation. A
    // link supplies no publisher, display name, branch or install authority.
    if ask.flathub {
        let id = ask.identity;
        if id.starts_with('-')
            || id.contains(':')
            || id.split('.').count() < 3
            || id.split('.').any(str::is_empty)
        {
            return Err("That is not a Flathub application id.".to_owned());
        }
        let item = if ask.x86_only && std::env::consts::ARCH != "x86_64" {
            unavailable_item(app_cli::flatpak::FlathubApp {
                name: id.clone(),
                id,
                other_processor_only: true,
            })
        } else {
            flathub_item(
                &FlatpakOffer {
                    name: id.clone(),
                    app: id,
                    description: String::new(),
                    version: String::new(),
                    branch: "stable".to_owned(),
                },
                &Installed::default(),
            )
        };
        return writes(&json!({ "item": record(&item)? }));
    }
    let installed = installed_rows()?;
    let listing = offers()?;
    if let Some(offer) = listing
        .apps
        .into_iter()
        .find(|offer| offer.package_id == ask.identity)
    {
        return writes(&json!({ "item": record(&tilo_item(&offer, &installed, 0))? }));
    }
    if let Some(bot) = listing
        .bots
        .into_iter()
        .find(|bot| bot.package_id == ask.identity)
    {
        return writes(&json!({ "item": record(&tilo_bot_item(&bot))? }));
    }
    let rows = app_cli::flatpak::cached_native_flathub();
    if let Some(item) = cached_flathub_item(&ask.identity, &installed, &rows) {
        return writes(&json!({ "item": record(&item)?, "flatpak": installed.flatpak }));
    }
    Ok(r#"{"item":null}"#.to_owned())
}

fn details(input: &str) -> Result<String, String> {
    #[derive(Deserialize)]
    struct Ask {
        identity: String,
    }
    let ask: Ask = reads(input)?;
    require_app_id(&ask.identity)?;
    let listing = offers()?;
    if let Some(offer) = listing
        .apps
        .into_iter()
        .find(|offer| offer.package_id == ask.identity)
    {
        let installed = installed_rows()?;
        let item = tilo_item(&offer, &installed, 0);
        return writes(&json!({
            "description": item.description,
            "developer": item.developer,
            "license": item.license,
            "homepage": item.homepage,
            "source_code": item.source_code,
            "size": offer.tapp_size_bytes,
            "installed_size": 0,
            "screenshots": item.screenshots,
            "permissions": [],
            "releases": [],
            "runtime": item.runtime,
            "runtime_registry": "",
            "digest": item.digest,
            "supported_languages": item.supported_languages,
        }));
    }
    // A directory bot has nothing a source says beyond its listing: what its program does and
    // reaches is on the item, and there is no version or screenshot to fetch.
    if let Some(bot) = listing
        .bots
        .into_iter()
        .find(|bot| bot.package_id == ask.identity)
    {
        let item = tilo_bot_item(&bot);
        return writes(&json!({
            "description": item.description,
            "developer": item.developer,
            "license": item.license,
            "homepage": item.homepage,
            "source_code": item.source_code,
            "size": 0,
            "installed_size": 0,
            "screenshots": item.screenshots,
            "permissions": [],
            "releases": [],
            "runtime": item.runtime,
            "runtime_registry": "",
            "digest": item.digest,
            "supported_languages": item.supported_languages,
        }));
    }
    // A Flathub app's page reads Flathub itself, in the app.
    writes(&json!({
        "description": "",
        "developer": "",
        "license": "",
        "homepage": "",
        "source_code": "",
        "size": 0,
        "installed_size": 0,
        "screenshots": [],
        "permissions": [],
        "releases": [],
        "runtime": "",
        "runtime_registry": "",
        "digest": "",
        "supported_languages": [],
    }))
}

fn browse(input: &str) -> Result<String, String> {
    #[derive(Deserialize)]
    struct Ask {
        name: String,
    }
    let ask: Ask = reads(input)?;
    let flatpak = app_cli::flatpak::Flatpak::from_env();
    let rows = flatpak.catalogue(&ask.name)?;
    let installed = installed_rows()?;
    let mut items = Vec::new();
    for line in rows.lines() {
        let columns: Vec<&str> = line.split('\t').collect();
        let Some(app) = columns.first().map(|id| id.trim()) else {
            continue;
        };
        if app.is_empty() {
            continue;
        }
        let mut item = Item {
            identity: app.to_owned(),
            name: columns
                .get(1)
                .map(|name| name.trim())
                .filter(|name| !name.is_empty())
                .unwrap_or(app)
                .to_owned(),
            summary: columns.get(2).map_or("", |text| text.trim()).to_owned(),
            origin: "remote".to_owned(),
            registry: ask.name.clone(),
            branch: columns
                .get(4)
                .map(|branch| branch.trim())
                .filter(|branch| !branch.is_empty())
                .unwrap_or("stable")
                .to_owned(),
            trust: "configured_remote".to_owned(),
            runnable: true,
            user_managed: true,
            updatable: false,
            trouble: String::new(),
            ..Item::default()
        };
        if let Some(version) = columns
            .get(3)
            .map(|version| version.trim())
            .filter(|v| !v.is_empty())
        {
            let text = record(&Version {
                version: version.to_owned(),
                ..Version::default()
            })?;
            item.versions.push(text);
            version.clone_into(&mut item.available);
        }
        if let Some(installed) = installed.version.get(app) {
            item.installed.clone_from(installed);
            item.fetched.clone_from(installed);
        }
        items.push(item);
    }
    writes(&json!({ "items": items.iter().map(record).collect::<Result<Vec<_>, _>>()? }))
}

fn remotes() -> Result<String, String> {
    let flatpak = app_cli::flatpak::Flatpak::from_env();
    match flatpak.status() {
        Ok(status) => Ok(writes(&json!({
            "remotes": status
                .remotes
                .iter()
                .map(|remote| record(&json!({
                    "name": remote.name,
                    "title": remote.title,
                    "url": remote.url,
                    "scope": "device",
                    "enabled": !remote.disabled,
                    "trouble": "",
                })))
                .collect::<Result<Vec<_>, _>>()?,
            "flatpak": status.available,
            "trouble": "",
        }))?),
        Err(error) => Ok(writes(&json!({
            "remotes": [],
            "flatpak": false,
            "trouble": error,
        }))?),
    }
}

/// The exact signed offer of a runtime, so its page says what installing it would run.
fn runtime(input: &str) -> Result<String, String> {
    #[derive(Deserialize)]
    struct Ask {
        runtime: String,
        #[serde(default)]
        registry: String,
    }
    let ask: Ask = reads(input)?;
    require_app_id(&ask.runtime)?;
    let listing = offers()?;
    let found: Vec<_> = listing
        .apps
        .into_iter()
        .filter(|offer| offer.package_id == ask.runtime)
        .filter(|offer| ask.registry.is_empty() || offer.registry == ask.registry)
        .collect();
    match found.len() {
        1 => {}
        0 => return writes(&json!({ "item": Value::Null })),
        _ => {
            return writes(&json!({
                "item": Value::Null,
                "trouble": "More than one repository offers this runtime. Choose one repository before installing.",
            }));
        }
    }
    let installed = installed_rows()?;
    let offer = found
        .first()
        .ok_or_else(|| "No enabled repository offers this runtime.".to_owned())?;
    writes(&json!({ "item": record(&tilo_item(offer, &installed, 0))? }))
}

// package files

/// The bytes a handed file names, from the content store the app's record lends the window.
fn file_bytes(reference: &str) -> Result<Vec<u8>, String> {
    let hash = reference
        .strip_prefix("tilo.content:")
        .or_else(|| reference.strip_prefix("tilo-blob://"))
        .unwrap_or(reference);
    tilo_resource::content::read_hash(hash).map_err(|refusal| refusal.to_string())
}

/// Whether `a` names a newer version than `b`: dot-separated numbers, then more parts.
fn version_greater(a: &str, b: &str) -> bool {
    if b.is_empty() {
        return !a.is_empty();
    }
    let left: Vec<u64> = a.split('.').map(|p| p.parse().unwrap_or(0)).collect();
    let right: Vec<u64> = b.split('.').map(|p| p.parse().unwrap_or(0)).collect();
    for i in 0..left.len().max(right.len()) {
        let x = left.get(i).copied().unwrap_or(0);
        let y = right.get(i).copied().unwrap_or(0);
        if x != y {
            return x > y;
        }
    }
    false
}

fn require_app_id(app: &str) -> Result<(), String> {
    let ok = !app.is_empty()
        && app.len() <= 255
        && app != "."
        && app != ".."
        && app
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'_' | b':'));
    if ok {
        Ok(())
    } else {
        Err("that is not an app identity".to_owned())
    }
}

/// Reviews a package file a person handed the Store: what it is, and the exact root the workspace
/// checks before it installs anything.
fn review(input: &str) -> Result<String, String> {
    #[derive(Deserialize)]
    struct Ask {
        file: String,
    }
    let ask: Ask = reads(input)?;
    let bytes = file_bytes(&ask.file)?;
    review_bytes(&bytes)
}

/// Check the same file at review and again before a hand-off. Its own signature
/// authenticates the bytes, without saying who trusts that publisher.
fn signed_app(bytes: &[u8]) -> Result<tilo_app_package::PackageMeta, &'static str> {
    if bytes.is_empty() || bytes.len() > MAX_IMPORT_BYTES {
        return Err("Choose a Tilo app package smaller than 64 MiB.");
    }
    let mut discard = tilo_app_package::blobs::DiscardBlobs;
    let Ok(tapp) = tilo_app_package::tapp::read(bytes, &mut discard) else {
        return Err("This file is not a valid signed Tilo package.");
    };
    check_publisher(&tapp.meta)?;
    let package = &tapp.meta.manifest.package;
    if !matches!(package.kind, tilo_app_package::Kind::App) {
        return Err(
            "Choose an app package. System components and runtimes use the system updater.",
        );
    }
    if registry_types::BlockList::load().is_blocked(&package.id) {
        return Err("This app is blocked.");
    }
    Ok(tapp.meta)
}

/// The signed root authenticates the manifest bytes. The publisher they
/// name must be the same key that signed the root, as the builder requires.
fn check_publisher(meta: &tilo_app_package::PackageMeta) -> Result<(), &'static str> {
    if meta.root.signature.is_none() {
        return Err(tilo_app_package::UNSIGNED_REFUSAL_KEY);
    }
    if !tilo_app_package::signature_is_own(meta)
        || meta.manifest.publisher.identity_bytes().ok() != Some(meta.publisher())
    {
        return Err(tilo_app_package::SIGNATURE_REFUSAL_KEY);
    }
    Ok(())
}

fn review_bytes(bytes: &[u8]) -> Result<String, String> {
    let meta = match signed_app(bytes) {
        Ok(meta) => meta,
        Err(why) => return review_trouble(why),
    };
    let package = &meta.manifest.package;
    let root = hex::encode(meta.id.0);
    let publisher = hex::encode(meta.root.publisher_identity);
    // A file open and the chooser hand the window bytes, with no invocation
    // to read the person's catalogue or trust list. Only Install asks for one.
    let inspecting = tilo_action_line::continues_now().is_some_and(|ask| ask.invocation.is_none());
    let mut item = if inspecting {
        None
    } else {
        offered_package(&package.id, &root, &publisher)?
    };
    let local = item.is_none();
    let vouched = if local && !inspecting {
        match local_vouched(&meta) {
            Ok(vouched) => vouched,
            Err(why) => return review_trouble(&why),
        }
    } else {
        false
    };
    let item = item.get_or_insert_with(|| Item {
        identity: package.id.clone(),
        name: package.name.clone().unwrap_or_else(|| package.id.clone()),
        origin: "local".to_owned(),
        registry: "Local package".to_owned(),
        versions: vec![
            record(&Version {
                version: package.version.clone(),
                root: root.clone(),
                surface: String::new(),
                size: u64::try_from(bytes.len()).unwrap_or(u64::MAX),
                ..Version::default()
            })
            .unwrap_or_default(),
        ],
        available: package.version.clone(),
        runnable: true,
        publisher: publisher.clone(),
        user_managed: true,
        updatable: false,
        trouble: String::new(),
        ..Item::default()
    });
    if local {
        // A file nobody the workspace trusts vouches for installs all the same, as an ordinary
        // app, once the person reads who signed it: the review says so rather than refusing it.
        (if vouched { "attestor" } else { "unverified" }).clone_into(&mut item.trust);
    }
    item.key = tilo_app_package::trust::short_fingerprint(&publisher);
    // The signed root can travel with all or only some of its blobs.
    item.digest = blake3::hash(bytes).to_hex().to_string();
    writes(&json!({
        "item": record(item)?,
        "root": root,
        "trouble": "",
    }))
}

fn offered_package(id: &str, root: &str, publisher: &str) -> Result<Option<Item>, String> {
    let listing = offers()?;
    let Some(offer) = listing.apps.iter().find(|offer| {
        offer.package_id == id
            && offer.tapp_root_hash_hex == root
            && offer.publisher_pubkey_hex == publisher
    }) else {
        return Ok(None);
    };
    let mut item = tilo_item(offer, &installed_rows()?, 0);
    item.versions.truncate(1);
    Ok(Some(item))
}

/// A standalone review with no device has no workspace endorsements.
fn local_vouched(meta: &tilo_app_package::PackageMeta) -> Result<bool, String> {
    match app_cli::device::Daemon::reach() {
        Ok(mut daemon) => publisher_trust(meta, &mut daemon),
        Err(_) if tilo_action_line::own_line().is_none() => Ok(false),
        Err(why) => Err(why),
    }
}

/// A revoked key refuses the package. A valid signature by a key with no
/// endorsement leaves the publisher unverified.
fn publisher_trust(
    meta: &tilo_app_package::PackageMeta,
    daemon: &mut app_cli::device::Daemon,
) -> Result<bool, String> {
    #[derive(Deserialize)]
    struct Trust {
        attestors: Vec<Attestor>,
        revoked: Vec<tilo_app_package::trust::RevokedKey>,
    }
    #[derive(Deserialize)]
    struct Attestor {
        id: String,
        pubkey_hex: String,
        scope: String,
    }
    let listed = daemon.workspace("workspace/trust#list", &json!({}))?;
    let listed: Trust = serde_json::from_value(listed)
        .map_err(|error| format!("Reading the workspace trust list: {error}"))?;
    let mut attestors = Vec::new();
    for row in listed.attestors {
        let attestor = tilo_app_package::trust::TrustedAttestor {
            id: row.id,
            pubkey_hex: row.pubkey_hex,
            scope: tilo_app_package::trust::AttestorScope::parse(&row.scope)
                .map_err(|error| error.to_string())?,
        };
        attestor.pubkey_bytes().map_err(|error| error.to_string())?;
        attestors.push(attestor);
    }
    let revoked = tilo_app_package::RevocationList {
        revoked: listed.revoked,
    };
    for key in &revoked.revoked {
        key.pubkey_bytes().map_err(|error| error.to_string())?;
    }
    if revoked.find(&meta.root.publisher_identity).is_some() {
        return Err(
            "Your workspace refuses this publisher's key, so this package can't be installed."
                .to_owned(),
        );
    }
    let system = package_store::system_settings::system_app_publishers().unwrap_or_default();
    Ok(tilo_app_package::verify::publisher_vouched(
        meta, &system, &attestors, &revoked,
    ))
}

fn review_trouble(why: &str) -> Result<String, String> {
    writes(&json!({ "trouble": why }))
}

// changes

/// A repository the app asks this device to browse.
#[derive(Deserialize)]
struct BrowseAsk {
    name: String,
}

/// The most bytes a package a person hands the Store may be.
const MAX_IMPORT_BYTES: usize = 64 * 1024 * 1024;

/// One change an app asks this device for.
#[derive(Clone, Debug, Default, Deserialize)]
struct Change {
    identity: String,
    kind: String,
    #[serde(default)]
    version: String,
    #[serde(default)]
    root: String,
    #[serde(default)]
    surface: String,
    #[serde(default)]
    publisher: String,
    #[serde(default)]
    flatpak: String,
    #[serde(default)]
    file: String,
}

fn change(change: &Change, update: bool, local: Option<&[u8]>) -> Result<String, String> {
    require_app_id(&change.identity)?;
    match change.kind.as_str() {
        "tilo" => {
            // The exact signed version the person reviewed, when the app named one: a registry
            // that changed its offer since must not move what is installed.
            let release = if !change.root.is_empty() && !change.publisher.is_empty() {
                app_cli::device::release(
                    &change.identity,
                    &change.version,
                    &change.surface,
                    &change.root,
                    &change.publisher,
                )
            } else {
                let offer = offers()?
                    .apps
                    .into_iter()
                    .find(|offer| {
                        offer.package_id == change.identity
                            && (change.version.is_empty() || offer.version == change.version)
                    })
                    .ok_or_else(|| {
                        "No repository offers this version now. Refresh the catalogue.".to_owned()
                    })?;
                app_cli::device::release_of(&offer)
            };
            let said = if update {
                "App updated."
            } else {
                "App installed."
            };
            app_cli::device::install_offered(&release).map(|_| said.to_owned())
        }
        "local" => {
            if change.file.is_empty() {
                return Err("Review this exact package before installing it.".to_owned());
            }
            // The bytes the app read when it asked for the change: installed as they are, with no
            // file staged here. An app's engine runs in a sandbox with no writable directory, so
            // a staged file has nowhere to stand.
            let Some(bytes) = local else {
                return Err(
                    "This package could not be read on this device. Review it again.".to_owned(),
                );
            };
            // The package the reviewed card names, and no other: a file changed since its review
            // is reviewed again.
            let meta = signed_app(bytes)?;
            if meta.manifest.package.id != change.identity
                || meta.manifest.package.version != change.version
                || hex::encode(meta.id.0) != change.root
                || hex::encode(meta.root.publisher_identity) != change.publisher
            {
                return Err("This file changed since its review. Review it again.".to_owned());
            }
            if tilo_action_line::own_line().is_some()
                && tilo_action_line::continues_now()
                    .and_then(|ask| ask.invocation)
                    .is_none()
            {
                return Err("Choose Install reviewed package in the Store.".to_owned());
            }
            // Use the running Install call, before uploading even the first piece.
            // An unverified publisher is allowed, a refusal or revocation stops here.
            publisher_trust(&meta, &mut app_cli::device::Daemon::reach()?)?;
            app_cli::device::install_package(bytes, "the reviewed package", false)
                .map(|_| "Package installed. Open it from its app details.".to_owned())
        }
        "flatpak" => {
            // The workspace derives its lowercase key from the reference.
            // The Flatpak id in that reference must keep its original case.
            let branch = if change.flatpak.is_empty() {
                "stable"
            } else {
                &change.flatpak
            };
            let reference = format!(
                "app/{}/{}/{branch}",
                change.identity,
                std::env::consts::ARCH
            );
            let mut daemon = app_cli::device::Daemon::reach()?;
            daemon
                .workspace(
                    "workspace/apps#install",
                    &json!({
                        "app": change.identity.to_ascii_lowercase(),
                        "version": branch,
                        "flatpak": reference,
                    }),
                )
                .map(|_| "Added to the workspace.".to_owned())
        }
        "install-runtime" => {
            let offer = offers()?
                .apps
                .into_iter()
                .find(|offer| offer.package_id == change.identity)
                .ok_or_else(|| {
                    "No enabled repository offers the required runtime for this computer."
                        .to_owned()
                })?;
            app_cli::device::install_offered(&app_cli::device::release_of(&offer))
                .map(|_| format!("Installed {}.", offer.display_name))
        }
        _ => Err("unsupported change".to_owned()),
    }
}

fn uninstall(change: &Change) -> Result<String, String> {
    require_app_id(&change.identity)?;
    let app = if change.kind == "flatpak" {
        change.identity.to_ascii_lowercase()
    } else {
        change.identity.clone()
    };
    app_cli::device::on_app(&app, "uninstall").map(|_| "App removed.".to_owned())
}

fn pin(change: &Change, pinned: bool) -> Result<String, String> {
    require_app_id(&change.identity)?;
    app_cli::device::on_app(&change.identity, if pinned { "pin" } else { "unpin" }).map(|_| {
        if pinned {
            "Kept on this device.".to_owned()
        } else {
            "Allowed to update.".to_owned()
        }
    })
}

fn update_all(
    input: &str,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<String, String> {
    #[derive(Deserialize)]
    struct Ask {
        list: Vec<Change>,
    }
    let ask: Ask = reads(input)?;
    let total = u64::try_from(ask.list.len()).unwrap_or(u64::MAX);
    let mut updated = 0_u64;
    let mut first_error = None;
    progress(0, total);
    for (done, app) in (1..=total).zip(&ask.list) {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        // Keep the version and signature the person saw, just as Update on one
        // app does. A batch cannot request a runtime or a local package review.
        let result = match app.kind.as_str() {
            "tilo" | "flatpak" => change(app, true, None),
            _ => Err("This app cannot be updated here.".to_owned()),
        };
        match result {
            Ok(_) => updated = updated.saturating_add(1),
            Err(why) => {
                first_error.get_or_insert_with(|| format!("{}: {why}", app.identity));
            }
        }
        progress(done, total);
    }
    // The window reads the cached catalogue when the job ends. Refresh it on
    // this job's workspace line even when only some of the updates succeeded.
    if updated > 0 {
        catalogue(true)?;
    }
    match first_error {
        Some(why) => Err(format!("Updated {updated} of {total} apps. {why}")),
        None => Ok(format!("Updated {updated} apps.")),
    }
}

// repositories

fn remote_change(op: &str, input: &str) -> Result<String, String> {
    #[derive(Deserialize)]
    struct Ask {
        name: String,
        #[serde(default)]
        url: String,
        #[serde(default)]
        enabled: bool,
    }
    let ask: Ask = reads(input)?;
    let flatpak = app_cli::flatpak::Flatpak::from_env();
    match op {
        "remote-add" => flatpak.remote_add(&ask.name, &ask.url)?,
        "remote-enable" => flatpak.remote_set_enabled(&ask.name, ask.enabled)?,
        "remote-remove" => flatpak.remote_remove(&ask.name)?,
        _ => return Err("unsupported repository change".to_owned()),
    }
    Ok("Repository updated.".to_owned())
}

// reports

fn registry_of(app: &str, wanted: &str) -> Result<app_cli::RegistryConfig, String> {
    let name = if wanted.is_empty() {
        let offered = offers()?;
        offered
            .apps
            .into_iter()
            .find(|offer| offer.package_id == app)
            .map(|offer| offer.registry)
            .or_else(|| {
                offered
                    .bots
                    .into_iter()
                    .find(|bot| bot.package_id == app)
                    .map(|bot| bot.registry_name)
            })
    } else {
        Some(wanted.to_owned())
    }
    .ok_or_else(|| "The app's registry is unavailable.".to_owned())?;
    app_cli::config::load_registries()?
        .registries
        .into_iter()
        .find(|registry| registry.enabled && registry.name == name)
        .ok_or_else(|| "The app's registry is unavailable.".to_owned())
}

// directory bots

/// Add a directory bot's program as the person's saved shortcut: it runs through the same trigger
/// runner as any automation, and the workspace's host runs it for them when their own devices are
/// away. A program given as text — a developer's own, or one a file holds — is checked and saved
/// the same way, with no registry and no version to fetch.
fn add_bot(input: &str) -> Result<String, String> {
    #[derive(Deserialize)]
    struct Ask {
        #[serde(default)]
        identity: String,
        #[serde(default)]
        registry: String,
        #[serde(default)]
        program: String,
    }
    let ask: Ask = reads(input)?;
    let program = if ask.program.trim().is_empty() {
        require_app_id(&ask.identity)?;
        let registry = registry_of(&ask.identity, &ask.registry)?;
        tilo_bot_directory::fetch_listed_bot(&registry, &ask.identity, tilo_bot_directory::NEWEST)
            .map_err(|error| error.to_string())?
            .program
    } else {
        let program = tilo_automation::program::parse_program(ask.program.as_bytes())
            .map_err(|error| error.to_string())?;
        tilo_automation::program::check_structure(&program).map_err(|errors| {
            errors
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join("; ")
        })?;
        program
    };
    let name = program.name.clone();
    // The program's own id names the shortcut, so adding a newer program of the same bot replaces
    // what runs instead of saving a second copy beside it.
    let id = program.id.clone();
    let mut daemon = app_cli::device::Daemon::reach()?;
    let saved = daemon.workspace("workspace/shortcuts#list", &json!({}))?;
    let replacing = saved
        .as_array()
        .is_some_and(|list| list.iter().any(|one| one["id"] == json!(id)));
    let action = if replacing { "update" } else { "create" };
    daemon.workspace(
        &format!("workspace/shortcuts#{action}"),
        &json!({ "shortcut": program }),
    )?;
    Ok(format!(
        "“{name}” is saved in your shortcuts; the workspace's host runs it for you."
    ))
}

fn prepare_report(input: &str) -> Result<String, String> {
    #[derive(Deserialize)]
    struct Ask {
        identity: String,
        #[serde(default)]
        note: String,
        #[serde(default)]
        case: String,
        #[serde(default)]
        registry: String,
        appeal: bool,
    }
    let ask: Ask = reads(input)?;
    require_app_id(&ask.identity)?;
    let registry = registry_of(&ask.identity, &ask.registry)?;
    let now = unix_now();
    let mutation = if ask.appeal {
        registry_types::ModerationMutation::PublisherAppeal {
            case_id: ask.case.clone(),
            reason: ask.note.clone(),
            evidence_digest_hex: None,
        }
    } else {
        if !ask.case.is_empty() {
            return Err("this report was already submitted".to_owned());
        }
        let evidence =
            registry_types::report_evidence_digest(&ask.identity, "Not submitted", &ask.note, None)
                .map_err(|error| error.to_string())?;
        registry_types::ModerationMutation::FileReport {
            package_id: ask.identity.clone(),
            category: "policy".to_owned(),
            summary: ask.note.trim().to_owned(),
            evidence_digest_hex: evidence,
        }
    };
    let mut nonce = [0_u8; 16];
    getrandom::fill(&mut nonce).map_err(|error| error.to_string())?;
    let operation = registry_types::ExternalModerationOperation {
        destination: registry_types::ModerationDestination {
            base_url: registry.base_url.clone(),
            owner_pubkey_hex: registry.owner_pubkey_hex.clone(),
        },
        request_id: request_id(&ask.identity, &ask.note, now, &nonce),
        issued_at_unix: now,
        expires_at_unix: now.saturating_add(3600),
        mutation,
    };
    operation.validate()?;
    let operation = serde_json::to_string(&operation)
        .map_err(|error| format!("the report does not write: {error}"))?;
    writes(&json!({
        "operation": operation,
        "registry": registry.name,
        "trouble": "",
    }))
}

fn report_status(input: &str) -> Result<String, String> {
    #[derive(Deserialize)]
    struct Ask {
        identity: String,
        case: String,
        #[serde(default)]
        registry: String,
    }
    let ask: Ask = reads(input)?;
    let registry = registry_of(&ask.identity, &ask.registry)?;
    match verified_case(&registry, &ask.case) {
        Ok(case) => writes(&json!({
            "case": case.case_id,
            "status": status_words(case.status),
            "situation": "",
            "trouble": "",
        })),
        Err(error) => writes(&json!({
            "case": ask.case,
            "status": "",
            "situation": "",
            "trouble": error,
        })),
    }
}

fn status_words(status: registry_types::ModerationCaseStatus) -> &'static str {
    match status {
        registry_types::ModerationCaseStatus::Open => "Open",
        registry_types::ModerationCaseStatus::NeedsInformation => "Needs information",
        registry_types::ModerationCaseStatus::Appealed => "Appealed",
        registry_types::ModerationCaseStatus::ClosedNoAction => "Closed, no action",
        registry_types::ModerationCaseStatus::Quarantined => "Quarantined",
        registry_types::ModerationCaseStatus::Restored => "Restored",
    }
}

/// The registry's verified status for a case: its owner-signed transparency log, not a mutable
/// server projection.
fn verified_case(
    registry: &app_cli::RegistryConfig,
    case_id: &str,
) -> Result<registry_types::ModerationCase, String> {
    let valid = !case_id.is_empty()
        && case_id.len() <= 96
        && case_id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'_'));
    if !valid {
        return Err("invalid case id".to_owned());
    }
    let snapshot = app_cli::client::fetch_snapshot(registry).map_err(|error| error.to_string())?;
    let mut events = Vec::new();
    let mut from = 1_u64;
    loop {
        let page = transparency(&registry.base_url, from)?;
        if page.events.is_empty() {
            break;
        }
        events.extend(page.events);
        if events.len() > 10_000 {
            return Err("the registry returned an invalid moderation response".to_owned());
        }
        match page.next_sequence {
            Some(next) if next > from => from = next,
            Some(_) => {
                return Err("the registry returned an invalid moderation response".to_owned());
            }
            None => break,
        }
    }
    registry_types::derive_verified_case(
        &events,
        case_id,
        &registry.owner_pubkey_hex,
        snapshot.moderation_head_hex(),
    )
    .map_err(|error| error.to_string())
}

fn transparency(base_url: &str, from: u64) -> Result<registry_types::TransparencyPage, String> {
    let mut url = moderation_url(base_url, "moderation/transparency")?;
    url.query_pairs_mut()
        .append_pair("from", &from.max(1).to_string())
        .append_pair("limit", "100");
    let client = tilo_net::http::blocking_client()
        .connect_timeout(std::time::Duration::from_secs(5))
        .timeout(std::time::Duration::from_secs(15))
        .build()
        .map_err(|error| format!("http client: {error}"))?;
    let text = client
        .get(url)
        .send()
        .and_then(reqwest::blocking::Response::error_for_status)
        .and_then(reqwest::blocking::Response::text)
        .map_err(|error| format!("registry moderation service is offline: {error}"))?;
    serde_json::from_str(&text)
        .map_err(|_| "the registry returned an invalid moderation response".to_owned())
}

fn moderation_url(base_url: &str, suffix: &str) -> Result<reqwest::Url, String> {
    let mut url =
        reqwest::Url::parse(base_url).map_err(|_| "invalid registry address".to_owned())?;
    if url.scheme() != "https" || !url.username().is_empty() || url.password().is_some() {
        return Err("registry URL must be credential-free HTTPS".to_owned());
    }
    url.set_fragment(None);
    url.set_query(None);
    url.set_path(&format!("{}/{suffix}", url.path().trim_end_matches('/')));
    Ok(url)
}

fn request_id(package_id: &str, note: &str, now: u64, nonce: &[u8; 16]) -> String {
    let mut hasher = blake3::Hasher::new();
    hasher.update(package_id.as_bytes());
    hasher.update(&[0]);
    hasher.update(note.as_bytes());
    hasher.update(&now.to_le_bytes());
    hasher.update(nonce);
    let digest = hasher.finalize();
    format!(
        "store-{}",
        digest.to_hex().chars().take(32).collect::<String>()
    )
}

fn unix_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_secs())
}

// the small answers

fn block(input: &str) -> Result<String, String> {
    #[derive(Deserialize)]
    struct Ask {
        identity: String,
        blocked: bool,
    }
    let ask: Ask = reads(input)?;
    require_app_id(&ask.identity)?;
    let path = registry_types::block::person_list_path()
        .ok_or_else(|| "Your block list could not be saved. Try again.".to_owned())?;
    let mut blocks = registry_types::BlockList::load();
    if ask.blocked {
        blocks.block(&ask.identity);
    } else {
        blocks
            .unblock(&ask.identity, &registry_types::Blocker::Person)
            .map_err(|error| match error {
                registry_types::UnblockError::NotBlocked => "This app is not blocked.".to_owned(),
                registry_types::UnblockError::NotTheBlocker(_) => {
                    "Only whoever blocked this app can unblock it.".to_owned()
                }
            })?;
    }
    blocks
        .save_person(&path)
        .map_err(|_| "Your block list could not be saved. Try again.".to_owned())?;
    Ok("{}".to_owned())
}

// jobs

struct Job {
    state: Mutex<JobState>,
    cancel: AtomicBool,
}

#[derive(Clone, Debug, Default)]
struct JobState {
    state: String,
    done: u64,
    total: u64,
    error: String,
    status: String,
}

impl JobState {
    fn json(&self) -> Value {
        json!({
            "state": self.state,
            "done": self.done,
            "total": self.total,
            "why": self.error,
            "status": self.status,
        })
    }
}

mod jobs {
    use super::{
        Arc, AtomicBool, BTreeMap, Job, JobState, Mutex, OnceLock, Ordering, change, json,
        prepare_report, report_status, uninstall, update_all,
    };
    use tilolang_engine::{JobSink, Running, State};

    fn table() -> &'static Running<Job> {
        static JOBS: std::sync::OnceLock<Running<Job>> = std::sync::OnceLock::new();
        JOBS.get_or_init(Running::default)
    }

    /// Runs `work` as the job `id` after the answer, telling each move to `moved`.
    fn spawn(
        id: &str,
        moved: JobSink,
        op: &'static str,
        work: impl FnOnce(&AtomicBool, &mut dyn FnMut(u64, u64)) -> Result<String, String>
        + Send
        + 'static,
    ) -> Result<(), String> {
        let job = Arc::new(Job {
            state: Mutex::new(JobState {
                state: "running".to_owned(),
                ..JobState::default()
            }),
            cancel: AtomicBool::new(false),
        });
        table().keep(id, Arc::clone(&job), moved.clone());
        moved.moved(State::Running, JobState::default().json());
        let running = Arc::clone(&job);
        let named = id.to_owned();
        std::thread::Builder::new()
            .name(format!("store-{op}"))
            .spawn(move || {
                let cancel = Arc::clone(&running);
                let mut progress = |done: u64, total: u64| {
                    if let Ok(mut state) = running.state.lock() {
                        state.done = done;
                        state.total = total;
                        moved.moved(State::Running, state.json());
                    }
                };
                let outcome = {
                    // What this job changes on the device is admitted as the call it was asked
                    // by: the line the app's own process was handed carries it that way.
                    let asked = asking_jobs()
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .remove(&named);
                    match asked {
                        Some((workspace, invocation)) => {
                            tilo_action_line::continues(&workspace, Some(&invocation), || {
                                work(&cancel.cancel, &mut progress)
                            })
                        }
                        None => work(&cancel.cancel, &mut progress),
                    }
                };
                let Ok(mut state) = running.state.lock() else {
                    return;
                };
                let ended = if cancel.cancel.load(Ordering::Relaxed) {
                    State::Cancelled
                } else {
                    match outcome {
                        Ok(status) => {
                            state.status = status;
                            State::Done
                        }
                        Err(error) => {
                            state.error = error;
                            State::Failed
                        }
                    }
                };
                ended.word().clone_into(&mut state.state);
                table().end(&named, ended, state.json());
            })
            .map_err(|error| {
                table().end(id, State::Failed, json!({ "why": error.to_string() }));
                error.to_string()
            })?;
        Ok(())
    }

    /// The call each job started here continues, by its path, until the job takes it.
    fn asking_jobs() -> &'static Mutex<BTreeMap<String, (String, String)>> {
        static ASKING: OnceLock<Mutex<BTreeMap<String, (String, String)>>> = OnceLock::new();
        ASKING.get_or_init(|| Mutex::new(BTreeMap::new()))
    }

    pub(super) fn start(
        id: &str,
        op: &str,
        input: &str,
        who: Option<(&str, &str)>,
        moved: JobSink,
    ) -> Result<(), String> {
        if let Some((workspace, invocation)) = who {
            asking_jobs()
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .insert(id.to_owned(), (workspace.to_owned(), invocation.to_owned()));
        }
        let started = start_job(id, op, input, moved);
        if started.is_err() {
            asking_jobs()
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .remove(id);
        }
        started
    }

    fn start_job(id: &str, op: &str, input: &str, moved: JobSink) -> Result<(), String> {
        let input = input.to_owned();
        let op = op.to_owned();
        match op.as_str() {
            "catalogue" => spawn(id, moved, "catalogue", |cancel, progress| {
                if cancel.load(Ordering::Relaxed) {
                    return Ok(String::new());
                }
                progress(0, 1);
                super::catalogue(true)?;
                progress(1, 1);
                Ok("Store refreshed.".to_owned())
            }),
            "install" | "update" | "install-runtime" => {
                let asked: super::Change = super::reads(&input)?;
                let update = op == "update";
                // A package the person reviewed is read here, on the thread whose window holds
                // its content: the job runs on a thread of its own, which has no store.
                let local = (asked.kind == "local" && !asked.file.is_empty())
                    .then(|| super::file_bytes(&asked.file))
                    .transpose()?;
                spawn(id, moved, "change", move |cancel, _progress| {
                    if cancel.load(Ordering::Relaxed) {
                        return Ok(String::new());
                    }
                    change(&asked, update, local.as_deref())
                })
            }
            "uninstall" => {
                let asked: super::Change = super::reads(&input)?;
                spawn(id, moved, "uninstall", move |cancel, _| {
                    if cancel.load(Ordering::Relaxed) {
                        return Ok(String::new());
                    }
                    uninstall(&asked)
                })
            }
            "pin" | "unpin" => {
                let asked: super::Change = super::reads(&input)?;
                let pinned = op == "pin";
                spawn(id, moved, "pin", move |cancel, _| {
                    if cancel.load(Ordering::Relaxed) {
                        return Ok(String::new());
                    }
                    super::pin(&asked, pinned)
                })
            }
            "update-all" => spawn(id, moved, "update-all", move |cancel, progress| {
                update_all(&input, cancel, progress)
            }),
            "remote-add" | "remote-enable" | "remote-remove" => {
                let op = op.clone();
                spawn(id, moved, "remote", move |cancel, _| {
                    if cancel.load(Ordering::Relaxed) {
                        return Ok(String::new());
                    }
                    super::remote_change(&op, &input)
                })
            }
            "browse" => spawn(id, moved, "browse", move |cancel, _| {
                if cancel.load(Ordering::Relaxed) {
                    return Ok(String::new());
                }
                let ask: super::BrowseAsk = super::reads(&input)?;
                super::browse(&json!({ "name": ask.name }).to_string())
            }),
            "prepare-report" => spawn(id, moved, "prepare-report", move |_, _| {
                prepare_report(&input)
            }),
            "report-status" => spawn(id, moved, "report-status", move |_, _| {
                report_status(&input)
            }),
            "add-bot" => spawn(id, moved, "add-bot", move |cancel, _| {
                if cancel.load(Ordering::Relaxed) {
                    return Ok(String::new());
                }
                super::add_bot(&input)
            }),
            "submit-report" | "appeal" => Err(
                "A report is signed with your workspace identity, which this computer cannot do from here yet."
                    .to_owned(),
            ),
            other => Err(format!("`{other}` is no job this device runs")),
        }
    }

    /// Stop a job: it says `cancelled` once its work lets go. False for a job this device does
    /// not run, or one that had ended.
    pub(super) fn cancel(job: &str) -> bool {
        let Some((running, _)) = table().get(job) else {
            return false;
        };
        running.cancel.store(true, Ordering::Relaxed);
        true
    }
}

// the one dispatch

fn call(op: &str, input: &str) -> Result<String, String> {
    match op {
        "catalogue" => catalogue(false),
        "one" => one(input),
        "details" => details(input),
        "remotes" => remotes(),
        "browse" => browse(input),
        "runtime" => runtime(input),
        "review" => review(input),
        "reference" => reference(input),
        "prepare-report" => prepare_report(input),
        "report-status" => report_status(input),
        "add-bot" => add_bot(input),
        "block" => block(input),
        other => Err(format!("`{other}` is no op this device runs for {APP}")),
    }
}

/// Reads a `.flatpakref` a person opened: it joins the catalogue as a card, and installing it
/// stays a separate step.
fn reference(input: &str) -> Result<String, String> {
    #[derive(Deserialize)]
    struct Ask {
        file: String,
    }
    let ask: Ask = reads(input)?;
    let bytes = file_bytes(&ask.file)?;
    let Ok(contents) = std::str::from_utf8(&bytes) else {
        return writes(&json!({ "trouble": "The opened reference is not text." }));
    };
    let Some(found) = flatpak_ref(contents) else {
        return writes(&json!({ "trouble": "This file is not a Flatpak reference." }));
    };
    let installed = installed_rows()?;
    let item = Item {
        identity: found.app_id.clone(),
        name: if found.title.is_empty() {
            found.app_id.clone()
        } else {
            found.title.clone()
        },
        summary: found.comment.clone(),
        description: String::new(),
        origin: "flathub".to_owned(),
        registry: "Flathub".to_owned(),
        branch: found.branch.clone(),
        trust: "flathub".to_owned(),
        versions: vec![
            record(&Version {
                version: found.branch.clone(),
                ..Version::default()
            })
            .unwrap_or_default(),
        ],
        available: found.branch.clone(),
        installed: installed
            .version
            .get(&found.app_id)
            .cloned()
            .unwrap_or_default(),
        fetched: installed
            .version
            .get(&found.app_id)
            .cloned()
            .unwrap_or_default(),
        runnable: true,
        homepage: found.url.clone(),
        publisher: String::new(),
        user_managed: true,
        updatable: false,
        trouble: String::new(),
        ..Item::default()
    };
    writes(&json!({
        "item": record(&item)?,
        "root": found.url,
        "trouble": "",
    }))
}

#[derive(Debug)]
struct FlatpakRef {
    app_id: String,
    title: String,
    comment: String,
    url: String,
    branch: String,
}

fn flatpak_ref(content: &str) -> Option<FlatpakRef> {
    let mut in_ref = false;
    let mut app_id = None;
    let mut title = String::new();
    let mut comment = String::new();
    let mut url = String::new();
    let mut branch = String::new();
    for raw in content.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with(['#', ';']) {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            in_ref = line.eq_ignore_ascii_case("[Flatpak Ref]");
            continue;
        }
        if !in_ref {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let value = value.trim().to_owned();
        match key.trim() {
            "Name" if !value.is_empty() => app_id = Some(value),
            "Title" => title = value,
            "Comment" => comment = value,
            "Url" => url = value,
            "Branch" => branch = value,
            _ => {}
        }
    }
    let app_id = app_id?;
    if title.is_empty() {
        title.clone_from(&app_id);
    }
    if branch.is_empty() {
        "stable".clone_into(&mut branch);
    }
    Some(FlatpakRef {
        app_id,
        title,
        comment,
        url,
        branch,
    })
}

#[cfg(test)]
mod bot_tests {
    use super::*;

    /// What the Bots view reads of a listed bot: what its program does and reaches, where it
    /// comes from, and that it has no version to fetch on this computer.
    #[test]
    fn a_listed_bot_carries_what_its_program_does_and_reaches() {
        let bot = app_cli::bots::CatalogueBot {
            package_id: "so.tilo.bots.echo".into(),
            name: "Echo".into(),
            tagline: "Says what it is told".into(),
            description: "A program that posts on a schedule.".into(),
            icon_url: Some("https://example.test/echo.png".into()),
            publisher_pubkey_hex: "ab".repeat(32),
            registry_name: "Tilo main".into(),
            version: "1.2.0".into(),
            artifact: registry_types::BotArtifact {
                program_url: "https://example.test/echo.program".into(),
                program_blake3_hex: "00".repeat(32),
                program_size_bytes: 64,
                requires: registry_types::BotRequirements {
                    connectors: Vec::new(),
                    apps: vec!["so.tilo.chat".into()],
                    appearance: true,
                    triggers: vec!["schedule".into(), "resource_changed".into()],
                },
            },
        };
        let item = tilo_bot_item(&bot);
        assert!(item.bot, "the Store filters it among bots");
        assert_eq!(item.identity, "so.tilo.bots.echo");
        assert_eq!(item.registry, "Tilo main");
        assert_eq!(item.available, "1.2.0");
        assert_eq!(item.bot_triggers, ["schedule", "resource_changed"]);
        assert_eq!(item.bot_apps, ["so.tilo.chat"]);
        assert!(item.bot_appearance, "it may post under other names");
        assert!(
            item.installed.is_empty(),
            "nothing is fetched on this computer"
        );
        assert!(item.runnable, "a bot is always added, never built here");
    }

    #[test]
    fn a_public_review_takes_only_an_id_from_the_link() {
        let store = Store;
        let review = |id: &str| {
            store.call(
                "one",
                &json!({
                    "identity": id, "flathub": true, "name": "Forged",
                    "branch": "testing", "installed": "1.0",
                })
                .to_string(),
            )
        };
        let answer: Value = reads(&review("org.example.Editor").unwrap()).unwrap();
        let item: Value = reads(answer["item"].as_str().unwrap()).unwrap();
        assert_eq!(item["origin"], "flathub");
        assert_eq!(item["name"], "org.example.Editor");
        assert_eq!(item["branch"], "stable");
        assert_eq!(item["installed"], "");
        for bad in [
            "--help",
            "org..Editor",
            "org.example.Editor/beta",
            "https://example.com",
        ] {
            assert!(review(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_flatpak_reference_takes_the_app_only_from_its_own_section() {
        assert!(flatpak_ref("[Other]\nName=org.example.Other").is_none());
        assert!(flatpak_ref("[Flatpak Ref]\nName=").is_none());
        let app =
            flatpak_ref("[Flatpak Ref]\nName=org.example.Editor\n[Other]\nBranch=beta").unwrap();
        assert_eq!(app.app_id, "org.example.Editor");
        assert_eq!(app.title, app.app_id);
        assert_eq!(app.branch, "stable");
    }

    #[test]
    fn a_flathub_app_the_device_runs_says_so_and_offers_its_update() {
        let listing = "org.gnome.Editor\tText Editor\tEdits text\t47.1\tstable\tflathub\n\
                       org.gnome.Maps\tMaps\tFinds places\t46.0\tstable\tflathub\n";
        let offers = flatpak_offers(listing);
        assert_eq!(offers.len(), 2);
        assert_eq!(offers[0].app, "org.gnome.Editor");
        assert_eq!(offers[0].name, "Text Editor");
        assert_eq!(offers[0].version, "47.1");

        let mut installed = Installed::default();
        installed
            .version
            .insert("org.gnome.Editor".to_owned(), "47.1".to_owned());
        installed
            .version
            .insert("org.gnome.Maps".to_owned(), "45.2".to_owned());

        let linked = cached_flathub_item("org.gnome.Editor", &installed, listing)
            .expect("a link before the first catalogue read");
        assert_eq!(linked.installed, "47.1");
        assert_eq!(linked.branch, "stable");
        let current = flathub_item(&offers[0], &installed);
        assert_eq!(current.installed, "47.1", "the version this device runs");
        assert!(!current.updatable, "it is the version Flathub offers");

        let older = flathub_item(&offers[1], &installed);
        assert_eq!(older.installed, "45.2");
        assert!(older.updatable, "Flathub offers a newer one");

        let nowhere = flathub_item(&offers[1], &Installed::default());
        assert!(nowhere.installed.is_empty(), "a device that runs none");
        assert!(!nowhere.updatable, "and one that runs none is not updated");
    }
}

#[cfg(test)]
#[path = "../tests/support/package.rs"]
mod package_fixture;

#[cfg(test)]
mod install_tests {
    use super::package_fixture::reviewed_package;
    use super::*;
    use tilo_test_env::ScopedEnv;

    /// A package file only its own key signed, which no attestor the workspace trusts vouches
    /// for, reviews as from an unverified publisher rather than being refused.
    #[test]
    fn a_self_signed_file_reviews_as_from_an_unverified_publisher() {
        let scratch = tempfile::tempdir().expect("a scratch runtime");
        let bytes = reviewed_package(scratch.path()).expect("the signed file");
        let mut env = ScopedEnv::new();
        env.set("XDG_RUNTIME_DIR", scratch.path());
        env.set("TILO_DAEMON_NATIVE", scratch.path().join("native.sock"));
        env.remove("TILO_APPS_SYSTEM_DIR");
        let tapp = tilo_app_package::tapp::read(
            bytes.as_slice(),
            &mut tilo_app_package::blobs::DiscardBlobs,
        )
        .expect("the package reads");
        assert_eq!(local_vouched(&tapp.meta), Ok(false));
    }

    /// A package a person reviewed installs from the bytes its app read: the change needs no
    /// temporary file, which a sandbox with no writable directory has nowhere to put. The
    /// device is what answers here, and it is not there.
    #[test]
    fn a_reviewed_package_installs_with_no_writable_temp_dir() {
        let scratch = tempfile::tempdir().expect("a scratch runtime");
        let bytes = reviewed_package(scratch.path()).expect("the signed file");
        // A temporary directory that cannot be made: the path is a file.
        let no_temp = scratch.path().join("no-temp-dir");
        std::fs::write(&no_temp, b"").expect("the file that stands where a directory would");
        let mut env = ScopedEnv::new();
        env.set("TMPDIR", &no_temp);
        env.set("XDG_RUNTIME_DIR", scratch.path());
        env.set("TILO_DAEMON_NATIVE", scratch.path().join("native.sock"));
        let meta = tilo_app_package::tapp::read(
            bytes.as_slice(),
            &mut tilo_app_package::blobs::DiscardBlobs,
        )
        .expect("the package reads")
        .meta;
        let asked = Change {
            identity: "so.tilo.editor".to_owned(),
            kind: "local".to_owned(),
            file: "reviewed".to_owned(),
            root: hex::encode(meta.id.0),
            publisher: hex::encode(meta.root.publisher_identity),
            version: meta.manifest.package.version,
            ..Change::default()
        };
        let other = Change {
            root: "00".repeat(32),
            ..asked.clone()
        };
        let changed = change(&other, false, Some(&bytes)).expect_err("another package is refused");
        assert!(changed.contains("Review it again"), "{changed}");
        let error = change(&asked, false, Some(&bytes)).expect_err("no device answers this change");
        assert!(
            error.contains("isn't answering"),
            "the change reaches the device, not a temp file: {error}"
        );
    }
}

#[cfg(test)]
mod signature_tests {
    use super::*;
    use tilo_test_env::ScopedEnv;

    /// A small signed app and the bytes it writes, ready to forge a signature on.
    fn valid_package(scratch: &std::path::Path) -> (Vec<u8>, tilo_app_package::Packed) {
        let identity = tilo_app_package::pack::SigningIdentity::generate();
        let payload = scratch.join("payload");
        std::fs::create_dir_all(payload.join("bin")).expect("the payload's bin");
        std::fs::write(payload.join("bin/app"), b"#!/bin/true\ntilo app\n").expect("the payload");
        let publisher = hex::encode(identity.public_key_bytes());
        let manifest = format!(
            r#"
[package]
id = "so.tilo.forged"
version = "1.0.0"
kind = "app"

[publisher]
identity = "ed25519:{publisher}"
signature = ""

[sandbox]
namespaces = ["user"]
seccomp = "tilo-default"
landlock = "strict"

[sandbox.net]
mode = "off"

[entrypoint]
bin = "bin/app"
type = "gui"
"#
        );
        let manifest =
            tilo_app_package::Manifest::from_toml_str(&manifest).expect("the manifest reads");
        let packed = tilo_app_package::pack::pack(&payload, &manifest, &identity)
            .expect("the package packs");
        let bytes = tilo_app_package::tapp::to_bytes(&packed.meta, Some(&packed))
            .expect("the package writes");
        (bytes, packed)
    }

    /// The same package carrying no signature at all: its bytes, and the root they name.
    fn unsigned(packed: &tilo_app_package::Packed) -> (Vec<u8>, String) {
        let mut root = packed.meta.root.clone();
        root.signature = None;
        let meta = tilo_app_package::PackageMeta::from_root(
            root,
            packed.meta.manifest_bytes.clone(),
            packed.meta.collection_bytes.clone(),
        )
        .expect("the unsigned root reads");
        let bytes =
            tilo_app_package::tapp::to_bytes(&meta, Some(packed)).expect("the package writes");
        (bytes, hex::encode(meta.id.0))
    }

    /// The same package with a signature its named publisher never made: a real, public key and
    /// 64 random bytes, and the root those bytes name.
    fn forged(packed: &tilo_app_package::Packed) -> (Vec<u8>, String) {
        let mut root = packed.meta.root.clone();
        root.signature = Some([0x5a; 64]);
        let meta = tilo_app_package::PackageMeta::from_root(
            root,
            packed.meta.manifest_bytes.clone(),
            packed.meta.collection_bytes.clone(),
        )
        .expect("the forged root reads");
        let bytes =
            tilo_app_package::tapp::to_bytes(&meta, Some(packed)).expect("the package writes");
        (bytes, hex::encode(meta.id.0))
    }

    #[test]
    fn a_valid_root_signature_cannot_name_another_publisher_in_the_manifest() {
        let scratch = tempfile::tempdir().expect("a scratch runtime");
        let (_, packed) = valid_package(scratch.path());
        let other = tilo_app_package::pack::SigningIdentity::generate();
        let mut root = packed.meta.root.clone();
        root.publisher_identity = other.public_key_bytes();
        root.signature = Some(other.sign_signed_root(&root).unwrap());
        let meta = tilo_app_package::PackageMeta::from_root(
            root,
            packed.meta.manifest_bytes.clone(),
            packed.meta.collection_bytes.clone(),
        )
        .expect("the hashes still match");
        assert!(tilo_app_package::signature_is_own(&meta));
        assert_eq!(check_publisher(&packed.meta), Ok(()));
        assert_eq!(
            check_publisher(&meta),
            Err(tilo_app_package::SIGNATURE_REFUSAL_KEY)
        );
    }

    #[test]
    fn a_forged_signature_is_refused_at_the_review_and_the_hand_off() {
        let scratch = tempfile::tempdir().expect("a scratch runtime");
        let config = scratch.path().join("config");
        std::fs::create_dir_all(&config).expect("a scratch config");
        let mut env = ScopedEnv::new();
        env.set("TILO_STORE_CONFIG_DIR", &config);
        env.set("TILO_APPS_DATA_DIR", scratch.path().join("apps"));
        // A device that does not answer, so the valid control reaches the device at once.
        env.set("TILO_DAEMON_NATIVE", scratch.path().join("native.sock"));
        env.set("XDG_RUNTIME_DIR", scratch.path());
        let (valid, packed) = valid_package(scratch.path());

        let answer: serde_json::Value =
            serde_json::from_str(&review_bytes(&valid).expect("the signed file reviews"))
                .expect("the review reads");
        assert_eq!(answer["trouble"], "", "a signed file reviews normally");

        let (forged, forged_root) = forged(&packed);
        let answer: serde_json::Value =
            serde_json::from_str(&review_bytes(&forged).expect("the forged file answers"))
                .expect("the review reads");
        assert_eq!(
            answer["trouble"],
            tilo_app_package::SIGNATURE_REFUSAL_KEY,
            "the review never calls a forged signature verified"
        );
        assert!(answer.get("item").is_none(), "nothing about it is shown");

        let ask = |root: String| Change {
            identity: "so.tilo.forged".to_owned(),
            publisher: hex::encode(packed.meta.root.publisher_identity),
            version: packed.meta.manifest.package.version.clone(),
            kind: "local".to_owned(),
            file: "reviewed".to_owned(),
            root,
            ..Change::default()
        };
        let error =
            change(&ask(forged_root), false, Some(&forged)).expect_err("the hand-off refuses it");
        assert_eq!(error, tilo_app_package::SIGNATURE_REFUSAL_KEY);

        let (unsigned, unsigned_root) = unsigned(&packed);
        let answer: serde_json::Value =
            serde_json::from_str(&review_bytes(&unsigned).expect("the unsigned file answers"))
                .expect("the review reads");
        assert_eq!(
            answer["trouble"],
            tilo_app_package::UNSIGNED_REFUSAL_KEY,
            "the review says the file carries no signature"
        );
        let error = change(&ask(unsigned_root), false, Some(&unsigned))
            .expect_err("the hand-off refuses it");
        assert_eq!(error, tilo_app_package::UNSIGNED_REFUSAL_KEY);
        // The same package with its real signature gets past the signature check and reaches
        // the device, which does not answer here.
        let error = change(&ask(hex::encode(packed.meta.id.0)), false, Some(&valid))
            .expect_err("no device answers this change");
        assert!(
            error.contains("isn't answering"),
            "the valid package passes the signature check: {error}"
        );
    }
}
