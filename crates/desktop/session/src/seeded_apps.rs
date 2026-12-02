//! The tilolang apps a development session starts with (`tilo-session --seed-apps`, honoured by
//! development builds only): notes, tasks, chat, mail and the video app. A check that photographs
//! one app's scenarios names its own set instead, with `TILO_SEED_APPS` and `TILO_SEED_SCENARIO`:
//! the app is filled from the scenario the situation names.
//!
//! Each is an **installed package**, as it is on a person's device: the app's `.tapp` is
//! installed into the session's own package store (`tilolang run` builds and installs them), the
//! session reads each app's payload from its store row, and the app runs through the launcher
//! like any other. Loading it here publishes the record it keeps: the app's root made and filled
//! by its first scenario (the seed data its shots and tests start from), published as the session
//! publishes a room's records ([`tilolang_service::ResourceService`]), so every note,
//! task, channel and mailbox is a resource the session's `find` finds, a layout places and
//! an agent reads and changes through its actions.
//!
//! Each app's resources are the ones its windows open: once the session holds the workspace the
//! person is in, they are kept in the workspace's store ([`tilo_service::Service::keep_in_workspace`]),
//! filled with the seed data where the workspace is the person's own and holds none of the app's
//! yet (a workspace they joined is never seeded), so the app's window,
//! the REPL, an agent's programs and the canvas read and change one copy. Until then they are kept
//! in memory.
//!
//! There is no second way for an app to reach a session: an app that is not installed is not run,
//! and an app that is installed has the manifest the launcher and connector planning read. Its
//! scenario data is the only fixture here, and a person's session starts its apps empty.

use app_catalogue::apps::InstalledApp;
use tilolang_service::ResourceService;
use tilolang_service::notices::NOTICE_TAGS;
use tilolang_tilo::bundle::Bundle;
use tilolang_tilo::host::Host;

use crate::platform::notice::Toolkit;

/// Whether this build seeds the apps `--seed-apps` asks for: development builds only, the
/// optimised one with the developer overrides (`dev-overrides`) included, so a session whose
/// feel is measured on an optimised build shows the same scenario a debug one does.
pub const SEEDED_BY_THIS_BUILD: bool = cfg!(any(debug_assertions, feature = "dev-overrides"));

/// The tilolang apps a development session installs and seeds. Discussion is no app here: Tasks
/// and Notes are made with it, so the comments on a task or a note are kept in that app's own
/// record, as a package an app uses that is not installed keeps its records in it.
pub const APPS: [&str; 5] = [
    "so.tilo.notes",
    "so.tilo.tasks",
    "so.tilo.chat",
    "so.tilo.mail",
    "so.tilo.tube",
];

/// The variable naming the apps a session seeds instead of [`APPS`], as space-separated
/// application ids: a check that photographs an app's scenarios opens a session with the one app
/// it shows.
pub const SEED_APPS_ENV: &str = "TILO_SEED_APPS";
/// The variable naming the scenario [`SEED_APPS_ENV`]'s apps are filled from: an app's first
/// scenario when unset.
pub const SEED_SCENARIO_ENV: &str = "TILO_SEED_SCENARIO";

/// The apps [`SEED_APPS_ENV`] names, or [`APPS`] when it names none.
#[must_use]
pub fn named_apps() -> Vec<String> {
    std::env::var(SEED_APPS_ENV)
        .ok()
        .map(|named| {
            named
                .split([',', ' '])
                .map(str::trim)
                .filter(|app| !app.is_empty())
                .map(str::to_owned)
                .collect::<Vec<_>>()
        })
        .filter(|apps| !apps.is_empty())
        .unwrap_or_else(|| APPS.iter().map(|app| (*app).to_owned()).collect())
}

/// The scenario [`SEED_SCENARIO_ENV`] names, if any.
#[must_use]
pub fn named_scenario() -> Option<String> {
    std::env::var(SEED_SCENARIO_ENV)
        .ok()
        .map(|scenario| scenario.trim().to_owned())
        .filter(|scenario| !scenario.is_empty())
}

/// The records of the installed apps `apps` names, each in a record of its own as its windows
/// keep it: the app's root made and filled by `scenario` when named, else by its first scenario,
/// each step as its authorship names it, published for them. Before them, the session's own
/// document, which keeps the records of the packages the session runs itself (the shell,
/// [`tilo_service::Service::share`]).
///
/// # Errors
/// An app is not installed as a tilolang package, its payload does not read, or the scenario
/// does not run.
pub fn seeded(
    person: &str,
    device: Option<&str>,
    catalog: &package_store::Catalog,
    apps: &[String],
    scenario: Option<&str>,
) -> Result<Vec<ResourceService>, String> {
    // The sample answers of the services the apps' origins stand for, which each seed takes in
    // before its scenario.
    tilolang_mail::sample::register();
    tilolang_youtube::sample::register();
    let installed = installed_apps(catalog, apps)?;
    let mut services = vec![session_document(person, device)?];
    for app in &installed {
        services.push(told(seeded_app(person, app, scenario)?, device));
    }
    Ok(services)
}

/// [`seeded`] over the app store the environment names (`$TILO_APPS_DATA_DIR`, else the
/// person's `$XDG_DATA_HOME/tilo-apps`), for the apps and scenario the environment names.
///
/// # Errors
/// The store cannot be located, or [`seeded`] fails.
pub fn seeded_from_env(person: &str, device: Option<&str>) -> Result<Vec<ResourceService>, String> {
    let catalog = package_store::Catalog::from_env().map_err(|error| error.to_string())?;
    let apps = named_apps();
    let scenario = named_scenario();
    seeded(person, device, &catalog, &apps, scenario.as_deref())
}

/// The session's own document, which keeps the records of the packages the session runs itself
/// (the shell, [`tilo_service::Service::share`]): what a session starts with whether or not it
/// seeds any app, so the package the shell actually shows — the store's installed
/// `so.tilo.shell`, else this build's stand-in (`docs/designs/app-language/shell.md` §6) — is one
/// a REPL's or an agent's program names, as it is on a device whose store holds the shell.
///
/// # Errors
/// The document's host does not open.
pub fn session_document(person: &str, device: Option<&str>) -> Result<ResourceService, String> {
    let host = Host::open(
        tilolang_tilo::resources::ResourceStore::in_memory(),
        tilo_actions::Actor::from(tilo_actions::MemberId::person(person)),
        None,
        || None,
    )
    .map_err(|e| e.to_string())?;
    let mut service = ResourceService::session_document(host, person);
    service.set_words(std::rc::Rc::new(crate::i18n::SeededWords));
    Ok(told(service, device))
}

/// The record of the installed app `app`: its root made and filled by `scenario` when named,
/// else by its first scenario, as steps its authorship names, in a record of its own.
fn seeded_app(
    person: &str,
    app: &InstalledApp,
    scenario: Option<&str>,
) -> Result<ResourceService, String> {
    let host = Host::open(
        tilolang_tilo::resources::ResourceStore::in_memory(),
        tilo_actions::Actor::from(tilo_actions::MemberId::person(person)),
        None,
        || None,
    )
    .map_err(|e| e.to_string())?;
    // The packages the app is made with ride in its own bundle, and keep their records in its
    // record.
    let bundle =
        Bundle::read(&app.payload_root).map_err(|error| format!("{}: {error}", app.app_id))?;
    // Every device's store decides each change of the app's records against the app's surface,
    // as it does for the app's own process: a store that does not know it refuses every write
    // the app makes, and its records never reach the workspace.
    let surface = bundle
        .surface()
        .map_err(|error| format!("{}: {error}", app.app_id))?;
    collab_types::app_surface::register_package(&bundle.meta.app, &surface);
    // The packages it is made with keep their records in its record (Tube's Playback), and are
    // decided against their own surfaces, which say when one of them is live.
    for (used, surface) in bundle
        .import_surfaces()
        .map_err(|error| format!("{}: {error}", app.app_id))?
    {
        collab_types::app_surface::register_package(&used, &surface);
    }
    // The platform's packages it and the packages it is made with use (the workspace's members,
    // `use tilo.workspace`), described before the bundle links, as an app's own window holds
    // them: its scenario reads `workspace.members` like any of its actions does.
    let uses: Vec<String> = bundle
        .imports
        .iter()
        .flat_map(|import| import.meta.uses.iter())
        .chain(&bundle.meta.uses)
        .cloned()
        .collect();
    tilolang_tilo::platform::load(host.runtime(), &uses);
    let package = host
        .load_bundle(&bundle)
        .map_err(|error| format!("{}: {error}", app.app_id))?;
    let name = package.meta.app.clone();
    let scenario = match scenario {
        Some(named) => Some(
            package
                .meta
                .scenarios
                .iter()
                .find(|scenario| scenario.name == named)
                .map(|scenario| (scenario.name.clone(), scenario.action.clone()))
                .ok_or_else(|| format!("{name} has no scenario {named:?}"))?,
        ),
        None => package
            .meta
            .scenarios
            .first()
            .map(|scenario| (scenario.name.clone(), scenario.action.clone())),
    };
    let seed = {
        let (name, person) = (name.clone(), person.to_owned());
        move |host: &Host| -> Result<(), String> {
            host.root_of(&name)
                .map_err(|error| format!("{name}'s root: {error}"))?;
            // What the app's outside services hold (Mail's account and its mail, YouTube's
            // channels and videos) is the services' to write, never a scenario's: it comes in
            // through each service's origin first, so the scenario's actions act on it.
            if scenario.is_some() {
                tilolang_tilo::origin::take_in_samples(
                    host,
                    &name,
                    &tilolang_tilo::clock::system_time(),
                )?;
            }
            if let Some((called, action)) = &scenario {
                match host.runtime().invoke_action(
                    &tilo_actions::Actor::from(tilo_actions::MemberId::person(&person)),
                    (action.as_str(), vec![]),
                ) {
                    Ok(_) => {}
                    // In a workspace the scenario does only what the person does: a step it takes
                    // as someone else is refused and stops it there, which only a runtime deciding
                    // by the workspace answers. What it wrote before that stands, and the app opens
                    // on it; what it left out is said once, here.
                    Err(tilolang_tilo::runtime::RuntimeError::Stopped(why)) => tracing::warn!(
                        app = %name,
                        scenario = %called,
                        %why,
                        "the app's first scenario was seeded up to a step the person may not take"
                    ),
                    // Any other failure is a broken seed, in a workspace or not.
                    Err(error) => return Err(format!("{name}'s scenario \"{called}\": {error}")),
                }
            }
            // A workspace of many items, to feel the app as a person with that many does.
            if let Some(items) = seed_items() {
                tilolang_tilo::seed::seed(
                    host,
                    &name,
                    items,
                    &tilolang_tilo::clock::system_time(),
                )?;
            }
            Ok(())
        }
    };
    seed(&host)?;
    let mut service = ResourceService::of_app(name, host, person);
    service.set_words(std::rc::Rc::new(crate::i18n::SeededWords));
    service.set_seed(seed);
    Ok(service)
}

/// How many items beyond its scenario's each seeded app starts with: `$TILO_SEED_ITEMS`, none
/// without it.
fn seed_items() -> Option<usize> {
    tilo_failure::ignored!(
        "a seed count that is not a number asks for no seeded items",
        std::env::var("TILO_SEED_ITEMS").ok()?.parse().ok()
    )
    .filter(|items| *items > 0)
}

/// `service`, what its apps tell reaching the person through the platform's notifier this
/// session serves, as any app's notification does, and its records published. `device` is this
/// device's id on the person's other devices: a notice addressed to another one shows nothing
/// here.
fn told(mut service: ResourceService, device: Option<&str>) -> ResourceService {
    service.set_tell(Toolkit::new(
        tilo_process_services::notify::system(Some("so.tilo.session")),
        NOTICE_TAGS,
    ));
    if let Some(device) = device {
        service.set_device(device);
    }
    tilo_service::Service::settle(&mut service);
    service
}

/// The installed packages `apps` names, each an app of the language: a payload that carries
/// the compiled module (a Rust app's payload does not).
///
/// # Errors
/// One of `apps` is not installed, or is installed as a package of another kind.
fn installed_apps(
    catalog: &package_store::Catalog,
    apps: &[String],
) -> Result<Vec<InstalledApp>, String> {
    let installed = app_catalogue::apps::read(catalog).map_err(|error| error.to_string())?;
    let mut found = Vec::new();
    for app in apps {
        let one = installed
            .iter()
            .find(|installed| installed.app_id == app.as_str())
            .ok_or_else(|| format!("{app} is not installed in this session's app store"))?;
        if !one
            .payload_root
            .join(tilolang_tilo::bundle::WASM_FILE)
            .is_file()
        {
            return Err(format!(
                "{app} is installed as a package that is not a tilolang app"
            ));
        }
        found.push(one.clone());
    }
    Ok(found)
}
