//! What every app commits about itself for people to find it by, gathered at build time.
//!
//! Each app commits its catalogue entry beside itself — `fleet.json` next to a native app's
//! manifest, next to a tilolang package's `app.tl` — written and checked by `tilolang describe
//! --fleet --write` and `--check`. This script finds those files by listing the app directories,
//! reads them and the surfaces a native app names: no app is compiled, and no file every app
//! shares is written from all of them. A change to one app's entry rebuilds this crate; a change
//! to anything else does not.

use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::error::Error;
use std::fs;
use std::path::{Path, PathBuf};

use serde::Deserialize;

/// An action an app offers while it is closed (`[[offers]]`), as its entry names it.
#[derive(Deserialize)]
struct Offer {
    resource: String,
    resource_kind: String,
    action: String,
    label: String,
    description: String,
    kind: String,
    operation: String,
    confirm: bool,
    asks: Vec<Asked>,
    keywords: Vec<String>,
    icon: String,
}

/// One value an offered action asks for.
#[derive(Deserialize)]
struct Asked {
    name: String,
    #[serde(rename = "type")]
    ty: String,
    description: String,
}

/// One action an app's windows run on keys.
#[derive(Deserialize)]
struct Command {
    action: String,
    label: String,
    key: String,
}

/// An app's catalogue entry, as the app commits it.
#[derive(Deserialize)]
struct Entry {
    id: String,
    name: String,
    category: String,
    platforms: Vec<String>,
    tagline: String,
    names: Vec<String>,
    keywords: Vec<String>,
    /// `(kind, label)` of each kind of record it creates.
    resource_types: Vec<(String, String)>,
    offers: Vec<Offer>,
    commands: Vec<Command>,
    /// Whether search and the Store offer it.
    listed: bool,
    /// Its compiled surface, when the app generates it from its own source.
    #[serde(default)]
    surface: Option<String>,
    /// The file beside the app that holds its compiled surface.
    #[serde(default)]
    surface_file: Option<String>,
}

/// One app and its compiled surface: empty when it ships none.
struct App {
    entry: Entry,
    surface: String,
}

/// An app's compiled surface (`surface.json`), as far as its actions' parameters are read here.
#[derive(Deserialize)]
struct Surface {
    #[serde(default)]
    resources: Vec<SurfaceResource>,
}

/// One kind of record an app declares, and the verbs it publishes on it.
#[derive(Deserialize)]
struct SurfaceResource {
    kind: String,
    #[serde(default)]
    verbs: Vec<SurfaceVerb>,
}

/// One action an app publishes, by the name an address uses.
#[derive(Deserialize)]
struct SurfaceVerb {
    #[serde(default)]
    name: String,
    #[serde(default)]
    params: Vec<SurfaceParam>,
}

/// One value a verb takes, as its declaration names it.
#[derive(Clone, Deserialize)]
struct SurfaceParam {
    name: String,
    #[serde(default)]
    required: bool,
    #[serde(default, rename = "type")]
    ty: serde_json::Value,
}

/// A service whose actions a workspace answers, as the fleet names it: its id, the
/// name people call it, and the surface file its own code writes beside its crate. Its actions are
/// the workspace's, so a program of another language reaches them as it reaches an app's.
const SERVICES: [(&str, &str, &str); 2] = [
    (
        "tilo.workspace",
        "Workspace",
        "crates/core/tilo-workspace-service/workspace-surface.json",
    ),
    (
        "tilo.account",
        "Account",
        "crates/core/tilo-api/account-surface.json",
    ),
];

fn main() -> Result<(), Box<dyn Error>> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../..")
        .canonicalize()
        .map_err(|error| format!("a Tilo checkout: {error}"))?;
    let apps_dir = root.join("apps");
    if !apps_dir.is_dir() {
        // A packaged crate carries no apps: it is built from its own sources alone, where no app
        // is known, so it compiles an empty fleet and says so.
        println!(
            "cargo::warning=tilo-fleet-catalogue: {} holds no apps, so this build compiles an empty fleet",
            apps_dir.display()
        );
        return write(&render(&[], &[]));
    }
    // Every app's committed entry, in the order the fleet reads them: the `fleet.json` files the
    // app directories hold. Listing them here is how this learns an app was added or removed,
    // and each directory is watched for that; a file inside one reruns it through its entry.
    let mut apps: Vec<App> = Vec::new();
    for file in entries_of(&root) {
        apps.push(read(&file)?);
    }
    // Each settings section is a resource of the workspace whichever app shows it, typed by the
    // surface the sections publish: a package in a crate of its own.
    let sections = root.join("crates/desktop/settings-sections/published.json");
    watch(&sections);
    let sections_surface = fs::read_to_string(&sections)?;
    // The services whose actions are the workspace's, each from the file its own code writes.
    let mut services: Vec<(&str, &str, String)> = SERVICES
        .iter()
        .map(|(id, name, file)| {
            let path = root.join(file);
            watch(&path);
            Ok((*id, *name, fs::read_to_string(&path)?))
        })
        .collect::<Result<_, std::io::Error>>()?;
    services.push((
        "so.tilo.settings.sections",
        "Settings sections",
        sections_surface,
    ));
    claim_each_id(&apps)?;
    write(&render(&apps, &services))
}

/// Write the fleet's module into `OUT_DIR`, where it is included from.
fn write(module: &str) -> Result<(), Box<dyn Error>> {
    let out_dir = env::var("OUT_DIR")?;
    fs::write(Path::new(&out_dir).join("fleet.rs"), module)?;
    Ok(())
}

/// An entry file's app and the surface it points at.
fn read(file: &Path) -> Result<App, Box<dyn Error>> {
    watch(file);
    let text = fs::read_to_string(file)?;
    let entry: Entry =
        serde_json::from_str(&text).map_err(|error| format!("{}: {error}", file.display()))?;
    let surface = match (&entry.surface, &entry.surface_file) {
        (Some(surface), _) => surface.clone(),
        (None, Some(name)) => {
            let path = file
                .parent()
                .ok_or_else(|| format!("{}: no directory", file.display()))?
                .join(name);
            watch(&path);
            fs::read_to_string(&path)?
        }
        (None, None) => String::new(),
    };
    Ok(App { entry, surface })
}

/// Rerun this script when `path` changes.
fn watch(path: &Path) {
    println!("cargo::rerun-if-changed={}", path.display());
}

/// Every app's committed entry, in the order the fleet reads them: a native app's entry under
/// `apps` and a tilolang package's under `apps/tl`, each a `fleet.json` beside its declaration.
/// The caller watches the contents of each entry. Here we track additions and removals.
fn entries_of(root: &Path) -> Vec<PathBuf> {
    let apps = root.join("apps");
    // Cargo watches directories recursively. The preview build supplies the
    // entry names on every invocation so editing an app's view can reuse
    // the catalogue. Other callers still need directory discovery.
    println!("cargo::rerun-if-env-changed=TILO_FLEET_ENTRY_NAMES");
    if env::var_os("TILO_FLEET_ENTRY_NAMES").is_none() {
        watch(&apps);
    }
    let mut files = Vec::new();
    for dir in dirs(&apps).into_iter().chain(dirs(&apps.join("tl"))) {
        let file = dir.join("fleet.json");
        if file.is_file() {
            files.push(file);
        }
    }
    files
}

/// The directories under `dir`, in the order files sort; none when `dir` does not exist.
fn dirs(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut found: Vec<PathBuf> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.is_dir())
        .collect();
    found.sort();
    found
}

/// Add one line to the module.
fn line(out: &mut String, text: &str) {
    out.push_str(text);
    out.push('\n');
}

/// Refuse two apps claimed by one id: a device could not tell them apart.
fn claim_each_id(apps: &[App]) -> Result<(), Box<dyn Error>> {
    let mut claimed: Vec<&str> = Vec::new();
    for app in apps {
        let id = app.entry.id.as_str();
        if claimed.contains(&id) {
            return Err(format!("{id} is claimed by two apps").into());
        }
        claimed.push(id);
    }
    Ok(())
}

/// The fleet's Rust module: every listed app's entry, and every package's surfaced declarations.
fn render(apps: &[App], services: &[(&str, &str, String)]) -> String {
    let mut out = String::from(
        "// What every app commits about itself, gathered by this crate's build script from each\n\
         // app's `fleet.json` (`tilolang describe --fleet --write`). Not edited by hand.\n\n\
         use super::FleetApp;\n\n",
    );
    let listed: Vec<&App> = apps.iter().filter(|app| app.entry.listed).collect();
    out.push_str(&surfaces(apps, services));
    out.push_str(&surface_names(apps, services));
    out.push_str(&parameters(apps));
    out.push_str("pub(super) const APPS: &[FleetApp] = &[\n");
    for app in &listed {
        out.push_str(&app_module(app));
    }
    out.push_str("];\n");
    out
}

/// Each package's compiled surface, as its package ships it.
fn surfaces(apps: &[App], services: &[(&str, &str, String)]) -> String {
    let mut out = String::from(
        "/// Each package's compiled surface, as its package ships it: what a task's programs\n\
         /// compile against there, and what the SDK's types and the API's description describe,\n\
         /// by the package's id. A service's surface is here too: its actions are the workspace's.\n\
         /// The `surfaces` feature carries it; apps and the web desktop leave it off.\n\
         #[cfg(feature = \"surfaces\")]\n\
         pub(super) const SURFACES: &[(&str, &str)] = &[\n",
    );
    for app in apps.iter().filter(|app| !app.surface.is_empty()) {
        line(
            &mut out,
            &format!("    ({}, {}),", quoted(&app.entry.id), quoted(&app.surface)),
        );
    }
    for (id, _, surface) in services {
        line(
            &mut out,
            &format!("    ({}, {}),", quoted(id), quoted(surface)),
        );
    }
    out.push_str("];\n\n");
    out
}

/// The name of each package that ships a surface.
fn surface_names(apps: &[App], services: &[(&str, &str, String)]) -> String {
    let mut out = String::from(
        "/// The name of each package that ships a surface (`SURFACES`), including the services\n\
         /// the fleet does not list.\n\
         #[cfg(feature = \"surfaces\")]\n\
         pub(super) const SURFACE_NAMES: &[(&str, &str)] = &[\n",
    );
    for app in apps.iter().filter(|app| !app.surface.is_empty()) {
        line(
            &mut out,
            &format!(
                "    ({}, {}),",
                quoted(&app.entry.id),
                quoted(&app.entry.name)
            ),
        );
    }
    for (id, name, _) in services {
        line(
            &mut out,
            &format!("    ({}, {}),", quoted(id), quoted(name)),
        );
    }
    out.push_str("];\n\n");
    out
}

/// Each parameter an app's actions declare, as the app's committed surface names it: the handle a
/// caller passes an argument with. A parameter renamed in the app's declaration is gone from here,
/// so the call site stops compiling instead of the argument going nowhere.
fn parameters(apps: &[App]) -> String {
    let mut out = String::from(
        "/// The parameters each app's actions declare, as its committed surface names them: the\n\
         /// handle a caller passes an argument with, so a renamed parameter fails where it is\n\
         /// passed rather than the argument going nowhere. Not edited by hand.\n\
         pub mod parameters {\n",
    );
    for app in apps.iter().filter(|app| !app.surface.is_empty()) {
        let Ok(surface) = serde_json::from_str::<Surface>(&app.surface) else {
            continue;
        };
        let module = ident(app.entry.id.rsplit('.').next().unwrap_or(&app.entry.id));
        let mut verbs: BTreeMap<String, Vec<(String, Vec<SurfaceParam>)>> = BTreeMap::new();
        for resource in &surface.resources {
            for verb in &resource.verbs {
                if verb.name.is_empty() || verb.name.starts_with('$') {
                    continue;
                }
                verbs
                    .entry(verb.name.clone())
                    .or_default()
                    .push((resource.kind.clone(), verb.params.clone()));
            }
        }
        let mut app_out = String::new();
        for (verb, declarations) in &verbs {
            let signatures: BTreeSet<Vec<(&str, bool, &str)>> = declarations
                .iter()
                .map(|(_, params)| {
                    params
                        .iter()
                        .map(|param| (param.name.as_str(), param.required, param_type(&param.ty)))
                        .collect()
                })
                .collect();
            if signatures.len() <= 1 {
                let params = declarations.first().map_or(&[][..], |(_, params)| params);
                app_out.push_str(&parameter_module(&ident(verb), params));
            } else {
                // A verb one app publishes on several kinds with different parameters takes them
                // by the kind's own module, so neither kind's names stand for the other.
                line(
                    &mut app_out,
                    &format!("    /// The `{verb}` of each kind that declares it."),
                );
                for (kind, params) in declarations {
                    let kind = ident(kind.rsplit('.').next().unwrap_or(kind));
                    line(&mut app_out, &format!("    pub mod {kind} {{"));
                    app_out.push_str(&parameter_module(&ident(verb), params));
                    line(&mut app_out, "    }");
                }
            }
        }
        if app_out.is_empty() {
            continue;
        }
        line(&mut out, &format!("/// {}'s actions.", app.entry.name));
        line(
            &mut out,
            "#[allow(\n    clippy::module_inception,\n    reason = \"a verb declared per kind takes the kind's module, and a kind may share the app's \
             name\"\n)]",
        );
        line(&mut out, &format!("pub mod {module} {{"));
        out.push_str(&app_out);
        line(&mut out, "}");
    }
    out.push_str("}\n\n");
    out
}

/// The module `name` holding one verb's parameters.
fn parameter_module(name: &str, params: &[SurfaceParam]) -> String {
    let mut out = String::new();
    if params.is_empty() {
        return out;
    }
    line(&mut out, &format!("    pub mod {name} {{"));
    line(
        &mut out,
        "        use tilo_actions::{ActionParam, ParamType};",
    );
    for param in params {
        let const_name = ident(&param.name).to_ascii_uppercase();
        let constructor = if param.required {
            "required"
        } else {
            "optional"
        };
        line(
            &mut out,
            &format!("        /// `{}`, as the action declares it.", param.name),
        );
        line(
            &mut out,
            &format!(
                "        pub static {const_name}: ActionParam = \
                 ActionParam::{constructor}({}, {}, \"\");",
                quoted(&param.name),
                param_type(&param.ty),
            ),
        );
    }
    line(&mut out, "    }");
    out
}

/// The [`ParamType`] a declared type names, as the surface writes it.
fn param_type(ty: &serde_json::Value) -> &'static str {
    match ty {
        serde_json::Value::Object(fields) => {
            if let Some(inner) = fields.get("option") {
                param_type(inner)
            } else if fields.contains_key("resource") {
                "ParamType::Resource"
            } else if fields.contains_key("list") {
                "ParamType::Array"
            } else {
                "ParamType::Object"
            }
        }
        serde_json::Value::String(name) => match name.as_str() {
            "bool" => "ParamType::Boolean",
            "int" => "ParamType::Integer",
            "float" => "ParamType::Number",
            "json" | "map" | "union" => "ParamType::Object",
            _ => "ParamType::Text",
        },
        _ => "ParamType::Text",
    }
}

/// `text` as the Rust identifier it is spelled as: one module or constant name.
fn ident(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for character in text.chars() {
        if character.is_ascii_alphanumeric() || character == '_' {
            out.push(character.to_ascii_lowercase());
        } else {
            out.push('_');
        }
    }
    if out.is_empty() || out.starts_with(|character: char| character.is_ascii_digit()) {
        out.insert(0, '_');
    }
    out
}

/// One entry of the fleet's `APPS`.
fn app_module(app: &App) -> String {
    let entry = &app.entry;
    let mut out = String::from("    FleetApp {\n");
    line(&mut out, &format!("        id: {},", quoted(&entry.id)));
    line(&mut out, &format!("        name: {},", quoted(&entry.name)));
    line(
        &mut out,
        &format!("        category: {},", quoted(&entry.category)),
    );
    line(
        &mut out,
        &format!("        platforms: {},", literals(&entry.platforms)),
    );
    line(
        &mut out,
        &format!("        tagline: {},", quoted(&entry.tagline)),
    );
    line(
        &mut out,
        &format!("        names: {},", literals(&entry.names)),
    );
    line(
        &mut out,
        &format!("        keywords: {},", literals(&entry.keywords)),
    );
    let types: Vec<String> = entry
        .resource_types
        .iter()
        .map(|(kind, label)| format!("({}, {})", quoted(kind), quoted(label)))
        .collect();
    line(
        &mut out,
        &format!("        resource_types: &[{}],", types.join(", ")),
    );
    let mut offers = String::new();
    for offer in &entry.offers {
        line(&mut offers, &offer_line(offer));
    }
    line(&mut out, &format!("        offers: {},", quoted(&offers)));
    let mut commands = String::new();
    for command in &entry.commands {
        line(
            &mut commands,
            &[
                command.action.as_str(),
                command.label.as_str(),
                command.key.as_str(),
            ]
            .join("\t"),
        );
    }
    line(
        &mut out,
        &format!("        commands: {},", quoted(&commands)),
    );
    out.push_str("    },\n");
    out
}

/// One line of an app's offers: its fields in order, each after a tab.
fn offer_line(offer: &Offer) -> String {
    [
        offer.resource.clone(),
        offer.resource_kind.clone(),
        offer.action.clone(),
        offer.label.clone(),
        offer.description.clone(),
        offer.kind.clone(),
        offer.operation.clone(),
        String::from(if offer.confirm { "1" } else { "0" }),
        asks(&offer.asks),
        offer.keywords.join("\u{1f}"),
        offer.icon.clone(),
    ]
    .join("\t")
}

/// What an offer's values ask for: name, type and words per value, values after a record
/// separator and a value's fields after a group separator.
fn asks(asked: &[Asked]) -> String {
    let parts: Vec<String> = asked
        .iter()
        .map(|asked| {
            [
                asked.name.as_str(),
                asked.ty.as_str(),
                asked.description.as_str(),
            ]
            .join("\u{1d}")
        })
        .collect();
    parts.join("\u{1e}")
}

/// `value` as a Rust string literal.
fn quoted(value: &str) -> String {
    let mut out = String::with_capacity(value.len().saturating_add(2));
    out.push('"');
    for character in value.chars() {
        match character {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{1e}' => out.push_str("\\u{1e}"),
            '\u{1d}' => out.push_str("\\u{1d}"),
            '\u{1f}' => out.push_str("\\u{1f}"),
            other => out.push(other),
        }
    }
    out.push('"');
    out
}

/// `items` as a slice of Rust string literals.
fn literals(items: &[String]) -> String {
    let quoted: Vec<String> = items.iter().map(|item| quoted(item)).collect();
    format!("&[{}]", quoted.join(", "))
}
