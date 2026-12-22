//! Tilolang in a browser page.
//!
//! - **Packages** ([`compile_package`], [`open_app`]): a tree of package files, read as the
//!   `tilolang` tool reads a directory of packages ([`files`]), compiled in dependency order
//!   against what the platform and the native apps publish; an app of it run over one of its
//!   scenarios, its window laid out by the toolkit and written as semantic HTML
//!   ([`window::AppPage`]), and what the person does on that page acted on the window.
//! - **The playground** ([`playground`]): one source text, run by two people whose workspaces sync,
//!   and its view trees as JSON.
//! - **Highlighting** ([`playground::tokenize`]): a source's spans as the toolkit's code editor
//!   colours them.
//!
//! Every export takes and answers JSON text, so a page needs no bindings of its own.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use base64::Engine as _;
use serde::Deserialize;
use serde_json::{Value as Json, json};
use wasm_bindgen::prelude::*;

pub mod files;
pub mod playground;
pub mod web_bridge;

use files::{Failure, Tree};
use tilolang_window::{OpenedFile, Packages};
use web_bridge::{Staging, WebUiPage};

/// The most a page opens an app with: a file it holds whole in memory before any app reads it.
const MAX_OPENED_BYTES: usize = 512 * 1024 * 1024;

type CompiledEntry = (
    Vec<tilolang::source::BuiltPackage>,
    Vec<tilolang::meta::PackageMeta>,
);

thread_local! {
    static WEB_PAGES: RefCell<BTreeMap<u32, WebUiPage>> = const { RefCell::new(BTreeMap::new()) };
    static NEXT: RefCell<u32> = const { RefCell::new(1) };
    static FILES_CACHE: RefCell<Option<BTreeMap<String, String>>> = const { RefCell::new(None) };
    static COMPILED_CACHE: RefCell<BTreeMap<String, CompiledEntry>> = const { RefCell::new(BTreeMap::new()) };
}

/// Cache the workspace's `.tl` package tree once so subsequent `open_app("", root, options)` calls
/// skip re-parsing the multi-megabyte `apps.json` and reuse compiled packages.
#[wasm_bindgen]
pub fn set_files(files_json: &str) -> String {
    match parse_files(files_json) {
        Ok(files) => {
            let count = files.len();
            FILES_CACHE.with(|cache| *cache.borrow_mut() = Some(files));
            COMPILED_CACHE.with(|cache| cache.borrow_mut().clear());
            json!({ "ok": true, "files": count }).to_string()
        }
        Err(failure) => failed(&failure),
    }
}

/// Incrementally merge per-app `.tl` files into the cached package tree so the browser can
/// lazy-load individual apps (`apps/<slug>.json`) on demand instead of fetching all 72 apps upfront.
#[wasm_bindgen]
pub fn merge_files(files_json: &str) -> String {
    match parse_files(files_json) {
        Ok(files) => merge(files),
        Err(failure) => failed(&failure),
    }
}

fn merge(files: BTreeMap<String, String>) -> String {
    let added = files.len();
    let total = FILES_CACHE.with(|cache| {
        let mut guard = cache.borrow_mut();
        let map = guard.get_or_insert_with(BTreeMap::new);
        // Overlapping bundles include identical dependencies. Only a changed
        // file invalidates an app, including changes in one of its imports.
        let changed: Vec<_> = files
            .iter()
            .filter(|(path, text)| map.get(*path) != Some(*text))
            .map(|(path, _)| std::path::Path::new(path))
            .collect();
        COMPILED_CACHE.with(|cache| {
            cache.borrow_mut().retain(|_, (built, _)| {
                !built
                    .iter()
                    .any(|package| changed.iter().any(|path| path.starts_with(&package.dir)))
            });
        });
        map.extend(files);
        map.len()
    });
    json!({ "ok": true, "added": added, "files": total }).to_string()
}

fn next_handle() -> u32 {
    NEXT.with(|next| {
        let mut guard = next.borrow_mut();
        let handle = *guard;
        *guard = handle.wrapping_add(1).max(1);
        handle
    })
}

#[cfg(target_arch = "wasm32")]
#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_namespace = console)]
    fn error(message: &str);
}

/// A panic in the page's module says what failed on the console before the module stops, rather
/// than leaving the page an `unreachable` to puzzle over.
#[cfg(target_arch = "wasm32")]
#[wasm_bindgen(start)]
fn start() {
    std::panic::set_hook(Box::new(|info| error(&format!("tilolang-web: {info}"))));
}

/// Resolve one page of the shared catalogue on demand. A conversation can
/// have thousands of pickers but only the open one needs any of these names.
#[wasm_bindgen]
pub fn web_emoji(query: &str, group: Option<usize>, tone: usize) -> String {
    use tilo_ui_base::emoji_catalogue::{catalogue, emoji_name, picker_choices};
    use tilo_ui_base::i18n::widget_text;

    let choices: Vec<_> = picker_choices(query, group, tone)
        .into_iter()
        .map(|glyph| (glyph, emoji_name(glyph)))
        .collect();
    let groups: Vec<_> = catalogue()
        .groups()
        .into_iter()
        .map(|g| (g.icon, g.label))
        .collect();
    let tones: Vec<_> = catalogue()
        .tones("👍")
        .into_iter()
        .map(|g| (g, emoji_name(g)))
        .collect();
    json!({
        "choices": choices,
        "groups": groups,
        "tones": tones,
        "title": widget_text("emoji-chooser-title"),
        "search": widget_text("emoji-chooser-search"),
        "categories": widget_text("emoji-chooser-groups"),
        "skin": widget_text("emoji-chooser-tones"),
        "empty": widget_text("emoji-chooser-no-results"),
        "close": widget_text("host-window-close"),
    })
    .to_string()
}

/// Browser uses native CSS/system fonts directly; no WASM font blob loading required.
#[wasm_bindgen]
pub fn startup_fonts() -> String {
    "[]".to_owned()
}

/// Kept for ABI compatibility; browser renders text with its own native font engine.
#[wasm_bindgen]
pub fn add_font(_bytes: &[u8]) -> String {
    json!({ "ok": true }).to_string()
}

/// Fonts are always ready in the browser's native DOM text engine.
#[wasm_bindgen]
pub fn fonts_ready() -> bool {
    true
}

/// The files a page hands over: `{ "apps/tl/tasks/app.tl": "…", … }`.
fn parse_files(files_json: &str) -> Result<BTreeMap<String, String>, Failure> {
    serde_json::from_str(files_json).map_err(|error| Failure {
        message: format!("the files are not a JSON object of path to text: {error}"),
        diagnostics: Vec::new(),
    })
}

fn read_files(files_json: &str) -> Result<Tree, Failure> {
    Tree::read(parse_files(files_json)?)
}

/// A package with no root opens no window of its own: its views are drawn where a host shows them
/// (a player's card in the shell). The page is such a host: a package beside it, in the directory
/// this answers, holds one new resource of the type the package's first view draws and shows it
/// through that view, as the shell would. `None` when the package declares no view that draws
/// one of its own types.
fn host_of(app: &tilolang::meta::PackageMeta, root: &str) -> Option<(String, String)> {
    let (view, ty) = app
        .views
        .iter()
        .filter(|v| v.presents.is_none() && v.row_of.is_none())
        .find_map(|view| {
            let [param] = view.params.as_slice() else {
                return None;
            };
            let ty = app
                .types
                .iter()
                .find(|t| t.id == param.ty || t.name == param.ty)?;
            Some((view.name.clone(), ty.name.clone()))
        })?;
    let dir = format!("{}.host", root.trim_end_matches('/'));
    let source = format!(
        "app {id}.host \"{title}\"\n\n\
         use {id} as hosted\n\n\
         /// Where the page draws the package's `{view}` view, as a host does: one {ty}, made new.\n\
         type Host {{\n    held: Collection<hosted.{ty}>\n}}\n\n\
         root Host\n\n\
         initial action start(h: Host) {{\n    h.held.insert(hosted.{ty}())\n}}\n\n\
         default view host for Host\n\n\
         view host(h: Host) {{\n    for x in h.held {{\n        hosted.{view}(x)\n    }}\n}}\n",
        id = app.app,
        title = app.title,
    );
    Some((dir, source))
}

fn failed(failure: &Failure) -> String {
    json!({
        "ok": false,
        "message": failure.message,
        "diagnostics": failure.diagnostics,
    })
    .to_string()
}

fn refused(message: impl Into<String>) -> String {
    json!({ "ok": false, "message": message.into(), "diagnostics": [] }).to_string()
}

/// The file a page opens an app with, as `(name, media type, bytes)`: `None` when it opens none.
/// The name is the person's, so it stays a name and never a path.
fn opened_file(request: Option<OpenRequest>) -> Result<Option<(String, String, Vec<u8>)>, String> {
    let Some(request) = request else {
        return Ok(None);
    };
    let refused_name = request.name.is_empty()
        || request.name.len() > 255
        || request.name.chars().any(|c| matches!(c, '/' | '\\' | '\0'));
    if refused_name {
        return Err(format!("`{}` is no file name", request.name));
    }
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(request.bytes)
        .map_err(|error| format!("`{}`: {error}", request.name))?;
    if bytes.len() > MAX_OPENED_BYTES {
        return Err(format!("`{}` is too large to open here", request.name));
    }
    let media = request
        .media
        .unwrap_or_else(|| tilolang_tilo::runtime::blob::media_of(&request.name));
    Ok(Some((request.name, media, bytes)))
}

/// Install the files each package ships under `media/`, by the name an address (`pkg:<name>`)
/// gives it: a view or a scenario plays one from these bytes.
fn install_assets(built: &[tilolang::source::BuiltPackage]) {
    for package in built {
        tilolang_window::media_source::install_package_assets(
            package
                .source
                .assets
                .iter()
                .map(|asset| (asset.name.clone(), asset.bytes.clone())),
        );
    }
}

/// What a compile of `root` built: each package in dependency order, the app (`root`'s) last.
fn built_json(built: &[tilolang::source::BuiltPackage]) -> Json {
    let packages: Vec<Json> = built
        .iter()
        .map(|package| {
            let meta = &package.compiled.meta;
            json!({
                "dir": package.dir.display().to_string(),
                "app": meta.app,
                "title": meta.title,
                "wasmBytes": package.compiled.wasm.len(),
                "scenarios": meta.scenarios.iter().map(|s| s.name.clone()).collect::<Vec<_>>(),
                "roots": meta.roots.iter().filter_map(|id| {
                    meta.types.iter().find(|t| &t.id == id).map(|t| t.name.clone())
                }).collect::<Vec<_>>(),
            })
        })
        .collect();
    let app = packages.last().cloned().unwrap_or(Json::Null);
    json!({ "ok": true, "app": app, "packages": packages })
}

/// Compile the package in the directory `root` of `files_json` and the packages it uses.
///
/// Answers `{ok: true, app, packages}` or `{ok: false, message, diagnostics}`.
#[wasm_bindgen]
pub fn compile_package(files_json: &str, root: &str) -> String {
    match read_files(files_json).and_then(|tree| tree.compile(root)) {
        Ok((built, _)) => built_json(&built).to_string(),
        Err(failure) => failed(&failure),
    }
}

/// A file the page opened the app with: its name, the media type it declares, and its bytes as
/// base64, since a page's answer is JSON text.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct OpenRequest {
    name: String,
    media: Option<String>,
    bytes: String,
}

/// How [`open_app`] stages the window: `{scenario, root, width, height, dark, open, link}`, each
/// optional.
#[derive(Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
struct Options {
    /// The scenario to stage; absent stages the package's first, `""` none.
    scenario: Option<String>,
    root: Option<String>,
    width: Option<u32>,
    height: Option<u32>,
    dark: bool,
    /// Where the workspace's resources open on the web (`tilolang_tilo::share::LinkHome`, as
    /// JSON), when the page stands behind a workspace: what a resource's `share-link` mints
    /// under. Absent on a page no workspace stands behind, and then the link is refused.
    #[serde(default, alias = "linkHome")]
    link_home: Option<tilolang_tilo::share::LinkHome>,
    /// The file the app is opened with, as a shell opens one: its bytes are kept in the page's
    /// content store and the app's action for its kind reads them.
    #[serde(default, alias = "openFile")]
    open: Option<OpenRequest>,
    /// The link the app is opened with: its `open-link` shows what it names.
    #[serde(default)]
    link: Option<String>,
    /// Optional BCP-47 locale tag (e.g. `"en-US"`, `"de-DE"`).
    #[serde(default)]
    locale: Option<String>,
    /// Optional signed-in person id and display name for `invoker.principal()`.
    #[serde(default, alias = "viewerId")]
    viewer_id: Option<String>,
    /// Only panes of the same signed workspace exchange resource drags.
    #[serde(rename = "dragWorkspace")]
    drag_workspace: Option<String>,
    #[serde(default, alias = "viewerName")]
    viewer_name: Option<String>,
    /// Optional additional app packages (directories like `"apps/tl/tasks"`, slugs like `"tasks"`,
    /// or app ids like `"so.tilo.tasks"`) loaded alongside the main app so embedded dynamic views
    /// (`embed(m.sent_view, ...)`) can compile against and hydrate live cross-app resources.
    #[serde(default, rename = "extraPackages", alias = "extra_packages")]
    extra_packages: Option<Vec<String>>,
}

struct PreparedAppOpen {
    built: Vec<tilolang::source::BuiltPackage>,
    packages: Rc<Packages>,
    app: tilolang::meta::PackageMeta,
    hosted: Option<String>,
    scenario: Option<String>,
    opened: Option<(String, String, Vec<u8>)>,
    options: Options,
    viewport: (u32, u32),
}

#[allow(
    clippy::too_many_lines,
    reason = "parses options, compiles requested and extra packages, and prepares app state"
)]
fn prepare_app_open(
    files_json: &str,
    root: &str,
    options_json: &str,
    default_viewport: (u32, u32),
    require_fonts: bool,
) -> Result<PreparedAppOpen, String> {
    let mut options: Options = if options_json.trim().is_empty() {
        Options::default()
    } else {
        serde_json::from_str(options_json)
            .map_err(|error| refused(format!("the options do not read: {error}")))?
    };
    if let Some(locale) = options
        .locale
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        tilo_ui_base::i18n::set_person_locale(Some(locale));
        tilo_ui_base::i18n::I18nManager::set_locale(locale);
    }
    let _ = require_fonts;
    if options.open.is_some() && options.link.is_some() {
        return Err(refused("an app opens a file or a link, never both"));
    }
    let opened = opened_file(options.open.take()).map_err(refused)?;
    let use_cache = files_json.trim().is_empty();
    let cached = if use_cache {
        COMPILED_CACHE.with(|cache| cache.borrow().get(root).cloned())
    } else {
        None
    };
    let mut files_opt: Option<BTreeMap<String, String>> = None;
    let load_files = |files_opt: &mut Option<BTreeMap<String, String>>| -> Result<BTreeMap<String, String>, String> {
        if let Some(files) = files_opt {
            return Ok(files.clone());
        }
        let files = if use_cache {
            FILES_CACHE
                .with(|cache| cache.borrow().clone())
                .ok_or_else(|| refused("no cached files; call set_files first or pass files_json"))?
        } else {
            parse_files(files_json).map_err(|failure| failed(&failure))?
        };
        *files_opt = Some(files.clone());
        Ok(files)
    };
    let compile = |files: BTreeMap<String, String>, dir: &str| {
        Tree::read(files)
            .and_then(|tree| tree.compile(dir))
            .map_err(|failure| failed(&failure))
    };
    let (mut built, mut published) = if let Some(hit) = cached {
        hit
    } else {
        let files = load_files(&mut files_opt)?;
        let compiled = compile(files, root)?;
        if use_cache {
            COMPILED_CACHE.with(|cache| {
                cache.borrow_mut().insert(root.to_owned(), compiled.clone());
            });
        }
        compiled
    };
    let Some(mut app) = built.last().map(|package| package.compiled.meta.clone()) else {
        return Err(refused(format!("{root}: no package")));
    };
    let mut hosted = None;
    if app.roots.is_empty()
        && let Some((dir, source)) = host_of(&app, root)
    {
        let mut with_host = load_files(&mut files_opt)?;
        with_host.insert(format!("{dir}/app.tl"), source);
        (built, published) = compile(with_host, &dir)?;
        hosted = Some(app.app.clone());
        let Some(host) = built.last().map(|package| package.compiled.meta.clone()) else {
            return Err(refused(format!("{dir}: no package")));
        };
        app = host;
    }
    if let Some(extras) = options.extra_packages.as_deref()
        && !extras.is_empty()
        && let Ok(files) = load_files(&mut files_opt)
    {
        let mut have: std::collections::BTreeSet<String> =
            built.iter().map(|p| p.compiled.meta.app.clone()).collect();
        let mut have_published: std::collections::BTreeSet<String> =
            published.iter().map(|m| m.app.clone()).collect();
        let has_dir = |dir: &str| {
            let prefix = format!("{dir}/");
            files.keys().any(|k| k.starts_with(&prefix))
        };
        for raw in extras {
            let trimmed = raw.trim().trim_start_matches("./").trim_end_matches('/');
            if trimmed.is_empty() {
                continue;
            }
            let dir = if has_dir(trimmed) {
                trimmed.to_owned()
            } else if !trimmed.contains('/') {
                let candidate = format!("apps/tl/{trimmed}");
                if has_dir(&candidate) {
                    candidate
                } else if let Some(slug) = trimmed.strip_prefix("so.tilo.") {
                    let from_id = format!("apps/tl/{slug}");
                    if has_dir(&from_id) {
                        from_id
                    } else {
                        continue;
                    }
                } else {
                    continue;
                }
            } else {
                continue;
            };
            let extra_cached = if use_cache {
                COMPILED_CACHE.with(|cache| cache.borrow().get(&dir).cloned())
            } else {
                None
            };
            let extra_compiled = if let Some(hit) = extra_cached {
                Ok(hit)
            } else {
                let res = compile(files.clone(), &dir);
                if let Ok(ref ok) = res
                    && use_cache
                {
                    COMPILED_CACHE.with(|cache| {
                        cache.borrow_mut().insert(dir.clone(), ok.clone());
                    });
                }
                res
            };
            if let Ok((extra_built, extra_published)) = extra_compiled {
                for pkg in extra_built {
                    if have.insert(pkg.compiled.meta.app.clone()) {
                        built.push(pkg);
                    }
                }
                for meta in extra_published {
                    if have_published.insert(meta.app.clone()) {
                        published.push(meta);
                    }
                }
            }
        }
    }
    let scenario = if opened.is_some() || options.link.is_some() {
        None
    } else {
        match options.scenario.clone() {
            None => app.scenarios.first().map(|s| s.name.clone()),
            Some(named) => Some(named).filter(|name| !name.is_empty()),
        }
    };
    install_assets(&built);
    let compiled = Rc::new(built.iter().map(|b| b.compiled.clone()).collect::<Vec<_>>());
    let packages = Rc::new(Packages::new(compiled, published));
    let viewport = (
        options.width.unwrap_or(default_viewport.0),
        options.height.unwrap_or(default_viewport.1),
    );
    Ok(PreparedAppOpen {
        built,
        packages,
        app,
        hosted,
        scenario,
        opened,
        options,
        viewport,
    })
}

/// Compile and open an app through the single unified `WebUiPage` (co-located UI web renderers).
#[wasm_bindgen]
pub fn open_app(files_json: &str, root: &str, options_json: &str) -> String {
    web_open_app(files_json, root, options_json)
}

/// The open app's whole page body again: `{ok, body, gaps}`.
#[wasm_bindgen]
pub fn app_render(handle: u32) -> String {
    with_web_page(handle, |page| {
        Ok(json!({ "body": page.render(), "gaps": [] }))
    })
}

/// Dispatch a UI event on the open app `handle` (alias for `web_act`).
#[wasm_bindgen]
pub fn app_act(handle: u32, _id: u32, _target: Option<String>, action_json: &str) -> String {
    web_act(handle, action_json)
}

/// Hydrate the open app `handle` with live workspace CRDT documents.
#[wasm_bindgen]
pub fn app_hydrate(handle: u32, records_json: &str) -> String {
    let parsed: Json = match serde_json::from_str(records_json) {
        Ok(v) => v,
        Err(error) => return refused(format!("records JSON does not read: {error}")),
    };
    let list = parsed
        .get("records")
        .and_then(Json::as_array)
        .or_else(|| parsed.as_array());
    let Some(list) = list else {
        return refused("expected a JSON array or {records: [...]}");
    };
    let mut docs = Vec::with_capacity(list.len());
    for entry in list {
        let Some(hex_doc) = entry.get("document").and_then(Json::as_str) else {
            continue;
        };
        let id = entry
            .get("id")
            .or_else(|| entry.get("record"))
            .and_then(Json::as_str)
            .unwrap_or("*")
            .to_owned();
        let bytes = match decode_hex(hex_doc) {
            Ok(bytes) => bytes,
            Err(error) => return refused(format!("document `{id}` hex decode failed: {error}")),
        };
        docs.push((id, bytes));
    }
    with_web_page(handle, move |page| {
        let body = page.hydrate_documents(docs)?;
        Ok(json!({ "body": body }))
    })
}

/// Drain every typed workspace action pressed in `handle` since the last check: `{ok, pressed}`.
#[wasm_bindgen]
pub fn app_take_pressed(handle: u32) -> String {
    web_take_pressed(handle)
}

/// Keyed Activity pages requested by the visible view.
#[wasm_bindgen]
pub fn web_history_page(handle: u32) -> String {
    with_web_page(handle, |page| Ok(json!({"page": page.history_page()})))
}

/// Return the addresses actually requested by `invoked` and their provider record ids.
#[wasm_bindgen]
pub fn web_invocation_reads(handle: u32) -> String {
    with_web_page(handle, |page| Ok(json!({"reads": page.invocation_reads()})))
}

/// Apply a batch of authorized records, or null on loss of access.
#[wasm_bindgen]
pub fn web_set_invocations(handle: u32, workspace: &str, records: &str) -> String {
    with_web_page(handle, |page| {
        let batch: Option<BTreeMap<String, Json>> =
            serde_json::from_str(records).map_err(|why| format!("bad invocation batch: {why}"))?;
        Ok(json!({"body": page.set_invocations(workspace, batch.as_ref())?}))
    })
}

/// Stage a live platform-service reading into the open app `handle`.
#[wasm_bindgen]
pub fn app_set_reading(handle: u32, resource: &str, reading_json: &str) -> String {
    web_set_reading(handle, resource, reading_json)
}

/// Switch the active UI locale (BCP-47 tag, e.g. `"de-DE"`, `"en-US"`) on this thread.
#[wasm_bindgen]
pub fn set_locale(locale: &str) -> String {
    let trimmed = locale.trim();
    if trimmed.is_empty() {
        return refused("locale must not be empty");
    }
    tilo_ui_base::i18n::set_person_locale(Some(trimmed));
    tilo_ui_base::i18n::I18nManager::set_locale(trimmed);
    json!({ "ok": true, "locale": tilo_ui_base::i18n::I18nManager::current_locale() }).to_string()
}

fn decode_hex(s: &str) -> Result<Vec<u8>, String> {
    let bytes = s.as_bytes();
    if !bytes.len().is_multiple_of(2) {
        return Err("odd hex length".into());
    }
    let mut out = Vec::with_capacity(bytes.len() / 2);
    for pair in bytes.chunks_exact(2) {
        let &[b0, b1] = pair else {
            continue;
        };
        let hi = hex_nibble(b0)?;
        let lo = hex_nibble(b1)?;
        out.push((hi << 4) | lo);
    }
    Ok(out)
}

fn hex_nibble(b: u8) -> Result<u8, String> {
    match b {
        b'0'..=b'9' => Ok(b.saturating_sub(b'0')),
        b'a'..=b'f' => Ok(b.saturating_sub(b'a').saturating_add(10)),
        b'A'..=b'F' => Ok(b.saturating_sub(b'A').saturating_add(10)),
        _ => Err(format!("invalid hex byte 0x{b:02x}")),
    }
}

/// Mint a share link for `resource` on the open app `handle`.
#[wasm_bindgen]
pub fn app_share(handle: u32, resource: &str) -> String {
    with_web_page(handle, |page| page.share_link(resource))
}

/// Hand the open app `handle` the live `(provider, action)` pairs offered by the daemon's catalogue.
#[wasm_bindgen]
pub fn app_set_catalogue_actions(handle: u32, actions_json: &str) -> String {
    with_web_page(handle, |page| {
        let offered: Vec<(String, String)> = serde_json::from_str(actions_json)
            .map_err(|error| format!("bad catalogue actions: {error}"))?;
        let body = page.set_catalogue_actions(offered);
        Ok(json!({ "body": body, "patches": [] }))
    })
}

/// Resize the open app's window at `width` × `height`.
#[wasm_bindgen]
pub fn app_resize(handle: u32, width: u32, height: u32) -> String {
    web_resize(handle, width, height)
}

/// Close the open app `handle`; whether one was open.
#[wasm_bindgen]
pub fn app_close(handle: u32) -> bool {
    web_close_app(handle)
}

/// Switch the open app `handle` between dark and light theme: `{ok: true, css}`.
#[wasm_bindgen]
pub fn app_set_theme(handle: u32, dark: bool) -> String {
    web_set_theme(handle, dark)
}

// ── Direct `tilo_render_protocol::patch::Node -> Semantic Web HTML` exports ──

fn with_web_page(handle: u32, f: impl FnOnce(&mut WebUiPage) -> Result<Json, String>) -> String {
    WEB_PAGES.with(|pages| {
        let Ok(mut pages) = pages.try_borrow_mut() else {
            return refused("web page busy (re-entrant call)".to_owned());
        };
        let Some(page) = pages.get_mut(&handle) else {
            return refused(format!("no open web app with handle {handle}"));
        };
        match f(page) {
            Ok(Json::Object(mut map)) => {
                map.insert("ok".to_owned(), Json::Bool(true));
                Json::Object(map).to_string()
            }
            Ok(other) => json!({ "ok": true, "value": other }).to_string(),
            Err(message) => refused(message),
        }
    })
}

/// Compile and open an app directly over the component patch protocol (`WebUiPage`):
/// ZERO native `AppWindow`, ZERO Taffy pixel layout, ZERO Vello PNGs, ZERO `AccessNode` scraping.
#[wasm_bindgen]
pub fn web_open_app(files_json: &str, root: &str, options_json: &str) -> String {
    let mut prepared = match prepare_app_open(files_json, root, options_json, (1280, 800), false) {
        Ok(p) => p,
        Err(err_json) => return err_json,
    };
    let staging = Staging {
        scenario: prepared.scenario.as_deref(),
        root: prepared.options.root.as_deref(),
        viewport: prepared.viewport,
        dark: prepared.options.dark,
        link_home: prepared.options.link_home,
        open: prepared
            .opened
            .as_ref()
            .map(|(name, media, bytes)| OpenedFile {
                name: name.as_str(),
                media: media.as_str(),
                bytes: bytes.as_slice(),
            }),
        link: prepared.options.link.as_deref(),
        viewer_id: prepared.options.viewer_id.as_deref(),
        viewer_name: prepared.options.viewer_name.as_deref(),
    };
    let mut page = match WebUiPage::open(&prepared.app.app, &prepared.packages, staging) {
        Ok(p) => p,
        Err(message) => return refused(message),
    };
    page.drag_workspace = prepared.options.drag_workspace.filter(|id| !id.is_empty());
    // Keep package audio scoped to the open app, even when other apps
    // have a file of the same name or the page embeds extra packages.
    if let Some(root) = prepared
        .built
        .iter_mut()
        .find(|p| p.compiled.meta.app == prepared.app.app)
    {
        page.media
            .extend(root.source.assets.drain(..).map(|a| (a.name, a.bytes)));
    }
    let css = page.css();
    let body = page.render();
    let handle = next_handle();
    WEB_PAGES.with(|pages| {
        pages.borrow_mut().insert(handle, page);
    });
    let packages_json: Vec<Json> = prepared
        .built
        .iter()
        .map(|p| json!({ "app": p.compiled.meta.app, "title": p.compiled.meta.title }))
        .collect();
    json!({
        "ok": true,
        "handle": handle,
        "app": { "app": prepared.app.app, "title": prepared.app.title },
        "packages": packages_json,
        "scenario": prepared.scenario,
        "hosted": prepared.hosted,
        "css": css,
        "body": body,
    })
    .to_string()
}

/// Dispatch a semantic web UI event (`fire`, `toggle`, `edit`, `open`, `back`, `menu_toggle`,
/// `menu_close`, `form_edit`, `form_submit`, `form_cancel`, `undo`, `redo`, `answer`) and return
/// `{ok, body, pressed}`.
#[wasm_bindgen]
pub fn web_act(handle: u32, cmd_json: &str) -> String {
    dispatch(handle, cmd_json, false)
}

/// Dispatch a user activation synchronously so its clipboard offer can be
/// fulfilled before the browser ends the activation.
#[wasm_bindgen]
pub fn web_gesture(handle: u32, cmd_json: &str) -> String {
    dispatch(handle, cmd_json, true)
}

fn dispatch(handle: u32, cmd_json: &str, gesture: bool) -> String {
    let cmd: Json = match serde_json::from_str(cmd_json) {
        Ok(v) => v,
        Err(error) => return refused(format!("bad command JSON: {error}")),
    };
    // Read the other pane before borrowing the destination mutably. Never
    // fall back to a local node with the same key if the source went away.
    let dragged = if let Some(raw) = cmd.get("sourceHandle") {
        let source = raw
            .as_u64()
            .and_then(|id| u32::try_from(id).ok())
            .filter(|id| *id != handle);
        let resource = WEB_PAGES.with(|pages| {
            let pages = pages.try_borrow().ok()?;
            let from = pages.get(&source?)?;
            let to = pages.get(&handle)?;
            from.drag_to(to, cmd.get("source")?.as_str()?)
        });
        let Some(resource) = resource else {
            return refused("The dragged item is no longer available.");
        };
        Some(resource)
    } else {
        None
    };
    with_web_page(handle, |page| {
        let kind = cmd.get("kind").and_then(Json::as_str);
        if kind == Some("edit") && cmd.get("note").is_some() {
            let pressed = page.edit_note(&cmd, None)?;
            return Ok(json!({ "body": page.render(), "pressed": pressed }));
        }
        if kind == Some("chosen-files") {
            return page.answer_picker(&cmd);
        }
        if gesture
            && kind == Some("fire")
            && let Some(answer) = page.open_picker(&cmd)
        {
            return Ok(answer);
        }
        let paragraph = cmd.get("paragraph").filter(|_| {
            kind == Some("fire") && cmd.get("event").and_then(Json::as_str) == Some("choose")
        });
        let previous = paragraph.and_then(|origin| page.note_format(origin));
        let (body, copy) = if gesture && cmd.get("kind").and_then(Json::as_str) == Some("fire") {
            page.act_with_clipboard(&cmd, dragged.as_deref())?
        } else {
            (page.act_with_drag(&cmd, dragged.as_deref())?, None)
        };
        let event = cmd
            .get("ev")
            .or_else(|| cmd.get("event"))
            .and_then(Json::as_str);
        let pressed = page.pressed_for_event(event == Some("drop"), copy.is_some());
        // Only a new command emitted by the bound editor can style a selection.
        if pressed.is_empty()
            && let Some(origin) = paragraph
            && let Some(command) = page.note_format(origin)
            && previous.as_ref() != Some(&command)
            && let Some((level, _)) = command
                .strip_prefix("heading:")
                .and_then(|rest| rest.split_once(':'))
        {
            let edit = json!({"key":origin["key"], "note":origin, "text":origin["before"]});
            let pressed = page.edit_note(
                &edit,
                Some(level.parse().map_err(|_| "Invalid heading level.")?),
            )?;
            return Ok(json!({"body":page.render(),"pressed":pressed,"formatted":true}));
        }
        Ok(match copy {
            Some(text) => json!({ "body": body, "pressed": pressed, "copy": text }),
            None => json!({ "body": body, "pressed": pressed }),
        })
    })
}

/// The document currently presented by this window, if any. The caller
/// cannot supply a resource address or use this to read another record.
#[wasm_bindgen]
pub fn web_active_document(handle: u32) -> String {
    with_web_page(handle, |page| {
        Ok(json!({ "document": page.active_document() }))
    })
}

/// Resize the web app viewport and return `{ok, body}`.
#[wasm_bindgen]
pub fn web_resize(handle: u32, width: u32, height: u32) -> String {
    with_web_page(handle, |page| {
        let body = page.resize(width, height);
        Ok(json!({ "body": body }))
    })
}

/// Switch dark/light theme and return `{ok, css}`.
#[wasm_bindgen]
pub fn web_set_theme(handle: u32, dark: bool) -> String {
    with_web_page(handle, |page| {
        let css = page.set_theme(dark);
        Ok(json!({ "css": css }))
    })
}

/// Switch locale (e.g. `"de-DE"`, `"en-US"`) and return `{ok, body}`.
#[wasm_bindgen]
pub fn web_set_locale(handle: u32, locale: &str) -> String {
    with_web_page(handle, |page| {
        let body = page.set_locale(locale);
        Ok(json!({ "body": body }))
    })
}

/// Switch root view (e.g. `"web"` on `so.tilo.shell`) and return `{ok, body}`.
#[wasm_bindgen]
pub fn web_show_view(handle: u32, view: &str) -> String {
    with_web_page(handle, |page| {
        let body = page.show_view(view)?;
        Ok(json!({ "body": body }))
    })
}

/// Hydrate live workspace CRDT documents (`[[docId, hexBytes], ...]` or
/// `{"documents": [[docId, hexBytes], ...], "forget": [docId, ...]}`) and return `{ok, body}`.
#[wasm_bindgen]
pub fn web_hydrate(handle: u32, docs_json: &str) -> String {
    with_web_page(handle, |page| {
        let parsed: Json = serde_json::from_str(docs_json)
            .map_err(|error| format!("bad hydrate docs: {error}"))?;
        let (entries, forget): (Vec<(String, String)>, Vec<String>) = if parsed.is_array() {
            (
                serde_json::from_value(parsed)
                    .map_err(|error| format!("bad hydrate docs: {error}"))?,
                Vec::new(),
            )
        } else {
            let docs_val = parsed
                .get("documents")
                .cloned()
                .unwrap_or_else(|| Json::Array(Vec::new()));
            let forget_val = parsed
                .get("forget")
                .cloned()
                .unwrap_or_else(|| Json::Array(Vec::new()));
            (
                serde_json::from_value(docs_val)
                    .map_err(|error| format!("bad hydrate documents: {error}"))?,
                serde_json::from_value(forget_val)
                    .map_err(|error| format!("bad hydrate forget list: {error}"))?,
            )
        };
        let mut docs = Vec::with_capacity(entries.len());
        for (id, hex) in entries {
            docs.push((id, decode_hex(&hex)?));
        }
        let body = page.hydrate_and_forget(docs, &forget)?;
        Ok(json!({ "body": body }))
    })
}

/// Stage a live platform-service reading and return `{ok, body}`.
#[wasm_bindgen]
pub fn web_set_reading(handle: u32, resource: &str, reading_json: &str) -> String {
    with_web_page(handle, |page| {
        let body = page.set_reading(resource, reading_json)?;
        Ok(json!({ "body": body }))
    })
}

/// Bounded, scoped caption requests from the current Assistant view.
#[wasm_bindgen]
pub fn web_reply_model_reads(handle: u32) -> String {
    with_web_page(handle, |page| {
        Ok(json!({ "records": page.reply_model_reads() }))
    })
}

/// Apply a batch of reply captions, or `null` when the session lost access.
#[wasm_bindgen]
pub fn web_set_reply_models(handle: u32, workspace: &str, raw: &str) -> String {
    with_web_page(handle, |page| {
        Ok(json!({ "body": page.set_reply_models(workspace, raw) }))
    })
}

/// Drain pressed/foreign calls from the open web app.
#[wasm_bindgen]
pub fn web_take_pressed(handle: u32) -> String {
    with_web_page(handle, |page| {
        let pressed = page.take_pressed();
        Ok(json!({ "pressed": pressed }))
    })
}

/// Resume a pending foreign action call (`Invoked::Pending(call_id)`) with the daemon's
/// result `{ok: true, output: ...}` or `{ok: false, error: "..."}` and return `{ok, body, pressed}`.
#[wasm_bindgen]
pub fn web_answer_call(handle: u32, call_id: &str, result_json: &str) -> String {
    let parsed: Json = match serde_json::from_str(result_json) {
        Ok(v) => v,
        Err(error) => return refused(format!("bad call result JSON: {error}")),
    };
    let ok = parsed.get("ok").and_then(Json::as_bool).unwrap_or(true);
    let output = parsed.get("output").cloned();
    let error = parsed.get("error").and_then(Json::as_str);
    with_web_page(handle, |page| {
        let body = page.answer_call(call_id, ok, output, error)?;
        let pressed = page.take_pressed();
        Ok(json!({ "body": body, "pressed": pressed }))
    })
}

/// The packaged sound or local portrait of a currently rendered control. Addressed by
/// control key, never by an arbitrary file name from the browser.
#[wasm_bindgen]
pub fn web_media(handle: u32, key: &str) -> Vec<u8> {
    WEB_PAGES.with(|pages| {
        pages
            .borrow()
            .get(&handle)
            .and_then(|page| page.media_for(key))
            .unwrap_or_default()
    })
}

/// Close an open web app handle.
#[wasm_bindgen]
pub fn web_close_app(handle: u32) -> bool {
    WEB_PAGES.with(|pages| pages.borrow_mut().remove(&handle).is_some())
}
