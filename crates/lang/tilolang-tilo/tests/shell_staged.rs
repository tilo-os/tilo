//! The shell's package as `tilolang check` builds it, its scenarios and the packages they stage
//! included, over a host that runs it: what a test stages one of the shell's scenarios in. The
//! shell a session runs leaves its scenarios out (`tilolang_tilo::shell::compile`), so a test of
//! one builds the package from its directory.

use std::rc::Rc;
use std::sync::OnceLock;

use tilolang_runtime::Actor;
use tilolang_tilo::host::Host;

pub(crate) const SHELL: &str = "so.tilo.shell";

/// What the shell's views called, in order.
pub(crate) use crate::fixtures::invoker::Sent as Called;

pub(crate) fn ada() -> Actor {
    Actor::from(tilolang_tilo::runtime::ids::MemberId::person("ada"))
}

/// Load the shell's package and the packages it uses into `host`; what the shell's views call is
/// told to `called`. An asked record's `resolve` is its own, as the host declares it: nothing
/// publishes it, as nothing does in a session, and a view's answer reaches `called` as the
/// record's call.
pub(crate) fn load(host: &Host, called: &Called) {
    let (built, published) = built();
    for meta in published {
        host.runtime()
            .load_foreign(meta.clone())
            .unwrap_or_else(|why| panic!("{}: {why}", meta.app));
    }
    for compiled in built {
        host.load_compiled(compiled)
            .unwrap_or_else(|why| panic!("{}: {why}", compiled.meta.app));
    }
    host.runtime().set_foreign_invoker(called.clone());
    stage_device_settings(host);
}

/// The session's device settings a staged shell reads, as the device holds them before it draws:
/// the widget layer (`settings.widgets`) and the control hints (`settings.control_hints`). A
/// test's host publishes no session, so both read nothing and each view waits on a reading that
/// never comes, drawing the toolkit's page-shaped loading skeleton over the desktop while it
/// shows. The widgets read as a new install leaves them (nothing plays, nobody is here) and the
/// hints as the person turned them off, so nothing of theirs stands on the shell and a capture
/// shows the surface it is of. A scenario that stages either replaces its reading.
fn stage_device_settings(host: &Host) {
    crate::fixtures::set_reading(
        host,
        "devices/{device}/settings/widgets",
        &serde_json::json!({}),
    );
    crate::fixtures::set_reading(
        host,
        "settings/control-hints",
        &serde_json::json!({"learned": {"enabled": false, "known": [], "shown": {}}}),
    );
}

/// The shell's package and the packages it uses, built once from `apps/tl/shell`, with the
/// platform's and the native apps' descriptions they compile against.
fn built() -> &'static (Vec<tilolang::Compiled>, Vec<tilolang::PackageMeta>) {
    static BUILT: OnceLock<(Vec<tilolang::Compiled>, Vec<tilolang::PackageMeta>)> = OnceLock::new();
    BUILT.get_or_init(|| {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../apps/tl/shell");
        let (built, published) =
            tilolang_tilo::platform::compile(&dir, &[], &mut tilolang::SeededEntropy(0))
                .unwrap_or_else(|why| panic!("the shell and its scenarios compile: {why}"));
        (
            built.into_iter().map(|package| package.compiled).collect(),
            published,
        )
    })
}

/// The shell over a host that runs it, the packages its scenarios stage loaded beside it, staged
/// as its scenario `scenario`; what its views call is told to the [`Called`].
pub(crate) fn staged(scenario: &str) -> (Host, Called) {
    staged_with_host(scenario, |_| {})
}

pub(crate) fn staged_with_host(scenario: &str, setup: impl FnOnce(&Host)) -> (Host, Called) {
    let host = Host::new(ada(), || None).unwrap();
    setup(&host);
    let called = Called::default();
    load(&host, &called);
    host.root_of(SHELL).unwrap();
    let action = host
        .package(SHELL)
        .unwrap()
        .meta
        .scenarios
        .iter()
        .find(|staged| staged.name == scenario)
        .unwrap_or_else(|| panic!("the shell stages {scenario:?}"))
        .action
        .clone();
    host.runtime()
        .invoke_action(&ada(), (action.as_str(), vec![]))
        .unwrap();
    (host, called)
}

/// The desktop as the shell draws the person's layout.
pub(crate) fn desktop(host: &Host) -> tilolang_runtime::ViewInstance {
    let meta = &host.package(SHELL).unwrap().meta;
    let layout = meta
        .types
        .iter()
        .find(|ty| ty.name == "Layout")
        .expect("the shell declares its layout")
        .id
        .clone();
    let layout = host.root_resource(SHELL, &layout).unwrap();
    let view = meta
        .views
        .iter()
        .find(|view| view.name == "shell_view")
        .expect("the shell draws the layout")
        .id
        .clone();
    host.runtime()
        .open_view(
            &ada(),
            &view,
            vec![tilolang_runtime::Value::resource(&layout)],
        )
        .unwrap()
}

/// The shell's desktop in a window, driven without a display: the instance that runs the shell's
/// views and the window that shows the tree it sends.
#[cfg(target_os = "linux")]
pub(crate) struct StagedWindow {
    pub(crate) instance: tilolang_tilo::instance::Instance,
    pub(crate) harness: ui::headless::Driver,
    /// What the shell's views called, in order: every action a press ran, so a test reads what a
    /// press asked of a resource.
    pub(crate) called: Called,
}

/// How many times the window and its instance may answer each other before the frames are taken
/// as they are: the rows a list shows, then the rows those rows show.
#[cfg(target_os = "linux")]
const EXCHANGES: usize = 8;

/// The shell's package and the packages it uses, loaded as [`load`] loads them.
#[cfg(target_os = "linux")]
struct Shell {
    called: Called,
    /// What a window's app answered its find with, for a capture that stages one before the
    /// shell first draws.
    found: Option<StagedFind>,
}

/// What a window's app answered its find with: the state the shell's bar reads under the window's
/// address starting with `only`.
#[cfg(target_os = "linux")]
#[derive(Clone)]
struct StagedFind {
    only: String,
    state: serde_json::Value,
}

#[cfg(target_os = "linux")]
impl tilolang_runtime::delegate::Invoker for StagedFind {
    fn invoke(
        &self,
        _: &tilolang_runtime::delegate::Invocation,
    ) -> tilolang_runtime::delegate::Invoked {
        tilolang_runtime::delegate::Invoked::Done(tilolang_runtime::Value::none())
    }

    fn call(&self, _: &str, _: &serde_json::Value) -> tilolang_runtime::delegate::Invoked {
        tilolang_runtime::delegate::Invoked::Done(tilolang_runtime::Value::Json(Box::new(
            serde_json::json!({}),
        )))
    }

    fn state_shown(&self, address: &str, _: &str) -> Result<Option<serde_json::Value>, String> {
        if address.starts_with(&self.only) {
            return Ok(Some(self.state.clone()));
        }
        Ok(None)
    }
}

#[cfg(target_os = "linux")]
impl tilolang_tilo::instance::Platform for Shell {
    fn load(&self, host: &Host) -> u64 {
        load(host, &self.called);
        if let Some(found) = &self.found {
            host.runtime().set_foreign_invoker(found.clone());
        }
        0
    }

    fn phrase(&self, id: &str, _: &[(String, String)]) -> String {
        id.to_owned()
    }

    fn now(&self) -> String {
        "2026-11-23T09:00:00Z".to_owned()
    }

    fn waker(&self) -> tilolang_tilo::background::Waker {
        std::sync::Arc::new(|| {})
    }
}

#[cfg(target_os = "linux")]
impl StagedWindow {
    /// The shell staged as its scenario `scenario`, its desktop in a window of `viewport` in
    /// `theme`.
    pub(crate) fn staged(scenario: &str, viewport: (u32, u32), theme: tilo_ui_base::Theme) -> Self {
        Self::staged_over(
            scenario,
            viewport,
            theme,
            None,
            "ada",
            Rc::new(tilolang_tilo::names::Installed),
        )
    }

    /// The shell staged as `scenario` for the person `me`, naming people as `names` does: a test
    /// of what the bar says of a person nobody named yet, and of a reading that names them.
    pub(crate) fn staged_with(
        scenario: &str,
        viewport: (u32, u32),
        theme: tilo_ui_base::Theme,
        me: &str,
        names: Rc<dyn tilolang_runtime::NameHost>,
    ) -> Self {
        Self::staged_over(scenario, viewport, theme, None, me, names)
    }

    /// The shell staged as its scenario `scenario` with the window whose find address starts
    /// with `only` answered with `state`, before it first draws: its bar shows what the app
    /// found rather than the field a window with no find shows.
    pub(crate) fn staged_found(
        scenario: &str,
        viewport: (u32, u32),
        theme: tilo_ui_base::Theme,
        only: &str,
        state: serde_json::Value,
    ) -> Self {
        Self::staged_over(
            scenario,
            viewport,
            theme,
            Some(StagedFind {
                only: only.to_owned(),
                state,
            }),
            "ada",
            Rc::new(tilolang_tilo::names::Installed),
        )
    }

    fn staged_over(
        scenario: &str,
        viewport: (u32, u32),
        theme: tilo_ui_base::Theme,
        found: Option<StagedFind>,
        me: &str,
        names: Rc<dyn tilolang_runtime::NameHost>,
    ) -> Self {
        use tilolang_tilo::host::RootView;
        use tilolang_tilo::instance::{Config, Instance, Mode};

        let (app_end, window_end) = tilo_render_protocol::patch::local::pair();
        let called = Called::default();
        let mut instance = Instance::new(
            Config {
                app: SHELL.to_owned(),
                me: me.into(),
                mode: Mode::Live,
                device: None,
                store: tilolang_tilo::resources::ResourceStore::in_memory(),
                root: RootView {
                    root: Some("Layout".to_owned()),
                    view: None,
                },
                sink: Some(Box::new(tilolang_tilo::runtime::MemorySink::new())),
                link_home: None,
            },
            Rc::new(Shell {
                called: called.clone(),
                found,
            }),
            names,
            Box::new(app_end),
        );
        instance.sync();
        instance.settle_pending();
        if let Some(why) = instance.take_open_failure() {
            panic!("the shell's desktop did not open: {why}");
        }
        if let Err(why) = instance.stage(scenario) {
            panic!("{why}");
        }
        instance.update();
        let window = tilo_app_window::AppWindow::new(Box::new(window_end), Vec::new());
        let mut harness = ui::headless::Driver::new_with_theme(
            ui::State::new(),
            Box::new(window),
            viewport,
            theme,
        );
        // The window takes the keyboard as it opens, as a session's window does: what the app's
        // entry is then holds it.
        harness.send(&ui::winit::event::WindowEvent::Focused(true));
        let mut staged = Self {
            instance,
            harness,
            called,
        };
        staged.exchange();
        staged
    }

    /// Let the window and its instance answer each other until neither has more to say, laying the
    /// window out after each answer, and run out the motion that lands even when reduced.
    pub(crate) fn exchange(&mut self) {
        use tilo_app_window::AppWindow;

        for _ in 0..EXCHANGES {
            self.instance.settle_pending();
            let (moved, received, owing) = {
                let Some(window) = self
                    .harness
                    .root_widget_mut()
                    .as_any_mut()
                    .and_then(|widget| widget.downcast_mut::<AppWindow>())
                else {
                    break;
                };
                window.flush();
                let received = window.receive();
                let moved = self.instance.update();
                (moved, received, window.owes() || self.instance.pending())
            };
            self.harness.relayout();
            if !moved && !received && !owing {
                break;
            }
        }
        assert!(
            self.harness
                .settle_for_capture(tilo_process_services::time::Duration::from_secs(30)),
            "the window comes to rest: {:?}",
            self.harness.capture_blockers()
        );
    }

    /// Let the window and its instance answer each other for one frame read at `at`, laying the
    /// window out after each answer: no motion is run out, so a test steps a fade a frame at a
    /// time.
    pub(crate) fn frame_at(&mut self, at: tilo_process_services::time::Instant) {
        use tilo_app_window::AppWindow;

        tilo_process_services::time::testing::with_monotonic_time(at, || {
            self.instance.settle_pending();
            if let Some(window) = self
                .harness
                .root_widget_mut()
                .as_any_mut()
                .and_then(|widget| widget.downcast_mut::<AppWindow>())
            {
                window.flush();
                window.receive();
                self.instance.update();
            }
            self.harness.relayout();
        });
    }

    /// Every accessible node of the window, as a screen reader reads it.
    pub(crate) fn accessible(&self) -> Vec<tilo_ui_base::a11y::AccessNode> {
        let snapshot = self.harness.inspection();
        snapshot
            .root
            .nodes()
            .into_iter()
            .filter_map(|node| node.semantics.as_ref())
            .flat_map(tilo_ui_base::a11y::AccessNode::nodes)
            .cloned()
            .collect()
    }

    fn control_center(&self, name: &str) -> (f64, f64) {
        // A row is named for what it shows: its title, then what stands beside it ("Sony
        // WH-1000XM5, Connected"). The press names the title.
        let bare = |shown: &str| shown == name || shown.starts_with(&format!("{name}, "));
        let at = self
            .accessible()
            .into_iter()
            .find(|node| node.name.as_deref().is_some_and(bare) && node.bounds.is_some())
            .map_or_else(
                || {
                    let names: Vec<String> = self
                        .accessible()
                        .into_iter()
                        .filter_map(|node| node.name)
                        .collect();
                    panic!("the window offers `{name}`: {names:?}")
                },
                |node| node.bounds.expect("the control's bounds"),
            );
        (f64::midpoint(at.x0, at.x1), f64::midpoint(at.y0, at.y1))
    }

    /// Press the control `name` where it stands, as a person does.
    pub(crate) fn press(&mut self, name: &str) {
        let (x, y) = self.control_center(name);
        self.harness.click_at(x, y);
        self.exchange();
    }

    /// A text input has a retained widget. Its bounds are on the widget,
    /// while virtual controls supply their own bounds on the access node.
    pub(crate) fn press_field(&mut self, name: &str) {
        let snapshot = self.harness.inspection();
        let [x, y, w, h] = snapshot
            .root
            .nodes()
            .into_iter()
            .find(|node| {
                node.semantics.as_ref().is_some_and(|access| {
                    access.role == tilo_ui_base::a11y::Role::TextInput
                        && access.name.as_deref() == Some(name)
                }) && node.rect[2] > 1.0
                    && node.rect[3] > 1.0
            })
            .unwrap_or_else(|| panic!("missing field {name}: {:?}", self.said()))
            .rect;
        self.harness.click_at(x + w / 2.0, y + h / 2.0);
        self.exchange();
    }

    /// A touch must land without a mouse move switching the shell to pointer sizing first.
    pub(crate) fn tap(&mut self, name: &str) {
        let (x, y) = self.control_center(name);
        self.harness.tap_at(x, y);
        self.exchange();
    }

    /// What holds the keyboard, named as a screen reader announces it.
    pub(crate) fn holds_keyboard(&self) -> Option<String> {
        self.harness
            .focused_access_node()
            .and_then(|node| node.name)
    }

    /// Every word the window shows, as a screen reader reads them.
    pub(crate) fn said(&self) -> Vec<String> {
        tilo_ui_base::a11y::texts(self.harness.root_widget())
    }

    /// Whether any word the window shows holds `words`.
    pub(crate) fn shows(&self, words: &str) -> bool {
        self.said().iter().any(|text| text.contains(words))
    }

    /// Whether the view asked `name` since it opened.
    pub(crate) fn ran(&self, name: &str) -> bool {
        self.called.all().iter().any(|invocation| {
            matches!(invocation, tilolang_runtime::delegate::Invocation::Action { name: asked, .. } if asked == name)
        })
    }
}

/// The bar's face says "You: open your card" while nobody has named the person, and the name the
/// person's reading gives them once it does — the lookup says unnamed in its type, so the view
/// words that case instead of reading the display stand-in as a name.
#[cfg(target_os = "linux")]
#[test]
fn the_bar_says_you_until_the_workspace_names_the_person() {
    use std::cell::RefCell;
    use std::rc::Rc;

    use tilolang_runtime::{Actor, NameHost};

    /// A reading of the person's name: none until the workspace names them, then the name.
    struct Reading(Rc<RefCell<Option<String>>>);

    impl NameHost for Reading {
        fn name(&self, who: &Actor) -> Option<String> {
            who.member_id().and_then(|_| self.0.borrow().clone())
        }
    }

    let named: Rc<RefCell<Option<String>>> = Rc::default();
    let key = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    let mut theme = tilo_ui_base::Theme::dark();
    theme.reduce_motion = true;
    let mut shell = StagedWindow::staged_with(
        "the default shell",
        (1280, 800),
        theme,
        key,
        Rc::new(Reading(Rc::clone(&named))),
    );
    let labels_of = |shell: &StagedWindow| -> Vec<String> {
        shell
            .accessible()
            .into_iter()
            .filter_map(|node| node.name)
            .collect()
    };
    let labels = labels_of(&shell);
    assert!(
        labels.iter().any(|said| said == "You: open your card"),
        "the bar words the person nobody named yet: {labels:?}"
    );

    // The workspace names them: the bar says their name without another open.
    *named.borrow_mut() = Some("Bo".to_owned());
    shell.instance.person_changed();
    shell.exchange();
    let labels = labels_of(&shell);
    assert!(
        labels.iter().any(|said| said == "Bo: open your card"),
        "the bar says the name the reading gives: {labels:?}"
    );
}

#[test]
fn the_macos_window_controls_leave_today_readable_beside_the_tasks_views() {
    let theme = tilo_ui_base::Theme::light();
    let (words, _) = ui::widget::window_header::header_row::test_measure_title(
        &mut tilo_ui_base::font_catalog::fixture_renderer(),
        &theme,
        "Today",
        None,
    );
    let mut shell = StagedWindow::staged("the macos preset", (1280, 800), theme);
    assert!(
        shell
            .harness
            .settle_for_capture(tilo_process_services::time::Duration::from_secs(10))
    );
    let tree = shell.harness.inspection();
    let find = |widget: &str, name: &str| {
        tree.root
            .nodes()
            .into_iter()
            .find(|node| {
                node.widget == widget
                    && node.semantics.as_ref().and_then(|s| s.name.as_deref()) == Some(name)
            })
            .unwrap_or_else(|| panic!("missing {widget} for {name}"))
            .rect
    };
    let [x, y, width, height] = find("NavShellTitle", "Today");
    let [left, top, views, row] = find("ToggleGroup", "Tasks");
    assert!(width + 0.5 >= words, "Today needs {words}, got {width}");
    assert!(views > 0.0 && x + width <= left && y < top + row && y + height > top);
}

#[test]
fn canvas_drop_moves_the_preview_to_the_nearest_dot_across_the_origin() {
    use tilolang_runtime::{ResourceRef, Value, delegate::Invocation};

    let (host, called) = staged("files and selection preview");
    let package = host.package(SHELL).unwrap();
    let drop = package
        .meta
        .actions
        .iter()
        .find(|action| action.name == "place_dropped")
        .unwrap();
    let preview = ResourceRef::root("shell:place:selection_preview", "host.Resource");
    host.runtime()
        .invoke_action(
            &ada(),
            (
                drop.id.as_str(),
                vec![
                    Value::resource(&preview),
                    Value::List(vec![Value::Int(-47), Value::Int(51)]),
                ],
            ),
        )
        .unwrap();
    let sent = called.all();
    let Some(Invocation::Action { name, args, .. }) = sent.last() else {
        panic!("the drop should move the preview");
    };
    assert_eq!(name, "position");
    let argument = |key| args.iter().find(|(k, _)| k == key).map(|(_, v)| v);
    assert!(
        matches!(argument("place"), Some(Value::Ref(place)) if place.target.doc == preview.doc)
    );
    assert_eq!(argument("x"), Some(&Value::some(Value::Int(-48))));
    assert_eq!(argument("y"), Some(&Value::some(Value::Int(48))));
}
