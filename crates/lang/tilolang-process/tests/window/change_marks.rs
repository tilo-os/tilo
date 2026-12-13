//! What tests of change marks read of a window: the marks it shows, their pixels, and the
//! api the run goes through.

use ui::headless::Driver;
use ui::tilo_actions::{ActionContext, ActionInvoker};

pub(crate) const RUN: &str = "issue-7@8000000000000001";

/// The agent's run of issue 7, acting for `ada`, as the broker stamps it.
pub(crate) fn run() -> (ActionInvoker, ActionContext) {
    (
        ActionInvoker::agent("helper", "ada").acting_for("ada"),
        ActionContext::default().with_group(
            RUN,
            "Tidy the notes",
            ui::tilo_actions::context::AGENT_SESSION_GROUP,
        ),
    )
}

/// A window a test drives.
pub(crate) trait Driven {
    /// The display-less driver the window is drawn in.
    fn harness(&mut self) -> &mut ui::headless::Driver;
    /// Its frames until it is at rest.
    fn settle(&mut self);
}

/// `rounds` of the frames a capture waits for, each laid out again: the window at rest, as a
/// capture photographs it.
pub(crate) fn captured(app: &mut impl Driven, rounds: usize) {
    for _ in 0..rounds {
        app.harness()
            .settle_for_capture(tilo_process_services::time::Duration::from_millis(300));
        app.harness().relayout();
    }
}

/// The window at rest, as a capture photographs it.
pub(crate) fn at_rest(app: &mut impl Driven) {
    captured(app, 8);
}

/// A window the installed package's app runs, in a display-less driver: the window `--shots`,
/// `--headless-drive` and `--data-dir` open.
pub(crate) struct TestApp {
    /// The display-less driver the window is drawn in.
    driver: Box<Driver>,
    /// While held, every motion reads arrived: what a capture photographs is the window at rest.
    _settled: Option<ui::motion::testing::Settled>,
}

impl TestApp {
    /// The window `--shots --scenario` draws: the package installed in this process's app on a
    /// fresh profile, the scenario staged, at `viewport`, at rest.
    pub(crate) fn capture_at(scenario: Option<&str>, viewport: (u32, u32)) -> Result<Self, String> {
        let settled = ui::motion::testing::settled();
        Self::open(None, Some(settled), scenario, viewport, false)
    }

    /// The window `--headless-drive --scenario` drives: the same fixtures staged as a capture's,
    /// in a window that moves as a person drives it, at `viewport`.
    pub(crate) fn drive_at(scenario: &str, viewport: (u32, u32)) -> Result<Self, String> {
        Self::open(None, None, Some(scenario), viewport, true)
    }

    /// The window `--data-dir` opens: the app on `directory`, with the records an earlier window
    /// of it left there.
    pub(crate) fn open_data_dir(directory: &std::path::Path) -> Result<Self, String> {
        Self::open(Some(directory), None, None, (1280, 800), false)
    }

    /// The window the installed package's app draws on the profile `data_dir` names (a fresh
    /// capture profile when it names none), with `scenario` staged when one is named: the launch
    /// the native runner takes, without a window on screen. `driven` is a window a person drives,
    /// as `--headless-drive` opens one, rather than a capture at rest.
    fn open(
        data_dir: Option<&std::path::Path>,
        settled: Option<ui::motion::testing::Settled>,
        scenario: Option<&str>,
        viewport: (u32, u32),
        driven: bool,
    ) -> Result<Self, String> {
        // The runner answers the calls a window makes of a provider in this process; a window
        // opened without it (a capture, a drive) needs that answered too.
        ui::remote_actions::install_serve(tilo_action_calls::serve);
        let spec = tilolang_process::window::launch_spec();
        let mut args = ui::launch::LaunchArgs::component();
        args.viewport = Some(viewport);
        args.scenario = scenario.map(str::to_owned);
        if let Some(directory) = data_dir {
            args = args.with_option("--data-dir", directory.to_string_lossy());
        } else if driven {
            // A drive stages its scenario on a profile of its own and plays its motion, as
            // `--headless-drive` does.
            args.headless = Some(ui::headless::Spec::default());
        } else {
            // A capture stages its scenario on a profile of its own, as `--shots` does.
            args.shots = Some(std::path::PathBuf::new());
        }
        let window = spec
            .build_displayless_window(&args)
            .map_err(|error| error.to_string())?;
        Ok(Self {
            driver: Box::new(window),
            _settled: settled,
        })
    }

    /// The display-less driver the window is drawn in.
    pub(crate) fn harness(&mut self) -> &mut Driver {
        &mut self.driver
    }

    /// Its frames until the host owes nothing and the window drew what its instance sent.
    pub(crate) fn settle(&mut self) {
        for _ in 0..3 {
            self.driver.relayout();
            self.driver.persist_tick();
            self.driver.relayout();
            self.driver.idle();
        }
    }

    /// The frames the window asks for at rest, as a live window runs them.
    pub(crate) fn idle(&mut self) {
        self.driver.idle();
    }

    /// The frame the window draws when something asks for one, and one drawn now when none did.
    pub(crate) fn frame(&mut self) {
        if !self.frame_if_owed() {
            self.driver.relayout();
        }
    }

    /// The frame the window draws when something asks for one, and none when nothing does.
    pub(crate) fn frame_if_owed(&mut self) -> bool {
        self.driver.poll_frame().unwrap_or(false)
    }
}

impl Driven for TestApp {
    fn harness(&mut self) -> &mut Driver {
        &mut self.driver
    }

    fn settle(&mut self) {
        TestApp::settle(self);
    }
}

/// The package `name` installed and its scenario `scenario` staged at `viewport`, at rest.
pub(crate) fn staged(name: &str, scenario: &str, viewport: (u32, u32)) -> TestApp {
    crate::support::installed(name);
    let mut app = TestApp::capture_at(Some(scenario), viewport).expect("the scenario stages");
    at_rest(&mut app);
    app
}

/// Every resource `resources` publishes, with the ones under them.
pub(crate) fn flattened(
    resources: &[ui::tilo_actions::ResourceSpec],
) -> Vec<&ui::tilo_actions::ResourceSpec> {
    resources
        .iter()
        .flat_map(|resource| std::iter::once(resource).chain(flattened(&resource.children)))
        .collect()
}

/// Everything the window says, as a screen reader hears it: each node's accessible name.
pub(crate) fn said(app: &mut impl Driven) -> Vec<String> {
    app.harness().relayout();
    (app.harness().inspection().root.nodes().into_iter())
        .filter_map(|node| node.semantics.as_ref()?.name.clone())
        .collect()
}

/// A right click at `(x, y)`: the move, the press and the release of the secondary button.
pub(crate) fn right_click(app: &mut impl Driven, (x, y): (f64, f64)) {
    use ui::winit::event::{ElementState, MouseButton};
    let harness = app.harness();
    harness.send(&ui::synthetic_input::cursor_moved(x, y));
    for state in [ElementState::Pressed, ElementState::Released] {
        harness.send(&ui::synthetic_input::mouse_input(state, MouseButton::Right));
    }
    harness.relayout();
}

/// The names of the open menu's items, in order.
pub(crate) fn menu_items(app: &mut impl Driven) -> Vec<String> {
    fn items(node: &ui::a11y::AccessNode, out: &mut Vec<String>) {
        if node.role == ui::a11y::Role::MenuItem
            && let Some(name) = &node.name
        {
            out.push(name.clone());
        }
        for child in &node.children {
            items(child, out);
        }
    }
    let snapshot = app.harness().inspection();
    let all = snapshot.root.nodes();
    let mut out = Vec::new();
    for node in all.into_iter().filter(|node| node.widget == "ContextMenu") {
        if let Some(semantics) = &node.semantics
            && semantics.state.expanded == Some(true)
        {
            items(semantics, &mut out);
        }
    }
    out
}

pub(crate) fn settle(app: &mut impl Driven) {
    app.settle();
}

/// The window's change marks: the control in its header naming who changed what it shows ("Helper
/// (agent) changed 2 notes"), with the rect it takes. A window's mark is a button led by the
/// faces of everyone who changed what it shows, its label saying what they changed and how many.
pub(crate) fn marks(app: &mut impl Driven) -> Vec<(String, [f64; 4])> {
    let snapshot = app.harness().inspection();
    let all = snapshot.root.nodes();
    all.into_iter()
        .filter(|node| node.widget == "Button" || node.widget == "Chip")
        .filter_map(|node| {
            let name = node.semantics.as_ref()?.name.clone()?;
            let says_a_change = [" changed ", " made ", " removed "]
                .iter()
                .any(|said| name.contains(said));
            says_a_change.then_some((name, node.rect))
        })
        .collect()
}

/// The list's rows: each one's title, rect and whether it carries a change mark (what it says
/// to assistive technology names who changed it).
pub(crate) fn rows(app: &mut impl Driven) -> Vec<(String, [f64; 4], bool)> {
    let snapshot = app.harness().inspection();
    let all = snapshot.root.nodes();
    all.into_iter()
        .filter(|node| node.widget == "SwipeRow" || node.widget == "ListRow")
        .filter_map(|node| {
            let semantics = node.semantics.as_ref()?;
            // A row is titled with its own line and named by all of it, so the title is what
            // it is listed by and who changed it may be said in its name.
            let name = semantics.shown_name()?.to_owned();
            let marked = ["Made by", "Changed by", "Removed by"].iter().any(|said| {
                semantics
                    .name
                    .as_deref()
                    .is_some_and(|name| name.contains(said))
                    || semantics
                        .value
                        .as_deref()
                        .is_some_and(|value| value.contains(said))
            });
            Some((name, node.rect, marked))
        })
        .collect()
}

/// Chooses the sidebar's place `label`, as a person does: a row a change takes out of the
/// place it stood in is read where it went.
pub(crate) fn choose(app: &mut impl Driven, label: &str) {
    fn place<'a>(node: &'a ui::a11y::AccessNode, label: &str) -> Option<&'a ui::a11y::AccessNode> {
        if node.role == ui::a11y::Role::TreeItem && node.answers_to(label) {
            return Some(node);
        }
        node.children.iter().find_map(|child| place(child, label))
    }
    let snapshot = app.harness().inspection();
    let all = snapshot.root.nodes();
    let bounds = all
        .iter()
        .filter_map(|node| node.semantics.as_ref())
        .find_map(|access| place(access, label))
        .and_then(|access| access.bounds)
        .unwrap_or_else(|| panic!("the sidebar offers {label}"));
    app.harness().click_at(
        f64::midpoint(bounds.x0, bounds.x1),
        f64::midpoint(bounds.y0, bounds.y1),
    );
    settle(app);
}

/// A reference to the published resource of `app` labelled `label`, as an action's argument
/// names one.
pub(crate) fn reference(app_id: &str, app: &mut impl Driven, label: &str) -> serde_json::Value {
    let resources = app.harness().resources();
    let prefix = format!("tl:{app_id}:");
    let found = flattened(&resources)
        .into_iter()
        .find(|r| r.label == label && r.id.as_str().starts_with(&prefix))
        .unwrap_or_else(|| panic!("nothing of {app_id} is labelled {label}"));
    serde_json::json!({
        "app": app_id,
        "kind": found.kind,
        "id": found.id.as_str().trim_start_matches(&prefix),
        "label": "",
    })
}

/// The rows in place of removed items: their titles.
pub(crate) fn removed_rows(app: &mut impl Driven) -> Vec<String> {
    let snapshot = app.harness().inspection();
    let all = snapshot.root.nodes();
    all.into_iter()
        .filter(|node| node.widget == "SwipeRow" || node.widget == "ListRow")
        .filter_map(|node| {
            let semantics = node.semantics.as_ref()?;
            // Who removed it is said in the row's name or, under its title, in its value.
            [semantics.name.as_deref(), semantics.value.as_deref()]
                .into_iter()
                .flatten()
                .any(|said| said.contains("Removed by"))
                .then(|| semantics.shown_name().unwrap_or_default().to_owned())
        })
        .collect()
}

/// The id of the action labelled `label` the published resource `resource` offers.
pub(crate) fn action_id(app: &mut impl Driven, resource: &str, label: &str) -> String {
    let resources = app.harness().resources();
    let published = flattened(&resources)
        .into_iter()
        .find(|published| published.id.as_str() == resource)
        .unwrap_or_else(|| panic!("{resource} is not published"));
    published
        .actions
        .iter()
        .find(|a| a.label == label)
        .map_or_else(
            || {
                let offered: Vec<_> = published.actions.iter().map(|a| a.label.as_str()).collect();
                panic!("{resource} offers no `{label}`, only {offered:?}")
            },
            |action| action.id.clone(),
        )
}

/// How far the pixels of `rect` stray from grey at most: a mark in someone's colour does,
/// the neutral window around it does not.
pub(crate) fn chroma_in(app: &mut impl Driven, rect: [f64; 4]) -> u8 {
    let pixels = app.harness().render_rgba();
    let snapshot = app.harness().inspection();
    let [width, _] = snapshot.viewport;
    let scale = f64::from(width) / snapshot.root.rect[2].max(1.0);
    // Device pixels: whole, and never negative.
    let device = |v: f64| {
        usize::try_from(
            format!("{:.0}", (v * scale).max(0.0))
                .parse::<u64>()
                .unwrap(),
        )
        .unwrap()
    };
    let [x, y, w, h] = rect.map(device);
    let width = usize::try_from(width).unwrap();
    let mut most = 0u8;
    for py in y..y.saturating_add(h) {
        for px in x..x.saturating_add(w) {
            let at = py
                .saturating_mul(width)
                .saturating_add(px)
                .saturating_mul(4);
            if let Some(&[r, g, b, _]) = pixels
                .get(at..at.saturating_add(4))
                .and_then(|p| p.first_chunk::<4>())
            {
                most = most.max(r.max(g).max(b).saturating_sub(r.min(g).min(b)));
            }
        }
    }
    most
}

/// Where the shots go, when asked for: a relative directory is under the build's target
/// directory, where a remote builder can hand it back.
pub(crate) fn shots_dir() -> Option<std::path::PathBuf> {
    let dir = std::path::PathBuf::from(std::env::var_os("TILO_LEGIBILITY_SHOTS")?);
    let dir = match std::env::var_os("CARGO_TARGET_DIR") {
        Some(target) if dir.is_relative() => std::path::PathBuf::from(target).join(dir),
        _ => dir,
    };
    std::fs::create_dir_all(&dir).unwrap();
    Some(dir)
}

/// The first resource under `under` that offers the action labelled `label`: an item.
pub(crate) fn published_with(app: &mut impl Driven, under: &str, label: &str) -> String {
    let resources = app.harness().resources();
    let all = flattened(&resources);
    all.iter()
        .find(|r| {
            r.id.as_str().starts_with(under)
                && r.id.as_str() != under
                && r.actions.iter().any(|a| a.label == label)
        })
        .map_or_else(
            || {
                let ids: Vec<&str> = all.iter().map(|r| r.id.as_str()).collect();
                panic!("nothing under {under} offers `{label}`: {ids:?}")
            },
            |r| r.id.as_str().to_owned(),
        )
}

/// The rect of the `widget` whose name begins with `name`.
pub(crate) fn named(app: &mut impl Driven, widget: &str, name: &str) -> [f64; 4] {
    let snapshot = app.harness().inspection();
    let all = snapshot.root.nodes();
    let names: Vec<String> = all
        .iter()
        .filter_map(|node| {
            let name = node.semantics.as_ref()?.name.clone()?;
            Some(format!("{}:{name}", node.widget))
        })
        .collect();
    all.into_iter()
        .find(|node| {
            node.widget == widget
                && node
                    .semantics
                    .as_ref()
                    .and_then(|s| s.name.as_deref())
                    .is_some_and(|named| named.starts_with(name))
        })
        .map_or_else(
            || panic!("no {widget} named {name}: {names:?}"),
            |node| node.rect,
        )
}

/// The rect of the text field holding `text`.
pub(crate) fn text_field(app: &mut impl Driven, text: &str) -> [f64; 4] {
    let snapshot = app.harness().inspection();
    let all = snapshot.root.nodes();
    all.into_iter()
        .find(|node| {
            node.widget == "TextInput"
                && node
                    .semantics
                    .as_ref()
                    .and_then(|s| s.value.as_deref())
                    .is_some_and(|value| value == text)
        })
        .map_or_else(|| panic!("no field holds {text}"), |node| node.rect)
}

/// Every accessible node of the window.
pub(crate) fn accessible(app: &mut impl Driven) -> Vec<ui::a11y::AccessNode> {
    let snapshot = app.harness().inspection();
    snapshot
        .root
        .nodes()
        .into_iter()
        .filter_map(|node| node.semantics.as_ref())
        .flat_map(ui::a11y::AccessNode::nodes)
        .cloned()
        .collect()
}

/// Recursively collect non-empty string values from an inspection JSON subtree.
pub(crate) fn json_strings(value: &serde_json::Value, out: &mut Vec<String>) {
    match value {
        serde_json::Value::String(text) if !text.is_empty() => out.push(text.clone()),
        serde_json::Value::Array(items) => items.iter().for_each(|item| json_strings(item, out)),
        serde_json::Value::Object(fields) => fields
            .iter()
            .filter(|(key, _)| !matches!(key.as_str(), "path" | "widget" | "test_id"))
            .for_each(|(_, item)| json_strings(item, out)),
        _ => {}
    }
}

/// Every text the window shows, as its inspection JSON reads it, deduplicated and newline-joined.
pub(crate) fn inspection_text(app: &mut impl Driven) -> String {
    let json = app
        .harness()
        .inspection_json()
        .expect("the window is inspected");
    let mut out = Vec::new();
    json_strings(
        &serde_json::from_str(&json).expect("inspection is JSON"),
        &mut out,
    );
    out.dedup();
    out.join("\n")
}
