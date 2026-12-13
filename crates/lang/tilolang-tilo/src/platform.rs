//! The platform's apps a tilolang view reads but this runtime does not run: the device (its
//! sound, network, Bluetooth, modem, VPN, tethering, battery, power and displays), Settings
//! (every section of the person's settings and the device's, each set field by field through
//! its setters), Contacts (the workspace's contact directory), the image model
//! (the device's vision actions and the library analysis run), Files, a workspace's connected
//! accounts, its model providers, the person's account with their host, the problems this
//! computer recorded, and its own actions (its
//! members, roles, invitations and permissions).
//!
//! Each is a package read from the surface it publishes ([`crate::catalogue::package_of`]):
//! its types are what its resources read as and its actions are their published verbs. Its
//! named roots are the resources the session publishes (`use so.tilo.device as device` and then
//! `device.sound` reads the session's `sound`). The host hands their readings in
//! ([`crate::instance::Instance::set_reading`]) as a window follows them
//! ([`crate::platform_apps::Roots`]), so a view of them never holds a copy.
//!
//! One table ([`PUBLISHED`]) maps each app to the committed surface files it is read from, so a
//! new one is a row, and `tilolang check` and a task's host read the same packages.
//!
//! A package here may also publish views of its resources, as the declarations they are written
//! in (`templates`): they are templates, expanded where an app calls them, so the app draws the
//! package's resources, words and actions and the package needs no module of its own. The
//! device publishes the view of a device's facts that Settings and Remote both draw.
//!
//! Who is here, the windows this device shares and the invitations into a workspace are the
//! shell's to draw as `device.people`, `device.shares` and `device.invite`, beside the sound and
//! the rest.

use std::path::{Path, PathBuf};

use serde::Deserialize;
use tilo_actions::surface::Surface;
use tilolang::PackageMeta;
use tilolang::meta::NamedRootMeta;

use crate::catalogue::{package_of, parse_surfaces};

/// The app the device's resources are published as: `use so.tilo.device`.
pub const DEVICE_APP: &str = "so.tilo.device";
/// The app the person's MCP server is published as: `use tilo.mcp`. It is served by the
/// workspace's host, which lets each agent in, names the workspaces it reaches and stops one
/// at the person's word.
pub const MCP_SERVER_APP: &str = "tilo.mcp-server";

/// The app a workspace's model providers are published as: `use tilo.models`. The host that
/// runs the workspace keeps the providers, their keys in its vault, and the model each kind of
/// work runs on; a window reads them as `models.models` and changes them through its verbs.
pub const MODELS_APP: &str = "tilo.models";

/// The app a workspace's connected accounts are published as: `use tilo.accounts`. The host that
/// runs the workspace keeps the accounts record and the secrets in its vault; a window reads
/// them as `accounts.accounts`, each with the address it signs in at and how its last sync went,
/// and connects, signs in again and removes them through the resource's verbs.
pub const ACCOUNTS_APP: &str = "tilo.accounts";
/// The app the person's account with their host is published as: `use tilo.host-account as
/// billing`. The session publishes it as `billing.account`, with the plan, the payment method on
/// file, what its machines used, the invoices and the page where they are managed. Only
/// Settings reads it.
pub const HOST_ACCOUNT_APP: &str = "tilo.host-account";
/// The app this computer's crash reports are published as: `use tilo.crash-reports as crashes`.
/// The reports are files the host keeps in the person's private crash directory; a window reads
/// them as `crashes.reports`, each with what happened and when, and one report's text as
/// `resource("crash-report:<id>", of: crashes.CrashReportText)`. Nothing changes a report.
pub const CRASH_REPORTS_APP: &str = "tilo.crash-reports";

/// The app the workspace's activity is published as: `use so.tilo.history`. The app whose window
/// shows it is `so.tilo.activity`, and it reads this package (`history.history`, and the range a
/// view names of it) as any other package it uses.
pub const ACTIVITY_APP: &str = "so.tilo.history";
/// Contacts' app, whose directory of the workspace the session publishes.
/// The directory's package, whose root is one record of the workspace ([`CONTACTS_ROOTS`]).
/// Its own id, not the Contacts app's: the app is a tilolang package of that id, and a
/// package a view imports is one id.
pub const CONTACTS_APP: &str = "so.tilo.contacts.directory";
/// The workspace's backup plans' package: `use so.tilo.backups.plans as plans`, then
/// `plans.plans.plans`. One record of the workspace its devices run and its owner and
/// administrators set (`tilo_workspace_service::workspaces::backups`); the Backups app is a
/// tilolang package of its own id that reads it.
pub const BACKUP_PLANS_APP: &str = "so.tilo.backups.plans";
/// The settings sections' package: the person's and the device's settings as a view reads and
/// sets them, apart from the Settings app that shows them.
pub use tilo_actions::remote::settings_resources::SURFACE_APP as SECTIONS_APP;
/// The app a workspace's own actions are published under: `use tilo.workspace`.
pub const WORKSPACE_APP: &str = tilo_action_policy::agent_answers::WORKSPACE_APP;
/// The device's image model app: the picture bounded and sent to the model, as
/// actions, everything one picture was found to show as a single record
/// (`shows`), and the library analysis run (`tilo_vision_service`). It is a platform package,
/// not an installed app, so it has no first-party app id.
pub const VISION_APP: &str = "so.tilo.vision";

/// The app a workspace's invocations are read from: `use tilo.invocations`. A view lists them
/// with a query (`query(invocations.Invocation, status: .waiting, person: me)`), which the host
/// follows from the workspace ([`platform_listings`]).
pub const INVOCATIONS_APP: &str = tilo_actions::remote::WORKSPACE_INVOCATIONS_PROVIDER;

/// The app the styles the device's installed packages offer are read from: `use tilo.styles as
/// styles`, then `styles.installed.offered`. The device publishes them in its person's own
/// workspace, at this app (`tilo_workspace_service::styles::STYLES_APP`).
pub const STYLES_APP: &str = "tilo.styles";
const STYLES_ROOTS: &[(&str, &str, &str)] = &[("installed", "Styles", STYLES_APP)];

/// The app the session's own resources are described as: `use so.tilo.session`.
pub const SESSION_APP: &str = "so.tilo.session";
/// The app a workspace's environments are published as: `use tilo.environment`. The workspace's
/// machine — the environments a shell, a Browser or a Linux app runs in — is the system's, not
/// an app's: the device that keeps their records answers `create`, `list` and the record's
/// verbs (`tilo_action_services::environment_commands::APP_ACTIONS`) at `environment#...`, and a
/// device that takes the workspace's Linux work answers `run` on the same resource.
pub const ENVIRONMENT_APP: &str = tilo_action_services::environment_commands::PROVIDER;
/// The app a part of the shell is drawn as: `use desktop as desktop` reads the window menu's
/// reading (`desktop:window-menu`) and invokes its verbs.
pub const DESKTOP_APP: &str = "desktop";
/// What the session publishes, described as a package (`tilo_session::session_package`, which
/// a test holds to what its api publishes).
const SESSION_DESCRIPTION: &str = include_str!("../../../../apps/tl/session/surface.json");

/// The session's actions as its description declares them, by id: what a call's arguments
/// are sent as ([`tilo_actions::surface::nest_arguments`]).
pub fn session_verbs()
-> Result<std::collections::BTreeMap<String, tilo_actions::surface::VerbSurface>, String> {
    crate::catalogue::loose_verbs(SESSION_DESCRIPTION)
}

/// The session's package: its resources' types and actions, which a shell's views, an agent's
/// task and the REPL call as any package's (`session.place(resource: …, x: 80, y: 60)`).
///
/// It is the platform's copy of the app ([`platform_package`]), the one [`platform_packages`]
/// hands a window's host as well: one app is one package, so a host that loads the description a
/// shell or a keyboard was compiled against and then describes the platform's apps again holds
/// the session once, rather than two descriptions declaring its types and actions twice.
pub fn session_package() -> Result<PackageMeta, String> {
    platform_package(SESSION_APP)
}

/// The resource each of the session's loose actions is published on, by the action's id.
pub fn session_addresses() -> Result<std::collections::BTreeMap<String, String>, String> {
    crate::catalogue::addresses(SESSION_DESCRIPTION)
}

/// The resource kinds a program reads of Contacts: the workspace's directory, which Mail,
/// Calendar, Messages and a tilolang view read. The book Contacts keeps for its own window is
/// not one of them.
const CONTACTS_DIRECTORY_KIND: &str = "tilo.contacts.identities";

/// Each published resource a view names, by package: the name a view reads it by
/// (`device.sound`), its type there, and the resource the session publishes it as.
const DEVICE_ROOTS: &[(&str, &str, &str)] = &[
    ("sound", "Sound", "sound"),
    ("network", "Network", "network"),
    ("bluetooth", "Bluetooth", "bluetooth"),
    ("battery", "Battery", "power:battery"),
    ("battery_history", "BatteryHistory", "power:history"),
    ("power", "Power", "power"),
    ("displays", "Displays", "session:displays"),
    ("screen", "Screen", "session:screen"),
    ("input_devices", "InputDevices", "session:input-devices"),
    ("keyboard", "Keyboard", "session:keyboard"),
    ("privacy", "Privacy", "session:privacy"),
    ("notifications", "Notifications", "session:notifications"),
    ("osd", "Osd", "session:osd"),
    ("pad_map", "PadMap", "session:pad-map"),
    ("vpn", "Vpn", "vpn"),
    ("night_light", "NightLight", "session:night-light"),
    ("banners", "Banners", "session:banners"),
    ("time", "Time", "session:time"),
    ("input", "Input", "session:input"),
    // Whether this device keeps a process ready so apps open without waiting for one.
    ("spares", "Spares", "session:spares"),
    // The room the shell's bar and dock leave on the display the view draws, measured from what
    // its style laid out, so a widget stands clear of both at any size they are.
    ("room", "Room", "session:room"),
    ("clock", "Clock", "session:clock"),
    ("apps", "Apps", "session:apps"),
    ("windows", "Windows", "session:windows"),
    ("tray", "Tray", "session:tray"),
    ("agents", "Agents", "session:agents"),
    ("folders", "Folders", "session:folders"),
    // The folder a file question's card shows, while the question waits.
    ("browse", "Browse", "desktop:browse"),
    ("live", "Live", "session:live"),
    ("search", "Search", "session:search"),
    ("launchpad", "Launchpad", "session:launchpad"),
    ("wallpaper", "Wallpaper", "session:wallpaper"),
    ("said", "Said", "session:notice"),
    ("overlays", "Overlays", "desktop:overlays"),
    ("power_menu", "PowerMenu", "desktop:power-menu"),
    (
        "display_confirm",
        "DisplayConfirm",
        "desktop:display-confirm",
    ),
    ("power_hold", "PowerHold", "desktop:power-hold"),
    // The lock screen, which only the session's own lock view reads. Its name is not the power
    // action `lock` a menu and an agent run: a reading and an action of one word would be the
    // same name to a view reading `device.<name>`, and the action would take it.
    ("lock_screen", "Lock", "lock"),
    (
        "workspace_settings",
        "WorkspaceSettings",
        "desktop:workspace-settings",
    ),
    ("display_sheet", "DisplaySheet", "desktop:display-sheet"),
    ("dictation_card", "DictationCard", "desktop:dictation"),
    (
        "workspace_directory",
        "WorkspaceDirectory",
        "desktop:workspace-directory",
    ),
    ("invite_sheet", "InviteSheet", "desktop:invite-sheet"),
    ("shortcut_guide", "ShortcutGuide", "desktop:shortcut-guide"),
    ("people", "People", "session:people"),
    ("shares", "Shares", "session:window-share"),
    ("invite", "Invite", "session:invite"),
    ("nearby_send", "NearbySend", "session:nearby-send"),
    ("devices", "Devices", "session:devices"),
    ("continuity", "Continuity", "session:continuity"),
    // The person's Tilo below their workspaces: their workspaces elsewhere and the hosts running
    // theirs, with the plan, what it used and its credit.
    ("yours", "Yours", "session:yours"),
    ("server", "Server", "device:server"),
    ("diagnostics", "Diagnostics", "device:diagnostics"),
    ("speakers", "Speakers", "session:speakers"),
    ("printers", "Printers", "printers"),
    ("users", "Users", "users"),
    ("drives", "Drives", "drives"),
    ("scanners", "Scanners", "scanners"),
    ("storage", "Storage", "storage"),
    ("disk_unlock", "DiskUnlock", "disk-unlock"),
    ("host_info", "HostInfo", "host-info"),
    ("codec_pack", "CodecPack", "codec-pack"),
    ("windows_compat", "WindowsCompat", "windows-compat"),
    ("windows_apps", "WindowsApps", "windows-apps"),
    ("firmware", "Firmware", "firmware"),
    ("containers", "Containers", "containers"),
    ("processes", "Processes", "processes"),
    ("disks", "Disks", "disks"),
    ("firewall", "Firewall", "firewall"),
    ("journal", "Journal", "journal"),
    ("modem", "Modem", "modem"),
    ("tethering", "Tethering", "tethering"),
    // What the machine booted, what update waits, and the zone its clock keeps.
    ("update", "SystemUpdate", "system-update"),
    ("time_zone", "TimeZone", "time-zone"),
    ("quick_settings", "QuickSettings", "session:quick-settings"),
    ("clipboard", "Clipboard", "session:clipboard"),
];
/// The activity's root, the one resource every change and every verb of it is on.
const ACTIVITY_ROOTS: &[(&str, &str, &str)] = &[("history", "Activity", "workspace.activity")];

/// Where the workspace's members are read: everyone in it now, which every host reads through
/// its store, in the workspace it is in ([`crate::host::Host::follow_members`]).
pub const WORKSPACE_MEMBERS: &str = "workspace/members";
/// Where the workspace's content is read: its owners' limits on what members post there, and
/// the content a limit refused, which every host serves its runtime from what it decides by
/// ([`crate::content::Host::give_content`]).
pub const WORKSPACE_CONTENT: &str = "workspace/content";
/// Where the workspace's grants are read: what its apps, people and agents were given beyond
/// their own documents, which the session publishes for the workspaces it shows.
pub const WORKSPACE_ACCESS: &str = "workspace/access";
/// The workspace's roots a view names (`use tilo.workspace as workspace`): its members, its
/// content, the record of its agents and its grants, which the session publishes.
const WORKSPACE_ROOTS: &[(&str, &str, &str)] = &[
    ("members", "Members", WORKSPACE_MEMBERS),
    ("content", "Content", WORKSPACE_CONTENT),
    ("agents", "WorkspaceAgent", "workspace:tilo.workspace.agent"),
    ("access", "Access", WORKSPACE_ACCESS),
];

/// The resource a workspace root is read as, of the type its package reads it as.
fn workspace_resource(doc: &str, ty: &str) -> crate::runtime::ResourceRef {
    crate::runtime::ResourceRef {
        doc: doc.to_owned(),
        item: None,
        ty: format!("{WORKSPACE_APP}#{ty}"),
    }
}

/// The resource the workspace's members are read as, of the type its package reads it as.
#[must_use]
pub fn workspace_members() -> crate::runtime::ResourceRef {
    workspace_resource(WORKSPACE_MEMBERS, "Members")
}

/// The resource the workspace's grants are read as, of the type its package reads it as.
#[must_use]
pub fn workspace_access() -> crate::runtime::ResourceRef {
    workspace_resource(WORKSPACE_ACCESS, "Access")
}

/// The resource the workspace's content is read as, of the type its package reads it as.
#[must_use]
pub fn workspace_content() -> crate::runtime::ResourceRef {
    workspace_resource(WORKSPACE_CONTENT, "Content")
}

/// The MCP server's root, the one resource every grant and every verb of it is on.
const MCP_SERVER_ROOTS: &[(&str, &str, &str)] = &[("server", "Server", "mcp.server")];

/// The model providers' root, the one resource every provider and every verb of them is on.
const MODELS_ROOTS: &[(&str, &str, &str)] = &[("models", "ModelProviders", "models")];
/// The accounts' root, the one resource every account and every verb of them is on.
const ACCOUNTS_ROOTS: &[(&str, &str, &str)] = &[("accounts", "Accounts", "accounts")];
/// The host account's root, the one resource its plan, card, usage and invoices are
/// read from.
const HOST_ACCOUNT_ROOTS: &[(&str, &str, &str)] = &[("account", "HostAccount", "host-account")];
/// The reports' root, every report this computer recorded.
const CRASH_REPORT_ROOTS: &[(&str, &str, &str)] = &[("reports", "CrashReports", "crash-reports")];
const VISION_ROOTS: &[(&str, &str, &str)] = &[
    ("image_model", "ImageModel", "vision:vision.image-model"),
    ("analysis", "Analysis", "vision:vision.analysis"),
];
/// The contacts directory of the workspace, which Contacts keeps and Mail,
/// Calendar, Messages and a tilolang view read: one record every member sees,
/// its actions the ones Contacts publishes (`project-contact`,
/// `confirm-endpoint`, `confirm-account`, and the rest), answered by the
/// session's contacts service.
const CONTACTS_ROOTS: &[(&str, &str, &str)] = &[(
    "directory",
    "Identities",
    "contacts:tilo.contacts.identities",
)];

/// The workspace's backup plans, one record every member reads and its owner and
/// administrators change, answered by the session's backups service.
const BACKUP_PLANS_ROOTS: &[(&str, &str, &str)] =
    &[("plans", "Plans", "backups:tilo.backups.plans")];

/// What the settings provider publishes, as a view reads it: each section's resource with its
/// fields and the verbs it declares, the service's readings (the agent model choice, the
/// providers, the shortcuts table), and where each is published (written by the sections' own
/// test, beside them).
const SECTIONS_SURFACE: &str = include_str!("../../../desktop/settings-sections/published.json");

pub use tilo_actions::remote::settings_resources::DEVICE_KEY;

/// The resource `published` (as a view names it, [`platform_roots`]) on the device `device` (its
/// key in lowercase hex): where the session publishes it there.
#[must_use]
pub fn on_device(published: &str, device: &str) -> String {
    published.replace(DEVICE_KEY, device)
}

/// Where Settings publishes the person's region and formats (the `locale` section), which a
/// device that never chose them still has to read before a session publishes one.
pub const SETTINGS_LOCALE: &str = "settings/locale";

/// What a device that has chosen no region or formats yet reads at [`SETTINGS_LOCALE`]: every
/// field the section's type defaults them to (`tilo_locale::Locale::default()`), so a view that
/// formats a number, a day or a unit lays out rather than trapping on a root no session has
/// published. A literal, because the section's type lives in `tilo-locale`, which pulls the app
/// toolkit into a wasm build of a page; the host's test holds it to the type.
pub const SETTINGS_LOCALE_DEFAULTS: &str = concat!(
    r#"{"currency":"USD","date_format":"Language","time_format":"Language","#,
    r#""measurement":"Metric","number_style":"DecimalPoint","first_day_of_week":"Monday"}"#,
);

/// What the platform root `published` reads before any session publishes it: the new-install
/// defaults of a root whose type has them ([`SETTINGS_LOCALE_DEFAULTS`]), and nothing for every
/// other root, so a view over one lays out as it does on a computer without that resource.
#[must_use]
pub fn platform_root_defaults(published: &str) -> &'static str {
    if published == SETTINGS_LOCALE {
        SETTINGS_LOCALE_DEFAULTS
    } else {
        "{}"
    }
}

/// Each of Settings' resources a view names, read from the sections' surface: its name in a
/// view (`settings.power`), its kind, and where the session publishes it, a device section's
/// address with [`DEVICE_KEY`] where the device's key goes.
fn settings_roots() -> Result<Vec<(String, String, String)>, String> {
    #[derive(Deserialize)]
    struct Root {
        name: String,
        kind: String,
        published: String,
    }
    #[derive(Deserialize)]
    struct File {
        roots: Vec<Root>,
    }
    let file: File = serde_json::from_str(SECTIONS_SURFACE)
        .map_err(|error| format!("the settings sections' surface: {error}"))?;
    Ok(file
        .roots
        .into_iter()
        .map(|root| (root.name, root.kind, root.published))
        .collect())
}

/// One app the platform publishes to programs: what people call it, the resource kinds of its
/// surface a program reads (all of them when empty), the roots a program names of it
/// (`(name, type, published resource)`), and the committed surface files it is read from.
struct Published {
    app: &'static str,
    title: &'static str,
    kinds: &'static [&'static str],
    roots: &'static [(&'static str, &'static str, &'static str)],
    /// The app's own committed surface, and beside it the surface of a service that publishes
    /// some of its resources (the settings service's agent model choice, the image model
    /// service's run): each read the same way, whichever wrote it.
    files: &'static [&'static str],
    /// Its actions keep the ids its file declares (a tilolang package's description), rather
    /// than being named by its app.
    described: bool,
    /// The types whose records a view lists with a query, each with the record of the app its
    /// listing is read from (`{"items": [...]}`); their filters are the defaults of their
    /// fields.
    listed: &'static [(&'static str, &'static str)],
}

/// One view a published package offers other apps, as it is written: the name a caller writes
/// after the package's alias, the file it is declared in, and the declaration itself.
struct ViewSource {
    name: &'static str,
    file: &'static str,
    source: &'static str,
}

/// The views the platform's packages offer other apps to draw, by app, as the declarations they
/// are written in: a template expands where an app calls it, so a package whose resources a
/// session publishes — one this runtime never runs — still offers the views of them that its apps
/// share, without a module of its own.
const VIEWS: &[(&str, &[ViewSource])] = &[(
    DEVICE_APP,
    &[ViewSource {
        name: "device_view",
        file: "crates/desktop/device-surfaces/views/device_view.tl",
        source: include_str!("../../../desktop/device-surfaces/views/device_view.tl"),
    }],
)];

/// The apps the platform publishes to programs, one row each: where an app keeps the surface
/// it publishes, which a program naming it compiles against and the host reads its readings
/// by. `tilolang check` reads these files; a task's host loads the same packages.
// What a workspace's host keeps for a person, as the packages code compiles against
// (`use tilo.vault as vault`, `tilo.accounts`, `tilo.models`): the surfaces
// `tilo-workspace-records` offers, committed beside it and held to that crate's declaration by
// its tests, so a build reads what the host answers and the two cannot drift.
const HOST_KEPT: &[Published] = &[
    Published {
        app: "tilo.vault",
        title: "Vault",
        kinds: &[],
        roots: &[],
        files: &[include_str!(
            "../../../core/workspace-records/vault-package.json"
        )],
        described: false,
        listed: &[],
    },
    Published {
        app: "tilo.accounts",
        title: "Connected accounts",
        kinds: &[],
        roots: ACCOUNTS_ROOTS,
        files: &[include_str!(
            "../../../core/workspace-records/accounts-package.json"
        )],
        described: false,
        listed: &[],
    },
    Published {
        app: "tilo.models",
        title: "Model providers",
        kinds: &[],
        roots: MODELS_ROOTS,
        files: &[include_str!(
            "../../../core/workspace-records/models-package.json"
        )],
        described: false,
        listed: &[],
    },
];

const PUBLISHED: &[Published] = &[
    Published {
        app: DEVICE_APP,
        title: "Device",
        kinds: &[],
        roots: DEVICE_ROOTS,
        files: &[include_str!(
            "../../../desktop/device-surfaces/device-surface.json"
        )],
        described: false,
        listed: &[],
    },
    Published {
        app: SECTIONS_APP,
        title: "Settings",
        kinds: &[],
        // Its roots are the sections' ([`settings_roots`]), and every resource it
        // publishes is one of the sections'.
        roots: &[],
        files: &[SECTIONS_SURFACE],
        described: false,
        listed: &[],
    },
    Published {
        app: ACTIVITY_APP,
        title: "Activity",
        kinds: &[],
        roots: ACTIVITY_ROOTS,
        // What the workspace's activity reads as, beside the session that serves it.
        files: &[include_str!(
            "../../../desktop/session-core/activity-surface.json"
        )],
        described: false,
        listed: &[],
    },
    Published {
        app: MCP_SERVER_APP,
        title: "MCP server",
        kinds: &[],
        roots: MCP_SERVER_ROOTS,
        // What the server lets in reads as, written beside the host that serves it.
        files: &[include_str!(
            "../../../core/tilo-workspace-service/mcp-server-surface.json"
        )],
        described: false,
        listed: &[],
    },
    Published {
        app: HOST_ACCOUNT_APP,
        title: "Hosting account",
        kinds: &[],
        roots: HOST_ACCOUNT_ROOTS,
        // What the person's account with their host reads as, written beside the session
        // that answers it.
        files: &[include_str!(
            "../../../desktop/session/host-account-surface.json"
        )],
        described: false,
        listed: &[],
    },
    Published {
        app: CRASH_REPORTS_APP,
        title: "Crash reports",
        kinds: &[],
        roots: CRASH_REPORT_ROOTS,
        // What this computer's reports read as, written beside the service that keeps them.
        files: &[include_str!(
            "../../../services/crash-reports/crash-reports-surface.json"
        )],
        described: false,
        listed: &[],
    },
    Published {
        app: CONTACTS_APP,
        title: "Contacts",
        kinds: &[CONTACTS_DIRECTORY_KIND],
        roots: CONTACTS_ROOTS,
        files: &[include_str!(
            "../../../core/tilo-contact-directory/surface.json"
        )],
        described: false,
        listed: &[],
    },
    Published {
        app: BACKUP_PLANS_APP,
        title: "Backups",
        kinds: &[],
        roots: BACKUP_PLANS_ROOTS,
        // What the plans read as, written beside the service that keeps them.
        files: &[include_str!(
            "../../../core/tilo-workspace-service/backups-surface.json"
        )],
        described: false,
        listed: &[],
    },
    Published {
        app: VISION_APP,
        title: "Vision",
        kinds: &[],
        roots: VISION_ROOTS,
        files: &[include_str!("../../../services/vision/surface.json")],
        described: false,
        listed: &[],
    },
    Published {
        app: WORKSPACE_APP,
        title: "Workspace",
        kinds: &[],
        roots: WORKSPACE_ROOTS,
        // What a workspace's own actions are, written beside the service that publishes them.
        files: &[include_str!(
            "../../../core/tilo-workspace-service/workspace-surface.json"
        )],
        described: false,
        listed: &[],
    },
    Published {
        app: SESSION_APP,
        title: "Session",
        kinds: &[],
        // The on-screen keyboard as it stands over the focused field: its app reads it as
        // `session.keyboard` (whether it shows, where, and what the field asks of typing) and
        // types into the field through its actions.
        roots: &[("keyboard", "Keyboard", "keyboard")],
        files: &[include_str!("../../../../apps/tl/session/surface.json")],
        described: true,
        listed: &[],
    },
    Published {
        app: ENVIRONMENT_APP,
        title: "Environments",
        kinds: &[],
        // The workspace's environments as a view reads and follows them: one reading, kept
        // current from the records the workspace holds, never a copy of them.
        roots: &[(
            "environments",
            "Environments",
            tilo_action_services::environment_commands::ENVIRONMENTS,
        )],
        files: &[include_str!("../../../core/environment/surface.json")],
        described: true,
        listed: &[],
    },
    // A part of the shell a view draws: the window menu's reading as the view is compiled
    // against it (`use desktop as desktop`), which the shell's own view reads and no app of the
    // workspace declares.
    Published {
        app: DESKTOP_APP,
        title: "Window menu",
        kinds: &[],
        roots: &[],
        files: &[include_str!(
            "../../../desktop/session/window-menu-surface.json"
        )],
        described: false,
        listed: &[],
    },
    Published {
        app: STYLES_APP,
        title: "Styles",
        kinds: &[],
        roots: STYLES_ROOTS,
        // What the styles read as, written beside the type the device publishes them as.
        files: &[include_str!(
            "../../../core/tilo-workspace-service/styles-surface.json"
        )],
        described: false,
        listed: &[],
    },
    Published {
        app: INVOCATIONS_APP,
        title: "Invocations",
        kinds: &[],
        roots: &[],
        // What a workspace's invocations read as, written beside the type they are read from.
        files: &[include_str!(
            "../../../core/actions/src/remote/invocations-surface.json"
        )],
        described: false,
        listed: &[("Invocation", "")],
    },
    Published {
        app: "so.tilo.migrate.engine",
        title: "Migrate engine",
        kinds: &[],
        roots: &[],
        files: &[include_str!(
            "../../../../apps/tl/migrate-engine/surface.json"
        )],
        described: false,
        listed: &[],
    },
];

/// The device's surfaces as the file beside the session holds them: what the shell compiles
/// against and its own test holds to what the session publishes.
///
/// # Errors
///
/// A surface the file holds that does not read.
pub fn device_surfaces() -> Result<Vec<tilo_actions::surface::Surface>, String> {
    surfaces_of(include_str!(
        "../../../desktop/device-surfaces/device-surface.json"
    ))
}

/// The platform's resources a view reads, each as a view names it (`power:battery`,
/// `devices/{device}/settings/power`: the host reads one of the device's settings on its own
/// device, [`on_device`]) and as the view's type names it (`so.tilo.device#Battery`): what the
/// host reads for them. Each package's roots are its own table's, and Settings' are its
/// sections' ([`settings_roots`]), so one package's surface never keeps another's roots from a
/// view.
///
/// # Panics
/// Settings' committed surfaces do not read: a fault of the build itself.
#[must_use]
#[allow(
    clippy::expect_used,
    reason = "the surfaces are committed with the build; one that does not read is the build's fault"
)]
pub fn platform_roots() -> Vec<(String, String)> {
    static ROOTS: std::sync::OnceLock<Vec<(String, String)>> = std::sync::OnceLock::new();
    ROOTS
        .get_or_init(|| {
            let tables = PUBLISHED
                .iter()
                .chain(HOST_KEPT.iter())
                .flat_map(|published| {
                    published.roots.iter().map(move |(_, ty, published_as)| {
                        (
                            (*published_as).to_owned(),
                            format!("{}#{ty}", published.app),
                        )
                    })
                });
            tables
                .chain(settings_types().expect("Settings' committed surfaces read"))
                .collect()
        })
        .clone()
}

/// The type of the platform root published at `published`, when one is ([`platform_roots`]).
#[must_use]
pub fn root_type(published: &str) -> Option<String> {
    platform_roots()
        .into_iter()
        .find_map(|(root, ty)| (root == published).then_some(ty))
}

/// The app the platform root of type `ty` (`<app>#<type>`) is published as: the app whose package
/// types it, but for Settings' sections, which their own surface types ([`SECTIONS_APP`]) and
/// Settings publishes.
#[must_use]
pub fn published_as(ty: &str) -> &str {
    match ty.split_once('#').map_or(ty, |(app, _)| app) {
        SECTIONS_APP => tilo_actions::remote::settings_resources::APP,
        app => app,
    }
}

/// Settings' roots as [`platform_roots`] lists them: where each section is published, and the
/// type its kind reads as.
fn settings_types() -> Result<Vec<(String, String)>, String> {
    let mut surfaces = Vec::new();
    for published in PUBLISHED
        .iter()
        .filter(|published| published.app == SECTIONS_APP)
    {
        for file in published.files {
            surfaces.extend(surfaces_of(file)?);
        }
    }
    let types = crate::catalogue::kind_names_of(&surfaces);
    settings_roots()?
        .into_iter()
        .map(|(_, kind, published)| {
            let ty = types
                .get(&kind)
                .ok_or_else(|| format!("{SECTIONS_APP} publishes no `{kind}` with fields"))?;
            Ok((published, format!("{SECTIONS_APP}#{ty}")))
        })
        .collect()
}

/// The settings section a read names by `field`: where the section is published on this device
/// (with [`DEVICE_KEY`] where the device's key goes, as the sections' surface names it) and the
/// type its kind reads as. A section is named as its kind names it (`settings.power`) or as the
/// sections' surface names it (`power`). `None` when `field` names no section of the document.
#[must_use]
pub fn section_root(field: &str) -> Option<(String, String)> {
    let bare = field.strip_prefix("settings.").unwrap_or(field);
    let published = settings_roots()
        .ok()?
        .into_iter()
        .find(|(name, kind, _)| name == bare || kind == field || kind == bare)?
        .2;
    let ty = settings_types()
        .ok()?
        .into_iter()
        .find(|(at, _)| at == &published)?
        .1;
    Some((published, ty))
}

/// The types whose records a view lists with a query (`query(invocations.Invocation)`), each as
/// the view's type names it (`tilo.invocations#Invocation`), with the app and the record its
/// listing is read from: what the host follows for a view that lists them
/// ([`tilolang_runtime::foreign::listing_of`]).
#[must_use]
pub fn platform_listings() -> Vec<(String, &'static str, &'static str)> {
    PUBLISHED
        .iter()
        .flat_map(|published| {
            published.listed.iter().map(move |(ty, record)| {
                (format!("{}#{ty}", published.app), published.app, *record)
            })
        })
        .collect()
}

/// The listing `ty` (`<app>#<Type>`) is read from, when a view lists its records with a query:
/// the app and its record.
#[must_use]
pub fn listing_of(ty: &str) -> Option<(&'static str, &'static str)> {
    platform_listings()
        .into_iter()
        .find(|(listed, _, _)| listed == ty)
        .map(|(_, app, record)| (app, record))
}

/// The packages of the platform's apps, each read from the surface it publishes, its resources
/// named where the session publishes them.
///
/// The surfaces are this build's own, so they are read once: every build of a package reads
/// them, a development loop included.
pub fn platform_packages() -> Result<Vec<PackageMeta>, String> {
    packages().iter().cloned().collect()
}

/// Whether `app` is one of the platform's packages, read without copying them.
///
/// # Errors
/// A platform surface does not read.
pub fn is_platform_app(app: &str) -> Result<bool, String> {
    packages().iter().try_fold(false, |held, package| {
        Ok(held || package.as_ref().map_err(Clone::clone)?.app == app)
    })
}

/// The packages of the platform's apps among `apps`, each read from the surface it publishes:
/// what a package whose `use`s name them compiles against. An app whose surface does not read
/// stops only a package that names it.
///
/// # Errors
/// A surface of one of `apps` does not read.
pub fn platform_packages_of<'a>(
    apps: impl IntoIterator<Item = &'a str>,
) -> Result<Vec<PackageMeta>, String> {
    let named: std::collections::BTreeSet<&str> = apps.into_iter().collect();
    packages()
        .iter()
        .filter(|package| {
            package
                .as_ref()
                .map_or(true, |package| named.contains(package.app.as_str()))
        })
        .cloned()
        .collect()
}

/// The platform's packages the package written as `source` names with `use`: what it compiles
/// against, a built-in package or a test's alike.
///
/// # Errors
/// A named surface does not read.
pub fn named_platform_packages(source: &str) -> Result<Vec<PackageMeta>, String> {
    let parsed = tilo_failure::ignored!(
        "a source that does not parse names no package here; its compile, which runs next, says why",
        tilolang::parser::parse_module(source).0
    );
    let named: Vec<String> = parsed
        .map(|module| {
            module
                .items
                .into_iter()
                .filter_map(|item| match item {
                    tilolang::ast::Item::Use(used) => Some(used.app),
                    _ => None,
                })
                .collect()
        })
        .unwrap_or_default();
    platform_packages_of(named.iter().map(String::as_str))
}

/// [`named_platform_packages`] of a package of several files: the platform's packages any of
/// its files names with `use`, each once.
///
/// # Errors
/// A named surface does not read.
pub fn named_platform_packages_of(
    source: &tilolang::PackageSource,
) -> Result<Vec<PackageMeta>, String> {
    let mut named: Vec<String> = Vec::new();
    for file in &source.files {
        for app in tilolang::parser::parse_module(&file.text)
            .0
            .into_iter()
            .flat_map(|module| module.items)
            .filter_map(|item| match item {
                tilolang::ast::Item::Use(used) => Some(used.app),
                _ => None,
            })
        {
            if !named.contains(&app) {
                named.push(app);
            }
        }
    }
    platform_packages_of(named.iter().map(String::as_str))
}

/// Each platform app's package, or why its surface does not read, read once for the build.
fn packages() -> &'static [Result<PackageMeta, String>] {
    static PACKAGES: std::sync::OnceLock<Vec<Result<PackageMeta, String>>> =
        std::sync::OnceLock::new();
    PACKAGES.get_or_init(|| {
        let mut packages: Vec<Result<PackageMeta, String>> =
            PUBLISHED.iter().map(package).collect();
        packages.extend(HOST_KEPT.iter().map(package));
        // What the workspace's action registry offers, read and called by code: the one package
        // that is a module of the language as much as an app (`use tilo.actions as actions`).
        packages.push(Ok(tilolang::actions_meta()));
        packages
    })
}

/// The package of the platform's app `app` alone ([`platform_packages`]): what a view that uses
/// only that app compiles against.
///
/// # Errors
/// The platform publishes no app `app`, or its surface does not read.
pub fn platform_package(app: &str) -> Result<PackageMeta, String> {
    if app == tilolang::ACTIONS_APP {
        return Ok(tilolang::actions_meta());
    }
    PUBLISHED
        .iter()
        .chain(HOST_KEPT)
        .find(|published| published.app == app)
        .ok_or_else(|| format!("the platform publishes no app {app}"))
        .and_then(package)
}

/// The package [`Published`] describes: its surfaces, the resources a program reads of them,
/// and the roots a program names.
fn package(published: &Published) -> Result<PackageMeta, String> {
    let mut surfaces = Vec::new();
    for file in published.files {
        surfaces.extend(surfaces_of(file)?);
    }
    if !published.kinds.is_empty() {
        surfaces.retain(|surface| published.kinds.contains(&surface.kind.as_str()));
        let missing: Vec<&str> = published
            .kinds
            .iter()
            .copied()
            .filter(|kind| !surfaces.iter().any(|surface| surface.kind == *kind))
            .collect();
        if !missing.is_empty() {
            return Err(format!(
                "{} publishes no `{}`",
                published.app,
                missing.join("`, `")
            ));
        }
    }
    // The session's own resources are described here, as the runtime loads them
    // ([`session_package`]): its actions keep the ids its surface names them by (`Shell/place`),
    // which is what the code calling them compiles to. An app's directory of the same name
    // (`apps/tl/session`) names them by its app too (`so.tilo.session#Shell/place`), which no
    // call the runtime loads makes; the description here stands first, so a build reads it.
    let mut meta = if published.described {
        let file = published.files.first().copied().unwrap_or_default();
        crate::catalogue::described(published.app, published.title, file)?
    } else {
        package_of(published.app, published.title, &surfaces)
    };
    meta = crate::catalogue::one_action_per_id(meta)?;
    if !published.listed.is_empty() {
        tilolang::search::describe_defaults(&mut meta);
    }
    for (name, ty, published_as) in published.roots {
        let Some(id) = meta
            .types
            .iter()
            .find(|declared| declared.name == *ty)
            .map(|declared| declared.id.clone())
        else {
            return Err(format!("{} publishes no `{ty}`", meta.app));
        };
        meta.named_roots.push(NamedRootMeta {
            name: (*name).to_owned(),
            ty: id,
            published: Some((*published_as).to_owned()),
            device: false,
        });
    }
    if published.app == SECTIONS_APP {
        name_settings(&mut meta, &surfaces)?;
    }
    // The views the app publishes for other apps to draw through it: a template another package's
    // view calls, expanded where it is called, so an app of the device's or a workspace's is drawn
    // with the package's own words, types and actions and needs no module of the package's.
    for (_, views) in VIEWS.iter().filter(|(app, _)| *app == published.app) {
        for view in *views {
            meta.templates.push(tilolang::meta::TemplateMeta {
                name: view.name.to_owned(),
                file: view.file.to_owned(),
                source: view.source.to_owned(),
            });
        }
    }
    Ok(meta)
}

/// Settings' roots, one per section and reading ([`settings_roots`]), each the type its kind
/// reads as. Every field of a section is set by `set-<field>`, so a setting's verb can share its
/// id with one of another package's (Appearance's `set-mode` and the displays' `set-mode`): its
/// actions are named by their app, as a native app's are in a catalogue, so both packages load
/// side by side. The settings take the verb back ([`crate::catalogue::published_verb`]).
fn name_settings(meta: &mut PackageMeta, surfaces: &[Surface]) -> Result<(), String> {
    let types = crate::catalogue::kind_names_of(surfaces);
    for (name, kind, published) in settings_roots()? {
        let ty = types
            .get(&kind)
            .and_then(|ty| meta.types.iter().find(|declared| declared.name == *ty))
            .map(|declared| declared.id.clone())
            .ok_or_else(|| format!("{} publishes no `{kind}` with fields", meta.app))?;
        meta.named_roots.push(NamedRootMeta {
            name,
            ty,
            published: Some(published),
            device: false,
        });
    }
    for action in &mut meta.actions {
        action.id = crate::catalogue::action_id(&meta.app, &action.id);
    }
    Ok(())
}

/// The resources a published description declares, as the compiled form every receiver reads.
fn surfaces_of(file: &str) -> Result<Vec<Surface>, String> {
    parse_surfaces(file)
}

/// Where an app's preferences are published by the settings service: `settings/apps/<app>`.
#[must_use]
pub fn prefs_address(app: &str) -> String {
    format!("settings/apps/{app}")
}

/// The system's settings section that keeps `app`'s settings at [`prefs_address`], when one
/// does: `settings.osk-sources` for the on-screen keyboard. Its resource is that record, so the
/// app declares no preferences of its own there.
#[must_use]
pub fn section_keeping(app: &str) -> Option<String> {
    let at = prefs_address(app);
    settings_roots()
        .ok()?
        .into_iter()
        .find_map(|(_, kind, published)| (published == at).then_some(kind))
}

/// Load the platform packages `uses` names into a host's `runtime`, as descriptions before the bundle that
/// uses them links: what its views read as `device.sound` or `history.history`. The apps loaded
/// are returned, so the caller follows the roots each publishes. A package that does not load is
/// said and left out: the views that read it draw their waiting state.
pub fn load(runtime: &crate::runtime::Runtime, uses: &[String]) -> Vec<String> {
    let Ok(packages) = platform_packages() else {
        tracing::warn!("the platform's packages do not read");
        return Vec::new();
    };
    let mut loaded = Vec::new();
    for meta in packages {
        if !uses.contains(&meta.app) {
            continue;
        }
        let app = meta.app.clone();
        if let Err(error) = runtime.load_foreign(meta) {
            tracing::warn!(%app, %error, "a platform package did not load");
            continue;
        }
        loaded.push(app);
    }
    loaded
}

/// The packages a tilolang package may `use` that are no tilolang package directory: the
/// platform's ([`platform_packages`]: each app in its one table, read from
/// the committed surface beside it or beside the service that publishes its resources) and the
/// native apps among `search` ([`crate::catalogue::native_apps`]). What `tilolang check`, `build`, `describe` and
/// `layout-check` compile against; a native app the platform already provides is the platform's.
pub fn published_packages(search: &[PathBuf]) -> Result<Vec<PackageMeta>, String> {
    published_packages_with(crate::catalogue::native_apps(search)?)
}

/// As [`published_packages`], with native apps already read (a page holds their surfaces as
/// text, not in directories).
pub fn published_packages_with(
    natives: impl IntoIterator<Item = PackageMeta>,
) -> Result<Vec<PackageMeta>, String> {
    let mut out = platform_packages()?;
    for native in natives {
        if !out.iter().any(|meta| meta.app == native.app) {
            out.push(native);
        }
    }
    Ok(out)
}

/// The package in `dir` and the packages it uses, found in `search` (else among `dir`'s siblings),
/// compiled in dependency order against what the platform and the native apps among them publish
/// ([`published_packages`]); and that published metadata.
///
/// # Errors
///
/// The published packages cannot be read, or a package does not compile.
pub fn compile(
    dir: &Path,
    search: &[PathBuf],
    rng: &mut dyn tilolang::ids::Entropy,
) -> Result<(Vec<tilolang::source::BuiltPackage>, Vec<PackageMeta>), tilolang::source::BuildError> {
    compile_for(dir, search, &[], rng)
}

/// [`compile`], where the compile-as pairs say which id a package compiles as: a development
/// build is the device's own app, which is not the id its sources declare.
pub fn compile_for(
    dir: &Path,
    search: &[PathBuf],
    compile_as: &[(String, String)],
    rng: &mut dyn tilolang::ids::Entropy,
) -> Result<(Vec<tilolang::source::BuiltPackage>, Vec<PackageMeta>), tilolang::source::BuildError> {
    let published = published_packages(&tilolang::source::search_of(dir, search))
        .map_err(tilolang::source::BuildError::Read)?;
    let rust = tilolang::source::build_rust(dir, search, &published)?;
    let mut built =
        tilolang::source::compile_package_for(dir, search, &published, compile_as, rng)?;
    tilolang::source::carry_rust(&mut built, &rust)?;
    Ok((built, published))
}

/// [`compile_for`], where `keep` names the files of each package to read: a run that checks one
/// of a package's scenarios reads none of its other scenario files, so the run's inputs are the
/// scenario it checks and the code it stands on.
pub fn compile_where(
    dir: &Path,
    search: &[PathBuf],
    keep: &dyn Fn(&Path, &Path) -> bool,
    rng: &mut dyn tilolang::ids::Entropy,
) -> Result<(Vec<tilolang::source::BuiltPackage>, Vec<PackageMeta>), tilolang::source::BuildError> {
    let published = published_packages(&tilolang::source::search_of(dir, search))
        .map_err(tilolang::source::BuildError::Read)?;
    let built = tilolang::source::compile_package_where(dir, search, &published, &[], rng, keep)?;
    Ok((built, published))
}

#[cfg(test)]
#[allow(
    clippy::unwrap_used,
    clippy::panic,
    reason = "in a test these are the assertion, not a hazard"
)]
mod tests {
    use super::*;

    /// A page with no session behind it seeds the platform's roots from
    /// [`platform_root_defaults`]: nothing for every root that declares no defaults, and the
    /// region and formats section's own new-install defaults, which this holds to the type they
    /// stand for, so the literal a wasm build carries never drifts from the section.
    #[test]
    fn a_new_install_reads_the_settings_defaults_and_nothing_else() {
        let locale: tilo_locale::Locale = serde_json::from_str(SETTINGS_LOCALE_DEFAULTS)
            .expect("the defaults read as the section's type");
        assert_eq!(
            serde_json::to_value(locale).expect("the section writes as JSON"),
            serde_json::to_value(tilo_locale::Locale::default()).expect("its defaults write"),
            "the literal is the section's default, field for field"
        );
        assert_eq!(
            platform_root_defaults(SETTINGS_LOCALE),
            SETTINGS_LOCALE_DEFAULTS
        );
        for (published, _) in platform_roots() {
            if published == SETTINGS_LOCALE {
                continue;
            }
            assert_eq!(
                platform_root_defaults(&published),
                "{}",
                "`{published}` declares no defaults: a device without it reads nothing"
            );
        }
    }

    /// The environment package's surface names exactly the verbs the device answers for a record
    /// (`environment_commands::APP_ACTIONS`, which `ush`'s supervisor applies), beside the two the
    /// workspace's directory answers: `create` and `list`. A verb added to one side alone fails
    /// here, so the package a view compiles against and the device that answers it never
    /// disagree about what a caller may ask.
    #[test]
    fn the_environment_surface_names_the_verbs_the_device_answers() {
        #[derive(Deserialize)]
        struct File {
            resources: Vec<Resource>,
        }
        #[derive(Deserialize)]
        struct Resource {
            verbs: Vec<Verb>,
        }
        #[derive(Deserialize)]
        struct Verb {
            id: String,
        }
        let file: File =
            serde_json::from_str(include_str!("../../../core/environment/surface.json"))
                .expect("the environment surface reads");
        assert_eq!(file.resources.len(), 1, "one resource is the environments");
        let mut published: Vec<&str> = file.resources[0]
            .verbs
            .iter()
            .map(|verb| verb.id.as_str())
            .collect();
        published.sort_unstable();
        let mut asked: Vec<&str> = tilo_action_services::environment_commands::APP_ACTIONS.to_vec();
        asked.extend(["create", "list"]);
        asked.sort_unstable();
        assert_eq!(published, asked);
    }

    /// Every app the platform publishes reads as the package a program compiles against, its
    /// roots the resources the app names: an app whose committed surface stops carrying a root's
    /// kind fails here, with the error every host that reads the platform is given, before a
    /// daemon's first workspace does.
    #[test]
    fn every_published_root_is_a_type_its_surface_publishes() {
        for published in PUBLISHED {
            if let Err(why) = package(published) {
                panic!("{}: {why}", published.app);
            }
        }
    }

    /// Every type a published surface declares is the type the package declares under that
    /// name: a type another reading's type or kind already takes is renamed after its kind
    /// (`<Kind><Name>`), and `device.<Name>` would silently read another record. A new clash
    /// fails here, naming it.
    #[test]
    fn every_device_type_keeps_the_name_its_surface_gives() {
        // The clashes the device already has: the system monitor's own battery and network
        // readings, beside the device's battery and connectivity readings.
        const RENAMED: &[(&str, &str)] = &[("processes", "Battery"), ("processes", "Network")];
        let published = PUBLISHED
            .iter()
            .find(|published| published.app == DEVICE_APP)
            .expect("the device is one of the platform's apps");
        let mut surfaces = Vec::new();
        for file in published.files {
            surfaces.extend(
                surfaces_of(file)
                    .unwrap_or_else(|why| panic!("the device's surface does not read: {why}")),
            );
        }
        let meta = package_of(published.app, published.title, &surfaces);
        // The names a type's fields or cases carry, in the order and spelling the package
        // declares them: nested fields are the type's own and no field of the record.
        let names = |names: &mut dyn Iterator<Item = &str>| -> Vec<String> {
            // A row's `$address` is where its actions are called, not a field code reads;
            // a nested field belongs to the type it names, not to the record.
            let mut names: Vec<String> = names
                .map(|name| name.replace('-', "_"))
                .filter(|name| !name.contains('.') && !name.starts_with('$'))
                .collect();
            names.sort();
            names
        };
        for surface in &surfaces {
            for ty in &surface.types {
                if RENAMED.contains(&(surface.kind.as_str(), ty.name.as_str())) {
                    continue;
                }
                // A resource kind's own type may repeat a named type's name with the same
                // fields (`saved-network` and the network reading's `SavedNetwork`); any type of
                // the name with the fields the surface declares is the one code reads.
                let kept = if ty.is_enum() {
                    let want = names(&mut ty.cases.iter().map(|case| case.name.as_str()));
                    meta.enums.iter().any(|declared| {
                        declared.name == ty.name
                            && names(&mut declared.variants.iter().map(|case| case.name.as_str()))
                                == want
                    })
                } else {
                    let want = names(&mut ty.fields.iter().map(|field| field.name.as_str()));
                    meta.types.iter().any(|declared| {
                        declared.name == ty.name
                            && names(&mut declared.fields.iter().map(|field| field.name.as_str()))
                                == want
                    })
                };
                assert!(
                    kept,
                    "the `{}` reading's `{}` is not the type the device declares as `{}`: another \
                     reading's type of that name takes it, and the catalogue renames one of them \
                     after its kind, so `device.{}` stops reading this one. Give one of them \
                     another name",
                    surface.kind, ty.name, ty.name, ty.name
                );
            }
        }
    }

    /// Code reads the catalogue and calls an action by address: the two verbs and the record
    /// they answer compile against the packages the platform publishes.
    #[test]
    fn the_registry_packages_are_what_code_names() {
        let source = r#"app test.registry "Registry"

use tilo.actions as actions
use tilo.invocations as invocations

type Counter {
    value: Int merge counter
}

root Counter

default view counter for Counter

view counter(c: Counter) {
    text("{c.value}")
}

action look() -> Int {
    let found = actions.catalogue(query: .none, app: .none)
    found.offers.len()
}

action poke(address: Text, arguments: json.Value) -> Text {
    let made = actions.call(address: address, arguments: arguments)
    made.status.label()
}
"#;
        let used = platform_packages_of(["tilo.actions", "tilo.invocations"])
            .expect("the platform's registry packages read");
        let compiled = tilolang::compile_package(source, &tilolang::IdsLock::new(), &used)
            .unwrap_or_else(|diagnostics| {
                panic!("the registry packages compile: {diagnostics:#?}")
            });
        assert!(
            compiled
                .meta
                .uses
                .contains(&tilolang::ACTIONS_APP.to_owned())
        );
    }
}
