//! App scaffolding used by the `tilolang` command. Rendering is deliberately pure, so
//! tests assert every generated line without touching a disk.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::ffi::OsString;
use std::fmt::Write as _;
use std::io::{self, BufRead as _, BufReader, IsTerminal, Write as _};
#[cfg(unix)]
use std::os::unix::process::CommandExt as _;
use std::path::{Path, PathBuf};
use std::process::{Child, Command as ProcessCommand, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::{Duration, Instant, SystemTime};

use anyhow::{Context, Result, bail};
use tilo_files::ChangeKind;
use tilo_files::native::{ChangeWatch, WatchEvent as Event};

pub mod android;
pub mod capability_usage;
pub mod ci;
pub mod contract;
mod dev_reload;
mod font_assets;
pub mod interface_versions;
mod json;
pub mod native_libs;
/// Binding a package to a signed native SDK checks its ELF evidence, a Linux runtime bundle's.
#[cfg(target_os = "linux")]
pub mod native_sdk;
mod pack;
pub mod push;
mod resource_kinds;
mod scaffold_files;
pub mod size;
pub mod sources;
pub mod standalone;
pub mod surface;
pub mod targets;
pub mod tilo;

use scaffold_files::{app_catalog, app_surface, headless_actions};

const APP_AGENT_GUIDE: &str = include_str!("../templates/AGENTS.md");
const STARTER_APP_TEMPLATE: &str = include_str!("../templates/starter.rs");
const STARTER_APP_CATALOG: &str = include_str!("../templates/starter.ftl");
const STARTER_APP_TESTS: &str = include_str!("../templates/tests/starter.rs");
const NATIVE_APP_TESTS: &str = include_str!("../templates/tests/native.rs");

const TL_STARTER_APP: &str = include_str!("../templates/tl/starter/app.tl");
/// The tilolang package that carries its own Rust crate (`tilolang new --rust`).
const TL_RUST_APP: &str = include_str!("../templates/tl/rust/app.tl");
const TL_RUST_APP_ID: &str = "so.tilo.template.rust";
/// What a package's Rust crate compiles to: the target the runtime runs it as.
pub const PACKAGE_RUST_TARGET: &str = "wasm32-unknown-unknown";
const TL_RUST_README: &str = include_str!("../templates/tl/rust/README.md");
const TL_RUST_LIB: &str = include_str!("../templates/tl/rust/rust/src/lib.rs");
const TL_STARTER_README: &str = include_str!("../templates/tl/starter/README.md");
const TL_DOCUMENT_APP: &str = include_str!("../templates/tl/document/app.tl");
const TL_DOCUMENT_README: &str = include_str!("../templates/tl/document/README.md");
const TL_COLLECTION_APP: &str = include_str!("../templates/tl/collection/app.tl");
const TL_COLLECTION_README: &str = include_str!("../templates/tl/collection/README.md");
const TL_GRAPH_APP: &str = include_str!("../templates/tl/graph/app.tl");
const TL_GRAPH_README: &str = include_str!("../templates/tl/graph/README.md");

/// A starting point `tilolang new` scaffolds and the author then owns.
///
/// Templates are few and small: each is the least code that is a correct Tilo app of one shape.
/// Programs that teach one concept are examples (`tilolang examples`), not templates.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Template {
    Starter,
    Document,
    Collection,
    Graph,
}

impl Template {
    /// Every template, in the order `--list-templates` and the prompt show.
    pub const ALL: [Self; 4] = [Self::Starter, Self::Document, Self::Collection, Self::Graph];

    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Starter => "starter",
            Self::Document => "document",
            Self::Collection => "collection",
            Self::Graph => "graph",
        }
    }

    #[must_use]
    pub fn description(self) -> &'static str {
        match self {
            Self::Starter => "One resource, one action, one bound field: the smallest correct app",
            Self::Document => "One collaborative document with a live preview",
            Self::Collection => "A list of items the user adds, edits, checks off and removes",
            Self::Graph => {
                "Two places of one window, a view of its own, and controls bound to the resource"
            }
        }
    }

    /// The id the template's own sources declare, which a created app's replaces.
    #[must_use]
    pub fn app_id(self) -> &'static str {
        match self {
            Self::Starter => "so.tilo.template.starter",
            Self::Document => "so.tilo.template.document",
            Self::Collection => "so.tilo.template.collection",
            Self::Graph => "so.tilo.template.graph",
        }
    }

    /// The tilolang package `tilolang new --template NAME` writes: its sources and the README
    /// that says what it teaches. The ids lock is drawn once the files compile, so a package
    /// never shares a declaration id with another.
    #[must_use]
    pub fn tl_files(self) -> &'static [(&'static str, &'static str)] {
        match self {
            Self::Starter => &[("app.tl", TL_STARTER_APP), ("README.md", TL_STARTER_README)],
            Self::Document => &[
                ("app.tl", TL_DOCUMENT_APP),
                ("README.md", TL_DOCUMENT_README),
            ],
            Self::Collection => &[
                ("app.tl", TL_COLLECTION_APP),
                ("README.md", TL_COLLECTION_README),
            ],
            Self::Graph => &[("app.tl", TL_GRAPH_APP), ("README.md", TL_GRAPH_README)],
        }
    }

    fn surface(self) -> &'static str {
        match self {
            Self::Starter => include_str!("../templates/starter.surface.toml"),
            // A tilolang package's surface is its own sources.
            Self::Document | Self::Collection | Self::Graph => "",
        }
    }

    fn catalog(self) -> &'static str {
        match self {
            Self::Starter => STARTER_APP_CATALOG,
            // A tilolang package keeps its words in its own sources.
            Self::Document | Self::Collection | Self::Graph => "",
        }
    }
}

#[must_use]
pub fn templates_json() -> serde_json::Value {
    Template::ALL
        .iter()
        .map(|template| {
            serde_json::json!({
                "name": template.name(),
                "description": template.description(),
                "default": *template == Template::Starter,
            })
        })
        .collect()
}

/// What a serialized UI graph node's prop must hold, as the component's own
/// `GRAPH_PROPS` declares it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum GraphPropKind {
    /// Any string.
    Text,
    /// A non-empty string naming something the app resolves.
    Path,
}

/// The props a graph component reads, from its code.
#[derive(Debug)]
struct GraphPropsContract {
    props: Vec<(String, GraphPropKind)>,
}

impl GraphPropsContract {
    fn invalid_props(&self, props: &serde_json::Map<String, serde_json::Value>) -> Option<String> {
        self.props.iter().find_map(|(field, kind)| match kind {
            GraphPropKind::Text => (!props.get(field).is_some_and(serde_json::Value::is_string))
                .then(|| format!("requires string prop {field:?}")),
            GraphPropKind::Path => props
                .get(field)
                .and_then(serde_json::Value::as_str)
                .is_none_or(|path| path.trim().is_empty())
                .then(|| format!("requires non-empty string prop {field:?}")),
        })
    }
}

#[derive(Debug)]
pub struct NewAppRequest {
    pub name: Option<String>,
    pub app_id: Option<String>,
    pub title: Option<String>,
    /// `None` prompts in an interactive terminal and defaults to `Starter` for deterministic
    /// non-interactive use.
    pub template: Option<Template>,
    /// Create the one Rust starter crate instead of a tilolang package.
    pub rust: bool,
    /// Create a tilolang package that carries its own Rust crate (`rust: "rust"`): the top rung
    /// of the ladder, on the same app interface as every tilolang package.
    pub carries_rust: bool,
    pub directory: Option<PathBuf>,
    /// `None` discovers `TILO_UI_PATH`, a surrounding checkout, the running executable's checkout, then
    /// the public toolkit.
    pub ui_path: Option<PathBuf>,
    pub sdk_git: Option<String>,
    /// `None` pins the commit this CLI was built from.
    pub sdk_rev: Option<String>,
    /// Builds on the published SDK: `tilo-app` at this version requirement from the registry.
    pub sdk_version: Option<String>,
    pub dry_run: bool,
}

enum SdkRequest {
    Discover,
    Checkout(PathBuf),
    Git {
        url: Option<String>,
        rev: Option<String>,
    },
    Registry(Option<String>),
}

impl NewAppRequest {
    fn sdk_request(&self) -> SdkRequest {
        if self.ui_path.is_none()
            && let Some(version) = &self.sdk_version
        {
            let version = version.trim();
            return SdkRequest::Registry((!version.is_empty()).then(|| version.to_owned()));
        }
        match (&self.ui_path, &self.sdk_git, &self.sdk_rev) {
            (Some(ui), _, _) => SdkRequest::Checkout(ui.clone()),
            (None, None, None) => SdkRequest::Discover,
            (None, url, rev) => SdkRequest::Git {
                url: url.clone(),
                rev: rev.clone(),
            },
        }
    }
}

#[derive(Debug)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each says a distinct thing about what was created: a preview, workspace membership, the Rust starter, and a new repository"
)]
pub struct CreateOutcome {
    pub destination: PathBuf,
    pub package_name: String,
    pub app_id: String,
    pub files: Vec<PathBuf>,
    pub dry_run: bool,
    pub workspace_member: bool,
    pub sdk: Option<standalone::SdkSource>,
    /// The one Rust starter crate rather than a tilolang package.
    pub rust: bool,
    /// Only an app created outside every git work tree gets one.
    pub git_initialized: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub enum AddArtifact {
    Scenario { name: String },
}

#[derive(Debug)]
pub struct AddRequest {
    pub start: PathBuf,
    pub artifact: AddArtifact,
    pub force: bool,
    pub dry_run: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub struct AddOutcome {
    pub app_dir: PathBuf,
    /// Primary artifact followed by any generated source files that changed.
    pub files: Vec<PathBuf>,
    pub updated: Vec<PathBuf>,
    pub dry_run: bool,
    pub next_command: Option<String>,
}

#[derive(Debug)]
pub struct LocaleSyncRequest {
    pub start: PathBuf,
    /// One locale to synchronize, or every non-source catalog when absent.
    pub locale: Option<String>,
    /// Remove entries, attributes, and values no longer present in `en-US`.
    pub prune: bool,
    /// Reset only patterns whose external variable set no longer matches the source.
    pub reset_variables: bool,
    pub dry_run: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub struct LocaleSyncOutcome {
    pub app_dir: PathBuf,
    pub checked: Vec<String>,
    pub files: Vec<PathBuf>,
    /// Contract differences deliberately preserved by the selected options.
    pub unresolved: Vec<String>,
    pub dry_run: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DoctorStatus {
    Pass,
    Warning,
    Fail,
}

#[derive(Debug, PartialEq, Eq)]
pub struct DoctorCheck {
    pub status: DoctorStatus,
    pub label: &'static str,
    pub detail: String,
}

#[derive(Debug)]
pub struct DoctorReport {
    pub app_dir: PathBuf,
    pub checks: Vec<DoctorCheck>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AppTask {
    Run,
    Test,
}

impl AppTask {
    fn cargo_subcommand(self) -> &'static str {
        match self {
            Self::Run => "run",
            Self::Test => "test",
        }
    }
}

/// A fully resolved Cargo invocation for one app: keeping planning separate from execution makes the
/// command testable.
#[derive(Debug, PartialEq, Eq)]
pub struct CargoPlan {
    pub app_dir: PathBuf,
    pub program: OsString,
    pub args: Vec<OsString>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct AppQualityPlan {
    pub format: CargoPlan,
    pub clippy: CargoPlan,
    pub test: CargoPlan,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AppFormatMode {
    #[default]
    Check,
    Apply,
}

#[derive(Debug)]
pub struct ShotRequest {
    pub output: PathBuf,
    pub viewport: Option<(u32, u32)>,
    pub scenario: Option<String>,
    pub forwarded: Vec<OsString>,
}

#[derive(Debug)]
pub struct InspectRequest {
    pub output: PathBuf,
    pub viewport: Option<(u32, u32)>,
    pub actions: Option<PathBuf>,
    pub dump: Option<PathBuf>,
    pub targets: Option<PathBuf>,
    pub audit: bool,
    pub audit_report: Option<PathBuf>,
}

#[derive(Debug)]
pub struct ScenarioRunRequest {
    pub start: PathBuf,
    /// One named file under `tests/scenarios`; absent runs the complete suite.
    pub name: Option<String>,
    pub viewport: Option<(u32, u32)>,
    /// Optional directory for per-case semantic, target, and document JSON. Relative paths are resolved
    /// from the discovered app root.
    pub artifacts: Option<PathBuf>,
    pub audit: bool,
}

#[derive(Debug)]
pub struct ScenarioSuitePlan {
    pub app_dir: PathBuf,
    /// Builds the app once, in the caller's environment: a Cargo wrapper such as a remote builder reads
    /// its own configuration from the XDG directories each case replaces.
    build: CargoPlan,
    /// The binary `build` reports, else the only one it builds.
    bin: Option<String>,
    cases: Vec<ScenarioCasePlan>,
    artifact_dir: Option<PathBuf>,
}

#[derive(Debug)]
struct ScenarioCasePlan {
    name: String,
    source: PathBuf,
    args: Vec<OsString>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct ScenarioSuiteOutcome {
    pub passed: Vec<String>,
    pub failed: Vec<ScenarioFailure>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct ScenarioFailure {
    pub name: String,
    pub source: PathBuf,
    pub detail: String,
}

#[derive(Debug)]
pub struct DevRequest {
    pub forwarded: Vec<OsString>,
    pub watch_ui: bool,
    pub debounce: Duration,
    pub timings: bool,
    /// Cargo profile every build of the app uses; `None` is Cargo's `dev`.
    pub profile: Option<String>,
}

impl DevRequest {
    fn profile(&self) -> Option<&str> {
        self.profile.as_deref()
    }
}

/// The profile `tilolang dev --release` picks: release optimisation without LTO, the profile thin Tilo
/// builds ship with. It links the toolkit dynamically, so the app still reloads in place.
pub const DEV_RELEASE_PROFILE: &str = "thin-app";

/// Quiet period `tilolang dev` waits after a save before it builds.
pub const DEV_DEBOUNCE_MS: u64 = 30;

pub use dev_reload::run_as_build_tool_if_requested;

#[derive(Debug)]
pub struct PackageRequest {
    /// Independently selected signed native SDK; never an authored runtime override.
    #[cfg(target_os = "linux")]
    pub sdk: Option<native_sdk::SdkSelection>,
    pub output: Option<PathBuf>,
    pub identity: Option<PathBuf>,
    /// `None` picks `thin-app` for a thin build and `release` for a static one.
    pub profile: Option<String>,
    /// Link everything into the binary instead of against the toolkit and `libstd` the OS ships. Static
    /// binaries are several times the size limit.
    pub static_link: bool,
    pub target: Option<String>,
    pub platform: PackagePlatform,
    /// `None` builds for the host architecture.
    pub arch: Option<PackageArch>,
    pub features: Vec<String>,
    pub no_default_features: bool,
    pub force: bool,
    /// A folder of the signed `.tapp`s the app carries, each named by its package root: a phone's
    /// APK packs them so its store can install them at first start. Nothing else packs them here.
    pub carried_apps: Option<PathBuf>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, clap::ValueEnum)]
pub enum PackagePlatform {
    /// A thin Tilo OS app, linked against the toolkit the OS ships.
    #[default]
    Tilo,
    Linux,
    Windows,
    Macos,
    Android,
}

impl PackagePlatform {
    /// Every platform, in the order `check --platform all` visits them.
    pub const ALL: [Self; 5] = [
        Self::Tilo,
        Self::Linux,
        Self::Windows,
        Self::Macos,
        Self::Android,
    ];

    #[must_use]
    pub const fn cli_name(self) -> &'static str {
        match self {
            Self::Tilo => "tilo",
            Self::Linux => "linux",
            Self::Windows => "windows",
            Self::Macos => "macos",
            Self::Android => "android",
        }
    }

    /// Refuses a build this machine cannot execute: one for another operating system, or for another
    /// architecture.
    pub fn ensure_runs_here(self, arch: Option<PackageArch>) -> Result<()> {
        let os = match self {
            Self::Android => bail!(
                "an android build runs on a device or an emulator, not here; \
                 `tilolang run --platform android` installs it on one"
            ),
            Self::Tilo | Self::Linux => "linux",
            Self::Windows => "windows",
            Self::Macos => "macos",
        };
        let name = self.cli_name();
        if std::env::consts::OS != os {
            bail!(
                "a {name} build does not run on {}; build it with \
                 `tilolang build --platform {name}` and run it on {os}",
                std::env::consts::OS
            );
        }
        if let Some(arch) = arch
            && Some(arch) != PackageArch::host()
        {
            bail!(
                "this machine is {}, so it cannot run an {} build; build it with \
                 `tilolang build --platform {name} --arch {}` and run it there",
                std::env::consts::ARCH,
                arch.as_str(),
                arch.as_str()
            );
        }
        Ok(())
    }

    #[must_use]
    pub const fn registry_name(self) -> &'static str {
        match self {
            Self::Tilo => registry_types::TILO_OS_PLATFORM,
            Self::Linux => registry_types::LINUX_PLATFORM,
            Self::Windows => registry_types::WINDOWS_PLATFORM,
            Self::Macos => registry_types::MACOS_PLATFORM,
            Self::Android => registry_types::ANDROID_PLATFORM,
        }
    }

    #[must_use]
    pub fn triple(self, arch: PackageArch) -> String {
        let arch = arch.as_str();
        match self {
            Self::Tilo | Self::Linux => format!("{arch}-unknown-linux-gnu"),
            Self::Windows => format!("{arch}-pc-windows-msvc"),
            Self::Macos => format!("{arch}-apple-darwin"),
            Self::Android => format!("{arch}-linux-android"),
        }
    }

    const fn executable_suffix(self) -> &'static str {
        match self {
            Self::Windows => ".exe",
            Self::Tilo | Self::Linux | Self::Macos | Self::Android => "",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PackageArch {
    X86_64,
    Aarch64,
}

impl PackageArch {
    pub const ALL: [Self; 2] = [Self::Aarch64, Self::X86_64];

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::X86_64 => "x86_64",
            Self::Aarch64 => "aarch64",
        }
    }

    #[must_use]
    pub fn host() -> Option<Self> {
        match std::env::consts::ARCH {
            "x86_64" => Some(Self::X86_64),
            "aarch64" => Some(Self::Aarch64),
            _ => None,
        }
    }

    #[must_use]
    pub fn of_triple(triple: &str) -> Option<Self> {
        match triple.split('-').next()? {
            "x86_64" => Some(Self::X86_64),
            "aarch64" => Some(Self::Aarch64),
            _ => None,
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct PackageOutcome {
    pub output: PathBuf,
    pub entrypoints: Vec<PathBuf>,
    pub size: size::SizeReport,
}

const COMPONENT_REGISTRY_HEADER: &str = "// @generated by tilolang; Rust component registry.\n";
const COMPONENT_ENTRY_PREFIX: &str = "// tilolang:component=";
const GRAPH_COMPONENT_ENTRY_PREFIX: &str = "// tilolang:graph-component=";

struct PendingWrite {
    path: PathBuf,
    source: String,
    description: &'static str,
}

/// Adds one conventional app artifact and any required generated wiring.
pub fn add_app_artifact(request: AddRequest) -> Result<AddOutcome> {
    let app_dir = resolve_app_dir(&request.start)?;
    if !app_dir.join("tilo-app.toml").is_file() {
        bail!(
            "{} is not a Tilo app (missing tilo-app.toml)",
            app_dir.display()
        );
    }

    let AddArtifact::Scenario { name } = request.artifact;
    validate_artifact_name(&name)?;
    let relative = PathBuf::from("tests")
        .join("scenarios")
        .join(format!("{name}.json"));
    let path = app_dir.join(&relative);
    protect_destination(&path, request.force)?;
    let writes = vec![PendingWrite {
        path,
        source: "[]\n".to_owned(),
        description: "headless scenario",
    }];
    let next_command = Some(format!("tilolang scenario run {name}"));
    let updated = writes
        .iter()
        .filter(|write| write.path.exists())
        .map(|write| write.path.clone())
        .collect();
    if !request.dry_run {
        write_batch(&writes)?;
    }
    Ok(AddOutcome {
        app_dir,
        files: writes.into_iter().map(|write| write.path).collect(),
        updated,
        dry_run: request.dry_run,
        next_command,
    })
}

const LOCALE_REGISTRY_HEADER: &str = "// @generated by tilolang; locale registry.\n";
const GENERATED_LOCALE_SETUP: &str = "pub mod locales;";

/// Synchronizes catalog structure with `locales/en-US.ftl` without replacing translated values.
pub fn sync_locale_catalogs(request: &LocaleSyncRequest) -> Result<LocaleSyncOutcome> {
    let app_dir = resolve_app_dir(&request.start)?;
    if !app_dir.join("tilo-app.toml").is_file() {
        bail!(
            "{} is not a Tilo app (missing tilo-app.toml)",
            app_dir.display()
        );
    }
    if let Some(locale) = request.locale.as_deref() {
        validate_locale(locale)?;
        if locale.eq_ignore_ascii_case("en-US") {
            bail!("en-US is the source catalog and cannot be synchronized to itself");
        }
    }

    let source_path = app_dir.join("locales/en-US.ftl");
    let source_text = std::fs::read_to_string(&source_path)
        .with_context(|| format!("reading source catalog {}", source_path.display()))?;
    let source_resource = parse_editable_fluent(&source_text, &source_path)?;
    let source_contract = parse_fluent_catalog(&source_text)
        .with_context(|| format!("validating source catalog {}", source_path.display()))?;

    let mut targets = if let Some(locale) = request.locale.as_deref() {
        let path = app_dir.join("locales").join(format!("{locale}.ftl"));
        if !path.is_file() {
            bail!(
                "translation catalog {} does not exist; write `locales/{locale}.ftl` and register it in `src/locales.rs`",
                path.display()
            );
        }
        vec![(locale.to_owned(), path)]
    } else {
        files_with_extension(&app_dir.join("locales"), "ftl")
            .map_err(anyhow::Error::msg)?
            .into_iter()
            .filter_map(|path| {
                let locale = path
                    .file_stem()
                    .and_then(std::ffi::OsStr::to_str)?
                    .to_owned();
                (locale != "en-US").then_some((locale, path))
            })
            .collect()
    };
    targets.sort_by(|left, right| left.0.cmp(&right.0));

    let mut writes = Vec::new();
    let mut checked = Vec::new();
    let mut unresolved = Vec::new();
    for (locale, path) in targets {
        validate_locale(&locale).with_context(|| format!("catalog filename for {locale:?}"))?;
        let original = std::fs::read_to_string(&path)
            .with_context(|| format!("reading translation catalog {}", path.display()))?;
        let mut translation = parse_editable_fluent(&original, &path)?;
        let changed = synchronize_fluent_resource(
            &source_resource,
            &mut translation,
            request.prune,
            request.reset_variables,
        );
        let synchronized = if changed {
            fluent_syntax::serializer::serialize(&translation)
        } else {
            original
        };
        let synchronized_contract = parse_fluent_catalog(&synchronized)
            .with_context(|| format!("validating synchronized catalog {}", path.display()))?;
        unresolved.extend(
            fluent_contract_drift(&source_contract, &synchronized_contract)
                .into_iter()
                .map(|difference| format!("{locale}: {difference}")),
        );
        checked.push(locale);
        if changed {
            writes.push(PendingWrite {
                path,
                source: synchronized,
                description: "synchronized locale catalog",
            });
        }
    }
    if !request.dry_run {
        write_batch(&writes)?;
    }
    Ok(LocaleSyncOutcome {
        app_dir,
        checked,
        files: writes.into_iter().map(|write| write.path).collect(),
        unresolved,
        dry_run: request.dry_run,
    })
}

fn parse_editable_fluent(
    source: &str,
    path: &Path,
) -> Result<fluent_syntax::ast::Resource<String>> {
    fluent_syntax::parser::parse(source.to_owned()).map_err(|(_, errors)| {
        anyhow::anyhow!("parsing Fluent catalog {}: {errors:?}", path.display())
    })
}

fn synchronize_fluent_resource(
    source: &fluent_syntax::ast::Resource<String>,
    translation: &mut fluent_syntax::ast::Resource<String>,
    prune: bool,
    reset_variables: bool,
) -> bool {
    let mut changed = false;
    for source_entry in &source.body {
        let Some(source_id) = editable_fluent_entry_id(source_entry) else {
            continue;
        };
        if let Some(target_entry) = translation
            .body
            .iter_mut()
            .find(|entry| editable_fluent_entry_id(entry).as_deref() == Some(&source_id))
        {
            changed |= synchronize_fluent_entry(source_entry, target_entry, prune, reset_variables);
        } else {
            translation.body.push(source_entry.clone());
            changed = true;
        }
    }
    if prune {
        let source_ids: BTreeSet<_> = source
            .body
            .iter()
            .filter_map(editable_fluent_entry_id)
            .collect();
        let before = translation.body.len();
        translation.body.retain(|entry| {
            editable_fluent_entry_id(entry).is_none_or(|id| source_ids.contains(&id))
        });
        changed |= translation.body.len() != before;
    }
    changed
}

fn editable_fluent_entry_id(entry: &fluent_syntax::ast::Entry<String>) -> Option<String> {
    use fluent_syntax::ast::Entry;

    match entry {
        Entry::Message(message) => Some(message.id.name.clone()),
        Entry::Term(term) => Some(format!("-{}", term.id.name)),
        Entry::Comment(_)
        | Entry::GroupComment(_)
        | Entry::ResourceComment(_)
        | Entry::Junk { .. } => None,
    }
}

fn synchronize_fluent_entry(
    source: &fluent_syntax::ast::Entry<String>,
    translation: &mut fluent_syntax::ast::Entry<String>,
    prune: bool,
    reset_variables: bool,
) -> bool {
    use fluent_syntax::ast::Entry;

    match (source, translation) {
        (Entry::Message(source), Entry::Message(translation)) => {
            let mut changed = synchronize_fluent_value(
                source.value.as_ref(),
                &mut translation.value,
                prune,
                reset_variables,
            );
            changed |= synchronize_fluent_attributes(
                &source.attributes,
                &mut translation.attributes,
                prune,
                reset_variables,
            );
            changed
        }
        (Entry::Term(source), Entry::Term(translation)) => {
            let changed = reset_variables
                && fluent_pattern_variables(&source.value)
                    != fluent_pattern_variables(&translation.value);
            if changed {
                translation.value = source.value.clone();
            }
            changed
                | synchronize_fluent_attributes(
                    &source.attributes,
                    &mut translation.attributes,
                    prune,
                    reset_variables,
                )
        }
        _ => false,
    }
}

fn synchronize_fluent_value(
    source: Option<&fluent_syntax::ast::Pattern<String>>,
    translation: &mut Option<fluent_syntax::ast::Pattern<String>>,
    prune: bool,
    reset_variables: bool,
) -> bool {
    match (source, translation.as_mut()) {
        (Some(source), None) => {
            *translation = Some(source.clone());
            true
        }
        (None, Some(_)) if prune => {
            *translation = None;
            true
        }
        (Some(source), Some(translation))
            if reset_variables
                && fluent_pattern_variables(source) != fluent_pattern_variables(translation) =>
        {
            *translation = source.clone();
            true
        }
        _ => false,
    }
}

fn synchronize_fluent_attributes(
    source: &[fluent_syntax::ast::Attribute<String>],
    translation: &mut Vec<fluent_syntax::ast::Attribute<String>>,
    prune: bool,
    reset_variables: bool,
) -> bool {
    let mut changed = false;
    for source_attribute in source {
        if let Some(target_attribute) = translation
            .iter_mut()
            .find(|attribute| attribute.id.name == source_attribute.id.name)
        {
            if reset_variables
                && fluent_pattern_variables(&source_attribute.value)
                    != fluent_pattern_variables(&target_attribute.value)
            {
                target_attribute.value = source_attribute.value.clone();
                changed = true;
            }
        } else {
            translation.push(source_attribute.clone());
            changed = true;
        }
    }
    if prune {
        let source_ids: BTreeSet<_> = source
            .iter()
            .map(|attribute| attribute.id.name.as_str())
            .collect();
        let before = translation.len();
        translation.retain(|attribute| source_ids.contains(attribute.id.name.as_str()));
        changed |= translation.len() != before;
    }
    changed
}

fn parse_locale_registry(source: &str) -> Result<Vec<String>> {
    if !source.starts_with(LOCALE_REGISTRY_HEADER) {
        bail!("missing generated locale-registry header");
    }
    let file = syn::parse_file(source).context("generated locale registry is not valid Rust")?;
    let declaration = file
        .items
        .into_iter()
        .find_map(|item| match item {
            syn::Item::Macro(item)
                if item
                    .mac
                    .path
                    .segments
                    .last()
                    .is_some_and(|segment| segment.ident == "embedded_catalog") =>
            {
                Some(item.mac.tokens)
            }
            _ => None,
        })
        .context("the locale registry declares no `ui::embedded_catalog!`")?;
    let mut literals = Vec::new();
    string_literals(declaration, &mut literals);
    let mut locales: Vec<String> = Vec::new();
    for literal in literals {
        let locale = literal.trim_matches('"');
        validate_locale(locale)?;
        if let Some(existing) = locales
            .iter()
            .find(|existing| existing.eq_ignore_ascii_case(locale))
        {
            bail!("locale {locale:?} duplicates registered locale {existing:?}");
        }
        locales.push(locale.to_owned());
    }
    Ok(locales)
}

/// Every string literal in `tokens`, groups descended into.
fn string_literals(tokens: proc_macro2::TokenStream, out: &mut Vec<String>) {
    for token in tokens {
        match token {
            proc_macro2::TokenTree::Literal(literal) => out.push(literal.to_string()),
            proc_macro2::TokenTree::Group(group) => string_literals(group.stream(), out),
            _ => {}
        }
    }
}

/// The messages, not terms, of a source catalog, in catalog order of ids.
pub(crate) fn catalog_message_ids(contract: &FluentCatalogContract) -> Vec<String> {
    contract
        .entries
        .keys()
        .filter(|id| !id.starts_with('-'))
        .cloned()
        .collect()
}

fn catalog_declaration(locales: &[String]) -> String {
    format!(
        "ui::embedded_catalog!(pub static CATALOG, [{}]);",
        locales
            .iter()
            .map(|locale| format!("{locale:?}"))
            .collect::<Vec<_>>()
            .join(", ")
    )
}

fn locale_registry(locales: &[String]) -> String {
    let mut source = String::from(LOCALE_REGISTRY_HEADER);
    source.push_str("// Edit Fluent catalogs under locales/; tilolang maintains this registry.\n");
    let _ = writeln!(source, "\n{}", catalog_declaration(locales));
    source
}

fn write_batch(writes: &[PendingWrite]) -> Result<()> {
    write_batch_with(writes, |write| {
        tilo_files::native::atomic::write_creating_parent_preserving_mode(
            &write.path,
            write.source.as_bytes(),
        )
        .with_context(|| format!("publishing {} {}", write.description, write.path.display()))
    })
}

fn write_batch_with(
    writes: &[PendingWrite],
    mut publish: impl FnMut(&PendingWrite) -> Result<()>,
) -> Result<()> {
    let originals = writes
        .iter()
        .map(|write| {
            std::fs::read(&write.path)
                .map(Some)
                .or_else(|error| {
                    (error.kind() == io::ErrorKind::NotFound)
                        .then_some(None)
                        .ok_or(error)
                })
                .with_context(|| format!("reading {} before generation", write.path.display()))
        })
        .collect::<Result<Vec<_>>>()?;

    for (index, write) in writes.iter().enumerate() {
        if let Err(error) = publish(write) {
            let mut rollback_failures = Vec::new();
            for (restore, original) in writes
                .iter()
                .zip(&originals)
                .take(index.saturating_add(1))
                .rev()
            {
                let result = match original {
                    Some(source) => {
                        tilo_files::native::atomic::write_creating_parent_preserving_mode(
                            &restore.path,
                            source,
                        )
                        .with_context(|| {
                            format!("publishing generator rollback {}", restore.path.display())
                        })
                    }
                    None if restore.path.exists() => std::fs::remove_file(&restore.path)
                        .with_context(|| format!("removing new {}", restore.path.display())),
                    None => Ok(()),
                };
                if let Err(rollback) = result {
                    rollback_failures.push(format!("{}: {rollback:#}", restore.path.display()));
                }
            }
            if rollback_failures.is_empty() {
                return Err(error)
                    .context("publishing generated files; earlier writes rolled back");
            }
            bail!(
                "{error:#}; rollback was incomplete: {}",
                rollback_failures.join("; ")
            );
        }
    }
    Ok(())
}

fn protect_destination(path: &Path, force: bool) -> Result<()> {
    if path.exists() && !force {
        bail!(
            "{} already exists; pass --force to replace it",
            path.display()
        );
    }
    Ok(())
}

/// `source` as rustfmt lays it out. Formatting only tidies generated code, so a computer
/// without rustfmt (no Rust toolchain yet, or one without its rustfmt component) gets it as
/// generated, unless `RUSTFMT` names a formatter, which then has to run.
fn rustfmt_source(source: &str, path: &Path) -> Result<String> {
    let named = std::env::var_os("RUSTFMT");
    let rustfmt = named.clone().unwrap_or_else(|| OsString::from("rustfmt"));
    let spawned = ProcessCommand::new(&rustfmt)
        .args(["--emit", "stdout", "--edition", "2024"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn();
    let mut child = match spawned {
        Err(error) if named.is_none() && error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(source.to_owned());
        }
        spawned => spawned.with_context(|| {
            format!(
                "starting rustfmt for generated Rust {}; install the rustfmt component or set RUSTFMT",
                path.display()
            )
        })?,
    };
    child
        .stdin
        .take()
        .context("opening rustfmt input")?
        .write_all(source.as_bytes())
        .with_context(|| format!("sending generated Rust {} to rustfmt", path.display()))?;
    let output = child
        .wait_with_output()
        .with_context(|| format!("waiting for rustfmt on {}", path.display()))?;
    if !output.status.success() {
        let detail = String::from_utf8_lossy(&output.stderr);
        // rustup answers for a toolchain that lacks the rustfmt component as if rustfmt ran.
        if named.is_none() && detail.contains("'rustfmt' is not installed") {
            return Ok(source.to_owned());
        }
        bail!(
            "rustfmt rejected generated Rust {}: {}",
            path.display(),
            detail.trim()
        );
    }
    String::from_utf8(output.stdout)
        .with_context(|| format!("rustfmt returned non-UTF-8 output for {}", path.display()))
}

fn parse_component_registry(source: &str) -> Result<Vec<String>> {
    if !source.starts_with(COMPONENT_REGISTRY_HEADER) {
        bail!("missing generated component-registry header");
    }
    let mut names = Vec::new();
    for line in source.lines() {
        if let Some(name) = line.strip_prefix(COMPONENT_ENTRY_PREFIX) {
            validate_component_name(name)?;
            if names.iter().any(|existing| existing == name) {
                bail!("component {name:?} is registered more than once");
            }
            names.push(name.to_owned());
        }
    }
    Ok(names)
}

fn parse_graph_component_registry(source: &str, components: &[String]) -> Result<BTreeSet<String>> {
    let mut names = BTreeSet::new();
    for line in source.lines() {
        if let Some(name) = line.strip_prefix(GRAPH_COMPONENT_ENTRY_PREFIX) {
            validate_component_name(name)?;
            if !components.iter().any(|component| component == name) {
                bail!("graph component {name:?} is not in the component registry");
            }
            if !names.insert(name.to_owned()) {
                bail!("graph component {name:?} is registered more than once");
            }
        }
    }
    Ok(names)
}

fn component_rust_names(name: &str) -> Result<(String, String)> {
    validate_component_name(name)?;
    let module_name = name.replace('-', "_");
    syn::parse_str::<syn::Ident>(&module_name)
        .with_context(|| format!("component name {name:?} is not a usable Rust module name"))?;
    let type_name = title_from_name(name).replace(' ', "");
    syn::parse_str::<syn::Ident>(&type_name)
        .with_context(|| format!("component name {name:?} is not a usable Rust type name"))?;
    Ok((module_name, type_name))
}

fn validate_artifact_name(name: &str) -> Result<()> {
    validate_package_name(name).map_err(|_| {
        anyhow::anyhow!(
            "invalid artifact name {name:?}; use lowercase ASCII letters, digits, and single hyphens"
        )
    })
}

fn validate_component_name(name: &str) -> Result<()> {
    validate_artifact_name(name)?;
    let module_name = name.replace('-', "_");
    syn::parse_str::<syn::Ident>(&module_name).map_err(|_| {
        anyhow::anyhow!(
            "invalid component name {name:?}; choose a kebab-case name that is also a Rust identifier"
        )
    })?;
    Ok(())
}

fn validate_locale(locale: &str) -> Result<()> {
    let mut parts = locale.split('-');
    let language = parts.next().unwrap_or_default();
    let rest: Vec<_> = parts.collect();
    let valid_language =
        (2..=8).contains(&language.len()) && language.bytes().all(|byte| byte.is_ascii_lowercase());
    let valid_rest = rest.iter().all(|part| {
        !part.is_empty() && part.len() <= 8 && part.bytes().all(|byte| byte.is_ascii_alphanumeric())
    });
    if !valid_language || !valid_rest || locale.ends_with('-') {
        bail!(
            "invalid locale {locale:?}; use a BCP-47-style tag such as `de`, `en-GB`, or `zh-Hant-TW`"
        );
    }
    Ok(())
}

fn shell_display_path(path: &Path) -> String {
    let rendered = path.to_string_lossy();
    if rendered
        .bytes()
        .all(|byte| byte.is_ascii_alphanumeric() || b"/_-.".contains(&byte))
    {
        rendered.into_owned()
    } else {
        format!("'{}'", rendered.replace('\'', "'\\''"))
    }
}

/// Why `program` did not start for `doing`. A missing `cargo` means this computer has no Rust
/// toolchain, which a Rust app is checked and built with, so the error says how to install it.
pub(crate) fn not_started(
    program: &std::ffi::OsStr,
    doing: impl std::fmt::Display,
    error: io::Error,
) -> anyhow::Error {
    let named = Path::new(program).file_stem();
    if error.kind() == io::ErrorKind::NotFound && named == Some(std::ffi::OsStr::new("cargo")) {
        return anyhow::anyhow!(
            "{doing}: Rust isn't installed (no `cargo` on PATH). A Rust app needs Rust to check \
             and build it: install it with rustup (https://rustup.rs), then run this again"
        );
    }
    anyhow::Error::new(error).context(format!("starting {doing}"))
}

impl CargoPlan {
    pub fn execute(&self) -> Result<()> {
        let mut command = ProcessCommand::new(&self.program);
        command.args(&self.args).current_dir(&self.app_dir);
        attach_surface_env(&mut command, &self.app_dir);
        let status = command
            .status()
            .map_err(|error| not_started(&self.program, self.program.to_string_lossy(), error))?;
        if !status.success() {
            bail!(
                "{} {} failed with {status}",
                self.program.to_string_lossy(),
                self.args
                    .first()
                    .map_or_else(|| "command".into(), |arg| arg.to_string_lossy())
            );
        }
        Ok(())
    }
}

impl DoctorReport {
    #[must_use]
    pub fn is_ready(&self) -> bool {
        !self
            .checks
            .iter()
            .any(|check| check.status == DoctorStatus::Fail)
    }

    #[must_use]
    pub fn summary(&self) -> String {
        let mut output = format!("Tilo app: {}\n", self.app_dir.display());
        for check in &self.checks {
            let mark = match check.status {
                DoctorStatus::Pass => "✓",
                DoctorStatus::Warning => "!",
                DoctorStatus::Fail => "✗",
            };
            let _ = writeln!(output, "  {mark} {}: {}", check.label, check.detail);
        }
        output.push_str(if self.is_ready() {
            "\nReady for `tilolang run`."
        } else {
            "\nNot ready; fix the failed checks above."
        });
        output
    }
}

/// Inspect an app's source and package wiring without compiling it.
///
/// `start` may be the app directory or any descendant. All expected app problems are accumulated in the
/// report so one run can fix more than one issue; only filesystem access failures are returned as
/// `Err`.
pub fn doctor_app(start: &Path) -> Result<DoctorReport> {
    Ok(doctor_resolved_app(resolve_app_dir(start)?))
}

fn doctor_resolved_app(app_dir: PathBuf) -> DoctorReport {
    doctor_app_with_entry(app_dir, Entry::Program)
}

/// How a platform starts the app: a desktop runs its program (`src/main.rs`), and Android loads
/// its library, whose entry `android::check_library_entry` reads.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Entry {
    Program,
    Library,
}

pub(crate) fn doctor_app_with_entry(app_dir: PathBuf, entry: Entry) -> DoctorReport {
    let mut checks = Vec::new();
    let package_name = check_cargo_manifest(&app_dir, &mut checks);
    let manifest = check_package_manifest(&app_dir, &mut checks);
    if let Some(manifest) = &manifest {
        interface_versions::check(manifest, &mut checks);
    }
    let package_id = manifest
        .as_ref()
        .map(|manifest| manifest.package.id.clone());

    check_app_root(&app_dir, &mut checks);
    if entry == Entry::Program {
        check_source_file(
            &app_dir,
            "src/main.rs",
            "launch lifecycle",
            &[
                "ui::main!",
                "framework::run::<",
                "framework::launch_spec::<",
            ],
            &mut checks,
        );
    }
    let draws_nothing = manifest
        .as_ref()
        .and_then(|manifest| manifest.entrypoint.as_ref())
        .is_some_and(|entrypoint| entrypoint.r#type == tilo_app_package::EntrypointType::Cli);
    if draws_nothing {
        // A CLI-only app is never handed a surface, so it has no controls to publish; it may still
        // consume other apps' actions.
        checks.push(DoctorCheck {
            status: DoctorStatus::Pass,
            label: "resource/action surface",
            detail: "CLI entrypoint draws no controls, so there is no surface to publish"
                .to_owned(),
        });
    } else {
        check_resource_action_surface(&app_dir, &mut checks);
    }
    check_ui_graph_artifacts(&app_dir, &mut checks);
    check_locale_artifacts(&app_dir, &mut checks);
    check_headless_scenarios(&app_dir, &mut checks);

    if let (Some(name), Some(id)) = (package_name, package_id) {
        checks.push(DoctorCheck {
            status: DoctorStatus::Pass,
            label: "identity",
            detail: format!("Cargo package {name} → app id {id}"),
        });
    }

    DoctorReport { app_dir, checks }
}

fn rust_sources(
    root: &Path,
    dir: &Path,
    sources: &mut Vec<(PathBuf, String)>,
) -> std::io::Result<()> {
    let mut entries = std::fs::read_dir(dir)?
        .map(|entry| entry.map(|entry| entry.path()))
        .collect::<std::io::Result<Vec<_>>>()?;
    entries.sort();
    for path in entries {
        if path.is_dir() {
            rust_sources(root, &path, sources)?;
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            let text = std::fs::read_to_string(&path)?;
            let relative = path.strip_prefix(root).unwrap_or(&path).to_path_buf();
            sources.push((relative, text));
        }
    }
    Ok(())
}

/// Where an app's sources use the app framework, read from the parsed items rather than their text, so
/// `#[resource(..)]`, `#[ui::tilo_resource::resource(..)]` and `impl ui::framework::ResourceApp for`
/// are all recognised.
#[derive(Debug, Default)]
struct FrameworkUse {
    resource: Option<PathBuf>,
    host: Option<PathBuf>,
}

impl FrameworkUse {
    fn of(sources: &[(PathBuf, String)]) -> Self {
        let mut found = Self::default();
        for (file, text) in sources {
            // A file that does not parse fails the build, which reports it better than this check
            // could.
            if let Ok(parsed) = syn::parse_file(text) {
                found.visit(&parsed.items, file);
            }
        }
        found
    }

    fn visit(&mut self, items: &[syn::Item], file: &Path) {
        fn last_segment(path: &syn::Path) -> Option<String> {
            path.segments
                .last()
                .map(|segment| segment.ident.to_string())
        }
        for item in items {
            match item {
                syn::Item::Impl(item) => {
                    let attribute = item.attrs.iter().any(|attribute| {
                        last_segment(attribute.path()).as_deref() == Some("resource")
                    });
                    let implemented = item
                        .trait_
                        .as_ref()
                        .and_then(|(_, path, _)| last_segment(path));
                    if attribute || implemented.as_deref() == Some("Resource") {
                        self.resource.get_or_insert_with(|| file.to_path_buf());
                    }
                    if implemented.as_deref() == Some("ResourceApp") {
                        self.host.get_or_insert_with(|| file.to_path_buf());
                    }
                }
                syn::Item::Mod(module) => {
                    if let Some((_, items)) = &module.content {
                        self.visit(items, file);
                    }
                }
                _ => {}
            }
        }
    }
}

/// The app's root: `src/lib.rs` declares `pub fn app_root`, or the crate implements `ResourceApp`, in
/// whichever module it keeps it.
fn check_app_root(app_dir: &Path, checks: &mut Vec<DoctorCheck>) {
    let (status, detail) = match std::fs::read_to_string(app_dir.join("src/lib.rs")) {
        Err(error) => (DoctorStatus::Fail, format!("src/lib.rs: {error}")),
        Ok(source) if rust_code_only(&source).contains("pub fn app_root") => {
            (DoctorStatus::Pass, "src/lib.rs".to_owned())
        }
        Ok(_) => {
            let mut sources = Vec::new();
            // An unreadable source directory leaves the host unfound, which the warning below reports.
            let _ = rust_sources(app_dir, &app_dir.join("src"), &mut sources);
            match FrameworkUse::of(&sources).host {
                Some(file) => (
                    DoctorStatus::Pass,
                    format!("{} implements ResourceApp", file.display()),
                ),
                None => (
                    DoctorStatus::Warning,
                    "src/lib.rs does not use the generated impl ResourceApp for contract"
                        .to_owned(),
                ),
            }
        }
    };
    checks.push(DoctorCheck {
        status,
        label: "app root",
        detail,
    });
}

fn check_resource_action_surface(app_dir: &Path, checks: &mut Vec<DoctorCheck>) {
    let mut sources = Vec::new();
    if rust_sources(app_dir, &app_dir.join("src"), &mut sources).is_err() {
        return;
    }
    // The resource and its verbs may live in the app's model crate (`apps/<name>-model`), which
    // the app's window draws: those sources are the app's too.
    if let (Some(parent), Some(name)) = (app_dir.parent(), app_dir.file_name()) {
        let model = parent.join(format!("{}-model", name.to_string_lossy()));
        if model.join("Cargo.toml").is_file() {
            let _ = rust_sources(app_dir, &model.join("src"), &mut sources);
        }
    }
    let source = sources
        .iter()
        .map(|(_, text)| text.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    let code = rust_code_only(&source);
    let toolkit_host = code.contains("ui::assistant::immediate(")
        || code.contains("ui::assistant::form(")
        || code.contains("resource_actions::immediate(")
        || code.contains("resource_actions::form(");
    let toolkit_descriptor = code.contains("ui::assistant::resource(")
        || code.contains("ui::assistant::typed_resource(")
        || code.contains("resource_actions::resource(")
        || code.contains("resource_actions::typed_resource(")
        || code.contains("ActionForm::new(")
        || code.contains("ui::assistant::ActionForm::new(");
    let custom_catalogue = code.contains("fn resources(") && code.contains("ActionSpec::");
    let custom_invocation = code.contains("fn start_operation(");
    let custom_operation =
        code.contains("OperationKind::Effect") || code.contains("OperationKind::View");
    // A window that draws tilolang views: their package publishes the resources and actions they
    // bind, and the window hosts them.
    let tilolang_window = code.contains("tilolang_process::window::");
    let toolkit_surface = toolkit_host && toolkit_descriptor;
    let custom_surface = custom_catalogue && (!custom_operation || custom_invocation);
    // `#[resource]` publishes the model's field edits and turns `#[action]` methods into verbs, the
    // replayable catalogue `ResourceApp` hosts; a hand-written `impl Resource` (a custom storage
    // layout) is the same contract.
    let framework_use = FrameworkUse::of(&sources);
    let framework = framework_use.resource.is_some() && framework_use.host.is_some();
    let (status, detail) = if framework || toolkit_surface || custom_surface || tilolang_window {
        (
            DoctorStatus::Pass,
            if tilolang_window && !framework {
                "its windows are tilolang views, whose package publishes their resources and actions"
            } else if framework {
                "the app framework publishes the resource's field edits and verbs"
            } else if toolkit_surface {
                "native SDK host publishes a typed resource/action catalogue"
            } else if custom_operation {
                "custom widget publishes and invokes a typed resource/action catalogue"
            } else {
                "custom widget publishes registered replayable resource actions"
            }
            .to_owned(),
        )
    } else {
        let mut missing = Vec::new();
        if !toolkit_descriptor && !custom_catalogue {
            missing.push("typed Resource/ActionSpec descriptor");
        }
        if !toolkit_host && !custom_invocation {
            missing.push("native host or Widget invocation implementation");
        }
        if missing.is_empty() {
            missing.push("matching host/descriptor or custom catalogue/invocation pair");
        }
        (
            DoctorStatus::Fail,
            format!(
                "missing {}; Tilo apps must expose meaningful controls through resources/actions",
                missing.join(", ")
            ),
        )
    };
    checks.push(DoctorCheck {
        status,
        label: "resource/action surface",
        detail,
    });
}

/// Strip comments and string contents before checking generated Rust structure. This is intentionally a
/// small lexical pass rather than a Rust parser: the doctor needs to reject prose that merely names the
/// native SDK contract.
#[allow(
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing,
    reason = "the byte cursor is bounded by the loop and advances by inspected token widths"
)]
fn rust_code_only(source: &str) -> String {
    let bytes = source.as_bytes();
    let mut output = String::with_capacity(source.len());
    let mut index = 0;
    let mut block_depth = 0_u32;
    let mut string = false;
    while index < bytes.len() {
        if block_depth > 0 {
            if bytes.get(index..index + 2) == Some(b"/*") {
                block_depth = block_depth.saturating_add(1);
                output.push_str("  ");
                index += 2;
            } else if bytes.get(index..index + 2) == Some(b"*/") {
                block_depth = block_depth.saturating_sub(1);
                output.push_str("  ");
                index += 2;
            } else {
                output.push(if bytes[index] == b'\n' { '\n' } else { ' ' });
                index += 1;
            }
        } else if string {
            let byte = bytes[index];
            output.push(if byte == b'\n' { '\n' } else { ' ' });
            index += 1;
            if byte == b'\\' && index < bytes.len() {
                output.push(' ');
                index += 1;
            } else if byte == b'"' {
                string = false;
            }
        } else if bytes.get(index..index + 2) == Some(b"//") {
            while index < bytes.len() && bytes[index] != b'\n' {
                output.push(' ');
                index += 1;
            }
        } else if bytes.get(index..index + 2) == Some(b"/*") {
            block_depth = 1;
            output.push_str("  ");
            index += 2;
        } else if let Some(end) = raw_string_end(bytes, index) {
            // A raw string's quotes are not delimiters: `r#"a="b""#`.
            for &byte in &bytes[index..end] {
                output.push(if byte == b'\n' { '\n' } else { ' ' });
            }
            index = end;
        } else if let Some(length) = char_literal_length(bytes, index) {
            // `'"'` is a character, not the start of a string.
            output.push_str(&" ".repeat(length));
            index += length;
        } else if bytes[index] == b'"' {
            string = true;
            output.push(' ');
            index += 1;
        } else {
            output.push(char::from(bytes[index]));
            index += 1;
        }
    }
    output
}

/// Where the raw string literal (`r"…"`, `r#"…"#`, `br#"…"#`) starting at `index` ends, if one starts
/// there.
#[allow(
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing,
    reason = "the byte cursor is bounded by the slice and advances by inspected token widths"
)]
fn raw_string_end(bytes: &[u8], index: usize) -> Option<usize> {
    let starts_word = index == 0
        || !bytes
            .get(index - 1)
            .is_some_and(|byte| byte.is_ascii_alphanumeric() || *byte == b'_');
    let mut at = index;
    if bytes.get(at) == Some(&b'b') {
        at += 1;
    }
    if !starts_word || bytes.get(at) != Some(&b'r') {
        return None;
    }
    at += 1;
    let hashes = bytes[at..].iter().take_while(|byte| **byte == b'#').count();
    at += hashes;
    if bytes.get(at) != Some(&b'"') {
        return None;
    }
    at += 1;
    while at < bytes.len() {
        if bytes[at] == b'"'
            && bytes.len() >= at + 1 + hashes
            && bytes[at + 1..at + 1 + hashes]
                .iter()
                .all(|byte| *byte == b'#')
        {
            return Some(at + 1 + hashes);
        }
        at += 1;
    }
    Some(bytes.len())
}

/// The length of the character literal (`'"'`, `'\''`, `'\u{22}'`) starting at `index`, if one starts
/// there; a lifetime (`'a`) is not one.
#[allow(
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing,
    reason = "the byte cursor is bounded by the slice and advances by inspected token widths"
)]
fn char_literal_length(bytes: &[u8], index: usize) -> Option<usize> {
    if bytes.get(index) != Some(&b'\'') {
        return None;
    }
    if bytes.get(index + 1) == Some(&b'\\') {
        // The escaped character itself may be a quote: `'\''`.
        let close = bytes
            .get(index + 3..)?
            .iter()
            .take(10)
            .position(|byte| *byte == b'\'')?;
        return Some(close + 4);
    }
    let width = match bytes.get(index + 1)? {
        byte if *byte < 0x80 => 1,
        byte if *byte >= 0xf0 => 4,
        byte if *byte >= 0xe0 => 3,
        _ => 2,
    };
    (bytes.get(index + 1 + width) == Some(&b'\'')).then_some(width + 2)
}

/// The package manifest of the app in `app_dir`: its `tilo-app.toml`, or the `tilo-runtime.toml`
/// of a runtime whose binary runs the apps that name it (the tilolang runtime).
pub(crate) fn package_manifest_path(app_dir: &Path) -> PathBuf {
    let app = app_dir.join("tilo-app.toml");
    let runtime = app_dir.join("tilo-runtime.toml");
    if !app.is_file() && runtime.is_file() {
        runtime
    } else {
        app
    }
}

pub(crate) fn resolve_app_dir(start: &Path) -> Result<PathBuf> {
    let start = if start.is_file() {
        start.parent().unwrap_or(start)
    } else {
        start
    };
    let app_dir = start
        .ancestors()
        .find(|dir| dir.join("Cargo.toml").is_file() || dir.join("tilo-app.toml").is_file())
        .unwrap_or(start)
        .canonicalize()
        .with_context(|| format!("resolving app directory {}", start.display()))?;
    Ok(app_dir)
}

pub fn plan_app_task(start: &Path, task: AppTask, forwarded: &[OsString]) -> Result<CargoPlan> {
    let app_dir = resolve_app_dir(start)?;
    let report = doctor_resolved_app(app_dir.clone());
    if !report.is_ready() {
        bail!("app preflight failed\n\n{}", report.summary());
    }
    let manifest = app_dir.join("Cargo.toml");
    let samples = task == AppTask::Run && declares_samples_feature(&manifest);
    let mut args = vec![
        OsString::from(task.cargo_subcommand()),
        OsString::from("--manifest-path"),
        manifest.into_os_string(),
    ];
    if samples {
        args.extend(samples_feature_args());
    }
    if !forwarded.is_empty() {
        args.push(OsString::from("--"));
        args.extend_from_slice(forwarded);
    }
    Ok(CargoPlan {
        app_dir,
        program: std::env::var_os("CARGO").unwrap_or_else(|| OsString::from("cargo")),
        args,
    })
}

pub fn plan_platform_clippy(
    start: &Path,
    platform: PackagePlatform,
    arch: Option<PackageArch>,
) -> Result<Option<CargoPlan>> {
    if platform == PackagePlatform::Android {
        bail!("the android platform is checked by `android::clippy`");
    }
    let Some(arch) = arch.or_else(PackageArch::host) else {
        bail!(
            "cannot tell which architecture to check on {}; pass --arch",
            std::env::consts::ARCH
        );
    };
    if platform.ensure_runs_here(Some(arch)).is_ok() {
        return Ok(None);
    }
    let app_dir = resolve_app_dir(start)?;
    let manifest = app_dir.join("Cargo.toml");
    let package = cargo_package_name(&manifest)?;
    Ok(Some(CargoPlan {
        app_dir,
        program: std::env::var_os("CARGO").unwrap_or_else(|| OsString::from("cargo")),
        args: vec![
            OsString::from("clippy"),
            OsString::from("--manifest-path"),
            manifest.into_os_string(),
            OsString::from("--package"),
            OsString::from(package),
            OsString::from("--target"),
            OsString::from(platform.triple(arch)),
            OsString::from("--no-deps"),
            OsString::from("--"),
            OsString::from("-D"),
            OsString::from("warnings"),
        ],
    }))
}

pub fn plan_app_quality(
    start: &Path,
    forwarded: &[OsString],
    format_mode: AppFormatMode,
) -> Result<AppQualityPlan> {
    let app_dir = resolve_app_dir(start)?;
    let report = doctor_resolved_app(app_dir.clone());
    if !report.is_ready() {
        bail!("app preflight failed\n\n{}", report.summary());
    }
    let manifest = app_dir.join("Cargo.toml");
    let package = cargo_package_name(&manifest)?;
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| OsString::from("cargo"));
    let base = || CargoPlan {
        app_dir: app_dir.clone(),
        program: cargo.clone(),
        args: Vec::new(),
    };

    let mut format = base();
    format.args = vec![
        OsString::from("fmt"),
        OsString::from("--manifest-path"),
        manifest.clone().into_os_string(),
        OsString::from("--package"),
        OsString::from(&package),
    ];
    if format_mode == AppFormatMode::Check {
        format.args.push(OsString::from("--check"));
    }

    let mut clippy = base();
    clippy.args = vec![
        OsString::from("clippy"),
        OsString::from("--manifest-path"),
        manifest.clone().into_os_string(),
        OsString::from("--package"),
        OsString::from(&package),
        OsString::from("--all-targets"),
        OsString::from("--no-deps"),
        OsString::from("--"),
        OsString::from("-D"),
        OsString::from("warnings"),
    ];

    let mut test = base();
    test.args = vec![
        OsString::from("test"),
        OsString::from("--manifest-path"),
        manifest.into_os_string(),
        OsString::from("--package"),
        OsString::from(package),
    ];
    if !forwarded.is_empty() {
        test.args.push(OsString::from("--"));
        test.args.extend_from_slice(forwarded);
    }

    Ok(AppQualityPlan {
        format,
        clippy,
        test,
    })
}

pub fn plan_app_shot(start: &Path, request: ShotRequest) -> Result<CargoPlan> {
    let mut app_args = vec![OsString::from("--shots"), request.output.into_os_string()];
    if let Some((width, height)) = request.viewport {
        app_args.extend([
            OsString::from("--viewport"),
            OsString::from(format!("{width}x{height}")),
        ]);
    }
    if let Some(scenario) = request.scenario {
        app_args.extend([OsString::from("--scenario"), OsString::from(scenario)]);
    }
    app_args.extend(request.forwarded);
    plan_app_task(start, AppTask::Run, &app_args)
}

/// Construct a preflighted, windowless semantic-inspection invocation.
///
/// The optional actions file contains a JSON array of normal headless-driver
/// actions. Output paths are passed to the app unchanged and are therefore
/// relative to the discovered app root when they are not absolute.
///
/// # Errors
///
/// Returns an error when the app cannot be resolved, preflight fails, an
/// output path is not valid UTF-8, or the actions file is unreadable or is not
/// a JSON array.
pub fn plan_app_inspection(start: &Path, request: InspectRequest) -> Result<CargoPlan> {
    let app_dir = resolve_app_dir(start)?;
    let mut payload = serde_json::Map::new();
    payload.insert("inspect".into(), json_path(&request.output)?);
    payload.insert(
        "actions".into(),
        request.actions.as_deref().map_or_else(
            || Ok(serde_json::Value::Array(Vec::new())),
            |path| {
                let path = if path.is_absolute() {
                    path.to_path_buf()
                } else {
                    app_dir.join(path)
                };
                read_actions(&path)
            },
        )?,
    );
    if let Some((width, height)) = request.viewport {
        payload.insert("viewport".into(), serde_json::json!([width, height]));
    }
    if let Some(path) = request.dump {
        payload.insert("dump".into(), json_path(&path)?);
    }
    if let Some(path) = request.targets {
        payload.insert("targets".into(), json_path(&path)?);
    }
    if request.audit {
        payload.insert("audit".into(), serde_json::Value::Bool(true));
    }
    if let Some(path) = request.audit_report {
        payload.insert("audit_report".into(), json_path(&path)?);
    }
    let app_args = [
        OsString::from("--headless-drive"),
        OsString::from(serde_json::Value::Object(payload).to_string()),
    ];
    plan_app_task(&app_dir, AppTask::Run, &app_args)
}

fn json_path(path: &Path) -> Result<serde_json::Value> {
    path.to_str()
        .map(|path| serde_json::Value::String(path.to_owned()))
        .with_context(|| format!("path is not valid UTF-8: {}", path.display()))
}

fn read_actions(path: &Path) -> Result<serde_json::Value> {
    let source = std::fs::read_to_string(path)
        .with_context(|| format!("reading inspection actions {}", path.display()))?;
    tilo_headless_schema::parse_actions(&source).map_err(|error| {
        anyhow::anyhow!("validating inspection actions {}: {error}", path.display())
    })?;
    let actions: serde_json::Value = serde_json::from_str(&source)
        .with_context(|| format!("parsing inspection actions {}", path.display()))?;
    Ok(actions)
}

/// Discover and preflight one or every saved headless scenario.
///
/// Every action file is parsed before the returned plan can start the app, so an invalid later scenario
/// never leaves a partially executed suite.
pub fn plan_scenario_suite(request: &ScenarioRunRequest) -> Result<ScenarioSuitePlan> {
    let app_dir = resolve_app_dir(&request.start)?;
    let artifact_dir = request.artifacts.as_ref().map(|path| {
        if path.is_absolute() {
            path.clone()
        } else {
            app_dir.join(path)
        }
    });
    let scenarios = discover_scenarios(&app_dir, request.name.as_deref())?;
    if scenarios.is_empty() {
        bail!("no headless scenarios found; add one with `tilolang add scenario smoke`");
    }
    let mut cases = Vec::with_capacity(scenarios.len());
    for (name, source) in scenarios {
        let actions = read_actions(&source)?;
        let mut payload = serde_json::Map::new();
        payload.insert("actions".into(), actions);
        if let Some((width, height)) = request.viewport {
            payload.insert("viewport".into(), serde_json::json!([width, height]));
        }
        if request.audit {
            payload.insert("audit".into(), serde_json::Value::Bool(true));
        }
        if let Some(directory) = &artifact_dir {
            payload.insert(
                "inspect".into(),
                json_path(&directory.join(format!("{name}.inspect.json")))?,
            );
            payload.insert(
                "targets".into(),
                json_path(&directory.join(format!("{name}.targets.json")))?,
            );
            payload.insert(
                "dump".into(),
                json_path(&directory.join(format!("{name}.document.json")))?,
            );
            if request.audit {
                payload.insert(
                    "audit_report".into(),
                    json_path(&directory.join(format!("{name}.audit.json")))?,
                );
            }
        }
        cases.push(ScenarioCasePlan {
            name,
            source,
            args: vec![
                OsString::from("--headless-drive"),
                OsString::from(serde_json::Value::Object(payload).to_string()),
            ],
        });
    }
    let report = doctor_resolved_app(app_dir.clone());
    if !report.is_ready() {
        bail!("app preflight failed\n\n{}", report.summary());
    }
    let bin = load_app_package_spec(app_dir.clone())
        .ok()
        .and_then(|spec| spec.gui_bin);
    let mut build_args = vec![
        OsString::from("build"),
        OsString::from("--manifest-path"),
        app_dir.join("Cargo.toml").into_os_string(),
        OsString::from("--message-format=json-render-diagnostics"),
    ];
    if declares_samples_feature(&app_dir.join("Cargo.toml")) {
        build_args.extend(samples_feature_args());
    }
    match &bin {
        Some(bin) => build_args.extend([OsString::from("--bin"), OsString::from(bin)]),
        None => build_args.push(OsString::from("--bins")),
    }
    Ok(ScenarioSuitePlan {
        build: CargoPlan {
            app_dir: app_dir.clone(),
            program: std::env::var_os("CARGO").unwrap_or_else(|| OsString::from("cargo")),
            args: build_args,
        },
        bin,
        app_dir,
        cases,
        artifact_dir,
    })
}

fn discover_scenarios(app_dir: &Path, requested: Option<&str>) -> Result<Vec<(String, PathBuf)>> {
    if let Some(name) = requested {
        if name == "default" {
            let path = app_dir.join("tests/headless-actions.json");
            if !path.is_file() {
                bail!("default scenario tests/headless-actions.json does not exist");
            }
            return Ok(vec![(name.to_owned(), path)]);
        }
        validate_artifact_name(name)?;
        let path = app_dir.join("tests/scenarios").join(format!("{name}.json"));
        if !path.is_file() {
            bail!("scenario {name:?} does not exist at {}", path.display());
        }
        return Ok(vec![(name.to_owned(), path)]);
    }

    let mut scenarios = Vec::new();
    let conventional = app_dir.join("tests/headless-actions.json");
    if conventional.is_file() {
        scenarios.push(("default".to_owned(), conventional));
    }
    let named_start = scenarios.len();
    for path in files_with_extension(&app_dir.join("tests/scenarios"), "json")
        .map_err(anyhow::Error::msg)?
    {
        let name = path
            .file_stem()
            .and_then(std::ffi::OsStr::to_str)
            .ok_or_else(|| anyhow::anyhow!("scenario filename is not valid UTF-8"))?;
        validate_artifact_name(name)?;
        if name == "default" {
            bail!("tests/scenarios/default.json conflicts with the reserved default scenario");
        }
        scenarios.push((name.to_owned(), path));
    }
    scenarios
        .get_mut(named_start..)
        .unwrap_or_default()
        .sort_by(|left, right| left.0.cmp(&right.0).then_with(|| left.1.cmp(&right.1)));
    Ok(scenarios)
}

impl ScenarioSuitePlan {
    #[must_use]
    pub fn len(&self) -> usize {
        self.cases.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.cases.is_empty()
    }

    #[must_use]
    pub fn artifact_dir(&self) -> Option<&Path> {
        self.artifact_dir.as_deref()
    }

    /// Build the app, then run every prevalidated case against the binary in
    /// deterministic order. Each case receives private XDG directories and
    /// cannot read or overwrite normal app state. Failures are accumulated so
    /// one run reports the complete suite.
    ///
    /// # Errors
    ///
    /// Returns an error when the build fails or reports no app binary, or an
    /// isolated state directory or child process cannot be created. Non-zero
    /// scenario exits are returned in `failed`.
    pub fn execute(&self) -> Result<ScenarioSuiteOutcome> {
        let program = self.build_app()?;
        self.run_cases(&program)
    }

    fn build_app(&self) -> Result<PathBuf> {
        let mut child = self.build_command().spawn().map_err(|error| {
            let doing = format!("{} build", self.build.program.to_string_lossy());
            not_started(&self.build.program, doing, error)
        })?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| anyhow::anyhow!("Cargo build has no artifact stream"))?;
        let manifest = self.app_dir.join("Cargo.toml");
        let manifest = manifest.canonicalize().unwrap_or(manifest);
        let mut artifacts = HashMap::new();
        for line in BufReader::new(stdout).lines() {
            let line = line.context("reading Cargo artifact stream")?;
            collect_cargo_message(&line, &manifest, &mut artifacts);
        }
        let status = child.wait().context("waiting for Cargo build")?;
        if !status.success() {
            bail!("building the app for its scenarios failed with {status}");
        }
        if let Some(bin) = &self.bin {
            return artifacts.remove(bin).ok_or_else(|| {
                anyhow::anyhow!("Cargo build completed without reporting binary {bin}")
            });
        }
        let mut executables = artifacts
            .into_values()
            .filter(|path| path.extension().is_none_or(|extension| extension != "so"));
        match (executables.next(), executables.next()) {
            (Some(executable), None) => Ok(executable),
            (None, _) => bail!("Cargo build reported no app binary"),
            (Some(_), Some(_)) => bail!(
                "the app builds several binaries; name the GUI one in tilo-app.toml's entrypoint"
            ),
        }
    }

    /// The app build, in the environment the command was started in.
    ///
    /// A variable in a build's environment keys every build script's and proc
    /// macro's cache entry by it, and the test environment's (a fresh HOME, a
    /// private audio endpoint, a PID) differ per job, so a build carrying them
    /// shares no cache with any other job's. tools/test-env.sh writes the
    /// caller's environment, and the build inputs, before it sets the test
    /// one, and the build gets that file's environment instead. Outside a test
    /// environment the build inherits the caller's already.
    fn build_command(&self) -> ProcessCommand {
        let mut command = ProcessCommand::new(&self.build.program);
        command
            .args(&self.build.args)
            .current_dir(&self.build.app_dir)
            .stdout(Stdio::piped());
        let environment = std::env::var_os("TILO_TEST_ENVIRONMENT")
            .map(PathBuf::from)
            .and_then(|root| build_environment(&root));
        if let Some(environment) = environment {
            command.env_clear().envs(environment);
        }
        command
    }

    fn run_cases(&self, program: &Path) -> Result<ScenarioSuiteOutcome> {
        if let Some(directory) = &self.artifact_dir {
            std::fs::create_dir_all(directory).with_context(|| {
                format!(
                    "creating scenario artifact directory {}",
                    directory.display()
                )
            })?;
        }
        let mut passed = Vec::new();
        let mut failed = Vec::new();
        for case in &self.cases {
            eprintln!("[scenario] {} ({})", case.name, case.source.display());
            let state = tempfile::Builder::new()
                .prefix("tilo-scenario-")
                .tempdir()
                .with_context(|| format!("creating isolated state for scenario {:?}", case.name))?;
            let mut command = ProcessCommand::new(program);
            attach_surface_env(&mut command, &self.app_dir);
            let status = command
                .args(&case.args)
                .current_dir(&self.app_dir)
                .env("XDG_DATA_HOME", state.path().join("data"))
                .env("XDG_STATE_HOME", state.path().join("state"))
                .env("XDG_CONFIG_HOME", state.path().join("config"))
                .env("XDG_CACHE_HOME", state.path().join("cache"))
                .env_remove("TILO_PACKAGE_ID")
                .env_remove("TILO_WORKSPACE_ID")
                .status()
                .with_context(|| format!("starting scenario {:?}", case.name))?;
            if status.success() {
                passed.push(case.name.clone());
            } else {
                failed.push(ScenarioFailure {
                    name: case.name.clone(),
                    source: case.source.clone(),
                    detail: status.to_string(),
                });
            }
        }
        Ok(ScenarioSuiteOutcome { passed, failed })
    }
}

/// The environment a build is given, from the file
/// tools/with-test-environment.sh keeps beside the fresh HOME: the caller's
/// environment and the build inputs. `None` outside a test environment.
fn build_environment(test_environment: &Path) -> Option<Vec<(OsString, OsString)>> {
    let written = std::fs::read(test_environment.join("build-environment")).ok()?;
    Some(parse_environment(&written))
}

/// `env -0`'s entries: KEY=value, each NUL-terminated, so a value may hold a
/// newline. An empty entry, or one with no name or no `=`, is not a variable
/// and is skipped.
fn parse_environment(source: &[u8]) -> Vec<(OsString, OsString)> {
    use std::os::unix::ffi::OsStringExt as _;
    source
        .split(|byte| *byte == 0)
        .filter_map(|entry| {
            let separator = entry.iter().position(|byte| *byte == b'=')?;
            let (name, value) = entry.split_at(separator);
            if name.is_empty() {
                return None;
            }
            Some((
                OsString::from_vec(name.to_vec()),
                OsString::from_vec(value.strip_prefix(b"=").unwrap_or_default().to_vec()),
            ))
        })
        .collect()
}

#[derive(Debug)]
#[allow(
    clippy::struct_excessive_bools,
    reason = "each is a feature the app's own metadata declares, and reads as one where used"
)]
struct AppPackageSpec {
    app_dir: PathBuf,
    cargo_package: String,
    manifest_path: PathBuf,
    entrypoints: Vec<(String, PathBuf)>,
    gui_bin: Option<String>,
    thin_feature: bool,
    /// Whether the app depends on the OS toolkit's `runtime-dylib`: an app on the published SDK
    /// does not, since that toolkit is built from a Tilo tree, and always links statically.
    links_toolkit_dylib: bool,
    /// Whether its Android build takes pushes from a `UnifiedPush` distributor, as its Cargo
    /// metadata declares (`[package.metadata.tilo-app] unified-push = true`).
    unified_push: bool,
    /// Whether its Android build offers a home-screen widget, as its Cargo metadata declares
    /// (`[package.metadata.tilo-app] home-widget = true`): the manifest carries the receiver
    /// then, drawing from the snapshot the app writes.
    home_widget: bool,
}

/// Build an app's declared entrypoints, assemble its payload, sign it through
/// `tilo-app-package`, verify the result, and publish the completed `.tapp` atomically.
///
/// An app-local `payload/` directory is copied into the package before the
/// freshly built binaries are placed at their manifest paths. Relative output
/// and identity paths are resolved from the discovered app root.
///
/// # Errors
///
/// Returns an error when preflight, compilation, staging, packing, or
/// verification fails, or when the destination exists without `force`.
pub fn package_app(start: &Path, request: &PackageRequest) -> Result<PackageOutcome> {
    #[cfg(target_os = "linux")]
    native_sdk::validate_request(request)?;
    if request.platform == PackagePlatform::Android {
        if request.arch.is_none() {
            bail!("an Android package is one architecture here; pass --arch aarch64 or x86_64");
        }
        return android::package(start, request, &android::PackageOptions::default())?
            .pop()
            .ok_or_else(|| anyhow::anyhow!("no Android package was built"));
    }
    let NativeTarget {
        spec,
        desktop,
        desktop_arch,
        thin,
        profile,
        shipped,
        triple,
    } = NativeTarget::resolve(start, request)?;
    let manifest_source = std::fs::read_to_string(&spec.manifest_path)
        .with_context(|| format!("reading {}", spec.manifest_path.display()))?;
    let budget = package_budget(desktop, &manifest_source, &spec.manifest_path)?;
    let output = package_output(&spec, request, desktop_arch)?;
    let output_parent = output
        .parent()
        .ok_or_else(|| anyhow::anyhow!("package output has no parent: {}", output.display()))?;
    let built = build_entrypoints(
        &spec,
        &BuildPlan {
            bins: &shipped,
            triple: triple.as_deref(),
            thin,
            profile: &profile,
        },
        request,
    )?;
    let staging = tempfile::Builder::new()
        .prefix(".tilo-app-package-")
        .tempdir_in(output_parent)
        .with_context(|| {
            format!(
                "creating package staging area in {}",
                output_parent.display()
            )
        })?;
    let payload = staging.path().join("payload");
    stage_payload(&spec, &shipped, &built, &payload)?;

    let staged_package = staging.path().join("package.tapp");
    let identity = signing_identity(&spec.app_dir, request.identity.as_deref())?;
    let resource_kinds = package_resources(&spec, request, &built, triple.as_deref())?;
    let mut manifest = signed_manifest(
        &spec,
        request,
        &manifest_source,
        desktop_arch,
        triple.as_deref(),
        &shipped,
    )?;
    #[cfg(target_os = "linux")]
    bind_signed_sdk(
        &mut manifest,
        request,
        built,
        (&payload, &shipped),
        (&spec.app_dir, triple.as_deref()),
    )?;
    let packed = pack::pack_manifest(
        manifest,
        resource_kinds,
        &payload,
        &staged_package,
        &identity,
    )?;
    let entrypoints: Vec<PathBuf> = shipped.iter().map(|(_, path)| path.clone()).collect();
    let size = within_budget(
        &payload,
        &entrypoints,
        packed.bytes,
        (budget, request.platform),
        &output,
    )?;
    std::fs::rename(&staged_package, &output)
        .with_context(|| format!("publishing package to {}", output.display()))?;
    eprintln!(
        "[tilolang] packaged {} ({}, {} bytes)",
        output.display(),
        packed.id,
        packed.bytes
    );
    Ok(PackageOutcome {
        output,
        entrypoints,
        size,
    })
}

/// What the payload may weigh: a desktop build carries the whole toolkit and answers to the
/// registry's desktop limit; a thin Tilo OS build is bounded by its `[budget]`.
fn package_budget(
    desktop: bool,
    manifest_source: &str,
    manifest_path: &Path,
) -> Result<size::Budget> {
    if desktop {
        return Ok(size::Budget::default());
    }
    size::Budget::from_manifest(manifest_source)
        .with_context(|| format!("reading [budget] from {}", manifest_path.display()))
}

/// Bind the package to the signed native SDK its build selected, checking the compiler's own ELF
/// evidence against the verified bundle.
#[cfg(target_os = "linux")]
fn bind_signed_sdk(
    manifest: &mut tilo_app_package::Manifest,
    request: &PackageRequest,
    built: HashMap<String, PathBuf>,
    staged: (&Path, &[(String, PathBuf)]),
    target: (&Path, Option<&str>),
) -> Result<()> {
    let Some(selection) = &request.sdk else {
        return Ok(());
    };
    manifest.package.runtime = Some(native_sdk::bind_staged(selection, built, staged, target)?);
    Ok(())
}

/// What a native `package` or `build` compiles, for which triple, and how.
struct NativeTarget {
    spec: AppPackageSpec,
    desktop: bool,
    desktop_arch: Option<PackageArch>,
    /// Linked against the toolkit the OS ships rather than carrying its own.
    thin: bool,
    profile: String,
    shipped: Vec<(String, PathBuf)>,
    triple: Option<String>,
}

impl NativeTarget {
    fn resolve(start: &Path, request: &PackageRequest) -> Result<Self> {
        let app_dir = resolve_app_dir(start)?;
        let report = doctor_resolved_app(app_dir.clone());
        if !report.is_ready() {
            bail!("app preflight failed\n\n{}", report.summary());
        }
        let spec = load_app_package_spec(app_dir)?;
        let desktop = request.platform != PackagePlatform::Tilo;
        if !desktop && !request.static_link && !spec.thin_feature && spec.links_toolkit_dylib {
            bail!(
                "{} has no `thin` feature, so it cannot link against the toolkit the OS ships; \
                 add `thin = [\"dep:runtime-dylib\"]` to [features] (as `tilolang new` does) or pass --static",
                spec.app_dir.join("Cargo.toml").display()
            );
        }
        // Linked against the toolkit the OS ships, unless asked not to or the app cannot.
        let thin = !desktop && !request.static_link && spec.thin_feature;
        let profile = package_profile(request, thin)?;
        let desktop_arch = match (desktop, request.arch.or_else(PackageArch::host)) {
            (false, _) => None,
            (true, Some(arch)) => Some(arch),
            (true, None) => bail!(
                "cannot tell which architecture to build for on {}; pass --arch",
                std::env::consts::ARCH
            ),
        };
        let shipped = shipped_binaries(&spec, request, desktop)?;
        let triple = request.target.clone().or_else(|| {
            desktop_arch
                .or(request.arch)
                .map(|arch| request.platform.triple(arch))
        });
        Ok(Self {
            spec,
            desktop,
            desktop_arch,
            thin,
            profile,
            shipped,
            triple,
        })
    }
}

/// A native build `tilolang build` left in Cargo's target directory.
#[derive(Debug)]
pub struct NativeBuild {
    pub app_dir: PathBuf,
    pub platform: PackagePlatform,
    pub triple: Option<String>,
    pub profile: String,
    /// Each Cargo binary built and where Cargo left it.
    pub executables: Vec<(String, PathBuf)>,
    /// Exact toolkit path emitted by Cargo when using the canonical SDK graph.
    pub sdk_toolkit: Option<PathBuf>,
    pub elapsed: Duration,
}

impl NativeBuild {
    #[must_use]
    pub fn to_json(&self) -> serde_json::Value {
        serde_json::json!({
            "app_dir": self.app_dir,
            "platform": self.platform.cli_name(),
            "target": self.triple,
            "profile": self.profile,
            "sdk_toolkit": self.sdk_toolkit,
            "executables": self
                .executables
                .iter()
                .map(|(bin, path)| serde_json::json!({"bin": bin, "path": path}))
                .collect::<Vec<_>>(),
            "elapsed_ms": u64::try_from(self.elapsed.as_millis()).unwrap_or(u64::MAX),
        })
    }
}

/// Compile an app's entrypoints for a native platform exactly as
/// [`package_app`] does, without assembling or signing a package: thin for
/// Tilo OS unless `static_link`, one self-contained executable otherwise.
///
/// # Errors
///
/// Returns an error for the Android platform, when preflight fails, or when
/// Cargo does.
pub fn build_native(start: &Path, request: &PackageRequest) -> Result<NativeBuild> {
    #[cfg(target_os = "linux")]
    native_sdk::validate_request(request)?;
    if request.platform == PackagePlatform::Android {
        bail!("an Android build is `android::build`: an APK, not executables");
    }
    let started = Instant::now();
    let target = NativeTarget::resolve(start, request)?;
    let built = build_entrypoints(
        &target.spec,
        &BuildPlan {
            bins: &target.shipped,
            triple: target.triple.as_deref(),
            thin: target.thin,
            profile: &target.profile,
        },
        request,
    )?;
    let executables = target
        .shipped
        .iter()
        .map(|(bin, _)| {
            built
                .get(bin)
                .map(|path| (bin.clone(), path.clone()))
                .ok_or_else(|| anyhow::anyhow!("Cargo did not report binary {bin}"))
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(NativeBuild {
        app_dir: target.spec.app_dir,
        platform: request.platform,
        triple: target.triple,
        profile: target.profile,
        executables,
        sdk_toolkit: built.get("sdk:runtime_dylib").cloned(),
        elapsed: started.elapsed(),
    })
}

/// Where the package goes: `--output`, or `dist/<package>.tapp` (with the platform and architecture for
/// a desktop build). Refuses to replace an existing file without `force`, and creates the directory.
#[cfg_attr(
    not(target_os = "linux"),
    allow(
        unused_variables,
        reason = "signed native SDK resources are a Linux package path"
    )
)]
fn package_resources(
    spec: &AppPackageSpec,
    request: &PackageRequest,
    built: &HashMap<String, PathBuf>,
    triple: Option<&str>,
) -> Result<Vec<String>> {
    #[cfg(target_os = "linux")]
    if let Some(sdk) = request.sdk.as_ref().filter(|sdk| sdk.compiler.is_some()) {
        return native_sdk::compiler::declared_resources(sdk, built, &spec.app_dir, triple);
    }
    resource_kinds::declared_by_app(&spec.app_dir)
}

fn package_output(
    spec: &AppPackageSpec,
    request: &PackageRequest,
    desktop_arch: Option<PackageArch>,
) -> Result<PathBuf> {
    let output = request.output.as_ref().map_or_else(
        || {
            let name = match desktop_arch {
                Some(arch) => format!(
                    "{}-{}-{}.tapp",
                    spec.cargo_package,
                    request.platform.registry_name(),
                    arch.as_str()
                ),
                None => format!("{}.tapp", spec.cargo_package),
            };
            spec.app_dir.join("dist").join(name)
        },
        |path| absolute_from(&spec.app_dir, path),
    );
    if output.exists() && !request.force {
        bail!(
            "package output {} already exists; pass --force to replace it",
            output.display()
        );
    }
    let parent = output
        .parent()
        .ok_or_else(|| anyhow::anyhow!("package output has no parent: {}", output.display()))?;
    std::fs::create_dir_all(parent)
        .with_context(|| format!("creating package output directory {}", parent.display()))?;
    Ok(output)
}

/// The Cargo binaries a package ships and their payload paths: every declared entrypoint for Tilo OS,
/// the GUI executable alone for a desktop build.
fn shipped_binaries(
    spec: &AppPackageSpec,
    request: &PackageRequest,
    desktop: bool,
) -> Result<Vec<(String, PathBuf)>> {
    if !desktop {
        return Ok(spec.entrypoints.clone());
    }
    let bin = spec.gui_bin.clone().ok_or_else(|| {
        anyhow::anyhow!(
            "{} has no GUI entrypoint; a {} build ships one executable",
            spec.manifest_path.display(),
            request.platform.registry_name()
        )
    })?;
    let path = PathBuf::from(format!("bin/{bin}{}", request.platform.executable_suffix()));
    Ok(vec![(bin, path)])
}

/// Fill `payload` with the app's `payload/` tree, its committed surface, the
/// built binaries and, when the app keeps a model, the module its package
/// carries for every device to apply its actions with.
fn stage_payload(
    spec: &AppPackageSpec,
    shipped: &[(String, PathBuf)],
    built: &HashMap<String, PathBuf>,
    payload: &Path,
) -> Result<()> {
    std::fs::create_dir(payload).context("creating staged payload")?;
    let app_payload = spec.app_dir.join("payload");
    if app_payload.is_dir() {
        copy_payload_tree(&app_payload, payload)?;
    }
    // The compiled public surface ships at the package root: what the OS offers of the app while
    // it is not running, in the one form the system addresses and hashes.
    let surface = spec.app_dir.join(tilo_surface_compile::SOURCE_FILE);
    if surface.is_file() {
        let compiled = tilo_surface_compile::compile_file(&surface).map_err(anyhow::Error::msg)?;
        let destination = payload.join(tilo_surface_compile::FILE);
        std::fs::write(&destination, compiled)
            .with_context(|| format!("writing {}", destination.display()))?;
    }
    for (cargo_bin, payload_path) in shipped {
        let source = built
            .get(cargo_bin)
            .ok_or_else(|| anyhow::anyhow!("Cargo did not report binary {cargo_bin}"))?;
        let destination = payload.join(payload_path);
        if let Some(parent) = destination.parent() {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("creating payload directory {}", parent.display()))?;
        }
        std::fs::copy(source, &destination).with_context(|| {
            format!("copying {} to {}", source.display(), destination.display())
        })?;
        let permissions = std::fs::metadata(source)?.permissions();
        std::fs::set_permissions(&destination, permissions)?;
    }
    Ok(())
}

/// The authored manifest around a desktop build's executable at `module`.
fn desktop_manifest(
    spec: &AppPackageSpec,
    platform: PackagePlatform,
    arch: PackageArch,
    manifest_source: &str,
    module: &Path,
) -> Result<tilo_app_package::Manifest> {
    let authored = tilo_app_package::Manifest::from_toml_str(manifest_source)
        .with_context(|| format!("parsing {}", spec.manifest_path.display()))?;
    tilo_app_package::desktop::desktop_manifest(
        &authored,
        platform.registry_name(),
        arch.as_str(),
        arch.as_str(),
        &module.to_string_lossy(),
    )
    .map_err(|error| {
        anyhow::anyhow!(
            "{}: {error}; a {} build declares the toolkit release it links as [package].runtime",
            spec.manifest_path.display(),
            platform.registry_name()
        )
    })
}

/// The manifest `tilolang package` signs for this build.
fn signed_manifest(
    spec: &AppPackageSpec,
    request: &PackageRequest,
    manifest_source: &str,
    desktop_arch: Option<PackageArch>,
    triple: Option<&str>,
    shipped: &[(String, PathBuf)],
) -> Result<tilo_app_package::Manifest> {
    if let (Some(arch), Some((_, module))) = (desktop_arch, shipped.first()) {
        return desktop_manifest(spec, request.platform, arch, manifest_source, module);
    }
    let arch = request
        .arch
        .or_else(|| triple.and_then(PackageArch::of_triple))
        .or_else(PackageArch::host)
        .ok_or_else(|| {
            anyhow::anyhow!(
                "cannot tell which architecture to build for on {}; pass --arch",
                std::env::consts::ARCH
            )
        })?;
    tilo_manifest(spec, manifest_source, arch)
}

/// The authored manifest, declaring exactly the architecture this build is for: the level it names for
/// that architecture, else the floor the scaffolded `.cargo/config.toml` builds at (`x86-64-v3`,
/// generic ARMv8-A). A package never claims a build it does not carry.
fn tilo_manifest(
    spec: &AppPackageSpec,
    manifest_source: &str,
    arch: PackageArch,
) -> Result<tilo_app_package::Manifest> {
    use tilo_app_package::manifest::{AArch64Level, IsaRequirements, X86_64Level};
    let mut manifest = tilo_app_package::Manifest::from_toml_str(manifest_source)
        .with_context(|| format!("parsing {}", spec.manifest_path.display()))?;
    let declared = manifest.package.isa;
    let undeclared = declared.x86_64.is_none() && declared.aarch64.is_none();
    manifest.package.isa = match arch {
        PackageArch::X86_64 => IsaRequirements {
            x86_64: declared
                .x86_64
                .or_else(|| undeclared.then_some(X86_64Level::V3)),
            aarch64: None,
        },
        PackageArch::Aarch64 => IsaRequirements {
            x86_64: None,
            aarch64: declared
                .aarch64
                .or_else(|| undeclared.then_some(AArch64Level::Armv8A)),
        },
    };
    if manifest.package.isa.x86_64.is_none() && manifest.package.isa.aarch64.is_none() {
        bail!(
            "{}: [package.isa] names other architectures, not {}, which this build is for",
            spec.manifest_path.display(),
            arch.as_str()
        );
    }
    Ok(manifest)
}

fn package_profile(request: &PackageRequest, thin: bool) -> Result<String> {
    let profile = request
        .profile
        .clone()
        .unwrap_or_else(|| if thin { "thin-app" } else { "release" }.to_owned());
    validate_profile_name(&profile)?;
    Ok(profile)
}

/// Prints where the staged package's bytes go and refuses it when it exceeds the app's `[budget]`,
/// before anything replaces `output`.
fn within_budget(
    payload: &Path,
    entrypoints: &[PathBuf],
    archive: u64,
    (budget, platform): (size::Budget, PackagePlatform),
    output: &Path,
) -> Result<size::SizeReport> {
    let limit = tilo_app_package::platform_size_limit(platform.registry_name());
    let size = size::SizeReport::measure(payload, entrypoints, archive, budget, limit)?;
    eprintln!("{}", size.render());
    let overruns = size.overruns();
    if !overruns.is_empty() {
        let kept = if output.exists() {
            "the previous package was kept"
        } else {
            "nothing was written"
        };
        bail!(
            "over budget, so {kept} at {}:\n  {}",
            output.display(),
            overruns.join("\n  ")
        );
    }
    Ok(size)
}

/// The publisher identity at `path`, relative to the app, or an ephemeral one when none is given.
fn signing_identity(
    app_dir: &Path,
    path: Option<&Path>,
) -> Result<tilo_app_package::SigningIdentity> {
    let Some(path) = path else {
        if let Some(key) =
            app_registry::publisher::key::discover(&app_registry::publisher::key::machine_store())?
        {
            eprintln!(
                "[tilolang] signing with publisher key {}",
                app_registry::publisher::key::public_hex(&key)
            );
            return Ok(tilo_app_package::SigningIdentity::from_seed(
                &key.to_bytes(),
            ));
        }
        eprintln!(
            "[tilolang] no --identity or publisher key; signing with an ephemeral key the registry will not accept"
        );
        return Ok(tilo_app_package::SigningIdentity::generate());
    };
    pack::load_identity(&absolute_from(app_dir, path))
}

fn load_app_package_spec(app_dir: PathBuf) -> Result<AppPackageSpec> {
    let cargo_path = app_dir.join("Cargo.toml");
    let cargo_source = std::fs::read_to_string(&cargo_path)
        .with_context(|| format!("reading {}", cargo_path.display()))?;
    let cargo: toml::Table = cargo_source
        .parse()
        .with_context(|| format!("parsing {}", cargo_path.display()))?;
    let cargo_package = cargo
        .get("package")
        .and_then(|package| package.get("name"))
        .and_then(toml::Value::as_str)
        .ok_or_else(|| anyhow::anyhow!("Cargo.toml is missing [package].name"))?
        .to_owned();
    let thin_feature = cargo
        .get("features")
        .and_then(|features| features.get("thin"))
        .is_some();
    let links_toolkit_dylib = cargo
        .get("dependencies")
        .and_then(|dependencies| dependencies.get("runtime-dylib"))
        .is_some();
    let android_app = cargo
        .get("package")
        .and_then(|package| package.get("metadata"))
        .and_then(|metadata| metadata.get("tilo-app"));
    let declared = |name: &str| {
        android_app
            .and_then(|app| app.get(name))
            .and_then(toml::Value::as_bool)
            .unwrap_or(false)
    };
    let unified_push = declared("unified-push");
    let home_widget = declared("home-widget");

    let manifest_path = app_dir.join("tilo-app.toml");
    let manifest_source = std::fs::read_to_string(&manifest_path)
        .with_context(|| format!("reading {}", manifest_path.display()))?;
    let manifest = tilo_app_package::Manifest::from_toml_str(&manifest_source)
        .with_context(|| format!("parsing {}", manifest_path.display()))?;
    let entrypoint = manifest
        .entrypoint
        .as_ref()
        .ok_or_else(|| anyhow::anyhow!("tilo-app.toml declares no package entrypoint"))?;
    let gui_bin = entrypoint
        .gui_bin_path()
        .and_then(|path| path.file_name())
        .and_then(|name| name.to_str())
        .map(str::to_owned);
    let mut payload_paths = Vec::new();
    if let Some(path) = entrypoint.gui_bin_path() {
        payload_paths.push(path.clone());
    }
    if let Some(path) = entrypoint.cli_bin_path()
        && !payload_paths.contains(path)
    {
        payload_paths.push(path.clone());
    }
    if payload_paths.is_empty() {
        bail!("tilo-app.toml declares no package entrypoint");
    }
    let entrypoints = payload_paths
        .into_iter()
        .map(|payload_path| {
            let cargo_bin = payload_path
                .file_name()
                .and_then(|name| name.to_str())
                .filter(|name| !name.is_empty())
                .ok_or_else(|| {
                    anyhow::anyhow!(
                        "entrypoint {} has no UTF-8 binary name",
                        payload_path.display()
                    )
                })?
                .to_owned();
            Ok((cargo_bin, payload_path))
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(AppPackageSpec {
        app_dir,
        cargo_package,
        manifest_path,
        entrypoints,
        gui_bin,
        thin_feature,
        links_toolkit_dylib,
        unified_push,
        home_widget,
    })
}

/// What [`build_entrypoints`] compiles: `bins` for `triple` (the host when `None`), linked against the
/// OS toolkit when `thin`.
struct BuildPlan<'a> {
    bins: &'a [(String, PathBuf)],
    triple: Option<&'a str>,
    thin: bool,
    profile: &'a str,
}

/// Point the build at the signed native SDK's canonical cohort wrapper, so the app and the toolkit
/// come from one checkout and one compiler.
#[cfg(target_os = "linux")]
fn configure_sdk_graph(
    command: &mut ProcessCommand,
    spec: &AppPackageSpec,
    plan: &BuildPlan<'_>,
    features: &mut Vec<String>,
) -> Result<()> {
    let root = find_repo_root(&spec.app_dir)
        .filter(|_| app_is_workspace_member(&spec.app_dir))
        .context("native SDK packaging requires a checkout workspace app; scaffold with tilolang new in the SDK checkout")?;
    *features =
        native_sdk::configure_graph(command, &root, plan.profile, &spec.cargo_package, features)?;
    if let Some(target) = plan.triple {
        command.arg("--target").arg(target);
    }
    Ok(())
}

fn build_entrypoints(
    spec: &AppPackageSpec,
    plan: &BuildPlan<'_>,
    request: &PackageRequest,
) -> Result<HashMap<String, PathBuf>> {
    #[cfg(target_os = "linux")]
    if request
        .sdk
        .as_ref()
        .is_some_and(|sdk| sdk.compiler.is_some())
    {
        return native_sdk::compiler::build(spec, plan, request);
    }
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| OsString::from("cargo"));
    let mut command = ProcessCommand::new(&cargo);
    command
        .arg("build")
        .arg("--manifest-path")
        .arg(spec.app_dir.join("Cargo.toml"))
        .arg("--profile")
        .arg(plan.profile)
        .arg("--message-format=json-render-diagnostics")
        .current_dir(&spec.app_dir)
        .stdout(Stdio::piped());
    for (cargo_bin, _) in plan.bins {
        command.arg("--bin").arg(cargo_bin);
    }
    let mut features = request.features.clone();
    #[cfg(target_os = "linux")]
    let against_sdk = request.sdk.is_some();
    // A signed native SDK is a Linux runtime bundle; no other platform selects one.
    #[cfg(not(target_os = "linux"))]
    let against_sdk = false;
    if against_sdk {
        #[cfg(target_os = "linux")]
        configure_sdk_graph(&mut command, spec, plan, &mut features)?;
    } else if plan.thin {
        let triple = if let Some(target) = plan.triple {
            target.to_owned()
        } else {
            host_triple(&spec.app_dir)?
        };
        let (key, flags) = prefer_dynamic_rustflags(&triple);
        command.arg("--target").arg(&triple).env(key, flags);
        if !features.iter().any(|feature| feature == "thin") {
            features.push("thin".to_owned());
        }
    } else if let Some(target) = plan.triple {
        command.arg("--target").arg(target);
    }
    if request.no_default_features {
        command.arg("--no-default-features");
    }
    if !features.is_empty() {
        command.arg("--features").arg(features.join(","));
    }
    let mut child = command.spawn().map_err(|error| {
        not_started(&cargo, format!("{} build", cargo.to_string_lossy()), error)
    })?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| anyhow::anyhow!("Cargo build has no artifact stream"))?;
    let expected_manifest = spec
        .app_dir
        .join("Cargo.toml")
        .canonicalize()
        .unwrap_or_else(|_| spec.app_dir.join("Cargo.toml"));
    let mut artifacts = HashMap::new();
    for line in BufReader::new(stdout).lines() {
        let line = line.context("reading Cargo artifact stream")?;
        collect_cargo_message(&line, &expected_manifest, &mut artifacts);
        #[cfg(target_os = "linux")]
        if request.sdk.is_some() {
            native_sdk::collect_toolkit(&line, &spec.app_dir, &mut artifacts)?;
        }
    }
    let status = child.wait().context("waiting for Cargo build")?;
    if !status.success() {
        // Asked only now: Cargo may have compiled on another machine, which needs none of this one's
        // development files.
        if plan.thin
            && plan.triple.is_none()
            && let Some(hint) = native_libs::thin_build_failure_hint()
        {
            bail!("Cargo package build failed with {status}\n{hint}");
        }
        bail!("Cargo package build failed with {status}");
    }
    for (cargo_bin, _) in plan.bins {
        if !artifacts.contains_key(cargo_bin) {
            bail!("Cargo build completed without reporting binary {cargo_bin}");
        }
    }
    Ok(artifacts)
}

fn collect_cargo_message(
    line: &str,
    expected_manifest: &Path,
    artifacts: &mut HashMap<String, PathBuf>,
) {
    let Ok(message) = serde_json::from_str::<serde_json::Value>(line) else {
        eprintln!("{line}");
        return;
    };
    if message.get("reason").and_then(serde_json::Value::as_str) == Some("compiler-message") {
        if let Some(rendered) = message
            .get("message")
            .and_then(|message| message.get("rendered"))
            .and_then(serde_json::Value::as_str)
        {
            eprint!("{rendered}");
        }
        return;
    }
    if message.get("reason").and_then(serde_json::Value::as_str) != Some("compiler-artifact") {
        return;
    }
    let manifest_matches = message
        .get("manifest_path")
        .and_then(serde_json::Value::as_str)
        .map(Path::new)
        // Cargo reports the path it was given; the caller's is canonical, and a path through a symlink
        // (macOS's /tmp, a CARGO_HOME under it) differs from it only in spelling.
        .is_some_and(|path| {
            path == expected_manifest
                || path
                    .canonicalize()
                    .is_ok_and(|path| path == expected_manifest)
        });
    if !manifest_matches {
        return;
    }
    let Some(name) = message
        .get("target")
        .and_then(|target| target.get("name"))
        .and_then(serde_json::Value::as_str)
    else {
        return;
    };
    if let Some(executable) = message
        .get("executable")
        .and_then(serde_json::Value::as_str)
    {
        artifacts.insert(name.to_owned(), PathBuf::from(executable));
    }
    let Some(files) = message
        .get("filenames")
        .and_then(serde_json::Value::as_array)
    else {
        return;
    };
    for file in files {
        let Some(path) = file.as_str() else {
            continue;
        };
        if Path::new(path)
            .extension()
            .is_some_and(|extension| extension == "so")
        {
            artifacts.insert(format!("dylib:{name}"), PathBuf::from(path));
        }
    }
}

fn copy_payload_tree(source: &Path, destination: &Path) -> Result<()> {
    for entry in std::fs::read_dir(source)
        .with_context(|| format!("reading payload overlay {}", source.display()))?
    {
        let entry = entry?;
        let file_type = entry.file_type()?;
        let target = destination.join(entry.file_name());
        if file_type.is_symlink() {
            bail!(
                "payload overlay contains unsupported symlink {}",
                entry.path().display()
            );
        }
        if file_type.is_dir() {
            std::fs::create_dir_all(&target)?;
            copy_payload_tree(&entry.path(), &target)?;
        } else if file_type.is_file() {
            std::fs::copy(entry.path(), &target)?;
            std::fs::set_permissions(&target, entry.metadata()?.permissions())?;
        }
    }
    Ok(())
}

fn absolute_from(base: &Path, path: &Path) -> PathBuf {
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        base.join(path)
    }
}

fn validate_profile_name(profile: &str) -> Result<()> {
    if profile.is_empty()
        || !profile
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
    {
        bail!("invalid Cargo profile {profile:?}");
    }
    Ok(())
}

static DEV_STOP_REQUESTED: AtomicBool = AtomicBool::new(false);

/// Run an app and restart it after relevant source or asset changes.
///
/// The app and Cargo children share a dedicated process group, so every
/// restart and Ctrl-C stops the previous application before starting another.
/// After the initial launch, changes are compiled while the last good app
/// remains alive. An app that links the shared toolkit reloads each open
/// window in that same process. Any other app is replaced by the new binary.
/// A failed build leaves the running app and the watcher alive for the next edit.
///
/// # Errors
///
/// Returns an error when the app cannot be resolved, its initial preflight
/// fails, signal handlers cannot be installed, or filesystem watching cannot
/// be started. On success, returns one timing record per reload when
/// `request.timings` is set.
pub fn dev_app(start: &Path, request: &DevRequest) -> Result<Vec<serde_json::Value>> {
    let app_dir = resolve_app_dir(start)?;
    let initial = dev_run_plan(&app_dir, request)?;
    let roots = dev_watch_roots(&app_dir, request.watch_ui)?;
    let (event_tx, event_rx) = mpsc::channel();
    let source_revision = Arc::new(AtomicU64::new(0));
    let callback_revision = Arc::clone(&source_revision);
    let callback_roots = roots.clone();
    let _watches = watch_dev_roots(&roots, move |event| {
        if event_requires_restart(event, &callback_roots) {
            callback_revision.fetch_add(1, Ordering::Release);
        }
        let _ = event_tx.send(event.clone());
    })?;
    let _signals = DevSignalGuard::install()?;
    provide_runtime_host(&app_dir);
    let _runtime = DevRuntimeGuard;
    eprintln!(
        "[tilolang] watching {}",
        roots
            .iter()
            .map(|root| root.display().to_string())
            .collect::<Vec<_>>()
            .join(", ")
    );
    let mut sources = snapshot_restart_sources(&roots).unwrap_or_default();
    let mut dev = dev_reload::DevLoop::new(
        dev_session_dir(&app_dir),
        request.timings,
        Arc::clone(&source_revision),
        request.profile.clone(),
    );
    // The first process has to be the prefer-dynamic host. A static binary links its own `ui`, so the
    // library built on the next save cannot run inside those windows.
    let mut child = if reloads_in_place(&app_dir, request.profile()) {
        None
    } else {
        spawn_dev_child_reported(&initial)
    };
    if child.is_none()
        && reloads_in_place(&app_dir, request.profile())
        && rebuild_running_dev_app(
            &initial,
            request,
            &mut child,
            &event_rx,
            &roots,
            &mut sources,
            &mut dev,
        )
    {
        stop_dev_child(&mut child);
        eprintln!("[tilolang] stopped");
        return Ok(Vec::new());
    }
    'watching: while !DEV_STOP_REQUESTED.load(Ordering::Relaxed) {
        match watch_tick(&event_rx, &roots) {
            WatchTick::Stop => bail!("app file watcher stopped"),
            WatchTick::Rebuild => {
                dev.changed_at = Some(SystemTime::now());
                if rebuild_running_dev_app(
                    &initial,
                    request,
                    &mut child,
                    &event_rx,
                    &roots,
                    &mut sources,
                    &mut dev,
                ) {
                    break 'watching;
                }
            }
            WatchTick::Idle => {}
        }
        dev.poll();
        report_child_exit(&mut child);
    }
    dev.finish(Duration::from_secs(2));
    stop_dev_child(&mut child);
    eprintln!("[tilolang] stopped");
    Ok(std::mem::take(&mut dev.reports))
}

fn rebuild_running_dev_app(
    plan: &CargoPlan,
    request: &DevRequest,
    child: &mut Option<Child>,
    events: &mpsc::Receiver<Event>,
    roots: &[PathBuf],
    sources: &mut HashMap<PathBuf, (SystemTime, u64)>,
    dev: &mut dev_reload::DevLoop,
) -> bool {
    drain_until_quiet(events, roots, request.debounce);
    if reload_catalogs_without_build(plan, request.profile(), child.as_ref(), roots, sources) {
        dev.changed_at = None;
        return false;
    }
    loop {
        if let Some(next) = snapshot_restart_sources(roots) {
            *sources = next;
        }
        let mut timings = dev.start();
        if let Some(timings) = timings.as_mut() {
            let waited = SystemTime::now()
                .duration_since(timings.changed)
                .unwrap_or_default();
            timings.set("debounce", waited.as_secs_f64() * 1000.0);
        }
        report_child_exit(child);
        eprintln!("[tilolang] change detected; rebuilding");
        let building_revision = dev.source_revision.load(Ordering::Acquire);
        let in_place = reloads_in_place(&plan.app_dir, request.profile());
        let candidate = if in_place {
            build_in_place_dev_app_for_loop(
                plan,
                events,
                roots,
                child.is_none(),
                sources,
                dev,
                &mut timings,
            )
        } else {
            build_dev_candidate_interruptible(plan, request.profile(), Some(events), roots)
        };
        let queued_restart = drain_pending_restart_events(events, roots);
        let superseded =
            queued_restart || dev.source_revision.load(Ordering::Acquire) != building_revision;
        if DEV_STOP_REQUESTED.load(Ordering::Relaxed) {
            return true;
        }
        if superseded {
            eprintln!(
                "[tilolang] newer change arrived during the build; skipping the stale candidate"
            );
            dev.changed_at = Some(SystemTime::now());
            drain_until_quiet(events, roots, request.debounce);
            continue;
        }
        match candidate {
            Ok(DevCandidate::Built(executable)) => {
                if in_place
                    && let Some(running) = child.as_ref()
                    && reload_running_dev_app(running)
                {
                    eprintln!("[tilolang] build succeeded; reloading the open windows");
                    if let Some(timings) = timings {
                        dev.signalled(timings);
                    }
                } else if in_place {
                    eprintln!("[tilolang] build succeeded; opening the app");
                    *child = spawn_thin_dev_binary_reported(
                        &plan.app_dir,
                        &executable,
                        &request.forwarded,
                    );
                } else {
                    restart_dev_app(child, &plan.app_dir, &executable, &request.forwarded);
                }
            }
            Ok(DevCandidate::Superseded) => {
                eprintln!(
                    "[tilolang] newer change arrived during the build; skipping the stale candidate"
                );
                dev.changed_at = Some(SystemTime::now());
                drain_until_quiet(events, roots, request.debounce);
                continue;
            }
            Err(error) => {
                let state = if child.is_some() {
                    "keeping the last good app running"
                } else {
                    "waiting for another change"
                };
                eprintln!("[tilolang] build failed; {state}\n{error:#}");
            }
        }
        return false;
    }
}

fn reload_catalogs_without_build(
    plan: &CargoPlan,
    profile: Option<&str>,
    child: Option<&Child>,
    roots: &[PathBuf],
    sources: &mut HashMap<PathBuf, (SystemTime, u64)>,
) -> bool {
    let Some(running) = child else {
        return false;
    };
    if !reloads_in_place(&plan.app_dir, profile) {
        return false;
    }
    let Some(next) = snapshot_restart_sources(roots) else {
        return false;
    };
    let app_dir = plan
        .app_dir
        .canonicalize()
        .unwrap_or_else(|_| plan.app_dir.clone());
    let changed = changed_sources(sources, &next);
    if changed.is_empty()
        || !changed.iter().all(|path| is_locale_catalog(&app_dir, path))
        || !reload_running_dev_app(running)
    {
        return false;
    }
    *sources = next;
    eprintln!("[tilolang] catalogs changed; reloading strings without a build");
    true
}

/// Paths added, removed or restamped between two source snapshots.
fn changed_sources<'a>(
    before: &'a HashMap<PathBuf, (SystemTime, u64)>,
    after: &'a HashMap<PathBuf, (SystemTime, u64)>,
) -> Vec<&'a Path> {
    let mut changed = after
        .iter()
        .filter(|(path, stamp)| before.get(*path) != Some(stamp))
        .map(|(path, _)| path.as_path())
        .collect::<Vec<_>>();
    changed.extend(
        before
            .keys()
            .filter(|path| !after.contains_key(*path))
            .map(PathBuf::as_path),
    );
    changed
}

/// A Fluent catalog directly under the app's `locales/`.
fn is_locale_catalog(app_dir: &Path, path: &Path) -> bool {
    let Ok(relative) = path.strip_prefix(app_dir) else {
        return false;
    };
    let mut components = relative.components();
    components
        .next()
        .is_some_and(|first| first.as_os_str() == "locales")
        && components.next().is_some()
        && components.next().is_none()
        && relative
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("ftl"))
}

fn drain_pending_restart_events(events: &mpsc::Receiver<Event>, roots: &[PathBuf]) -> bool {
    let mut restart = false;
    for _ in 0..DEV_EVENT_DRAIN_LIMIT {
        match events.try_recv() {
            Ok(event) => restart |= event_requires_restart(&event, roots),
            Err(mpsc::TryRecvError::Empty | mpsc::TryRecvError::Disconnected) => return restart,
        }
    }
    restart
}

enum DevCandidate {
    Built(PathBuf),
    /// A source edit arrived while Cargo was running. That process was stopped.
    Superseded,
}

struct DevCargo {
    args: Vec<OsString>,
    env: Vec<(OsString, OsString)>,
    pick: DevPick,
}

enum DevPick {
    Executable(String),
    DynamicLibrary,
}

#[cfg(test)]
fn build_dev_candidate(plan: &CargoPlan) -> Result<PathBuf> {
    match build_dev_candidate_interruptible(plan, None, None, &[])? {
        DevCandidate::Built(executable) => Ok(executable),
        DevCandidate::Superseded => bail!("development build was cancelled without a watcher"),
    }
}

fn build_dev_candidate_interruptible(
    plan: &CargoPlan,
    profile: Option<&str>,
    events: Option<&mpsc::Receiver<Event>>,
    roots: &[PathBuf],
) -> Result<DevCandidate> {
    let manifest = plan.app_dir.join("Cargo.toml");
    let expected_binary = dev_binary_name(&manifest)?;
    let mut args = vec![
        OsString::from("build"),
        OsString::from("--manifest-path"),
        manifest.as_os_str().to_os_string(),
        OsString::from("--bin"),
        OsString::from(&expected_binary),
    ];
    args.extend(cargo_profile_args(profile));
    args.push(OsString::from("--message-format=json-render-diagnostics"));
    run_dev_cargo(
        plan,
        events,
        roots,
        &DevCargo {
            args,
            env: Vec::new(),
            pick: DevPick::Executable(expected_binary),
        },
        None,
    )
}

fn run_dev_cargo(
    plan: &CargoPlan,
    events: Option<&mpsc::Receiver<Event>>,
    roots: &[PathBuf],
    cargo: &DevCargo,
    mut span: Option<&mut RustcSpan>,
) -> Result<DevCandidate> {
    let manifest = plan.app_dir.join("Cargo.toml");
    let expected_manifest = manifest.canonicalize().unwrap_or_else(|_| manifest.clone());
    let mut command = ProcessCommand::new(&plan.program);
    command
        .args(&cargo.args)
        .envs(cargo.env.iter().map(|(key, value)| (key, value)))
        .current_dir(&plan.app_dir)
        .stdin(Stdio::inherit())
        .stderr(Stdio::inherit())
        .stdout(Stdio::piped());
    #[cfg(unix)]
    command.process_group(0);
    let mut build = command.spawn().map_err(|error| {
        let doing = format!("{} build", plan.program.to_string_lossy());
        not_started(&plan.program, doing, error)
    })?;
    let stdout = build
        .stdout
        .take()
        .ok_or_else(|| anyhow::anyhow!("Cargo build has no artifact stream"))?;
    let (line_tx, line_rx) = mpsc::channel();
    std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines() {
            if line_tx.send(line).is_err() {
                break;
            }
        }
    });
    let mut artifacts = HashMap::new();
    loop {
        if DEV_STOP_REQUESTED.load(Ordering::Relaxed) {
            terminate_build_child(&mut build);
            bail!("development stopped");
        }
        if events.is_some_and(|events| newer_source_during_build(events, roots)) {
            terminate_build_child(&mut build);
            return Ok(DevCandidate::Superseded);
        }
        while let Ok(line) = line_rx.try_recv() {
            let line = line.context("reading Cargo development artifact stream")?;
            collect_cargo_message(&line, &expected_manifest, &mut artifacts);
        }
        match build.try_wait() {
            Ok(Some(status)) => {
                while let Ok(line) = line_rx.recv() {
                    let line = line.context("reading Cargo development artifact stream")?;
                    collect_cargo_message(&line, &expected_manifest, &mut artifacts);
                }
                if !status.success() {
                    bail!("Cargo development build failed with {status}");
                }
                let artifact = match &cargo.pick {
                    DevPick::Executable(name) => artifacts.remove(name).with_context(|| {
                        format!(
                            "Cargo build completed without reporting executable {name:?}; set package.default-run when the app has multiple binaries"
                        )
                    })?,
                    DevPick::DynamicLibrary => artifacts
                        .into_iter()
                        .find(|(name, _)| name.starts_with("dylib:"))
                        .map(|(_, path)| path)
                        .context("Cargo build completed without reporting a shared library")?,
                };
                return Ok(DevCandidate::Built(artifact));
            }
            Ok(None) => {}
            Err(error) => return Err(error).context("waiting for Cargo development build"),
        }
        #[cfg(unix)]
        if let Some(span) = span.as_mut() {
            span.observe(build.id());
        }
        std::thread::sleep(Duration::from_millis(if span.is_some() { 5 } else { 20 }));
    }
}

fn newer_source_during_build(events: &mpsc::Receiver<Event>, roots: &[PathBuf]) -> bool {
    drain_pending_restart_events(events, roots)
}

fn terminate_build_child(child: &mut Child) {
    #[cfg(unix)]
    {
        let root = child.id();
        let pids = descendant_pids(root);
        if let Ok(pid) = i32::try_from(root) {
            // SAFETY: the build was spawned as its own process group. Negating that pid signals Cargo
            // and the rustc children that inherited it.
            unsafe {
                libc::kill(pid.saturating_neg(), libc::SIGKILL);
            }
        }
        for pid in pids {
            if let Ok(pid) = i32::try_from(pid) {
                // SAFETY: `pid` is the build process or a descendant recorded from /proc before the
                // signal. SIGKILL is the cancel.
                unsafe {
                    libc::kill(pid, libc::SIGKILL);
                }
            }
        }
    }
    let _ = child.kill();
    let _ = child.wait();
}

/// The process and every descendant, found from `/proc/<pid>/status` `PPid`.
///
/// `/proc/<pid>/task/<pid>/children` is empty on kernels built without `CONFIG_PROC_CHILDREN`, which is
/// how a cancelled `sleep` survived the process-group signal in CI.
#[cfg(unix)]
fn descendant_pids(root: u32) -> Vec<u32> {
    let mut by_parent: HashMap<u32, Vec<u32>> = HashMap::new();
    if let Ok(entries) = std::fs::read_dir("/proc") {
        for entry in entries.flatten() {
            let Ok(pid) = entry.file_name().to_string_lossy().parse::<u32>() else {
                continue;
            };
            let Some(parent) = parent_pid(pid) else {
                continue;
            };
            by_parent.entry(parent).or_default().push(pid);
        }
    }
    let mut pids = vec![root];
    let mut cursor = 0usize;
    while let Some(pid) = pids.get(cursor).copied() {
        cursor = cursor.saturating_add(1);
        if let Some(children) = by_parent.get(&pid) {
            for child in children {
                if !pids.contains(child) {
                    pids.push(*child);
                }
            }
        }
    }
    pids
}

#[cfg(unix)]
fn parent_pid(pid: u32) -> Option<u32> {
    let text = std::fs::read_to_string(format!("/proc/{pid}/status")).ok()?;
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("PPid:") {
            return rest.trim().parse().ok();
        }
    }
    None
}

fn dev_binary_name(manifest: &Path) -> Result<String> {
    let source = std::fs::read_to_string(manifest)
        .with_context(|| format!("reading {}", manifest.display()))?;
    let value = source
        .parse::<toml::Table>()
        .with_context(|| format!("parsing {}", manifest.display()))?;
    let package = value
        .get("package")
        .and_then(toml::Value::as_table)
        .with_context(|| format!("{} has no [package] table", manifest.display()))?;
    package
        .get("default-run")
        .or_else(|| package.get("name"))
        .and_then(toml::Value::as_str)
        .map(str::to_owned)
        .with_context(|| format!("{} has no package name", manifest.display()))
}

/// Whether the app keeps its sample data and screenshot scenarios behind a `samples` feature. Release
/// builds leave it off; the runs and scenario suites this tool starts are development runs, so they
/// turn it on.
fn declares_samples_feature(manifest: &Path) -> bool {
    std::fs::read_to_string(manifest)
        .ok()
        .and_then(|source| source.parse::<toml::Table>().ok())
        .and_then(|value| {
            value
                .get("features")
                .and_then(|features| features.get("samples"))
                .map(|_| ())
        })
        .is_some()
}

fn samples_feature_args() -> [OsString; 2] {
    [OsString::from("--features"), OsString::from("samples")]
}

fn cargo_package_name(manifest: &Path) -> Result<String> {
    let source = std::fs::read_to_string(manifest)
        .with_context(|| format!("reading {}", manifest.display()))?;
    let value = source
        .parse::<toml::Table>()
        .with_context(|| format!("parsing {}", manifest.display()))?;
    value
        .get("package")
        .and_then(|package| package.get("name"))
        .and_then(toml::Value::as_str)
        .map(str::to_owned)
        .with_context(|| format!("{} has no package name", manifest.display()))
}

fn dev_watch_roots(app_dir: &Path, watch_ui: bool) -> Result<Vec<PathBuf>> {
    let mut roots = vec![
        app_dir
            .canonicalize()
            .with_context(|| format!("resolving app watch root {}", app_dir.display()))?,
    ];
    if watch_ui && let Some(sdk_dir) = local_ui_dependency(app_dir)? {
        if !roots.iter().any(|root| sdk_dir.starts_with(root)) {
            roots.push(sdk_dir.clone());
        }
        // The toolkit's sources an app is drawn from: the SDK's `ui-core` entry is the app
        // runner, which draws with the widgets (`tilo-ui`, at crates/ui/ui-core) over the base
        // (`tilo-ui-base`), and an edit to any of the three rebuilds the app.
        if let Some(runner_dir) = local_dependency(&sdk_dir, "ui-core")? {
            for dependency in ["tilo-ui", "tilo-ui-base"] {
                if let Some(toolkit_dir) = local_dependency(&runner_dir, dependency)?
                    && !roots.iter().any(|root| toolkit_dir.starts_with(root))
                {
                    roots.push(toolkit_dir);
                }
            }
            if !roots.iter().any(|root| runner_dir.starts_with(root)) {
                roots.push(runner_dir);
            }
        }
    }
    Ok(roots)
}

fn local_ui_dependency(app_dir: &Path) -> Result<Option<PathBuf>> {
    local_dependency(app_dir, "ui")
}

fn local_dependency(app_dir: &Path, dependency_name: &str) -> Result<Option<PathBuf>> {
    let manifest_path = app_dir.join("Cargo.toml");
    let source = std::fs::read_to_string(&manifest_path)
        .with_context(|| format!("reading {}", manifest_path.display()))?;
    let manifest = source
        .parse::<toml::Table>()
        .with_context(|| format!("parsing {}", manifest_path.display()))?;
    let targets = manifest
        .get("target")
        .and_then(toml::Value::as_table)
        .into_iter()
        .flat_map(toml::Table::values);
    let Some(path) = manifest
        .get("dependencies")
        .into_iter()
        .chain(targets.filter_map(|target| target.get("dependencies")))
        .filter_map(|dependencies| dependencies.get(dependency_name))
        .find_map(|dependency| dependency.get("path").and_then(toml::Value::as_str))
    else {
        return Ok(None);
    };
    let resolved = app_dir.join(path).canonicalize().with_context(|| {
        format!(
            "resolving local {dependency_name} dependency {}",
            app_dir.join(path).display()
        )
    })?;
    Ok(Some(resolved))
}

fn watch_dev_roots(
    roots: &[PathBuf],
    on_event: impl Fn(&Event) + Clone + Send + 'static,
) -> Result<Vec<ChangeWatch>> {
    roots
        .iter()
        .map(|root| {
            let on_event = on_event.clone();
            tilo_files::native::Watcher::tree(root)
                .skip(|directory| {
                    ignored_watch_component(directory.file_name().and_then(|name| name.to_str()))
                })
                .start(move |events| events.iter().for_each(&on_event))
                .with_context(|| format!("watching {}", root.display()))
        })
        .collect()
}

const DEV_EVENT_DRAIN_LIMIT: usize = 128;

#[derive(Debug)]
enum WatchTick {
    Idle,
    Rebuild,
    Stop,
}

fn watch_tick(events: &mpsc::Receiver<Event>, roots: &[PathBuf]) -> WatchTick {
    match events.recv_timeout(Duration::from_millis(100)) {
        Ok(event) if event_requires_restart(&event, roots) => WatchTick::Rebuild,
        Ok(_) | Err(RecvTimeoutError::Timeout) => WatchTick::Idle,
        Err(RecvTimeoutError::Disconnected) => WatchTick::Stop,
    }
}

fn source_watch_directories(root: &Path) -> Result<Vec<PathBuf>> {
    let mut found = Vec::new();
    let mut pending = vec![root.to_path_buf()];
    while let Some(directory) = pending.pop() {
        if ignored_watch_path(&directory, root) {
            continue;
        }
        let entries = std::fs::read_dir(&directory)
            .with_context(|| format!("reading watch directory {}", directory.display()))?;
        found.push(directory);
        for entry in entries {
            let entry = entry?;
            if entry.file_type()?.is_dir() {
                pending.push(entry.path());
            }
        }
    }
    Ok(found)
}

fn ignored_watch_path(path: &Path, root: &Path) -> bool {
    path.strip_prefix(root).is_ok_and(|relative| {
        relative
            .components()
            .any(|component| ignored_watch_component(component.as_os_str().to_str()))
    })
}

fn ignored_watch_component(component: Option<&str>) -> bool {
    matches!(component, Some("target" | ".git" | ".idea" | ".vscode"))
}

/// Modification time and length of every file that would restart the app. `None` when every watch root
/// is unreadable, so a failed scan is not mistaken for a deletion. One unreadable directory is skipped.
fn snapshot_restart_sources(roots: &[PathBuf]) -> Option<HashMap<PathBuf, (SystemTime, u64)>> {
    let mut stamps = HashMap::new();
    let mut saw_root = false;
    for root in roots {
        let Ok(directories) = source_watch_directories(root) else {
            continue;
        };
        saw_root = true;
        for directory in directories {
            let Ok(entries) = std::fs::read_dir(&directory) else {
                continue;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                if !restart_path(&path, roots) {
                    continue;
                }
                let Ok(metadata) = entry.metadata() else {
                    continue;
                };
                if metadata.is_dir() {
                    continue;
                }
                let modified = metadata.modified().unwrap_or(SystemTime::UNIX_EPOCH);
                stamps.insert(path, (modified, metadata.len()));
            }
        }
    }
    saw_root.then_some(stamps)
}

fn event_requires_restart(event: &Event, roots: &[PathBuf]) -> bool {
    event.kind == ChangeKind::Rescan || restart_path(&event.path, roots)
}

fn restart_path(path: &Path, roots: &[PathBuf]) -> bool {
    let relative = roots.iter().find_map(|root| path.strip_prefix(root).ok());
    let Some(relative) = relative else {
        return false;
    };
    if relative.as_os_str().is_empty() {
        return false;
    }
    if relative
        .components()
        .any(|component| ignored_watch_component(component.as_os_str().to_str()))
    {
        return false;
    }
    // LiveUi hot-reloads `ui/*.json` when TILO_UI_GRAPH_DIR is set; restarting would wipe
    // process-local state the graph edit is meant to preserve.
    if relative
        .components()
        .next()
        .is_some_and(|component| component.as_os_str() == "ui")
        && relative
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("json"))
    {
        return false;
    }
    let Some(name) = relative.file_name().and_then(|name| name.to_str()) else {
        return true;
    };
    let temporary_extension = relative.extension().is_some_and(|extension| {
        extension.eq_ignore_ascii_case("swp") || extension.eq_ignore_ascii_case("tmp")
    });
    name != "Cargo.lock" && !name.ends_with('~') && !name.starts_with(".#") && !temporary_extension
}

fn drain_until_quiet(events: &mpsc::Receiver<Event>, roots: &[PathBuf], quiet: Duration) {
    let mut deadline = Instant::now().checked_add(quiet);
    loop {
        if DEV_STOP_REQUESTED.load(Ordering::Relaxed) {
            return;
        }
        let Some(until) = deadline else {
            return;
        };
        let remaining = until.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return;
        }
        let poll = remaining.min(Duration::from_millis(100));
        match events.recv_timeout(poll) {
            Ok(event) => {
                if event_requires_restart(&event, roots) {
                    deadline = Instant::now().checked_add(quiet);
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
    }
}

fn attach_live_graph_env(command: &mut ProcessCommand, app_dir: &Path) {
    let ui_dir = app_dir.join("ui");
    if ui_dir.is_dir() {
        command.env("TILO_UI_GRAPH_DIR", ui_dir);
    }
}

/// Directory outside the watched app tree. The running app writes its document, route, and caret here
/// on SIGTERM; the next process reads them back.
fn dev_session_dir(app_dir: &Path) -> PathBuf {
    use std::hash::{Hash, Hasher};
    let identity = app_dir
        .canonicalize()
        .unwrap_or_else(|_| app_dir.to_path_buf());
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    identity.hash(&mut hasher);
    std::env::temp_dir().join(format!("tilo-dev-{:016x}", hasher.finish()))
}

/// The environment of an app `dev` starts: its dev session, its runtime host, and inside a Tilo session
/// the shell's file chooser. Returns this process's end of the chooser connection, to keep until the
/// app has started. Compile the app's `surface.toml` and name the compiled surface to the app,
/// by path and hash, as its launcher names the one its package ships: the app reads it from
/// there.
/// The font artifact cache the command prepared Tilo's fonts in, when it did: every app it starts
/// is told it (`TILO_FONT_ASSET_CACHE`), so an app run with a cache directory of its own (a
/// scenario's isolated state) still finds the fonts there.
static FONT_ARTIFACT_CACHE: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

/// Name the font artifact cache that holds the catalog the apps this command starts set text in.
pub fn keep_font_artifact_cache(cache: PathBuf) {
    let _ = FONT_ARTIFACT_CACHE.set(cache);
}

fn attach_surface_env(command: &mut ProcessCommand, app_dir: &Path) {
    if let Some(cache) = FONT_ARTIFACT_CACHE.get() {
        command.env("TILO_FONT_ASSET_CACHE", cache);
    }
    let Ok(Some(file)) = tilo_surface_compile::write_compiled(app_dir) else {
        return;
    };
    let Ok(bytes) = std::fs::read(&file) else {
        return;
    };
    let file = file.canonicalize().unwrap_or(file);
    command.env("TILO_SURFACE", &file).env(
        "TILO_SURFACE_HASH",
        blake3::hash(&bytes).to_hex().to_string(),
    );
}

fn attach_dev_session_env(command: &mut ProcessCommand, app_dir: &Path) -> Option<DevChooser> {
    attach_surface_env(command, app_dir);
    let dir = dev_session_dir(app_dir);
    if let Err(error) = std::fs::create_dir_all(&dir) {
        eprintln!(
            "[tilolang] cannot keep the dev session at {}: {error}",
            dir.display()
        );
        return None;
    }
    command.env("TILO_DEV_SESSION", dir);
    if let Some(runtime) = DEV_RUNTIME.get().and_then(Option::as_ref) {
        command
            .env("TILO_RUNTIME_BINARY", &runtime.host)
            .env("TILO_RUNTIME_PROFILE", &runtime.profile);
    }
    #[cfg(target_os = "linux")]
    {
        let mut kept: Vec<std::os::fd::OwnedFd> =
            attach_model_gateway(command, app_dir).into_iter().collect();
        kept.extend(attach_session_chooser(command, app_dir));
        kept.extend(attach_session_clipboard(command, app_dir));
        Some(kept)
    }
    #[cfg(not(target_os = "linux"))]
    {
        None
    }
}

/// `dev`'s ends of the connections it made for an app it started: the file chooser, and the services it
/// hands over as the launcher does.
#[cfg(target_os = "linux")]
type DevChooser = Vec<std::os::fd::OwnedFd>;
#[cfg(not(target_os = "linux"))]
type DevChooser = ();

/// The workspace in front of the Tilo session this command runs in, as its shell publishes it; `None`
/// outside a session.
#[cfg(target_os = "linux")]
fn session_workspace() -> Option<String> {
    let session = tilo_paths::login::session_dir(std::env::var_os("XDG_RUNTIME_DIR"))?;
    let workspace =
        std::fs::read_to_string(session.join(tilo_paths::login::WORKSPACE_ID_FILE)).ok()?;
    let workspace = workspace.trim();
    (!workspace.is_empty()).then(|| workspace.to_owned())
}

/// Hand the app the session's model gateway when its manifest declares it, connected and named for
/// the app the way the launcher does (`runtime_portal::session_services`), so features served by the
/// gateway (Canvas's select subject, Photos' analysis) work in a dev session as they do in a login.
/// Nothing is attached when no gateway runs in the session.
#[cfg(target_os = "linux")]
fn attach_model_gateway(
    command: &mut ProcessCommand,
    app_dir: &Path,
) -> Option<std::os::fd::OwnedFd> {
    use runtime_portal::session_services::{MODEL_GATEWAY, write_app_id};
    let source = std::fs::read_to_string(app_dir.join("tilo-app.toml")).ok()?;
    let manifest = tilo_app_package::Manifest::from_toml_str(&source).ok()?;
    manifest.sandbox.services.get(MODEL_GATEWAY)?;
    // A dev session may run without one: what the app requires, it runs without here, and says
    // what is missing.
    let path = tilo_paths::xdg::service_socket(MODEL_GATEWAY);
    let connected = tilo_files::native::socket::connect(&path).and_then(|mut stream| {
        write_app_id(&mut stream, &manifest.package.id)?;
        Ok(stream)
    });
    match connected {
        Ok(stream) => hand_service(command, MODEL_GATEWAY, stream.into()),
        Err(error) => {
            eprintln!(
                "[tilolang] no model gateway answers at {} ({error}); the app runs without it",
                path.display()
            );
            None
        }
    }
}

/// Hand the app the session shell's file chooser, the way the launcher hands one to an app the shell
/// starts: connected on the app's behalf and named for the app and the workspace it runs in before the
/// app holds it. Inside a Tilo session that runs no desktop portal this is how an app chooses files;
/// elsewhere nothing is attached. The returned descriptor is this process's end, kept until the app has
/// started.
#[cfg(target_os = "linux")]
fn attach_session_chooser(
    command: &mut ProcessCommand,
    app_dir: &Path,
) -> Option<std::os::fd::OwnedFd> {
    use runtime_portal::session_services::{CHOOSER, write_chooser_handshake};
    let workspace = session_workspace()?;
    let source = std::fs::read_to_string(app_dir.join("tilo-app.toml")).ok()?;
    let manifest = tilo_app_package::Manifest::from_toml_str(&source).ok()?;
    let path = tilo_paths::xdg::service_socket(CHOOSER);
    if !path.exists() {
        return None;
    }
    let connected = tilo_files::native::socket::connect(&path).and_then(|mut stream| {
        write_chooser_handshake(&mut stream, &manifest.package.id, &workspace)?;
        Ok(stream)
    });
    match connected {
        Ok(stream) => hand_service(command, CHOOSER, stream.into()),
        Err(error) => {
            eprintln!("[tilolang] the session's file chooser is unavailable: {error}");
            None
        }
    }
}

/// Hand the app the person's clipboard the way the launcher does in a login: the one service both
/// languages copy and paste through, the session's or this process serving the computer's own.
#[cfg(target_os = "linux")]
fn attach_session_clipboard(
    command: &mut ProcessCommand,
    _app_dir: &Path,
) -> Option<std::os::fd::OwnedFd> {
    use runtime_portal::session_services::CLIPBOARD;
    let clipboard = tilo_clipboard::service::for_app(&tilo_paths::xdg::service_socket(CLIPBOARD))?;
    hand_service(command, CLIPBOARD, clipboard.into())
}

/// Let the app inherit `fd` as service `name`'s descriptor: the end this process keeps until the app
/// has started, or `None` when it cannot be inherited.
#[cfg(target_os = "linux")]
fn hand_service(
    command: &mut ProcessCommand,
    name: &str,
    fd: std::os::fd::OwnedFd,
) -> Option<std::os::fd::OwnedFd> {
    use std::os::fd::AsRawFd as _;
    // SAFETY: `fd` is an open descriptor this process owns; F_GETFD and F_SETFD only read and change
    // its close-on-exec flag.
    let inheritable = unsafe {
        let flags = libc::fcntl(fd.as_raw_fd(), libc::F_GETFD);
        flags >= 0 && libc::fcntl(fd.as_raw_fd(), libc::F_SETFD, flags & !libc::FD_CLOEXEC) == 0
    };
    if !inheritable {
        return None;
    }
    command.env(
        runtime_portal::session_services::fd_env(name),
        fd.as_raw_fd().to_string(),
    );
    Some(fd)
}

static DEV_RUNTIME: std::sync::OnceLock<Option<DevRuntime>> = std::sync::OnceLock::new();

/// A runtime host and the private profile its daemon serves. The profile is the session's own: the
/// user's runtime daemon may be any other version, and an app cannot attach to a daemon that speaks
/// another protocol.
struct DevRuntime {
    host: PathBuf,
    profile: PathBuf,
}

/// Stops the session's runtime daemon when the dev loop ends, so the next session's daemon is started
/// from the host that session builds.
struct DevRuntimeGuard;

impl Drop for DevRuntimeGuard {
    fn drop(&mut self) {
        if let Some(runtime) = DEV_RUNTIME.get().and_then(Option::as_ref) {
            stop_runtime_daemon(runtime);
        }
    }
}

/// The pid the dev runtime's daemon reports, if one answers at the socket the runtime says it
/// listens at.
fn runtime_daemon_pid(runtime: &DevRuntime) -> Option<i32> {
    use std::io::Read as _;
    let said = ProcessCommand::new(&runtime.host)
        .arg("--profile")
        .arg(&runtime.profile)
        .arg("--socket")
        .stderr(Stdio::null())
        .output()
        .ok()
        .filter(|said| said.status.success())?;
    let socket = PathBuf::from(String::from_utf8(said.stdout).ok()?.trim_end());
    let mut stream = tilo_files::native::socket::connect(&socket).ok()?;
    stream.set_read_timeout(Some(Duration::from_secs(2))).ok()?;
    stream
        .set_write_timeout(Some(Duration::from_secs(2)))
        .ok()?;
    stream.write_all(b"{\"native\":\"status\"}\n").ok()?;
    let mut line = String::new();
    BufReader::new(stream)
        .take(16_385)
        .read_line(&mut line)
        .ok()?;
    let status: serde_json::Value = serde_json::from_str(&line).ok()?;
    i32::try_from(status.get("pid")?.as_u64()?)
        .ok()
        .filter(|pid| *pid > 0)
}

fn stop_runtime_daemon(runtime: &DevRuntime) {
    let Some(pid) = runtime_daemon_pid(runtime) else {
        return;
    };
    if unsafe { libc::kill(pid, libc::SIGTERM) } == 0 {
        eprintln!("[tilolang] stopped the dev runtime (pid {pid})");
    }
}

fn wants_runtime_host(var: impl Fn(&str) -> Option<OsString>, workspace_member: bool) -> bool {
    !workspace_member
        && var("TILO_RUNTIME_BINARY").is_none()
        && var("XDG_CURRENT_DESKTOP").as_deref() != Some("tilo".as_ref())
}

fn sdk_root_from_metadata(metadata: &serde_json::Value) -> Option<PathBuf> {
    let manifest = metadata
        .get("packages")?
        .as_array()?
        .iter()
        .find(|package| {
            package.get("name").and_then(serde_json::Value::as_str) == Some("tilo-app")
        })?
        .get("manifest_path")?
        .as_str()?;
    Path::new(manifest)
        .ancestors()
        .find(|root| root.join("crates/core/tilo-runtime/Cargo.toml").is_file())
        .map(Path::to_path_buf)
}

fn provide_runtime_host(app_dir: &Path) {
    let wanted = wants_runtime_host(
        |name| std::env::var_os(name),
        app_is_workspace_member(app_dir),
    );
    let host = wanted
        .then(|| build_runtime_host(app_dir))
        .and_then(|built| {
            built
                .inspect_err(|error| {
                    eprintln!(
                        "[tilolang] no runtime host for the app: {error:#}\n\
                     [tilolang] set TILO_RUNTIME_BINARY to one"
                    );
                })
                .ok()
        });
    let runtime = host.map(|host| {
        let runtime = DevRuntime {
            host,
            profile: dev_session_dir(app_dir).join("runtime"),
        };
        stop_runtime_daemon(&runtime);
        runtime
    });
    let _ = DEV_RUNTIME.set(runtime);
}

fn cargo_metadata(app_dir: &Path) -> Result<serde_json::Value> {
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| OsString::from("cargo"));
    let output = ProcessCommand::new(&cargo)
        .args(["metadata", "--format-version", "1", "--manifest-path"])
        .arg(app_dir.join("Cargo.toml"))
        .current_dir(app_dir)
        .stderr(Stdio::inherit())
        .output()
        .context("running cargo metadata")?;
    if !output.status.success() {
        bail!("cargo metadata failed with {}", output.status);
    }
    serde_json::from_slice(&output.stdout).context("parsing cargo metadata")
}

fn build_runtime_host(app_dir: &Path) -> Result<PathBuf> {
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| OsString::from("cargo"));
    let metadata = cargo_metadata(app_dir)?;
    let root = sdk_root_from_metadata(&metadata).ok_or_else(|| {
        anyhow::anyhow!("the app's tilo-app dependency is not in a Tilo checkout")
    })?;
    let manifest = root.join("crates/os/daemon/Cargo.toml");
    eprintln!(
        "[tilolang] building the runtime host from {}",
        root.display()
    );
    let mut child = ProcessCommand::new(&cargo)
        .args([
            "build",
            "--locked",
            "-p",
            "tilo-daemon",
            "--bin",
            "tilo-runtime",
        ])
        .arg("--message-format=json-render-diagnostics")
        .current_dir(&root)
        .stdout(Stdio::piped())
        .spawn()
        .context("starting the runtime host build")?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| anyhow::anyhow!("Cargo build has no artifact stream"))?;
    let expected = manifest.canonicalize().unwrap_or(manifest);
    let mut artifacts = HashMap::new();
    for line in BufReader::new(stdout).lines() {
        collect_cargo_message(
            &line.context("reading Cargo artifact stream")?,
            &expected,
            &mut artifacts,
        );
    }
    let status = child.wait().context("waiting for the runtime host build")?;
    if !status.success() {
        bail!("the runtime host build failed with {status}");
    }
    let host = artifacts
        .remove("tilo-runtime")
        .ok_or_else(|| anyhow::anyhow!("Cargo did not report the tilo-runtime binary"))?;
    eprintln!("[tilolang] runtime host {}", host.display());
    Ok(host)
}

fn spawn_dev_child(plan: &CargoPlan) -> Result<Child> {
    let mut command = ProcessCommand::new(&plan.program);
    command.args(&plan.args).current_dir(&plan.app_dir);
    attach_live_graph_env(&mut command, &plan.app_dir);
    let _chooser = attach_dev_session_env(&mut command, &plan.app_dir);
    #[cfg(unix)]
    command.process_group(0);
    let child = command
        .spawn()
        .with_context(|| format!("starting {}", plan.program.to_string_lossy()))?;
    eprintln!("[tilolang] started (pid {})", child.id());
    Ok(child)
}

fn spawn_dev_child_reported(plan: &CargoPlan) -> Option<Child> {
    match spawn_dev_child(plan) {
        Ok(child) => Some(child),
        Err(error) => {
            eprintln!("[tilolang] {error:#}; waiting for a change");
            None
        }
    }
}

fn spawn_dev_binary(app_dir: &Path, executable: &Path, forwarded: &[OsString]) -> Result<Child> {
    let mut command = ProcessCommand::new(executable);
    command.args(forwarded).current_dir(app_dir);
    attach_live_graph_env(&mut command, app_dir);
    let _chooser = attach_dev_session_env(&mut command, app_dir);
    #[cfg(unix)]
    command.process_group(0);
    let child = command
        .spawn()
        .with_context(|| format!("starting rebuilt app {}", executable.display()))?;
    eprintln!("[tilolang] started (pid {})", child.id());
    Ok(child)
}

fn spawn_dev_binary_reported(
    app_dir: &Path,
    executable: &Path,
    forwarded: &[OsString],
) -> Option<Child> {
    match spawn_dev_binary(app_dir, executable, forwarded) {
        Ok(child) => Some(child),
        Err(error) => {
            eprintln!("[tilolang] {error:#}; waiting for a change");
            None
        }
    }
}

fn report_child_exit(child: &mut Option<Child>) {
    let Some(running) = child else {
        return;
    };
    match running.try_wait() {
        Ok(Some(status)) => {
            eprintln!("[tilolang] app exited ({status}); waiting for a change");
            *child = None;
        }
        Ok(None) => {}
        Err(error) => {
            eprintln!("[tilolang] cannot inspect app process: {error}");
            *child = None;
        }
    }
}

fn reloads_in_place(app_dir: &Path, profile: Option<&str>) -> bool {
    profile_reloads_in_place(profile)
        && app_supports_in_place_reload(app_dir)
        && native_libs::thin_runtime_available()
}

fn profile_reloads_in_place(profile: Option<&str>) -> bool {
    matches!(profile, None | Some("dev" | DEV_RELEASE_PROFILE))
}

fn cargo_profile_args(profile: Option<&str>) -> Vec<OsString> {
    profile
        .map(|profile| vec![OsString::from("--profile"), OsString::from(profile)])
        .unwrap_or_default()
}

fn dev_run_plan(app_dir: &Path, request: &DevRequest) -> Result<CargoPlan> {
    if let Some(profile) = request.profile() {
        validate_profile_name(profile)?;
    }
    if !profile_reloads_in_place(request.profile()) && app_supports_in_place_reload(app_dir) {
        eprintln!(
            "[tilolang] the {:?} profile cannot link the toolkit dynamically; restarting the app on each change instead of reloading it in place",
            request.profile().unwrap_or("dev")
        );
    }
    let mut plan = plan_app_task(app_dir, AppTask::Run, &request.forwarded)?;
    plan.args
        .splice(3..3, cargo_profile_args(request.profile()));
    Ok(plan)
}

fn app_supports_in_place_reload(app_dir: &Path) -> bool {
    let Ok(manifest) = std::fs::read_to_string(app_dir.join("Cargo.toml")) else {
        return false;
    };
    let has_thin = manifest.lines().any(|line| {
        let line = line.trim();
        line.starts_with("thin ") || line.starts_with("thin=")
    });
    if !has_thin {
        return false;
    }
    std::fs::read_to_string(app_dir.join("src/lib.rs"))
        .unwrap_or_default()
        .contains("dev_reload_entry!")
}

/// Build the prefer-dynamic host and the app library that the host will `dlopen`. Stages the library
/// before returning the host executable. `need_host` is false when that executable is already running.
#[cfg(test)]
fn build_in_place_dev_app(
    plan: &CargoPlan,
    events: Option<&mpsc::Receiver<Event>>,
    roots: &[PathBuf],
    need_host: bool,
) -> Result<DevCandidate> {
    build_in_place_dev_app_with_cargo(plan, None, events, roots, need_host, &mut None)
}

fn build_in_place_dev_app_for_loop(
    plan: &CargoPlan,
    events: &mpsc::Receiver<Event>,
    roots: &[PathBuf],
    need_host: bool,
    sources: &HashMap<PathBuf, (SystemTime, u64)>,
    dev: &mut dev_reload::DevLoop,
    timings: &mut Option<dev_reload::ReloadTimings>,
) -> Result<DevCandidate> {
    let fast = (!need_host)
        .then(|| dev_reload::FastRebuild::load(dev.session()))
        .flatten()
        .filter(|fast| fast.covers(&changed_sources(&dev.baseline, sources)));
    if let Some(fast) = fast {
        eprintln!("[tilolang] building the reload library with rustc");
        match dev_reload::rebuild_with_rustc(&fast, events, roots, timings) {
            dev_reload::FastOutcome::Done(DevCandidate::Built(library)) => {
                let staging = SystemTime::now();
                let staged = stage_dev_reload_library(&plan.app_dir, &library)?;
                if let Some(timings) = timings.as_mut() {
                    timings.set("stage", elapsed_ms(staging));
                    timings.staged(staged.clone());
                }
                eprintln!("[tilolang] reload library {}", staged.display());
                return Ok(DevCandidate::Built(PathBuf::new()));
            }
            dev_reload::FastOutcome::Done(DevCandidate::Superseded) => {
                return Ok(DevCandidate::Superseded);
            }
            dev_reload::FastOutcome::Failed(error) => return Err(error),
            dev_reload::FastOutcome::Fallback(reason) => {
                eprintln!("[tilolang] {reason}; rebuilding with Cargo");
            }
        }
    }
    dev.baseline.clone_from(sources);
    let session = dev.session().to_path_buf();
    let profile = dev.profile.clone();
    build_in_place_dev_app_with_cargo(
        plan,
        profile.as_deref(),
        Some(events),
        roots,
        need_host,
        &mut Some((session.as_path(), timings)),
    )
}

fn elapsed_ms(since: SystemTime) -> f64 {
    SystemTime::now()
        .duration_since(since)
        .unwrap_or_default()
        .as_secs_f64()
        * 1000.0
}

/// Build the steps with Cargo. With a session, the reload library's rustc command is recorded there for
/// the next edit, and each step is timed.
fn build_in_place_dev_app_with_cargo(
    plan: &CargoPlan,
    profile: Option<&str>,
    events: Option<&mpsc::Receiver<Event>>,
    roots: &[PathBuf],
    need_host: bool,
    loop_state: &mut Option<(&Path, &mut Option<dev_reload::ReloadTimings>)>,
) -> Result<DevCandidate> {
    let manifest = plan.app_dir.join("Cargo.toml");
    let binary = dev_binary_name(&manifest)?;
    let linkage = if app_is_workspace_member(&plan.app_dir) {
        ThinDevLinkage::WorkspaceToolkit
    } else {
        ThinDevLinkage::Target(host_triple(&plan.app_dir)?)
    };
    let library_crate = cargo_library_name(&manifest);
    let mut executable = PathBuf::new();
    for mut step in thin_dev_steps(&manifest, &binary, &linkage, profile, need_host) {
        eprintln!("[tilolang] building {}", step.label);
        if let (DevPick::DynamicLibrary, Some((session, _)), Some(name)) = (
            &step.cargo.pick,
            loop_state.as_ref(),
            library_crate.as_deref(),
        ) {
            step.cargo
                .env
                .extend(dev_reload::capture_env(session, name));
        }
        let timing = loop_state
            .as_mut()
            .and_then(|(_, timings)| timings.as_mut());
        let mut span = timing.is_some().then(RustcSpan::default);
        let started = SystemTime::now();
        let built = run_dev_cargo(plan, events, roots, &step.cargo, span.as_mut())?;
        if let Some(timings) = loop_state
            .as_mut()
            .and_then(|(_, timings)| timings.as_mut())
        {
            let wall = elapsed_ms(started);
            let compiled = span.as_ref().map_or(0.0, |span| span.record(timings));
            timings.add("cargo", (wall - compiled).max(0.0));
        }
        match built {
            DevCandidate::Superseded => return Ok(DevCandidate::Superseded),
            DevCandidate::Built(artifact) => match step.cargo.pick {
                DevPick::Executable(_) => executable = artifact,
                DevPick::DynamicLibrary => {
                    let staging = SystemTime::now();
                    let staged = stage_dev_reload_library(&plan.app_dir, &artifact)?;
                    if let Some(timings) = loop_state
                        .as_mut()
                        .and_then(|(_, timings)| timings.as_mut())
                    {
                        timings.set("stage", elapsed_ms(staging));
                        timings.staged(staged.clone());
                    }
                    eprintln!("[tilolang] reload library {}", staged.display());
                }
            },
        }
    }
    Ok(DevCandidate::Built(executable))
}

fn cargo_library_name(manifest: &Path) -> Option<String> {
    let value = std::fs::read_to_string(manifest)
        .ok()?
        .parse::<toml::Table>()
        .ok()?;
    let explicit = value
        .get("lib")
        .and_then(|lib| lib.get("name"))
        .and_then(toml::Value::as_str);
    let package = value
        .get("package")
        .and_then(|package| package.get("name"))
        .and_then(toml::Value::as_str);
    explicit.or(package).map(|name| name.replace('-', "_"))
}

#[derive(Debug, Default)]
struct RustcSpan {
    first: Option<SystemTime>,
    linking: Option<SystemTime>,
    last: Option<SystemTime>,
}

impl RustcSpan {
    #[cfg(unix)]
    fn observe(&mut self, cargo: u32) {
        let now = SystemTime::now();
        let descendants = descendant_pids(cargo);
        let rustc = descendants
            .iter()
            .copied()
            .filter(|pid| process_name(*pid).is_some_and(|name| name == "rustc"))
            .collect::<Vec<_>>();
        if rustc.is_empty() {
            return;
        }
        self.first.get_or_insert(now);
        self.last = Some(now);
        let linking = descendants
            .iter()
            .any(|pid| parent_pid(*pid).is_some_and(|parent| rustc.contains(&parent)));
        if linking {
            self.linking.get_or_insert(now);
        }
    }

    /// Add compile and link time; returns the milliseconds rustc ran.
    fn record(&self, timings: &mut dev_reload::ReloadTimings) -> f64 {
        let (Some(first), Some(last)) = (self.first, self.last) else {
            return 0.0;
        };
        let linking = self.linking.unwrap_or(last);
        let ms = |from: SystemTime, to: SystemTime| {
            to.duration_since(from).unwrap_or_default().as_secs_f64() * 1000.0
        };
        timings.add("compile", ms(first, linking));
        timings.add("link", ms(linking, last));
        ms(first, last)
    }
}

#[cfg(unix)]
fn process_name(pid: u32) -> Option<String> {
    std::fs::read_to_string(format!("/proc/{pid}/comm"))
        .ok()
        .map(|name| name.trim().to_owned())
}

/// How a thin development build links the toolkit and `libstd` dynamically.
#[derive(Debug, Clone, PartialEq, Eq)]
enum ThinDevLinkage {
    /// `runtime-dylib` is a member of the app's workspace. It comes in as a dependency of the host and
    /// the library, with the flags both share: a step of its own with other flags made each of them
    /// rebuild it.
    WorkspaceToolkit,
    /// Outside the Tilo workspace Cargo cannot select `runtime-dylib` or set its features. Every
    /// artifact for this target triple is built with `-C prefer-dynamic` instead, so the toolkit is a
    /// dependency of the host. Build scripts and proc macros are host artifacts and keep their flags.
    Target(String),
}

struct ThinDevStep {
    label: &'static str,
    cargo: DevCargo,
}

fn thin_dev_steps(
    manifest: &Path,
    binary: &str,
    linkage: &ThinDevLinkage,
    profile: Option<&str>,
    need_host: bool,
) -> Vec<ThinDevStep> {
    let (target_args, env) = match linkage {
        ThinDevLinkage::WorkspaceToolkit => (Vec::new(), Vec::new()),
        ThinDevLinkage::Target(triple) => (
            vec![OsString::from("--target"), OsString::from(triple)],
            vec![prefer_dynamic_rustflags(triple)],
        ),
    };
    let app_step = |label, target: &[&str], pick| {
        let mut args = vec![
            OsString::from("rustc"),
            OsString::from("--manifest-path"),
            manifest.as_os_str().to_os_string(),
        ];
        args.extend(target.iter().map(OsString::from));
        args.extend(target_args.iter().cloned());
        args.extend(cargo_profile_args(profile));
        args.extend(
            [
                "--features",
                "thin",
                "--message-format=json-render-diagnostics",
                "--",
                "-C",
                "prefer-dynamic",
            ]
            .map(OsString::from),
        );
        ThinDevStep {
            label,
            cargo: DevCargo {
                args,
                env: env.clone(),
                pick,
            },
        }
    };
    let mut steps = Vec::new();
    if need_host {
        steps.push(app_step(
            "the reload host",
            &["--bin", binary],
            DevPick::Executable(binary.to_owned()),
        ));
    }
    steps.push(app_step(
        "the reload library",
        &["--lib", "--crate-type", "cdylib"],
        DevPick::DynamicLibrary,
    ));
    steps
}

fn app_is_workspace_member(app_dir: &Path) -> bool {
    let app_dir = app_dir
        .canonicalize()
        .unwrap_or_else(|_| app_dir.to_path_buf());
    find_repo_root(&app_dir).is_some_and(|root| {
        std::fs::read_to_string(root.join("Cargo.toml")).is_ok_and(|manifest| {
            app_dir
                .strip_prefix(&root)
                .is_ok_and(|member| manifest.contains(&format!("{:?}", member.to_string_lossy())))
        })
    })
}

fn prefer_dynamic_rustflags(triple: &str) -> (OsString, OsString) {
    let key = format!(
        "CARGO_TARGET_{}_RUSTFLAGS",
        triple.to_ascii_uppercase().replace(['-', '.'], "_")
    );
    let mut flags = std::env::var_os(&key).unwrap_or_default();
    if !flags.is_empty() {
        flags.push(" ");
    }
    flags.push("-C prefer-dynamic");
    (OsString::from(key), flags)
}

fn host_triple(app_dir: &Path) -> Result<String> {
    let output = ProcessCommand::new("rustc")
        .arg("-vV")
        .current_dir(app_dir)
        .output()
        .context("asking rustc for the host target")?;
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .find_map(|line| line.strip_prefix("host: "))
        .map(str::to_owned)
        .ok_or_else(|| anyhow::anyhow!("rustc -vV did not name a host target"))
}

fn stage_dev_reload_library(app_dir: &Path, library: &Path) -> Result<PathBuf> {
    let dir = dev_session_dir(app_dir);
    std::fs::create_dir_all(&dir).with_context(|| format!("creating {}", dir.display()))?;
    let seq_path = dir.join("reload.seq");
    let seq = std::fs::read_to_string(&seq_path)
        .ok()
        .and_then(|text| text.trim().parse::<u64>().ok())
        .unwrap_or(0)
        .saturating_add(1);
    std::fs::write(&seq_path, seq.to_string())
        .with_context(|| format!("writing {}", seq_path.display()))?;
    let destination = dir.join(format!("reload-{seq}.so"));
    std::fs::copy(library, &destination)
        .with_context(|| format!("copying {} to {}", library.display(), destination.display()))?;
    let pointer = dir.join("reload.path");
    std::fs::write(&pointer, format!("{}\n", destination.display()))
        .with_context(|| format!("writing {}", pointer.display()))?;
    remove_superseded_reload_libraries(&dir, seq);
    Ok(destination)
}

fn remove_superseded_reload_libraries(dir: &Path, current: u64) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let superseded = name
            .to_str()
            .and_then(|name| {
                let name = name.strip_prefix("reload-")?;
                name.strip_suffix(dev_reload::APP_TIMINGS_SUFFIX)
                    .unwrap_or(name)
                    .strip_suffix(".so")
            })
            .and_then(|seq| seq.parse::<u64>().ok())
            .is_some_and(|seq| seq.saturating_add(1) < current);
        if superseded {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

fn spawn_thin_dev_binary_reported(
    app_dir: &Path,
    executable: &Path,
    forwarded: &[OsString],
) -> Option<Child> {
    match spawn_thin_dev_binary(app_dir, executable, forwarded) {
        Ok(child) => Some(child),
        Err(error) => {
            eprintln!("[tilolang] {error:#}; waiting for a change");
            None
        }
    }
}

fn spawn_thin_dev_binary(
    app_dir: &Path,
    executable: &Path,
    forwarded: &[OsString],
) -> Result<Child> {
    let mut command = ProcessCommand::new(executable);
    command.args(forwarded).current_dir(app_dir);
    attach_live_graph_env(&mut command, app_dir);
    let _chooser = attach_dev_session_env(&mut command, app_dir);
    attach_dynamic_loader_env(&mut command, app_dir, executable);
    #[cfg(unix)]
    command.process_group(0);
    let child = command
        .spawn()
        .with_context(|| format!("starting reload host {}", executable.display()))?;
    eprintln!("[tilolang] started (pid {})", child.id());
    Ok(child)
}

fn attach_dynamic_loader_env(command: &mut ProcessCommand, app_dir: &Path, executable: &Path) {
    let mut dirs = Vec::new();
    if let Some(parent) = executable.parent() {
        dirs.push(parent.to_path_buf());
        dirs.push(parent.join("deps"));
    }
    if let Some(libdir) = rustc_target_libdir(app_dir) {
        dirs.push(libdir);
    }
    if let Some(existing) = std::env::var_os("LD_LIBRARY_PATH") {
        dirs.push(PathBuf::from(existing));
    }
    let mut value = OsString::new();
    for (index, dir) in dirs.iter().enumerate() {
        if index > 0 {
            value.push(":");
        }
        value.push(dir);
    }
    if !value.is_empty() {
        command.env("LD_LIBRARY_PATH", value);
    }
}

fn rustc_target_libdir(app_dir: &Path) -> Option<PathBuf> {
    let output = ProcessCommand::new("rustc")
        .arg("--print")
        .arg("target-libdir")
        .current_dir(app_dir)
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8(output.stdout).ok()?;
    let path = PathBuf::from(text.trim());
    path.is_dir().then_some(path)
}

/// Ask the running app to swap the contents of the windows it already has.
///
/// The process stays. A new process would be a new window. Without in-place reload the running app is
/// the old build and cannot load the new one, so it is replaced by `executable`.
fn restart_dev_app(
    child: &mut Option<Child>,
    app_dir: &Path,
    executable: &Path,
    forwarded: &[OsString],
) {
    if child
        .as_ref()
        .is_some_and(|running| !child_has_exited(running))
    {
        eprintln!("[tilolang] build succeeded; restarting the app");
    } else {
        eprintln!("[tilolang] build succeeded; opening the app");
    }
    stop_dev_child(child);
    *child = spawn_dev_binary_reported(app_dir, executable, forwarded);
}

fn reload_running_dev_app(child: &Child) -> bool {
    let Ok(pid) = i32::try_from(child.id()) else {
        return false;
    };
    if child_has_exited(child) {
        return false;
    }
    // SAFETY: `pid` is the dev app this loop spawned. SIGUSR1 asks it to reload in place; the app
    // installs a handler for that signal.
    unsafe { libc::kill(pid, libc::SIGUSR1) == 0 }
}

fn child_has_exited(child: &Child) -> bool {
    let Ok(pid) = i32::try_from(child.id()) else {
        return true;
    };
    // SAFETY: a signal of 0 only checks that the process exists.
    unsafe { libc::kill(pid, 0) != 0 }
}

fn stop_dev_child(child: &mut Option<Child>) {
    let Some(mut running) = child.take() else {
        return;
    };
    if running.try_wait().ok().flatten().is_some() {
        return;
    }
    stop_dev_process_tree(&mut running);
}

#[cfg(not(windows))]
fn stop_dev_process_tree(running: &mut Child) {
    bounded_command::terminate_tree(running, Duration::from_secs(1));
}

#[cfg(windows)]
fn stop_dev_process_tree(running: &mut Child) {
    let pid = running.id().to_string();
    let stopped_tree = ProcessCommand::new("taskkill")
        .args(["/PID", &pid, "/T", "/F"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|status| status.success());
    if !stopped_tree {
        let _ = running.kill();
    }
    let _ = running.wait();
}

extern "C" fn request_dev_stop(_signal: libc::c_int) {
    DEV_STOP_REQUESTED.store(true, Ordering::Relaxed);
}

struct DevSignalGuard {
    previous_interrupt: libc::sighandler_t,
    previous_terminate: libc::sighandler_t,
}

impl DevSignalGuard {
    fn install() -> Result<Self> {
        DEV_STOP_REQUESTED.store(false, Ordering::Relaxed);
        // SAFETY: the handler only stores to a lock-free atomic and has the C signal-handler ABI. The
        // previous disposition is retained for Drop.
        let previous_interrupt = unsafe {
            libc::signal(
                libc::SIGINT,
                request_dev_stop as *const () as libc::sighandler_t,
            )
        };
        if previous_interrupt == libc::sighandler_t::MAX {
            bail!("installing Ctrl-C handler failed");
        }
        // SAFETY: identical invariant to the SIGINT registration above.
        let previous_terminate = unsafe {
            libc::signal(
                libc::SIGTERM,
                request_dev_stop as *const () as libc::sighandler_t,
            )
        };
        if previous_terminate == libc::sighandler_t::MAX {
            // SAFETY: restore the valid disposition returned by `signal`.
            unsafe { libc::signal(libc::SIGINT, previous_interrupt) };
            bail!("installing termination handler failed");
        }
        Ok(Self {
            previous_interrupt,
            previous_terminate,
        })
    }
}

impl Drop for DevSignalGuard {
    fn drop(&mut self) {
        // SAFETY: both values were returned by successful `signal` calls.
        unsafe {
            libc::signal(libc::SIGINT, self.previous_interrupt);
            libc::signal(libc::SIGTERM, self.previous_terminate);
        }
    }
}

fn check_cargo_manifest(app_dir: &Path, checks: &mut Vec<DoctorCheck>) -> Option<String> {
    let path = app_dir.join("Cargo.toml");
    let source = match std::fs::read_to_string(&path) {
        Ok(source) => source,
        Err(error) => {
            checks.push(DoctorCheck {
                status: DoctorStatus::Fail,
                label: "Cargo manifest",
                detail: format!("{}: {error}", path.display()),
            });
            return None;
        }
    };
    let manifest = match source.parse::<toml::Table>() {
        Ok(manifest) => manifest,
        Err(error) => {
            checks.push(DoctorCheck {
                status: DoctorStatus::Fail,
                label: "Cargo manifest",
                detail: error.to_string(),
            });
            return None;
        }
    };
    let name = manifest
        .get("package")
        .and_then(|package| package.get("name"))
        .and_then(toml::Value::as_str)
        .map(str::to_owned);
    checks.push(DoctorCheck {
        status: if name.is_some() {
            DoctorStatus::Pass
        } else {
            DoctorStatus::Fail
        },
        label: "Cargo manifest",
        detail: name.as_ref().map_or_else(
            || "missing [package].name".to_string(),
            |name| format!("package {name}"),
        ),
    });
    check_ui_dependency(app_dir, &manifest, checks);
    name
}

fn check_package_manifest(
    app_dir: &Path,
    checks: &mut Vec<DoctorCheck>,
) -> Option<tilo_app_package::Manifest> {
    let path = app_dir.join("tilo-app.toml");
    let source = match std::fs::read_to_string(&path) {
        Ok(source) => source,
        Err(error) => {
            checks.push(DoctorCheck {
                status: DoctorStatus::Fail,
                label: "Tilo manifest",
                detail: format!("{}: {error}", path.display()),
            });
            return None;
        }
    };
    let manifest = match tilo_app_package::Manifest::from_toml_str(&source) {
        Ok(manifest) => manifest,
        Err(error) => {
            checks.push(DoctorCheck {
                status: DoctorStatus::Fail,
                label: "Tilo manifest",
                detail: error.to_string(),
            });
            return None;
        }
    };
    if let Err(error) = tilo_app_package::validate_manifest(&manifest) {
        checks.push(DoctorCheck {
            status: DoctorStatus::Fail,
            label: "Tilo manifest",
            detail: error.to_string(),
        });
        return None;
    }
    checks.push(DoctorCheck {
        status: DoctorStatus::Pass,
        label: "Tilo manifest",
        detail: format!("{} is schema-valid", manifest.package.id),
    });
    Some(manifest)
}

fn check_ui_dependency(app_dir: &Path, manifest: &toml::Table, checks: &mut Vec<DoctorCheck>) {
    let direct_dependency = manifest
        .get("dependencies")
        .and_then(|table| table.get("ui"))
        .into_iter();
    let target_dependencies = manifest
        .get("target")
        .and_then(toml::Value::as_table)
        .into_iter()
        .flat_map(toml::Table::values)
        .filter_map(|target| target.get("dependencies").and_then(|table| table.get("ui")));
    let evaluate = |ui: &toml::Value| {
        let package = ui.get("package").and_then(toml::Value::as_str);
        let path = ui.get("path").and_then(toml::Value::as_str);
        match (package, path) {
            (None, Some(_)) => (
                DoctorStatus::Fail,
                "dependency `ui` must declare `package = \"tilo-app\"`; depending on rendering core directly bypasses native app contracts".to_owned(),
            ),
            (Some("tilo-app"), Some(path)) => {
                let resolved = app_dir.join(path);
                let sdk_manifest = std::fs::read_to_string(resolved.join("Cargo.toml"))
                    .ok()
                    .and_then(|source| source.parse::<toml::Table>().ok());
                let is_sdk = sdk_manifest.as_ref().is_some_and(|manifest| {
                    manifest
                        .get("package")
                        .and_then(|package| package.get("name"))
                        .and_then(toml::Value::as_str)
                        == Some("tilo-app")
                });
                if is_sdk {
                    (DoctorStatus::Pass, format!("{}", resolved.display()))
                } else {
                    (
                        DoctorStatus::Fail,
                        format!("path {} is not a tilo-app SDK crate", resolved.display()),
                    )
                }
            }
            (Some("tilo-app"), None) => match ui.get("git").and_then(toml::Value::as_str) {
                Some(url) => {
                    let pin = ["rev", "tag", "branch"].iter().find_map(|key| {
                        ui.get(key)
                            .and_then(toml::Value::as_str)
                            .map(|value| format!(" {key} {value}"))
                    });
                    (
                        DoctorStatus::Pass,
                        format!("{url}{}", pin.as_deref().unwrap_or(" (default branch)")),
                    )
                }
                None => match ui.get("version").and_then(toml::Value::as_str) {
                    Some(version) => (DoctorStatus::Pass, format!("tilo-app {version} from the registry")),
                    None => (
                        DoctorStatus::Warning,
                        "non-path tilo-app dependency; SDK source could not be verified".into(),
                    ),
                },
            },
            (Some(package), _) => (
                DoctorStatus::Fail,
                format!("dependency `ui` renames `{package}`, expected the `tilo-app` SDK"),
            ),
            (None, None) => (
                DoctorStatus::Fail,
                "dependency `ui` must rename the `tilo-app` SDK".to_string(),
            ),
        }
    };
    let results = direct_dependency
        .chain(target_dependencies)
        .map(evaluate)
        .collect::<Vec<_>>();
    let (status, detail) = if results.is_empty() {
        (DoctorStatus::Fail, "missing dependency `ui`".to_string())
    } else if let Some(failed) = results
        .iter()
        .find(|(status, _)| *status == DoctorStatus::Fail)
    {
        failed.clone()
    } else if let Some(warning) = results
        .iter()
        .find(|(status, _)| *status == DoctorStatus::Warning)
    {
        warning.clone()
    } else {
        (
            DoctorStatus::Pass,
            results
                .into_iter()
                .map(|(_, detail)| detail)
                .collect::<Vec<_>>()
                .join(", "),
        )
    };
    checks.push(DoctorCheck {
        status,
        label: "Tilo app SDK",
        detail,
    });
}

fn check_source_file(
    app_dir: &Path,
    relative: &'static str,
    label: &'static str,
    expected: &[&str],
    checks: &mut Vec<DoctorCheck>,
) {
    let path = app_dir.join(relative);
    let (status, detail) = match std::fs::read_to_string(&path) {
        Ok(source) if expected.iter().any(|needle| source.contains(needle)) => {
            (DoctorStatus::Pass, relative.to_string())
        }
        Ok(_) => (
            DoctorStatus::Warning,
            format!(
                "{relative} does not use the generated {} contract",
                expected.first().copied().unwrap_or_default()
            ),
        ),
        Err(error) => (DoctorStatus::Fail, format!("{relative}: {error}")),
    };
    checks.push(DoctorCheck {
        status,
        label,
        detail,
    });
}

#[derive(Clone, Debug)]
struct GraphComponentUse {
    screen: String,
    node: String,
    name: String,
    props: serde_json::Map<String, serde_json::Value>,
}

#[derive(Debug)]
struct ComponentRegistryInspection {
    components: Vec<String>,
    graph_contracts: BTreeMap<String, GraphPropsContract>,
}

fn check_ui_graph_artifacts(app_dir: &Path, checks: &mut Vec<DoctorCheck>) {
    let files = match files_with_extension(&app_dir.join("ui"), "json") {
        Ok(files) => files,
        Err(detail) => {
            checks.push(DoctorCheck {
                status: DoctorStatus::Fail,
                label: "UI graphs",
                detail,
            });
            check_graph_component_contract(app_dir, &[], checks);
            return;
        }
    };
    if files.is_empty() {
        checks.push(DoctorCheck {
            status: DoctorStatus::Pass,
            label: "UI graphs",
            detail: "no serialized screens".to_owned(),
        });
        check_graph_component_contract(app_dir, &[], checks);
        return;
    }
    let mut component_uses = Vec::new();
    for path in files {
        let detail = relative_artifact(app_dir, &path);
        let result = std::fs::read_to_string(&path)
            .map_err(anyhow::Error::from)
            .and_then(|source| tilo_ui_graph::UiDocument::from_json(&source).map_err(Into::into));
        let (status, detail) = match result {
            Ok(document) => {
                component_uses.extend(document.nodes().into_iter().filter_map(|node| match node {
                    tilo_ui_graph::UiNode::Component {
                        id, name, props, ..
                    } => Some(GraphComponentUse {
                        screen: detail.clone(),
                        node: id.clone(),
                        name: name.clone(),
                        props: props.clone(),
                    }),
                    _ => None,
                }));
                (DoctorStatus::Pass, detail)
            }
            Err(error) => (DoctorStatus::Fail, format!("{detail}: {error}")),
        };
        checks.push(DoctorCheck {
            status,
            label: "UI graph",
            detail,
        });
    }
    check_graph_component_contract(app_dir, &component_uses, checks);
}

fn check_graph_component_contract(
    app_dir: &Path,
    uses: &[GraphComponentUse],
    checks: &mut Vec<DoctorCheck>,
) {
    let source = std::fs::read_to_string(app_dir.join("src/lib.rs")).unwrap_or_default();
    let app_owned_context = !source.contains("components::ui_graph_context()");
    let registry = match inspect_component_registry(app_dir) {
        Ok(Some(inspection)) => {
            checks.push(DoctorCheck {
                status: DoctorStatus::Pass,
                label: "component registry",
                detail: format!(
                    "{} component module(s), {} graph factory/factories",
                    inspection.components.len(),
                    inspection.graph_contracts.len()
                ),
            });
            Some(inspection)
        }
        Ok(None) if uses.is_empty() || app_owned_context => None,
        Ok(None) => {
            checks.push(DoctorCheck {
                status: DoctorStatus::Fail,
                label: "component registry",
                detail: "serialized component nodes require generated src/components/mod.rs"
                    .to_owned(),
            });
            None
        }
        Err(error) => {
            checks.push(DoctorCheck {
                status: DoctorStatus::Fail,
                label: "component registry",
                detail: error.to_string(),
            });
            return;
        }
    };
    if uses.is_empty() {
        return;
    }
    if app_owned_context {
        checks.push(DoctorCheck {
            status: DoctorStatus::Warning,
            label: "UI components",
            detail: format!(
                "{} serialized component node(s) use an app-owned build context; factory registration cannot be checked structurally",
                uses.len()
            ),
        });
        return;
    }
    let Some(inspection) = registry else {
        return;
    };
    for usage in uses {
        check_graph_component_use(
            usage,
            &inspection.components,
            &inspection.graph_contracts,
            checks,
        );
    }
}

fn inspect_component_registry(app_dir: &Path) -> Result<Option<ComponentRegistryInspection>> {
    let path = app_dir.join("src/components/mod.rs");
    let source = match std::fs::read_to_string(&path) {
        Ok(source) => source,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error).with_context(|| format!("reading {}", path.display())),
    };
    syn::parse_file(&source).with_context(|| format!("parsing {}", path.display()))?;
    let components = parse_component_registry(&source)?;
    let graph_components = parse_graph_component_registry(&source, &components)?;
    let mut graph_contracts = BTreeMap::new();
    for name in &components {
        let (module, _) = component_rust_names(name)?;
        let module_path = app_dir.join("src/components").join(format!("{module}.rs"));
        let module_source = std::fs::read_to_string(&module_path)
            .with_context(|| format!("reading registered component {name:?}"))?;
        syn::parse_file(&module_source)
            .with_context(|| format!("parsing registered component {name:?}"))?;
        if graph_components.contains(name) {
            if !module_source.contains("pub fn register_ui_graph(") {
                bail!("graph component {name:?} has no register_ui_graph factory");
            }
            graph_contracts.insert(name.clone(), graph_props_contract(name, &module_source)?);
        }
    }
    Ok(Some(ComponentRegistryInspection {
        components,
        graph_contracts,
    }))
}

/// The props contract a graph component declares in its own code.
fn graph_props_contract(name: &str, source: &str) -> Result<GraphPropsContract> {
    let file =
        syn::parse_file(source).with_context(|| format!("parsing graph component {name:?}"))?;
    let expression = file
        .items
        .iter()
        .find_map(|item| match item {
            syn::Item::Const(item) if item.ident == "GRAPH_PROPS" => Some(&item.expr),
            _ => None,
        })
        .with_context(|| format!("graph component {name:?} declares no `GRAPH_PROPS`"))?;
    let props = parse_graph_props(expression)
        .with_context(|| format!("graph component {name:?} has an unreadable `GRAPH_PROPS`"))?;
    Ok(GraphPropsContract { props })
}

/// The `(name, kind)` entries of a component's `GRAPH_PROPS` slice.
fn parse_graph_props(expression: &syn::Expr) -> Result<Vec<(String, GraphPropKind)>> {
    let syn::Expr::Reference(reference) = expression else {
        bail!("GRAPH_PROPS is not a slice");
    };
    let syn::Expr::Array(array) = reference.expr.as_ref() else {
        bail!("GRAPH_PROPS is not a slice literal");
    };
    let mut props = Vec::new();
    for element in &array.elems {
        let syn::Expr::Tuple(tuple) = element else {
            bail!("each entry is a (name, kind) tuple");
        };
        let mut parts = tuple.elems.iter();
        let (
            Some(syn::Expr::Lit(syn::ExprLit {
                lit: syn::Lit::Str(name),
                ..
            })),
            Some(kind),
        ) = (parts.next(), parts.next())
        else {
            bail!("each entry is a (name, kind) tuple");
        };
        let syn::Expr::Path(kind) = kind else {
            bail!("a kind is `GraphPropKind::Text` or `GraphPropKind::Path`");
        };
        let kind = match kind
            .path
            .segments
            .last()
            .map(|segment| segment.ident.to_string())
            .as_deref()
        {
            Some("Text") => GraphPropKind::Text,
            Some("Path") => GraphPropKind::Path,
            _ => bail!("unknown kind for prop {:?}", name.value()),
        };
        props.push((name.value(), kind));
    }
    if props.is_empty() {
        bail!("GRAPH_PROPS names no props");
    }
    Ok(props)
}

fn check_graph_component_use(
    usage: &GraphComponentUse,
    components: &[String],
    graph_components: &BTreeMap<String, GraphPropsContract>,
    checks: &mut Vec<DoctorCheck>,
) {
    let location = format!("{} node {:?}", usage.screen, usage.node);
    let Some(contract) = graph_components.get(&usage.name) else {
        let detail = if components.iter().any(|name| name == &usage.name) {
            format!(
                "{location} uses component {:?}, but that generated component has no graph factory",
                usage.name
            )
        } else {
            format!(
                "{location} uses unregistered component {:?}; register it in `src/components/mod.rs`",
                usage.name
            )
        };
        checks.push(DoctorCheck {
            status: DoctorStatus::Fail,
            label: "UI component",
            detail,
        });
        return;
    };
    let invalid = contract.invalid_props(&usage.props);
    if let Some(invalid) = invalid {
        checks.push(DoctorCheck {
            status: DoctorStatus::Fail,
            label: "UI component",
            detail: format!("{location} component {:?} {invalid}", usage.name),
        });
        return;
    }
    checks.push(DoctorCheck {
        status: DoctorStatus::Pass,
        label: "UI component",
        detail: format!("{location} → {:?}", usage.name),
    });
}

#[derive(Debug, PartialEq, Eq)]
struct FluentEntryContract {
    has_value: bool,
    attributes: BTreeSet<String>,
    value_variables: BTreeSet<String>,
    attribute_variables: BTreeMap<String, BTreeSet<String>>,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct FluentCatalogContract {
    entries: BTreeMap<String, FluentEntryContract>,
}

pub(crate) fn parse_fluent_catalog(source: &str) -> Result<FluentCatalogContract> {
    use fluent_syntax::ast::Entry;

    let resource = fluent::FluentResource::try_new(source.to_owned())
        .map_err(|(_, errors)| anyhow::anyhow!("{errors:?}"))?;
    let mut entries = BTreeMap::new();
    for entry in resource.entries() {
        let (id, contract) = match entry {
            Entry::Message(message) => (
                message.id.name.to_owned(),
                fluent_entry_contract(message.value.as_ref(), &message.attributes),
            ),
            Entry::Term(term) => (
                format!("-{}", term.id.name),
                fluent_entry_contract(Some(&term.value), &term.attributes),
            ),
            Entry::Comment(_)
            | Entry::GroupComment(_)
            | Entry::ResourceComment(_)
            | Entry::Junk { .. } => continue,
        };
        if entries.insert(id.clone(), contract).is_some() {
            bail!("duplicate Fluent entry {id:?}");
        }
    }
    Ok(FluentCatalogContract { entries })
}

fn fluent_entry_contract(
    value: Option<&fluent_syntax::ast::Pattern<&str>>,
    attributes: &[fluent_syntax::ast::Attribute<&str>],
) -> FluentEntryContract {
    FluentEntryContract {
        has_value: value.is_some(),
        attributes: attributes
            .iter()
            .map(|attribute| attribute.id.name.to_owned())
            .collect(),
        value_variables: value.map_or_else(BTreeSet::new, fluent_pattern_variables),
        attribute_variables: attributes
            .iter()
            .map(|attribute| {
                (
                    attribute.id.name.to_owned(),
                    fluent_pattern_variables(&attribute.value),
                )
            })
            .collect(),
    }
}

fn fluent_pattern_variables<S: AsRef<str>>(
    pattern: &fluent_syntax::ast::Pattern<S>,
) -> BTreeSet<String> {
    use fluent_syntax::ast::PatternElement;

    let mut variables = BTreeSet::new();
    for element in &pattern.elements {
        if let PatternElement::Placeable { expression } = element {
            collect_fluent_expression_variables(expression, &mut variables);
        }
    }
    variables
}

fn collect_fluent_expression_variables<S: AsRef<str>>(
    expression: &fluent_syntax::ast::Expression<S>,
    variables: &mut BTreeSet<String>,
) {
    use fluent_syntax::ast::Expression;

    match expression {
        Expression::Inline(inline) => collect_fluent_inline_variables(inline, variables),
        Expression::Select { selector, variants } => {
            collect_fluent_inline_variables(selector, variables);
            for variant in variants {
                variables.extend(fluent_pattern_variables(&variant.value));
            }
        }
    }
}

fn collect_fluent_inline_variables<S: AsRef<str>>(
    expression: &fluent_syntax::ast::InlineExpression<S>,
    variables: &mut BTreeSet<String>,
) {
    use fluent_syntax::ast::InlineExpression;

    match expression {
        InlineExpression::VariableReference { id } => {
            variables.insert(id.name.as_ref().to_owned());
        }
        InlineExpression::FunctionReference { arguments, .. } => {
            collect_fluent_argument_variables(arguments, variables);
        }
        InlineExpression::TermReference {
            arguments: Some(arguments),
            ..
        } => collect_fluent_argument_variables(arguments, variables),
        InlineExpression::Placeable { expression } => {
            collect_fluent_expression_variables(expression, variables);
        }
        InlineExpression::StringLiteral { .. }
        | InlineExpression::NumberLiteral { .. }
        | InlineExpression::MessageReference { .. }
        | InlineExpression::TermReference {
            arguments: None, ..
        } => {}
    }
}

fn collect_fluent_argument_variables<S: AsRef<str>>(
    arguments: &fluent_syntax::ast::CallArguments<S>,
    variables: &mut BTreeSet<String>,
) {
    for argument in &arguments.positional {
        collect_fluent_inline_variables(argument, variables);
    }
    for argument in &arguments.named {
        collect_fluent_inline_variables(&argument.value, variables);
    }
}

fn fluent_contract_drift(
    source: &FluentCatalogContract,
    translation: &FluentCatalogContract,
) -> Vec<String> {
    let mut drift = Vec::new();
    for (id, expected) in &source.entries {
        let Some(actual) = translation.entries.get(id) else {
            drift.push(format!("missing {id}"));
            continue;
        };
        if expected.has_value && !actual.has_value {
            drift.push(format!("{id} is missing its value"));
        } else if !expected.has_value && actual.has_value {
            drift.push(format!("{id} has an unexpected value"));
        } else if expected.value_variables != actual.value_variables {
            drift.push(format!(
                "{id} variables are {} instead of {}",
                fluent_variable_list(&actual.value_variables),
                fluent_variable_list(&expected.value_variables)
            ));
        }
        for attribute in expected.attributes.difference(&actual.attributes) {
            drift.push(format!("missing {id}.{attribute}"));
        }
        for attribute in actual.attributes.difference(&expected.attributes) {
            drift.push(format!("stale {id}.{attribute}"));
        }
        for attribute in expected.attributes.intersection(&actual.attributes) {
            let Some(expected_variables) = expected.attribute_variables.get(attribute) else {
                continue;
            };
            let Some(actual_variables) = actual.attribute_variables.get(attribute) else {
                continue;
            };
            if expected_variables != actual_variables {
                drift.push(format!(
                    "{id}.{attribute} variables are {} instead of {}",
                    fluent_variable_list(actual_variables),
                    fluent_variable_list(expected_variables)
                ));
            }
        }
    }
    for id in translation.entries.keys() {
        if !source.entries.contains_key(id) {
            drift.push(format!("stale {id}"));
        }
    }
    drift
}

fn fluent_variable_list(variables: &BTreeSet<String>) -> String {
    if variables.is_empty() {
        "none".to_owned()
    } else {
        variables
            .iter()
            .map(|variable| format!("${variable}"))
            .collect::<Vec<_>>()
            .join(", ")
    }
}

fn check_locale_artifacts(app_dir: &Path, checks: &mut Vec<DoctorCheck>) {
    let registry_path = app_dir.join("src/locales.rs");
    let files = match files_with_extension(&app_dir.join("locales"), "ftl") {
        Ok(files) => files,
        Err(detail) => {
            checks.push(DoctorCheck {
                status: DoctorStatus::Fail,
                label: "locales",
                detail,
            });
            return;
        }
    };
    if files.is_empty() && !registry_path.exists() {
        checks.push(DoctorCheck {
            status: DoctorStatus::Pass,
            label: "locales",
            detail: "no embedded catalogs".to_owned(),
        });
        return;
    }
    let mut catalog_ids = Vec::new();
    let mut catalogs = BTreeMap::new();
    for path in &files {
        let relative = relative_artifact(app_dir, path);
        let locale = path.file_stem().and_then(std::ffi::OsStr::to_str);
        let result = locale
            .ok_or_else(|| anyhow::anyhow!("filename is not valid UTF-8"))
            .and_then(|locale| {
                validate_locale(locale)?;
                catalog_ids.push(locale.to_owned());
                let source = std::fs::read_to_string(path)?;
                let contract = parse_fluent_catalog(&source)?;
                catalogs.insert(locale.to_owned(), contract);
                Ok(())
            });
        let (status, detail) = match result {
            Ok(()) => (DoctorStatus::Pass, relative),
            Err(error) => (DoctorStatus::Fail, format!("{relative}: {error}")),
        };
        checks.push(DoctorCheck {
            status,
            label: "locale catalog",
            detail,
        });
    }
    if !catalog_ids.iter().any(|locale| locale == "en-US") {
        checks.push(DoctorCheck {
            status: DoctorStatus::Fail,
            label: "source locale",
            detail: "missing locales/en-US.ftl".to_owned(),
        });
    } else if let Some(source) = catalogs.get("en-US") {
        for (locale, catalog) in &catalogs {
            if locale == "en-US" {
                continue;
            }
            let drift = fluent_contract_drift(source, catalog);
            checks.push(DoctorCheck {
                status: if drift.is_empty() {
                    DoctorStatus::Pass
                } else {
                    DoctorStatus::Warning
                },
                label: "locale contract",
                detail: if drift.is_empty() {
                    format!("locales/{locale}.ftl matches en-US")
                } else {
                    format!("locales/{locale}.ftl: {}", drift.join(", "))
                },
            });
        }
    }
    check_locale_registry(&registry_path, &catalog_ids, checks);
}

fn check_locale_registry(
    registry_path: &Path,
    catalog_ids: &[String],
    checks: &mut Vec<DoctorCheck>,
) {
    let Ok(registry) = std::fs::read_to_string(registry_path) else {
        checks.push(DoctorCheck {
            status: DoctorStatus::Warning,
            label: "locale registry",
            detail: "src/locales.rs is absent or unreadable; app-owned setup was not inspected"
                .to_owned(),
        });
        return;
    };
    if !registry.starts_with(LOCALE_REGISTRY_HEADER) {
        checks.push(DoctorCheck {
            status: DoctorStatus::Warning,
            label: "locale registry",
            detail: "src/locales.rs is app-owned and was not inspected".to_owned(),
        });
        return;
    }
    let registered = parse_locale_registry(&registry);
    let result = registered.and_then(|registered| {
        for locale in &registered {
            if !catalog_ids.iter().any(|catalog| catalog == locale) {
                bail!("registered locale {locale:?} has no locales/{locale}.ftl");
            }
        }
        let unregistered: Vec<_> = catalog_ids
            .iter()
            .filter(|locale| !registered.iter().any(|entry| entry == *locale))
            .cloned()
            .collect();
        if !unregistered.is_empty() {
            bail!("catalogs are not registered: {}", unregistered.join(", "));
        }
        Ok(registered.len())
    });
    checks.push(DoctorCheck {
        status: if result.is_ok() {
            DoctorStatus::Pass
        } else {
            DoctorStatus::Fail
        },
        label: "locale registry",
        detail: result.map_or_else(
            |error| format!("src/locales.rs: {error}"),
            |count| format!("{count} embedded catalog(s)"),
        ),
    });
}

fn check_headless_scenarios(app_dir: &Path, checks: &mut Vec<DoctorCheck>) {
    let mut files = Vec::new();
    let conventional = app_dir.join("tests/headless-actions.json");
    if conventional.is_file() {
        files.push(conventional);
    }
    match files_with_extension(&app_dir.join("tests/scenarios"), "json") {
        Ok(mut scenarios) => files.append(&mut scenarios),
        Err(detail) => {
            checks.push(DoctorCheck {
                status: DoctorStatus::Warning,
                label: "headless scenarios",
                detail,
            });
            return;
        }
    }
    if files.is_empty() {
        checks.push(DoctorCheck {
            status: DoctorStatus::Pass,
            label: "headless scenarios",
            detail: "no saved action sequences".to_owned(),
        });
        return;
    }
    for path in files {
        let relative = relative_artifact(app_dir, &path);
        let result = std::fs::read_to_string(&path)
            .map_err(|error| error.to_string())
            .and_then(|source| tilo_headless_schema::parse_actions(&source).map(|_| ()));
        let (status, detail) = match result {
            Ok(()) => (DoctorStatus::Pass, relative),
            Err(error) => (DoctorStatus::Warning, format!("{relative}: {error}")),
        };
        checks.push(DoctorCheck {
            status,
            label: "headless scenario",
            detail,
        });
    }
}

fn files_with_extension(directory: &Path, extension: &str) -> Result<Vec<PathBuf>, String> {
    if !directory.exists() {
        return Ok(Vec::new());
    }
    let entries = std::fs::read_dir(directory)
        .map_err(|error| format!("{}: {error}", directory.display()))?;
    let mut files = Vec::new();
    for entry in entries {
        let path = entry
            .map_err(|error| format!("{}: {error}", directory.display()))?
            .path();
        if path.is_file()
            && path
                .extension()
                .is_some_and(|candidate| candidate.eq_ignore_ascii_case(extension))
        {
            files.push(path);
        }
    }
    files.sort();
    Ok(files)
}

fn relative_artifact(app_dir: &Path, path: &Path) -> String {
    path.strip_prefix(app_dir)
        .unwrap_or(path)
        .display()
        .to_string()
}

impl CreateOutcome {
    #[must_use]
    pub fn headline(&self) -> String {
        let action = if self.dry_run {
            "Would create"
        } else {
            "Created"
        };
        format!(
            "{action} {} ({}) in {}",
            self.package_name,
            self.app_id,
            self.destination.display()
        )
    }

    #[must_use]
    pub fn summary(&self) -> String {
        let destination = shell_display_path(&self.destination);
        if self.dry_run {
            let mut summary = self.headline();
            for file in &self.files {
                let shown = file.strip_prefix(&self.destination).unwrap_or(file);
                let _ = write!(summary, "\n  {}", shown.display());
            }
            return summary;
        }
        let develop = format!("tilolang dev {destination}");
        let verify = format!("tilolang check {destination}");
        let mut notes = String::new();
        if let Some(sdk) = &self.sdk {
            let _ = write!(notes, "\n\nSDK: {}", sdk.describe());
        }
        if self.git_initialized {
            notes.push_str("\n\nInitialised a git repository for the app.");
        }
        if self.app_id.starts_with("local.") {
            let where_to_change = if self.rust {
                "tilo-app.toml and src/lib.rs"
            } else {
                "the `app` line of app.tl"
            };
            let _ = write!(
                notes,
                "\n\nThe app id {} is for local development. Change it in {where_to_change} to a namespace you control before publishing.",
                self.app_id
            );
        }
        format!(
            "{}{notes}\n\nStart developing:\n  {develop}\n\nVerify everything:\n  {verify}\n\nRun `tilolang --help` for testing, scenarios, screenshots, inspection, localization, and packaging.",
            self.headline()
        )
    }
}

#[derive(Debug)]
pub(crate) struct AppSpec {
    pub(crate) package_name: String,
    pub(crate) crate_name: String,
    pub(crate) title: String,
    pub(crate) app_id: String,
    /// What a Rust starter builds against; a tilolang package needs no SDK.
    pub(crate) sdk: Option<AppSdk>,
    pub(crate) template: Template,
    pub(crate) rust: bool,
    /// A tilolang package carrying its own Rust crate in `rust/`.
    pub(crate) carries_rust: bool,
}

impl AppSpec {
    fn links_toolkit_dylib(&self) -> bool {
        match &self.sdk {
            Some(AppSdk::Workspace { .. }) => true,
            Some(AppSdk::Standalone(standalone)) => !standalone.source.is_registry(),
            None => false,
        }
    }
}

#[derive(Debug)]
pub(crate) enum AppSdk {
    /// A member of the Tilo workspace, with the path from the app to `ui-core`.
    Workspace {
        ui_path: PathBuf,
    },
    Standalone(standalone::Standalone),
}

pub fn create_app_interactive(request: NewAppRequest) -> Result<CreateOutcome> {
    let interactive = io::stdin().is_terminal();
    let stdin = io::stdin();
    let stdout = io::stdout();
    create_app_interactive_with(request, &mut stdin.lock(), &mut stdout.lock(), interactive)
}

const SDK_FROM_GIT: &str = "git";

fn create_app_interactive_with(
    request: NewAppRequest,
    input: &mut impl io::BufRead,
    output: &mut impl io::Write,
    interactive: bool,
) -> Result<CreateOutcome> {
    let current_dir = std::env::current_dir().context("reading current directory")?;
    create_app_interactive_from(&current_dir, request, input, output, interactive)
}

fn prompt_sdk(
    current_dir: &Path,
    request: &mut NewAppRequest,
    input: &mut impl io::BufRead,
    output: &mut impl io::Write,
) -> Result<()> {
    let discovered = discover_ui_dir(current_dir, None).map(|path| path.display().to_string());
    let value = prompt_validated(
        input,
        output,
        "Toolkit ui path, or `git` for the Tilo repository",
        Some(discovered.as_deref().unwrap_or(SDK_FROM_GIT)),
        |value| {
            if value == SDK_FROM_GIT {
                return Ok(());
            }
            resolve_ui_dir(current_dir, None, Some(Path::new(value)))
                .map(|_| ())
                .context("invalid toolkit path")
        },
    )?;
    if value == SDK_FROM_GIT {
        request.sdk_git = Some(standalone::DEFAULT_SDK_GIT.to_owned());
    } else {
        request.ui_path = Some(PathBuf::from(value));
    }
    Ok(())
}

#[expect(
    clippy::too_many_lines,
    reason = "the one interactive wizard asks each question in order and reviews the answer"
)]
fn create_app_interactive_from(
    current_dir: &Path,
    mut request: NewAppRequest,
    input: &mut impl io::BufRead,
    output: &mut impl io::Write,
    interactive: bool,
) -> Result<CreateOutcome> {
    let full_wizard = request.name.is_none();
    if full_wizard {
        if !interactive {
            bail!("an app name is required when stdin is not interactive");
        }
        writeln!(output, "Create a Tilo app\n").context("showing wizard heading")?;
        request.name = Some(prompt_validated(
            input,
            output,
            "Package name",
            None,
            validate_package_name,
        )?);
    }
    let name = request.name.as_deref().unwrap_or_default();
    let default_title = title_from_name(name);
    if request.title.is_none() && interactive {
        request.title = Some(prompt(input, output, "App title", Some(&default_title))?);
    }
    let repo = find_repo_root(current_dir);
    if request.app_id.is_none() && full_wizard {
        let workspace_member = repo.is_some()
            && request.directory.as_deref().is_none_or(|dir| {
                repo.as_deref()
                    .is_some_and(|root| current_dir.join(dir).starts_with(root))
            });
        let default_id = default_app_id(name, workspace_member, request.rust);
        request.app_id = Some(prompt_validated(
            input,
            output,
            "App id",
            Some(&default_id),
            validate_app_id,
        )?);
    }
    if request.rust || request.carries_rust {
        request.template.get_or_insert(Template::Starter);
    } else if request.template.is_none() {
        request.template = Some(if interactive {
            prompt_template(input, output)?
        } else {
            Template::Starter
        });
    }
    let choose_sdk = request.rust
        && request.ui_path.is_none()
        && request.sdk_git.is_none()
        && request.sdk_rev.is_none()
        && request.sdk_version.is_none()
        && repo.is_none();
    if choose_sdk && interactive {
        prompt_sdk(current_dir, &mut request, input, output)?;
    }
    let toolkit = request
        .rust
        .then(|| -> Result<String> {
            let asked = match request.sdk_request() {
                SdkRequest::Discover if discover_ui_dir(current_dir, repo.as_deref()).is_none() => {
                    sdk_without_checkout()
                }
                asked => asked,
            };
            Ok(match asked {
                SdkRequest::Git { url, rev } => git_sdk_source(url, rev).describe(),
                SdkRequest::Registry(version) => standalone::SdkSource::Registry {
                    version: version
                        .or_else(|| {
                            standalone::Baseline::embedded()
                                .ok()?
                                .sdk_version()
                                .map(str::to_owned)
                        })
                        .unwrap_or_default(),
                }
                .describe(),
                SdkRequest::Discover | SdkRequest::Checkout(_) => {
                    resolve_ui_dir(current_dir, repo.as_deref(), request.ui_path.as_deref())?
                        .display()
                        .to_string()
                }
            })
        })
        .transpose()?;
    if full_wizard {
        let destination = new_app_destination(
            current_dir,
            repo.as_deref(),
            request.name.as_deref().unwrap_or_default(),
            request.directory.as_deref(),
            request.rust,
        );
        let template = request.template.unwrap_or(Template::Starter);
        let toolkit = toolkit.as_deref().unwrap_or("the tilolang runtime");
        writeln!(
            output,
            "\nReview:\n  App:         {}\n  Package:     {}\n  App id:      {}\n  Template:    {} — {}\n  Toolkit:     {}\n  Destination: {}",
            request.title.as_deref().unwrap_or_default(),
            request.name.as_deref().unwrap_or_default(),
            request.app_id.as_deref().unwrap_or_default(),
            template.name(),
            template.description(),
            toolkit,
            destination.display(),
        )
        .context("showing app review")?;
        if !prompt_confirm(input, output, "Create this app", true)? {
            bail!("app creation cancelled");
        }
    }
    create_app_from(current_dir, request)
}

pub fn create_app(request: NewAppRequest) -> Result<CreateOutcome> {
    let current_dir = std::env::current_dir().context("reading current directory")?;
    create_app_from(&current_dir, request)
}

fn create_app_from(current_dir: &Path, request: NewAppRequest) -> Result<CreateOutcome> {
    let package_name = request
        .name
        .as_deref()
        .ok_or_else(|| anyhow::anyhow!("an app name is required"))?;
    validate_package_name(package_name)?;
    let repo = find_repo_root(current_dir);
    let destination = new_app_destination(
        current_dir,
        repo.as_deref(),
        package_name,
        request.directory.as_deref(),
        request.rust,
    );
    validate_destination(&destination)?;

    let in_repo = repo
        .as_deref()
        .and_then(|root| destination.strip_prefix(root).ok())
        .filter(|path| path.components().next().is_some())
        .map(Path::to_path_buf);
    // A tilolang package is a directory of sources, not a Cargo member: only the Rust starter
    // joins the workspace and builds against the SDK.
    let workspace_path = request.rust.then(|| in_repo.clone()).flatten();
    let workspace_member = workspace_path.is_some();
    let app_id = request
        .app_id
        .clone()
        .unwrap_or_else(|| default_app_id(package_name, in_repo.is_some(), request.rust));
    validate_app_id(&app_id)?;

    let sdk = if request.rust || request.carries_rust {
        let sdk_request = match request.sdk_request() {
            SdkRequest::Discover if discover_ui_dir(current_dir, repo.as_deref()).is_none() => {
                sdk_without_checkout()
            }
            asked => asked,
        };
        // A package's Rust crate is a Cargo workspace of its own beside the package's sources, so
        // it builds against the SDK as an app outside the workspace does.
        Some(if workspace_member && !request.carries_rust {
            let ui_dir = resolve_ui_dir(current_dir, repo.as_deref(), request.ui_path.as_deref())?;
            AppSdk::Workspace {
                ui_path: relative_path(&canonical_destination(&destination), &ui_dir),
            }
        } else {
            AppSdk::Standalone(resolve_standalone_sdk(
                current_dir,
                &destination,
                repo.as_deref(),
                &sdk_request,
            )?)
        })
    } else {
        None
    };
    let title = request
        .title
        .unwrap_or_else(|| title_from_name(package_name));
    if title.trim().is_empty() {
        bail!("app title must not be empty");
    }
    let sdk_source = match &sdk {
        Some(AppSdk::Standalone(standalone)) => Some(standalone.source.clone()),
        Some(AppSdk::Workspace { .. }) | None => None,
    };
    let spec = AppSpec {
        package_name: package_name.to_string(),
        crate_name: package_name.replace('-', "_"),
        title,
        app_id: app_id.clone(),
        sdk,
        template: request.template.unwrap_or(Template::Starter),
        rust: request.rust,
        carries_rust: request.carries_rust,
    };
    let rendered = render(&spec)?;
    let files = rendered.iter().map(|(path, _)| path.clone()).collect();

    if !request.dry_run {
        let workspace_update = repo
            .as_deref()
            .zip(workspace_path.as_deref())
            .map(|(root, member)| prepare_workspace_member(root, member))
            .transpose()?
            .flatten();
        publish_new_app(&destination, &rendered, workspace_update.as_ref())?;
    }
    let git_initialized =
        !request.dry_run && !workspace_member && init_git_repository(&destination);

    Ok(CreateOutcome {
        destination,
        package_name: spec.package_name,
        app_id,
        files,
        dry_run: request.dry_run,
        workspace_member,
        sdk: sdk_source,
        rust: request.rust,
        git_initialized,
    })
}

/// Runs `git init` in a new app that no git work tree contains. Git is a convenience here: without it,
/// or when it fails, the app is still complete.
fn init_git_repository(destination: &Path) -> bool {
    let inside = ProcessCommand::new("git")
        .args(["rev-parse", "--is-inside-work-tree"])
        .current_dir(destination)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    match inside {
        Ok(status) if status.success() => return false,
        Ok(_) => {}
        Err(_) => {
            eprintln!("[tilolang] git is not installed; the app has no repository");
            return false;
        }
    }
    match ProcessCommand::new("git")
        .args(["init", "--quiet"])
        .current_dir(destination)
        .status()
    {
        Ok(status) if status.success() => true,
        outcome => {
            eprintln!(
                "[tilolang] git init in {} failed: {outcome:?}",
                destination.display()
            );
            false
        }
    }
}

/// Apps in the Tilo workspace belong to Tilo. Anyone else's app starts in a namespace nobody can
/// publish to until they choose one they have verified. A tilolang package keeps the hyphens its
/// name has; a Rust crate's name becomes the id's segments.
fn default_app_id(package_name: &str, workspace_member: bool, rust: bool) -> String {
    let prefix = if workspace_member {
        "so.tilo"
    } else {
        "local.dev"
    };
    if rust {
        format!("{prefix}.{}", package_name.replace('-', "."))
    } else {
        format!("{prefix}.{package_name}")
    }
}

/// A toolkit named with `--ui-path` or `TILO_UI_PATH`, or a checkout around the app, this CLI or its
/// build, is used in place. Otherwise the app builds against the Tilo repository at the commit this CLI
/// came from.
fn resolve_standalone_sdk(
    current_dir: &Path,
    destination: &Path,
    repo: Option<&Path>,
    request: &SdkRequest,
) -> Result<standalone::Standalone> {
    let checkout_ui = match request {
        SdkRequest::Discover => discover_ui_dir(current_dir, repo)
            .map(|_| resolve_ui_dir(current_dir, repo, None))
            .transpose()?,
        SdkRequest::Checkout(ui) => Some(resolve_ui_dir(current_dir, repo, Some(ui))?),
        SdkRequest::Git { .. } | SdkRequest::Registry(_) => None,
    };
    if let Some(ui_dir) = checkout_ui {
        let root = checkout_root_for_ui(&ui_dir).to_path_buf();
        let relative_ui = relative_path(&canonical_destination(destination), &ui_dir);
        return Ok(standalone::Standalone {
            source: standalone::SdkSource::Checkout(
                checkout_root_for_ui(&relative_ui).to_path_buf(),
            ),
            baseline: standalone::Baseline::from_checkout(&root)?,
        });
    }
    if let SdkRequest::Registry(version) = request {
        let baseline = standalone::Baseline::embedded()?;
        let version = match version {
            Some(version) => version.clone(),
            None => baseline
                .sdk_version()
                .context("this tilolang does not know its SDK version; pass --sdk-version")?
                .to_owned(),
        };
        return Ok(standalone::Standalone {
            source: standalone::SdkSource::Registry { version },
            baseline,
        });
    }
    let (url, rev) = match request {
        SdkRequest::Git { url, rev } => (url.clone(), rev.clone()),
        SdkRequest::Discover | SdkRequest::Checkout(_) | SdkRequest::Registry(_) => (None, None),
    };
    Ok(standalone::Standalone {
        source: git_sdk_source(url, rev),
        baseline: standalone::Baseline::embedded()?,
    })
}

/// What an app builds against when no checkout is around it, this CLI or `TILO_UI_PATH`: a released
/// `tilolang` (one built for a release, or from its published package, which carries no commit)
/// puts it on the published SDK of its release; any other on the Tilo repository at the commit it
/// came from.
fn sdk_without_checkout() -> SdkRequest {
    match standalone::RELEASE {
        Some(version) => SdkRequest::Registry(Some(version.to_owned())),
        None if standalone::BUILT_FROM_REV.is_none() => SdkRequest::Registry(None),
        None => SdkRequest::Git {
            url: None,
            rev: None,
        },
    }
}

/// The Tilo repository, at the commit this CLI came from unless named.
fn git_sdk_source(url: Option<String>, rev: Option<String>) -> standalone::SdkSource {
    standalone::SdkSource::Git {
        url: url.unwrap_or_else(|| standalone::DEFAULT_SDK_GIT.to_owned()),
        rev: rev.or_else(|| standalone::BUILT_FROM_REV.map(str::to_owned)),
    }
}

fn new_app_destination(
    current_dir: &Path,
    repo: Option<&Path>,
    package_name: &str,
    directory: Option<&Path>,
    rust: bool,
) -> PathBuf {
    directory.map_or_else(
        || {
            repo.map_or_else(
                || PathBuf::from(package_name),
                |root| {
                    if rust {
                        root.join("apps").join(package_name)
                    } else {
                        root.join("apps/tl").join(package_name)
                    }
                },
            )
        },
        |path| {
            if path.is_absolute() {
                path.to_path_buf()
            } else {
                current_dir.join(path)
            }
        },
    )
}

#[derive(Debug)]
struct WorkspaceUpdate {
    path: PathBuf,
    original: String,
    updated: String,
}

fn prepare_workspace_member(root: &Path, workspace_path: &Path) -> Result<Option<WorkspaceUpdate>> {
    let manifest_path = root.join("Cargo.toml");
    let manifest = std::fs::read_to_string(&manifest_path)
        .with_context(|| format!("reading {}", manifest_path.display()))?;
    let member_path = workspace_path.to_string_lossy();
    let member = format!("    {member_path:?},\n");
    if manifest.contains(member.trim()) {
        return Ok(None);
    }
    let Some(insert_at) = workspace_members_insert_at(&manifest) else {
        bail!(
            "{} has no [workspace] members list",
            manifest_path.display()
        );
    };
    let mut updated = String::with_capacity(manifest.len().saturating_add(member.len()));
    updated.push_str(manifest.get(..insert_at).unwrap_or_default());
    updated.push_str(&member);
    updated.push_str(manifest.get(insert_at..).unwrap_or_default());
    Ok(Some(WorkspaceUpdate {
        path: manifest_path,
        original: manifest,
        updated,
    }))
}

fn workspace_members_insert_at(manifest: &str) -> Option<usize> {
    let mut offset = 0_usize;
    let mut in_workspace = false;
    for line in manifest.split_inclusive('\n') {
        let syntax = line.split('#').next().unwrap_or_default().trim();
        if syntax.starts_with('[') {
            in_workspace = syntax == "[workspace]";
        } else if in_workspace
            && syntax
                .split_once('=')
                .is_some_and(|(key, value)| key.trim() == "members" && value.trim() == "[")
        {
            return Some(offset.saturating_add(line.len()));
        }
        offset = offset.saturating_add(line.len());
    }
    None
}

fn publish_new_app(
    destination: &Path,
    rendered: &[(PathBuf, String)],
    workspace: Option<&WorkspaceUpdate>,
) -> Result<()> {
    validate_destination(destination)?;
    let parent = destination
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    std::fs::create_dir_all(parent)
        .with_context(|| format!("creating app parent {}", parent.display()))?;
    let destination_permissions = std::fs::metadata(destination)
        .ok()
        .map(|metadata| metadata.permissions());
    let staging = tempfile::Builder::new()
        .prefix(".tilo-app-new-")
        .tempdir_in(parent)
        .with_context(|| format!("staging new app beside {}", destination.display()))?;
    for (relative, content) in rendered {
        let path = staging.path().join(relative);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("creating staged directory {}", parent.display()))?;
        }
        let mut file = std::fs::File::create(&path)
            .with_context(|| format!("creating staged app file {}", path.display()))?;
        file.write_all(content.as_bytes())
            .with_context(|| format!("writing staged app file {}", path.display()))?;
        file.sync_all()
            .with_context(|| format!("syncing staged app file {}", path.display()))?;
    }
    if let Some(permissions) = destination_permissions.as_ref() {
        std::fs::set_permissions(staging.path(), permissions.clone()).with_context(|| {
            format!(
                "preserving destination permissions for {}",
                destination.display()
            )
        })?;
    }
    publish_staged_app_with(
        staging.path(),
        destination,
        destination_permissions.as_ref(),
        workspace,
        |staged, destination| {
            std::fs::rename(staged, destination)
                .with_context(|| format!("publishing new app {}", destination.display()))?;
            std::fs::File::open(parent)
                .and_then(|directory| directory.sync_all())
                .with_context(|| format!("syncing app parent {}", parent.display()))
        },
    )
}

fn publish_staged_app_with(
    staged: &Path,
    destination: &Path,
    original_permissions: Option<&std::fs::Permissions>,
    workspace: Option<&WorkspaceUpdate>,
    publish: impl FnOnce(&Path, &Path) -> Result<()>,
) -> Result<()> {
    validate_destination(destination)?;
    if let Some(update) = workspace
        && let Err(error) = tilo_files::native::atomic::write_creating_parent_preserving_mode(
            &update.path,
            update.updated.as_bytes(),
        )
        .with_context(|| format!("publishing workspace manifest {}", update.path.display()))
    {
        let restore = tilo_files::native::atomic::write_creating_parent_preserving_mode(
            &update.path,
            update.original.as_bytes(),
        )
        .with_context(|| format!("publishing workspace rollback {}", update.path.display()));
        return match restore {
            Ok(()) => Err(error).context("registering app in workspace; manifest rolled back"),
            Err(rollback) => bail!("{error:#}; workspace rollback was incomplete: {rollback:#}"),
        };
    }

    let destination_existed = destination.exists();
    let publication = (|| {
        if destination_existed {
            std::fs::remove_dir(destination).with_context(|| {
                format!("preparing empty destination {}", destination.display())
            })?;
        }
        publish(staged, destination)
    })();
    if let Err(error) = publication {
        let mut rollback_failures = Vec::new();
        if !staged.exists()
            && destination.exists()
            && let Err(rollback) = std::fs::remove_dir_all(destination)
                .with_context(|| format!("removing generated app {}", destination.display()))
        {
            rollback_failures.push(rollback.to_string());
        }
        if destination_existed && !destination.exists() {
            let restore = std::fs::create_dir(destination)
                .with_context(|| format!("restoring empty {}", destination.display()))
                .and_then(|()| {
                    original_permissions.map_or(Ok(()), |permissions| {
                        std::fs::set_permissions(destination, permissions.clone()).with_context(
                            || format!("restoring permissions on {}", destination.display()),
                        )
                    })
                });
            if let Err(rollback) = restore {
                rollback_failures.push(rollback.to_string());
            }
        }
        if let Some(update) = workspace
            && let Err(rollback) =
                tilo_files::native::atomic::write_creating_parent_preserving_mode(
                    &update.path,
                    update.original.as_bytes(),
                )
                .with_context(|| format!("publishing workspace rollback {}", update.path.display()))
        {
            rollback_failures.push(rollback.to_string());
        }
        if rollback_failures.is_empty() {
            return Err(error).context("publishing new app; all external changes rolled back");
        }
        bail!(
            "{error:#}; new-app rollback was incomplete: {}",
            rollback_failures.join("; ")
        );
    }
    Ok(())
}

fn prompt(
    input: &mut impl io::BufRead,
    output: &mut impl io::Write,
    label: &str,
    default: Option<&str>,
) -> Result<String> {
    match default {
        Some(value) => write!(output, "{label} [{value}]: "),
        None => write!(output, "{label}: "),
    }
    .context("showing prompt")?;
    output.flush().context("showing prompt")?;
    let mut value = String::new();
    if input.read_line(&mut value).context("reading prompt")? == 0 {
        bail!("input ended while reading {label}");
    }
    let value = value.trim();
    if value.is_empty() {
        if let Some(default) = default {
            return Ok(default.to_string());
        }
        bail!("{label} must not be empty");
    }
    Ok(value.to_string())
}

fn prompt_validated(
    input: &mut impl io::BufRead,
    output: &mut impl io::Write,
    label: &str,
    default: Option<&str>,
    validate: impl Fn(&str) -> Result<()>,
) -> Result<String> {
    loop {
        let value = prompt(input, output, label, default)?;
        match validate(&value) {
            Ok(()) => return Ok(value),
            Err(error) => writeln!(output, "  ! {error}").context("showing validation error")?,
        }
    }
}

fn prompt_confirm(
    input: &mut impl io::BufRead,
    output: &mut impl io::Write,
    label: &str,
    default: bool,
) -> Result<bool> {
    let default_label = if default { "Y/n" } else { "y/N" };
    loop {
        let value = prompt(input, output, label, Some(default_label))?;
        match value.trim().to_ascii_lowercase().as_str() {
            "y" | "yes" => return Ok(true),
            "n" | "no" => return Ok(false),
            "y/n" => return Ok(default),
            _ => writeln!(output, "  ! answer `yes` or `no`")
                .context("showing confirmation error")?,
        }
    }
}

fn prompt_template(input: &mut impl io::BufRead, output: &mut impl io::Write) -> Result<Template> {
    let mut choices = String::from("\nTemplate:");
    for (number, template) in (1..).zip(Template::ALL) {
        let _ = write!(
            choices,
            "\n  {number}) {:<11}{}",
            template.name(),
            template.description()
        );
    }
    choices.push_str(
        "\n\nTo start from a complete example instead, run `tilolang examples` and then\n`tilolang new NAME --from-example EXAMPLE`.",
    );
    writeln!(output, "{choices}").context("showing template choices")?;
    loop {
        let value = prompt(input, output, "Template", Some("1"))?;
        match parse_template(&value) {
            Ok(template) => return Ok(template),
            Err(error) => writeln!(output, "  ! {error}").context("showing template error")?,
        }
    }
}

#[must_use]
pub fn retired_template_example(name: &str) -> Option<&'static str> {
    match name {
        "data" => Some("data-table"),
        "list" => Some("virtual-list"),
        "tree" | "workspace" => Some("tree-browser"),
        "async" => Some("background-task"),
        "qr" => Some("qr-code"),
        _ => None,
    }
}

fn parse_template(value: &str) -> Result<Template> {
    let value = value.trim().to_ascii_lowercase();
    if let Ok(index) = value.parse::<usize>()
        && let Some(template) = index
            .checked_sub(1)
            .and_then(|index| Template::ALL.get(index))
    {
        return Ok(*template);
    }
    if let Some(template) = Template::ALL
        .into_iter()
        .find(|template| template.name() == value)
    {
        return Ok(template);
    }
    if let Some(example) = retired_template_example(&value) {
        bail!(
            "the {value} template is now the `{example}` example; run `tilolang new NAME --from-example {example}`"
        );
    }
    bail!(
        "unknown template {value:?}; choose 1-{} or one of: {}",
        Template::ALL.len(),
        Template::ALL.map(Template::name).join(", ")
    )
}

fn validate_package_name(name: &str) -> Result<()> {
    let valid = !name.is_empty()
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        && name.bytes().next().is_some_and(|b| b.is_ascii_lowercase())
        && !name.ends_with('-')
        && !name.contains("--");
    if !valid {
        bail!(
            "invalid package name {name:?}; use lowercase ASCII letters, digits, and single hyphens"
        );
    }
    Ok(())
}

fn validate_app_id(id: &str) -> Result<()> {
    let parts: Vec<&str> = id.split('.').collect();
    let valid = parts.len() >= 3
        && parts.iter().all(|part| {
            !part.is_empty() && part.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        });
    if !valid {
        bail!("invalid app id {id:?}; use at least three dot-separated DNS-style components");
    }
    if !tilo_member_types::Grammar::CANONICAL.matches(id) {
        bail!(
            "invalid app id {id:?}; app ids must be at most {} bytes",
            tilo_member_types::MAX_APP_ID_BYTES
        );
    }
    Ok(())
}

fn validate_destination(path: &Path) -> Result<()> {
    if path
        .components()
        .any(|component| component == std::path::Component::ParentDir)
    {
        bail!("destination must not contain `..`: {}", path.display());
    }
    if !path.exists() {
        return Ok(());
    }
    if !path.is_dir() {
        bail!(
            "destination {} already exists and is not a directory",
            path.display()
        );
    }
    let mut entries = std::fs::read_dir(path)
        .with_context(|| format!("reading destination {}", path.display()))?;
    if entries.next().transpose()?.is_some() {
        bail!("destination {} is not empty", path.display());
    }
    Ok(())
}

fn title_from_name(name: &str) -> String {
    name.split('-')
        .filter(|part| !part.is_empty())
        .map(|part| {
            let mut chars = part.chars();
            chars.next().map_or_else(String::new, |first| {
                first.to_uppercase().chain(chars).collect()
            })
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn find_repo_root(start: &Path) -> Option<PathBuf> {
    start.ancestors().find_map(|path| {
        (path.join("crates/ui/ui-core/Cargo.toml").is_file() && path.join("apps").is_dir())
            .then(|| path.to_path_buf())
    })
}

fn ui_dir_from_ancestor(start: &Path) -> Option<PathBuf> {
    start.ancestors().find_map(|root| {
        let ui = root.join("crates/ui/ui-core");
        ui.join("Cargo.toml").is_file().then_some(ui)
    })
}

fn discover_ui_dir(current_dir: &Path, repo: Option<&Path>) -> Option<PathBuf> {
    if let Some(configured) = std::env::var_os("TILO_UI_PATH") {
        let configured = PathBuf::from(configured);
        let candidate = if configured.is_absolute() {
            configured
        } else {
            current_dir.join(configured)
        };
        return Some(candidate);
    }
    if let Some(root) = repo {
        return Some(root.join("crates/ui/ui-core"));
    }
    // A `tilolang` run from a checkout's `target`. Where the CLI was compiled is no answer: an
    // installed one runs on machines that never had that directory. This crate's tests stand in
    // for a CLI of the checkout they are built from, wherever their target directory is.
    let own = std::env::current_exe()
        .ok()
        .and_then(|executable| ui_dir_from_ancestor(&executable));
    #[cfg(test)]
    let own = own.or_else(|| ui_dir_from_ancestor(Path::new(env!("CARGO_MANIFEST_DIR"))));
    own.filter(|ui| !standalone::in_cargo_cache(ui))
}

fn resolve_ui_dir(
    current_dir: &Path,
    repo: Option<&Path>,
    requested: Option<&Path>,
) -> Result<PathBuf> {
    let candidate = requested.map_or_else(
        || discover_ui_dir(current_dir, repo),
        |path| {
            Some(if path.is_absolute() {
                path.to_path_buf()
            } else {
                current_dir.join(path)
            })
        },
    );
    let Some(candidate) = candidate else {
        bail!(
            "could not locate the Tilo UI toolkit; run inside a Tilo checkout, set TILO_UI_PATH, or pass `--ui-path /path/to/tilo/crates/ui/ui-core`"
        );
    };
    let toolkit = candidate.join("crates/ui/ui-core");
    let candidate = if !is_sdk_crate_path(&candidate) && toolkit.join("Cargo.toml").is_file() {
        toolkit
    } else {
        candidate
    };
    if !candidate.join("Cargo.toml").is_file() {
        bail!(
            "UI path {} does not contain Cargo.toml",
            candidate.display()
        );
    }
    candidate
        .canonicalize()
        .with_context(|| format!("resolving UI path {}", candidate.display()))
}

fn canonical_destination(destination: &Path) -> PathBuf {
    let absolute = std::path::absolute(destination).unwrap_or_else(|_| destination.to_path_buf());
    absolute
        .ancestors()
        .find_map(|ancestor| {
            let canonical = ancestor.canonicalize().ok()?;
            Some(canonical.join(absolute.strip_prefix(ancestor).ok()?))
        })
        .unwrap_or(absolute)
}

fn relative_path(from_dir: &Path, target: &Path) -> PathBuf {
    let from: Vec<_> = from_dir.components().collect();
    let to: Vec<_> = target.components().collect();
    let common = from.iter().zip(&to).take_while(|(a, b)| a == b).count();
    let mut out = PathBuf::new();
    for _ in common..from.len() {
        out.push("..");
    }
    for component in to.iter().skip(common) {
        out.push(component.as_os_str());
    }
    out
}

fn render(spec: &AppSpec) -> Result<Vec<(PathBuf, String)>> {
    if spec.carries_rust {
        return render_carrying_rust(spec);
    }
    if !spec.rust {
        return render_tl(spec);
    }
    let catalog = app_catalog(spec);
    let mut files = vec![
        (PathBuf::from("Cargo.toml"), cargo_toml(spec)?),
        (PathBuf::from("src/lib.rs"), app_lib(spec)),
        (
            PathBuf::from("src/locales.rs"),
            locale_registry(&["en-US".to_owned()]),
        ),
        (PathBuf::from("src/main.rs"), app_main(spec)),
        (PathBuf::from("tests/app.rs"), app_test(spec)),
        (
            PathBuf::from("tests/headless-actions.json"),
            headless_actions(spec),
        ),
        (PathBuf::from("tilo-app.toml"), app_manifest(spec)?),
        (PathBuf::from("README.md"), app_readme(spec)),
        (PathBuf::from("AGENTS.md"), APP_AGENT_GUIDE.to_owned()),
        (PathBuf::from("locales/en-US.ftl"), catalog),
        (PathBuf::from(surface::FILE), app_surface(spec)),
    ];
    if let Some(AppSdk::Standalone(standalone)) = &spec.sdk {
        files.extend(standalone.files()?);
    }
    for (path, source) in &mut files {
        if path.extension().is_some_and(|extension| extension == "rs") {
            *source = rustfmt_source(source, path)?;
        }
    }
    Ok(files)
}

/// A tilolang package: the template's sources under the app's own id and title. The ids lock is
/// written once the sources compile (`tilolang new` draws it), so a created package shares no
/// declaration id with another.
fn render_tl(spec: &AppSpec) -> Result<Vec<(PathBuf, String)>> {
    let mut files = Vec::new();
    for (path, source) in spec.template.tl_files() {
        let source = match *path {
            "app.tl" => {
                rename_app_header(source, spec.template.app_id(), &spec.app_id, &spec.title)
                    .map_err(anyhow::Error::msg)?
            }
            "README.md" => retitle_readme(source, &spec.title),
            _ => (*source).to_owned(),
        };
        files.push((PathBuf::from(path), source));
    }
    Ok(files)
}

/// A tilolang package that carries its own Rust crate: the package's sources, and the crate in
/// `rust/` built against the SDK the package was made with, in a Cargo workspace of its own.
fn render_carrying_rust(spec: &AppSpec) -> Result<Vec<(PathBuf, String)>> {
    let Some(AppSdk::Standalone(standalone)) = &spec.sdk else {
        bail!("a package's Rust crate builds against an SDK, and none was found");
    };
    let app = rename_app_header(TL_RUST_APP, TL_RUST_APP_ID, &spec.app_id, &spec.title)
        .map_err(anyhow::Error::msg)?;
    let mut files = vec![
        (PathBuf::from("app.tl"), app),
        (
            PathBuf::from("README.md"),
            retitle_readme(TL_RUST_README, &spec.title),
        ),
        (PathBuf::from("rust/src/lib.rs"), TL_RUST_LIB.to_owned()),
    ];
    let crate_name = format!("{}-rust", spec.package_name);
    let dir = Path::new("rust");
    files.extend(
        standalone
            .package_rust_files(&crate_name, dir)?
            .into_iter()
            .map(|(path, text)| (dir.join(path), text)),
    );
    Ok(files)
}

/// `source` with its `app OLD "Title"` header naming `app_id` and `title` instead.
pub fn rename_app_header(
    source: &str,
    old: &str,
    app_id: &str,
    title: &str,
) -> Result<String, String> {
    let prefix = format!("app {old} ");
    let mut renamed = false;
    let text = source
        .split_inclusive('\n')
        .map(|line| match line.strip_prefix(&prefix) {
            Some(rest) if !renamed => {
                renamed = true;
                // What follows the title (`(icon: ...)`) stays the template's.
                let after = rest
                    .strip_prefix('"')
                    .and_then(|rest| rest.split_once('"'))
                    .map_or("\n", |(_, after)| after);
                format!("app {app_id} {title:?}{after}")
            }
            _ => line.to_owned(),
        })
        .collect::<String>();
    if renamed {
        Ok(text)
    } else {
        Err(format!("the package declares no `{prefix}...` header"))
    }
}

/// `source` with its first heading naming `title`.
pub fn retitle_readme(source: &str, title: &str) -> String {
    match source.split_once('\n') {
        Some((heading, rest)) if heading.starts_with("# ") => format!("# {title}\n{rest}"),
        _ => source.to_owned(),
    }
}

fn cargo_toml(spec: &AppSpec) -> Result<String> {
    let license = match &spec.sdk {
        Some(AppSdk::Workspace { .. }) => "license.workspace = true\n",
        Some(AppSdk::Standalone(_)) | None => "license = \"AGPL-3.0-only\"\n",
    };
    // The shared toolkit dylib ships with the OS and is built from a Tilo tree, so an app on the
    // published SDK always links statically.
    let features = if spec.links_toolkit_dylib() {
        "[features]\nthin = [\"dep:runtime-dylib\"]\n\n"
    } else {
        ""
    };
    let mut manifest = format!(
        "[package]\nname = {name:?}\nversion = \"0.1.0\"\nedition = \"2024\"\npublish = false\n{license}\n[lib]\nname = {crate_name:?}\npath = \"src/lib.rs\"\n\n[[bin]]\nname = {name:?}\npath = \"src/main.rs\"\n\n{features}[dependencies]\n",
        name = spec.package_name,
        crate_name = spec.crate_name,
    );
    match &spec.sdk {
        Some(AppSdk::Workspace { ui_path }) => {
            let sdk_path = sdk_path_for_ui(ui_path);
            // The shared runtime dylib is the app SDK's sibling in the SDK group.
            let runtime_path = sdk_path.parent().map_or_else(
                || PathBuf::from("../../crates/sdk/runtime-dylib"),
                |sdk| sdk.join("runtime-dylib"),
            );
            // CI rejects a workspace member that cargo-hakari has not been told about. The hack's
            // feature set is native, so it stays off a wasm32 build (an app's packaged model); the
            // SDK's default features select nothing there.
            let _ = write!(
                manifest,
                "runtime-dylib = {{ path = {runtime:?}, optional = true }}\n\
                 ui = {{ package = \"tilo-app\", path = {sdk:?} }}\n\n\
                 [target.'cfg(not(target_arch = \"wasm32\"))'.dependencies]\n\
                 # The workspace-hack's native feature set does not build for wasm32.\n\
                 workspace-hack = {{ version = \"0.1\" }}\n\n\
                 [lints]\nworkspace = true\n",
                runtime = runtime_path.to_string_lossy(),
                sdk = sdk_path.to_string_lossy(),
            );
        }
        Some(AppSdk::Standalone(standalone)) => {
            manifest.push_str(&standalone.dependencies());
            if spec.links_toolkit_dylib() {
                manifest.push_str(
                    "\n# `resource` expands `#[cfg(tilo_model_guest)]` items into this app, whose build\n\
                     # is not the workspace's, so its cfgs are not the workspace's either.\n\
                     [lints.rust]\nunexpected_cfgs = { level = \"warn\", check-cfg = ['cfg(tilo_model_guest)'] }\n",
                );
            } else {
                manifest.push_str(
                    "\n# `ui::dev_reload_entry!` expands code for a `thin` build, which this app has not.\n\
                     # `resource` expands `#[cfg(tilo_model_guest)]` items into this app, whose build\n\
                     # is not the workspace's, so its cfgs are not the workspace's either.\n\
                     [lints.rust]\nunexpected_cfgs = { level = \"warn\", check-cfg = ['cfg(feature, values(\"thin\"))', 'cfg(tilo_model_guest)'] }\n",
                );
            }
            manifest.push_str(&standalone.manifest_tail()?);
        }
        None => bail!("a tilolang package keeps no Cargo manifest"),
    }
    Ok(manifest)
}

fn is_sdk_crate_path(ui_path: &Path) -> bool {
    ui_path.ends_with("crates/ui/ui-core") || ui_path.ends_with("crates/sdk/tilo-app")
}

fn checkout_root_for_ui(ui_path: &Path) -> &Path {
    if is_sdk_crate_path(ui_path) {
        ui_path
            .ancestors()
            .nth(3)
            .unwrap_or_else(|| Path::new(".."))
    } else {
        ui_path.parent().unwrap_or_else(|| Path::new(".."))
    }
}

fn sdk_path_for_ui(ui_path: &Path) -> PathBuf {
    checkout_root_for_ui(ui_path).join("crates/sdk/tilo-app")
}

fn app_lib(spec: &AppSpec) -> String {
    // The starter names its resource `generated.greeting`; an app's kind lives under its own id,
    // so two generated apps never share actions, permissions or search under one kind.
    let application =
        STARTER_APP_TEMPLATE.replace("kind = \"generated.", &format!("kind = \"{}.", spec.app_id));
    format!(
        "//! {title} application.\n\n/// The application id.\npub const APP_ID: &str = {app_id:?};\n/// The window and launcher title.\npub const APP_TITLE: &str = {title:?};\n\n{GENERATED_LOCALE_SETUP}\n\n{application}\nui::dev_reload_entry!(App);\n",
        title = spec.title,
        app_id = spec.app_id,
    )
}

fn app_main(spec: &AppSpec) -> String {
    let thin = if spec.links_toolkit_dylib() {
        "#[cfg(feature = \"thin\")]\nextern crate runtime_dylib;\n\n"
    } else {
        ""
    };
    format!(
        "//! The app's entry point on every target: the live window and the standard\n//! `--shots`, `--headless-drive` and `--native-audit` modes on Linux and macOS.\n\n{thin}ui::main!({crate_name}::App);\n",
        crate_name = spec.crate_name,
    )
}

fn app_test(spec: &AppSpec) -> String {
    // The test sources name the app crate `generated_app`: the Rust starter's smoke compile runs
    // these same tests against it under that name.
    format!("{STARTER_APP_TESTS}{NATIVE_APP_TESTS}").replace("generated_app", &spec.crate_name)
}

fn app_manifest(spec: &AppSpec) -> Result<String> {
    app_manifest_for(spec, &[scaffold_record(spec)], true)
}

/// The manifest of an app whose code declares `kinds`, naming them in
/// `[resources]`, and the template's own offers when `offers`.
fn app_manifest_for(spec: &AppSpec, kinds: &[String], offers: bool) -> Result<String> {
    // An app runs only where every service it names is served at a version Tilo serves, so a
    // scaffold names the current versions rather than the ones that were current when this line was
    // written. A service the image does not serve is a broken image, not a scaffold: say so and stop.
    let served = interface_versions::current();
    let version = |service: &str| {
        served.version(service).with_context(|| {
            format!("os/usr/share/tilo/system-interfaces.toml serves no {service} service")
        })
    };
    let kinds = kinds
        .iter()
        .map(|kind| format!("{kind:?}"))
        .collect::<Vec<_>>()
        .join(", ");
    let mut manifest = format!(
        "[package]\nid = {app_id:?}\nname = {title:?}\ncategory = \"Utility\"\nversion = \"0.1.0\"\nkind = \"app\"\nruntime = \"tilo-runtime/2026.07\"\n\n[package.isa]\nx86_64 = \"v3\"\naarch64 = \"aarch64\"\n\n[resources]\nkinds = [{kind}]\n\n[publisher]\nidentity = \"ed25519:0000000000000000000000000000000000000000000000000000000000000000\"\nsignature = \"\"\n\n[sandbox]\nnamespaces = [\"user\", \"pid\", \"uts\", \"ipc\", \"mount\"]\nseccomp = \"tilo-default\"\nlandlock = \"strict\"\n\n[sandbox.net]\nmode = \"off\"\n\n[sandbox.portals]\n\n[sandbox.services]\ncollab = \"optional@{collab}\"\ntilo-fs = \"optional@{fs}\"\n\n[entrypoint]\nbin = \"bin/{package}\"\ntype = \"gui\"\nsplash-budget = 250\n\n[providers]\nmime = []\next = []\n",
        app_id = spec.app_id,
        title = spec.title,
        package = spec.package_name,
        kind = kinds,
        collab = version("collab")?,
        fs = version("tilo-fs")?,
    );
    if offers {
        manifest.push_str(&scaffold_offers(spec));
    }
    Ok(manifest)
}

/// The record kind the Rust starter's code declares: the resource its view publishes, which the
/// manifest names in `[resources] kinds` as `tilolang surface` writes it.
fn scaffold_record(spec: &AppSpec) -> String {
    format!("{}.greeting", spec.app_id)
}

/// The actions the Rust starter offers a person while its app is closed, as its manifest's
/// `[[offers]]`: what `tilolang surface` writes for the app it scaffolds.
fn scaffold_offers(spec: &AppSpec) -> String {
    const HEADER: &str = "# What the app offers a person while it is closed: written by `tilolang surface` from\n\
                          # what its code publishes. Invoking one opens the app and invokes it there.\n";
    format!(
        "\n{HEADER}\n[[offers]]\nresource = {resource:?}\naction = \"clear\"\nlabel = \"Forget the name\"\noperation = \"document\"\n",
        resource = scaffold_record(spec),
    )
}

#[allow(
    clippy::too_many_lines,
    reason = "one linear generated README keeps the scaffolded workflow reviewable"
)]
fn app_readme(spec: &AppSpec) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "# {}", spec.title);
    let _ = writeln!(out, "\nGenerated by `tilolang new`.\n");
    let _ = writeln!(
        out,
        "The commands below are the `tilolang` command. It needs rustup and no system packages:\n\n```bash\n{}\n```\n",
        standalone::INSTALL_COMMAND
    );
    let _ = writeln!(
        out,
        "The app is written on the Tilo app framework: its state is a `#[derive(Model)]` resource, every edit is an `#[action]` method, and the view binds controls to those actions (`cx.input`, `cx.checkbox`, `cx.button`, `cx.control`, `cx.each`). Storage, sync, collaboration, history, per-author undo, permissions, the action palette, agents, scripts and search come from the framework; `Replica` tests the resource and `HeadlessApp` tests the running app. `tilolang doctor` rejects apps that remove this surface.\n"
    );
    let (resource, action, arguments) = ("greeting", "clear", "{}");
    let resource = format!("{}.{resource}", spec.app_id);
    let _ = writeln!(
        out,
        "Agents, scripts, and search invoke the same address as the visible control. Discover the live catalogue, then submit an invocation shaped like:\n"
    );
    let _ = writeln!(out, "```json");
    let _ = writeln!(
        out,
        "{{\"resource\":{resource:?},\"action\":{action:?},\"arguments\":{arguments}}}"
    );
    let _ = writeln!(out, "```");
    let sections: [(&str, &[&str]); 5] = [
        (
            "Develop: run the app, rebuilding and reloading it as you edit",
            &["tilolang dev", "tilolang run", "tilolang test"],
        ),
        (
            "Verify: `check` runs lints, structure, formatting, Clippy, tests, certification and audited scenarios",
            &[
                "tilolang check --fix",
                "tilolang scenario run",
                "tilolang scenario run --artifacts target/scenario-artifacts",
                "tilolang scenario run --audit --artifacts target/scenario-artifacts",
                "tilolang shot",
                "tilolang inspect --actions tests/headless-actions.json",
                "tilolang inspect --audit --audit-report target/audit/report.json --actions tests/headless-actions.json",
            ],
        ),
        (
            "Grow: add scenarios and keep translations in sync",
            &["tilolang add scenario empty-state", "tilolang locale sync"],
        ),
        (
            "Ship: build, sign and verify a package for each platform (`--platform tilo|linux|windows|macos`, `--arch x86_64|aarch64`; `build`, `run`, `dev` and `check` take the same flags)",
            &["tilolang package", "tilolang check --platform all"],
        ),
        (
            "Publish: create a publisher key, prove a namespace, and upload what `dist/` holds",
            &[
                "tilolang keys new",
                "tilolang apply --domain example.com",
                "tilolang publish",
                "tilolang add ci --forge github",
            ],
        ),
    ];
    for (heading, commands) in sections {
        let _ = writeln!(out, "\n{heading}:\n\n```bash");
        for command in commands {
            let _ = writeln!(out, "{command}");
        }
        let _ = writeln!(out, "```");
    }
    let _ = writeln!(
        out,
        "\nEvery command accepts `--json` and then writes one JSON document to stdout, for scripts and agents."
    );
    let _ = writeln!(
        out,
        "\nThe same source runs on Linux and macOS; `--target` picks the platform (each builds on its own host OS):\n"
    );
    let _ = writeln!(out, "```bash");
    let _ = writeln!(out, "tilolang run --target linux");
    let _ = writeln!(out, "tilolang run --target macos");
    let _ = writeln!(out, "tilolang build --target macos");
    let _ = writeln!(out, "tilolang package --target linux");
    let _ = writeln!(out, "tilolang package --target macos");
    let _ = writeln!(out, "```");
    let _ = writeln!(
        out,
        "\nCargo remains available directly with `cargo test` and `cargo run`."
    );
    let _ = writeln!(
        out,
        "\nTranslations live under `locales/`: write `locales/de-DE.ftl` and register it in `src/locales.rs`. After changing the source, `tilolang locale sync` adds missing units without replacing translations; `tilolang doctor` reports differences deliberately left for a translator while the toolkit falls back to the source catalog."
    );
    let _ = writeln!(out, "\nApp id: `{}`", spec.app_id);
    if spec.app_id.starts_with("local.dev.") {
        let _ = writeln!(
            out,
            "\nThis id is for local development. Before publishing, change it in `tilo-app.toml` and `src/lib.rs` to one inside a namespace you prove with `tilolang apply`: `example.com` proves `com.example`."
        );
    }
    out
}

#[cfg(test)]
mod tests;
