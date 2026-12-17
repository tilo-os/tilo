//! Reusable test stubs and lightweight helpers shared across the integration test suites.
#![allow(dead_code, reason = "each test binary uses a subset of these stubs")]

use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;

use tilo_render_protocol::patch::local::{End, pair};
use tilolang_runtime::ids::MemberId;
use tilolang_runtime::{Actor, UiNode, Value, ViewInstance};
use tilolang_tilo::action::DynAction;
use tilolang_tilo::background::Waker;
use tilolang_tilo::host::{Host, RootView};
use tilolang_tilo::instance::{Config, Instance, Mode, Platform};
use tilolang_tilo::publish::{PlanRequest, Planner};

/// The standard test person `"ada"`.
#[must_use]
pub fn ada() -> Actor {
    Actor::from(MemberId::person("ada"))
}

/// A `NameHost` that returns every actor's own id.
pub struct Alone;

impl tilolang_runtime::NameHost for Alone {
    fn name(&self, who: &Actor) -> Option<String> {
        Some(who.id().to_owned())
    }
}

/// A `Planner` that refuses every plan request, for tests that only inspect published surfaces.
pub struct NoPlanner;

impl Planner for NoPlanner {
    fn plan(&self, _: &PlanRequest<'_>) -> Result<DynAction, String> {
        Err("nothing runs while this test publishes".to_owned())
    }
}

/// A `Words` implementation backed by `tilo_app_window::i18n`.
pub struct ToolkitWords;

impl tilolang_runtime::Words for ToolkitWords {
    fn add(&self, catalogues: &[(String, String)]) {
        tilo_app_window::i18n::add_catalogues(catalogues);
    }

    fn add_used(&self, catalogues: &[(String, String)]) {
        tilo_app_window::i18n::add_shared_catalogues(catalogues);
    }

    fn word(&self, key: &str, args: &[(String, String)], source: &str) -> String {
        tilo_app_window::i18n::word(key, args, source)
    }

    fn revision(&self) -> u64 {
        tilo_app_window::i18n::revision()
    }
}

/// A `Words` implementation that echoes `source` for `d-*` keys and `"{key} {args:?}"` otherwise.
pub struct EchoWords;

impl tilolang_runtime::Words for EchoWords {
    fn add(&self, _catalogues: &[(String, String)]) {}

    fn add_used(&self, _catalogues: &[(String, String)]) {}

    fn word(&self, key: &str, args: &[(String, String)], source: &str) -> String {
        if key.starts_with("d-") {
            source.to_owned()
        } else {
            format!("{key} {args:?}")
        }
    }
}

/// Generates a deterministic `app.ids` text for an inline `.tl` source using `SeededEntropy(seed)`.
#[must_use]
pub fn compiled_ids(source: &str, seed: u64) -> String {
    tilolang::compile_package_with(
        source,
        &tilolang::IdsLock::new(),
        &[],
        &mut tilolang::SeededEntropy(seed),
    )
    .unwrap_or_else(|diagnostics| panic!("{diagnostics:#?}"))
    .ids
    .to_text()
}

/// Looks up `id` in a Fluent `.ftl` file string, falling back to `id`.
#[must_use]
pub fn ftl_phrase(locale: &str, id: &str) -> String {
    locale
        .lines()
        .find_map(|line| line.strip_prefix(id)?.trim_start().strip_prefix('='))
        .map_or_else(|| id.to_owned(), |words| words.trim().to_owned())
}

/// Compiles the Settings package (`apps/tl/settings`) against the platform's packages.
#[must_use]
pub fn compile_settings_package() -> tilolang::Compiled {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../apps/tl/settings");
    let source = tilolang::PackageSource::read_dir(&dir).expect("the package reads");
    let ids = tilolang::IdsLock::parse(
        &std::fs::read_to_string(dir.join("app.ids")).expect("the package's ids"),
    )
    .expect("its ids parse");
    let metas = crate::fixtures::settings_packages().expect("the platform's packages read");
    tilolang::compile_package_source(&source, &ids, &metas).expect("the package compiles")
}

/// Compiles and loads the Settings package (`apps/tl/settings`) into `host`, returning the
/// compiled package so callers can inspect its metadata or register platform packages.
pub fn load_settings_package(host: &Host) -> tilolang::Compiled {
    let compiled = compile_settings_package();
    host.load_compiled(&compiled).expect("the package loads");
    tilolang_tilo::platform::load(host.runtime(), &compiled.meta.uses);
    compiled
}

/// Invokes `action` on `app` in `host` as `"ada"` and returns the `InvokeOutcome::Done` value.
#[must_use]
pub fn host_call(host: &Host, app: &str, action: &str, args: Vec<Value>) -> Value {
    let id = host
        .package(app)
        .unwrap_or_else(|| panic!("the package `{app}`"))
        .meta
        .actions
        .iter()
        .find(|held| held.name == action)
        .unwrap_or_else(|| panic!("the action `{action}`"))
        .id
        .clone();
    match host.runtime().invoke_action(&ada(), (id.as_str(), args)) {
        Ok(tilolang_runtime::InvokeOutcome::Done(value)) => value,
        other => panic!("`{action}` answered {other:?}"),
    }
}

/// A configurable `Platform` stub for integration tests.
pub struct StaticPlatform {
    loader: Box<dyn Fn(&Host) -> u64>,
    now: String,
    locale: Option<&'static str>,
}

impl StaticPlatform {
    /// A platform that loads a single `(source, ids)` builtin package.
    #[must_use]
    pub fn single(source: &'static str, ids: &'static str) -> Self {
        Self::with_loader(move |host| {
            host.load_builtin(source, ids).unwrap();
            0
        })
    }

    /// A platform that loads a slice of `(source, ids)` builtin packages in order.
    #[must_use]
    pub fn packages(packages: &'static [(&'static str, &'static str)]) -> Self {
        Self::with_loader(move |host| {
            for (source, ids) in packages {
                host.load_builtin(source, ids).unwrap();
            }
            0
        })
    }

    /// A platform that loads the Settings package from `apps/tl/settings`.
    #[must_use]
    pub fn settings() -> Self {
        Self::with_loader(|host| {
            load_settings_package(host);
            0
        })
    }

    /// A platform with a custom loader closure.
    #[must_use]
    pub fn with_loader(loader: impl Fn(&Host) -> u64 + 'static) -> Self {
        Self {
            loader: Box::new(loader),
            now: "2026-11-23T09:00:00Z".to_owned(),
            locale: None,
        }
    }

    /// Override the fixed timestamp returned by `Platform::now`.
    #[must_use]
    pub fn with_now(mut self, now: impl Into<String>) -> Self {
        self.now = now.into();
        self
    }

    /// Override `Platform::phrase` to look up keys in an `.ftl` locale string.
    #[must_use]
    pub fn with_locale(mut self, locale: &'static str) -> Self {
        self.locale = Some(locale);
        self
    }
}

impl Platform for StaticPlatform {
    fn load(&self, host: &Host) -> u64 {
        (self.loader)(host)
    }

    fn phrase(&self, id: &str, _args: &[(String, String)]) -> String {
        match self.locale {
            Some(locale) => ftl_phrase(locale, id),
            None => id.to_owned(),
        }
    }

    fn now(&self) -> String {
        self.now.clone()
    }

    fn waker(&self) -> Waker {
        Arc::new(|| {})
    }
}

/// Opens a live `Instance` for `app` as `"ada"` with an in-memory store, `Alone` name host, and
/// default `RootView`, returning the instance and the window end of the local patch channel.
#[must_use]
pub fn open_live_window(app: &str, platform: impl Platform + 'static) -> (Instance, End) {
    open_live_window_with(app, "ada", RootView::default(), platform)
}

/// Like [`open_live_window`], with explicit `me` actor id and `root` view.
#[must_use]
pub fn open_live_window_with(
    app: &str,
    me: &str,
    root: RootView,
    platform: impl Platform + 'static,
) -> (Instance, End) {
    let (app_end, window_end) = pair();
    let mut instance = Instance::new(
        Config {
            app: app.to_owned(),
            me: me.into(),
            mode: Mode::Live,
            device: None,
            store: tilolang_tilo::resources::ResourceStore::in_memory(),
            root,
            sink: Some(Box::new(tilolang_tilo::runtime::MemorySink::new())),
            link_home: None,
        },
        Rc::new(platform),
        Rc::new(Alone),
        Box::new(app_end),
    );
    instance.sync();
    (instance, window_end)
}

/// The key of the first `ui.Button` in `node` whose `label` prop equals `label`.
#[must_use]
pub fn button_key_opt(node: &UiNode, label: &str) -> Option<String> {
    node.of_kind("ui.Button")
        .into_iter()
        .find(|b| b.props.get("label") == Some(&Value::text(label)))
        .map(|b| b.key.clone())
}

/// The key of the first node of `kind` in `node` whose `label` prop equals `label`.
#[must_use]
pub fn labelled_key_opt(node: &UiNode, kind: &str, label: &str) -> Option<String> {
    node.of_kind(kind)
        .into_iter()
        .find(|n| n.props.get("label") == Some(&Value::text(label)))
        .map(|n| n.key.clone())
}

/// Every `ui.Text` node's `"value"` string in `tree`.
#[must_use]
pub fn ui_text_values(tree: &UiNode) -> Vec<String> {
    tree.of_kind("ui.Text")
        .into_iter()
        .filter_map(|t| {
            t.props
                .get("value")
                .and_then(Value::as_text)
                .map(str::to_owned)
        })
        .collect()
}

/// Every `Value::Text` prop across all nodes in `view.tree()`.
#[must_use]
pub fn all_view_texts(view: &ViewInstance) -> Vec<String> {
    crate::fixtures::nodes(view.tree())
        .into_iter()
        .flat_map(|node| node.props.values())
        .filter_map(|v| match v {
            Value::Text(s) => Some(s.clone()),
            _ => None,
        })
        .collect()
}

/// The rows of the first `ui.VirtualList` in `view`, polling patches and opening each row's menu.
pub fn transcript_rows(view: &mut ViewInstance) -> Vec<UiNode> {
    view.poll_patches().unwrap();
    let list = view
        .tree()
        .first_of_kind("ui.VirtualList")
        .expect("a virtual list")
        .key
        .clone();
    let len = view.list_len(&list).unwrap_or(0);
    (0..len)
        .filter_map(|i| {
            let key = view.row_key(&list, i);
            view.menu_row(&list, key.as_deref());
            view.poll_patches().unwrap();
            view.row(&list, i).unwrap().cloned()
        })
        .collect()
}

/// Shared builtin package `(source, ids)` pairs for the most frequently loaded Tilo apps.
pub const CHAT_PKG: (&str, &str) = (
    include_str!("../../../../../apps/tl/chat/app.tl"),
    include_str!("../../../../../apps/tl/chat/app.ids"),
);
pub const DISCUSSION_PKG: (&str, &str) = (
    include_str!("../../../../../apps/tl/discussion/app.tl"),
    include_str!("../../../../../apps/tl/discussion/app.ids"),
);
pub const NOTES_PKG: (&str, &str) = (
    include_str!("../../../../../apps/tl/notes/app.tl"),
    include_str!("../../../../../apps/tl/notes/app.ids"),
);
pub const DISCORD_PKG: (&str, &str) = (
    include_str!("../../../../../apps/tl/discord/app.tl"),
    include_str!("../../../../../apps/tl/discord/app.ids"),
);
pub const CALCULATOR_PKG: (&str, &str) = (
    include_str!("../../../../../apps/tl/calculator/app.tl"),
    include_str!("../../../../../apps/tl/calculator/app.ids"),
);
pub const PLAYBACK_SOURCE: &str = include_str!("../../../../../apps/tl/playback/app.tl");
pub const EN_US_LOCALE: &str = include_str!("../../../../sdk/tilo-app-window/locales/en-US.ftl");

/// A file saved by [`ExportDevice`]: offered name, media type, and UTF-8 content.
#[derive(Debug)]
pub struct SavedExport {
    pub name: String,
    pub media: String,
    pub content: String,
}

/// A `Platform` stub that records exported files and keeps content blobs in memory, speaking the
/// platform's English locale (`EN_US_LOCALE`). Shared by `chat_export` and `notes_export`.
pub struct ExportDevice {
    packages: &'static [(&'static str, &'static str)],
    pub saved: std::cell::RefCell<Vec<SavedExport>>,
    kept: std::cell::RefCell<std::collections::BTreeMap<String, Vec<u8>>>,
    next: std::cell::Cell<u64>,
}

impl ExportDevice {
    #[must_use]
    pub fn new(packages: &'static [(&'static str, &'static str)]) -> Self {
        Self {
            packages,
            saved: std::cell::RefCell::new(Vec::new()),
            kept: std::cell::RefCell::new(std::collections::BTreeMap::new()),
            next: std::cell::Cell::new(0),
        }
    }

    /// Opens a live window for `app` as `"ada"` on a fresh [`ExportDevice`] running `packages`.
    #[must_use]
    pub fn open_window(
        app: &str,
        packages: &'static [(&'static str, &'static str)],
    ) -> (Instance, End, Rc<Self>) {
        let (app_end, far) = pair();
        let device = Rc::new(Self::new(packages));
        let mut instance = Instance::new(
            Config {
                app: app.to_owned(),
                me: "ada".into(),
                mode: Mode::Live,
                device: None,
                store: tilolang_tilo::resources::ResourceStore::in_memory(),
                root: RootView::default(),
                sink: Some(Box::new(tilolang_tilo::runtime::MemorySink::new())),
                link_home: None,
            },
            Rc::clone(&device) as Rc<dyn Platform>,
            Rc::new(tilolang_tilo::names::Installed),
            Box::new(app_end),
        );
        instance.sync();
        (instance, far, device)
    }
}

/// Invokes `action` of `app` on `instance` as `who` with `args`, returning the `Done` value.
#[must_use]
pub fn instance_call_as(
    instance: &Instance,
    app: &str,
    who: &str,
    action: &str,
    args: Vec<Value>,
) -> Value {
    let host = instance.host().expect("the host");
    let id = host
        .package(app)
        .expect("the package")
        .meta
        .actions
        .iter()
        .find(|declared| declared.name == action)
        .unwrap_or_else(|| panic!("no action {action}"))
        .id
        .clone();
    match host
        .runtime()
        .invoke_action(&Actor::from(MemberId::person(who)), (id.as_str(), args))
        .unwrap_or_else(|error| panic!("{action}: {error}"))
    {
        tilolang_runtime::InvokeOutcome::Done(value) => value,
        other => panic!("{action}: {other:?}"),
    }
}

/// Loads `apps/tl/settings` with all named platform packages into a fresh `Host` for `"ada"`,
/// returning `(host, compiled)`.
#[must_use]
pub fn load_settings_with_platform_packages() -> (Host, tilolang::Compiled) {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../apps/tl/settings");
    let source = tilolang::PackageSource::read_dir(&dir).expect("the package reads");
    let ids = tilolang::IdsLock::parse(
        &std::fs::read_to_string(dir.join("app.ids")).expect("the package's ids"),
    )
    .expect("its ids parse");
    let metas = crate::fixtures::settings_packages().expect("the platform's packages read");
    let host = Host::new(ada(), || None).expect("a host");
    for meta in tilolang_tilo::platform::named_platform_packages_of(&source)
        .expect("the platform's packages read")
    {
        host.runtime()
            .load_foreign(meta)
            .expect("the device is loaded");
    }
    let compiled =
        tilolang::compile_package_source(&source, &ids, &metas).expect("the package compiles");
    host.load_compiled(&compiled).expect("the package loads");
    (host, compiled)
}

impl Platform for ExportDevice {
    fn load(&self, host: &Host) -> u64 {
        for (source, ids) in self.packages {
            host.load_builtin(source, ids).expect("the package loads");
        }
        0
    }

    fn phrase(&self, id: &str, _: &[(String, String)]) -> String {
        ftl_phrase(EN_US_LOCALE, id)
    }

    fn now(&self) -> String {
        "2026-11-24T09:00:00Z".to_owned()
    }

    fn waker(&self) -> Waker {
        Arc::new(|| {})
    }

    fn save_file(
        &self,
        request: &tilolang_runtime::blob::SaveRequest,
        content: &[u8],
    ) -> Result<tilolang_runtime::blob::Saved, String> {
        self.saved.borrow_mut().push(SavedExport {
            name: request.name.clone(),
            media: request.media.clone(),
            content: String::from_utf8(content.to_vec()).expect("an export is text"),
        });
        Ok(tilolang_runtime::blob::Saved::At {
            to: request.name.clone(),
            reference: None,
        })
    }

    fn read_content(&self, hash: &str) -> Option<Vec<u8>> {
        self.kept.borrow().get(hash).cloned()
    }

    fn keep_content(
        &self,
        name: &str,
        media: &str,
        bytes: &[u8],
    ) -> Result<tilolang_runtime::blob::FileValue, String> {
        let next = self.next.get().saturating_add(1);
        self.next.set(next);
        let hash = format!("kept-{next}");
        self.kept.borrow_mut().insert(hash.clone(), bytes.to_vec());
        Ok(tilolang_runtime::blob::FileValue::new(
            name,
            media,
            i64::try_from(bytes.len()).unwrap_or(i64::MAX),
            hash,
        ))
    }
}

/// Pumps `instance` and a headless `Driver` running an `AppWindow` until neither has pending work
/// or `max_exchanges` rounds have elapsed.
#[cfg(target_os = "linux")]
pub fn exchange_driver(
    instance: &mut Instance,
    harness: &mut ui::headless::Driver,
    max_exchanges: usize,
) {
    for _ in 0..max_exchanges {
        instance.settle_pending();
        let (moved, received, owing) = {
            let Some(window) = harness
                .root_widget_mut()
                .as_any_mut()
                .and_then(|widget| widget.downcast_mut::<tilo_app_window::AppWindow>())
            else {
                break;
            };
            window.flush();
            let received = window.receive();
            let moved = instance.update();
            (moved, received, window.owes() || instance.pending())
        };
        harness.relayout();
        if !moved && !received && !owing {
            break;
        }
    }
    harness.relayout();
}

/// `app` opened live by the person `"ada"` over a fresh store, its packages loaded by `loader`,
/// with its window drawn headlessly at `size` in the light theme, at rest: the app's real path
/// from its instance to the widgets a person sees.
#[cfg(target_os = "linux")]
pub fn opened_window(
    app: &str,
    loader: impl Fn(&Host) -> u64 + 'static,
    size: (u32, u32),
) -> (Instance, ui::headless::Driver) {
    let (app_end, window_end) = pair();
    let mut instance = Instance::new(
        Config {
            app: app.to_owned(),
            me: "ada".into(),
            mode: Mode::Live,
            device: None,
            store: tilolang_tilo::resources::ResourceStore::in_memory(),
            root: RootView::default(),
            sink: None,
            link_home: None,
        },
        Rc::new(StaticPlatform::with_loader(loader)),
        Rc::new(tilolang_tilo::names::Installed),
        Box::new(app_end),
    );
    instance.sync();
    let window = tilo_app_window::AppWindow::new(Box::new(window_end), Vec::new());
    let mut theme = tilo_ui_base::Theme::light();
    theme.reduce_motion = true;
    let harness =
        ui::headless::Driver::new_with_theme(ui::State::new(), Box::new(window), size, theme);
    (instance, harness)
}

/// Every name the window gives assistive technology, with the value it reads beside it.
#[cfg(target_os = "linux")]
pub fn drawn_names(harness: &ui::headless::Driver) -> Vec<(String, Option<String>)> {
    harness
        .a11y_nodes()
        .into_iter()
        .filter_map(|(_, node)| Some((node.label()?.to_owned(), node.value().map(str::to_owned))))
        .collect()
}

/// The window as it stands, as `{name}-light.png` and `{name}-dark.png` in the directory
/// `TILO_WINDOW_SHOTS` names; nothing when it names none.
#[cfg(target_os = "linux")]
pub fn window_shots(
    instance: &mut Instance,
    harness: &mut ui::headless::Driver,
    size: (u32, u32),
    name: &str,
) {
    let Some(dir) = std::env::var_os("TILO_WINDOW_SHOTS").map(std::path::PathBuf::from) else {
        return;
    };
    std::fs::create_dir_all(&dir).expect("the shots' directory");
    for (theme, mut drawn) in [
        ("light", tilo_ui_base::Theme::light()),
        ("dark", tilo_ui_base::Theme::dark()),
    ] {
        drawn.reduce_motion = true;
        harness
            .relayout_themed(size, drawn)
            .expect("the window lays out in the theme");
        exchange_driver(instance, harness, 24);
        harness.render_png(&dir.join(format!("{name}-{theme}.png")));
    }
}

/// A simple in-memory `BlobHost` storing blobs by synthetic hash; `choose` and `save` return `Err`.
#[derive(Clone, Default)]
pub struct MemoryBlobs(pub Rc<std::cell::RefCell<std::collections::HashMap<String, Vec<u8>>>>);

impl MemoryBlobs {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }
}

impl tilolang_runtime::blob::BlobHost for MemoryBlobs {
    fn read(&self, hash: &str) -> Option<Vec<u8>> {
        self.0.borrow().get(hash).cloned()
    }

    fn choose(
        &self,
        _: &tilolang_runtime::blob::FileRequest,
    ) -> Result<Vec<tilolang_runtime::blob::FileValue>, String> {
        Err("no chooser here".to_owned())
    }

    fn save(
        &self,
        _: &tilolang_runtime::blob::SaveRequest,
        _: &[u8],
    ) -> Result<tilolang_runtime::blob::Saved, String> {
        Err("no chooser here".to_owned())
    }

    fn keep(
        &self,
        name: &str,
        media: &str,
        bytes: &[u8],
    ) -> Result<tilolang_runtime::blob::FileValue, String> {
        let mut held = self.0.borrow_mut();
        let hash = format!("{:064x}", held.len().saturating_add(1));
        held.insert(hash.clone(), bytes.to_vec());
        Ok(tilolang_runtime::blob::FileValue::new(
            name,
            media,
            i64::try_from(bytes.len()).unwrap_or(i64::MAX),
            hash,
        ))
    }
}

/// A `BlobHost` stub that always returns the same fixed bytes on `read`, an empty list on
/// `choose`, an error on `save`, and a fixed hash (`"cd".repeat(32)`) on `keep`.
pub struct FixedBlobs(pub &'static [u8]);

impl tilolang_runtime::blob::BlobHost for FixedBlobs {
    fn read(&self, _hash: &str) -> Option<Vec<u8>> {
        Some(self.0.to_vec())
    }

    fn choose(
        &self,
        _request: &tilolang_runtime::blob::FileRequest,
    ) -> Result<Vec<tilolang_runtime::blob::FileValue>, String> {
        Ok(Vec::new())
    }

    fn save(
        &self,
        _request: &tilolang_runtime::blob::SaveRequest,
        _content: &[u8],
    ) -> Result<tilolang_runtime::blob::Saved, String> {
        Err("this test writes no files out".to_owned())
    }

    fn keep(
        &self,
        name: &str,
        media: &str,
        bytes: &[u8],
    ) -> Result<tilolang_runtime::blob::FileValue, String> {
        Ok(tilolang_runtime::blob::FileValue::new(
            name,
            media,
            i64::try_from(bytes.len()).unwrap_or(i64::MAX),
            "cd".repeat(32),
        ))
    }
}

/// Forwards the non-`command` methods of `tilo_resource_store::Port` to `self.$field`.
#[macro_export]
macro_rules! delegate_port_methods {
    ($field:tt) => {
        fn declare(&self, schema: tilo_resource_store::Schema) {
            tilo_resource_store::Port::declare(&self.$field, schema);
        }

        fn set_record_reader(&self, reader: std::sync::Arc<dyn tilo_resource_store::RecordReader>) {
            tilo_resource_store::Port::set_record_reader(&self.$field, reader);
        }

        fn held(&self, document: &str) -> Option<Vec<(String, String)>> {
            tilo_resource_store::Port::held(&self.$field, document)
        }

        fn moved(&self) {
            tilo_resource_store::Port::moved(&self.$field);
        }
    };
    (*$field:tt) => {
        fn declare(&self, schema: tilo_resource_store::Schema) {
            tilo_resource_store::Port::declare(&*self.$field, schema);
        }

        fn set_record_reader(&self, reader: std::sync::Arc<dyn tilo_resource_store::RecordReader>) {
            tilo_resource_store::Port::set_record_reader(&*self.$field, reader);
        }

        fn held(&self, document: &str) -> Option<Vec<(String, String)>> {
            tilo_resource_store::Port::held(&*self.$field, document)
        }

        fn moved(&self) {
            tilo_resource_store::Port::moved(&*self.$field);
        }
    };
}
