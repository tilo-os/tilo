//! Shared small test helpers deduplicated across `crates/desktop/session/tests/`.

use std::time::{Duration, Instant};

use serde_json::{Map, Value, json};
use settings_store::hardware::DisplaySet;
use tilo_actions::remote::RemoteActionTarget;
use tilo_compositor::{InputEvent, Screenshot};
use tilo_desktop_policy::Window;
use tilo_session::Session;

use crate::common::people::Device;

/// The window place and node of the field holding `value` , as assistive technology reads it: an
/// editable text field (the shell's own places are drawn by the shell, so its window is the one
/// that carries them).
pub fn editable_field(session: &Session, value: &str) -> Option<(usize, ui::accesskit::NodeId)> {
    for (place, _, tree) in session.a11y_windows() {
        for (id, node) in tree.nodes {
            if matches!(
                node.role(),
                ui::accesskit::Role::TextInput | ui::accesskit::Role::MultilineTextInput
            ) && node.value() == Some(value)
            {
                return Some((place, id));
            }
        }
    }
    None
}

/// Run frames until `done` holds, naming the caller's source location on timeout.
#[track_caller]
pub fn until_ok(session: &mut Session, mut done: impl FnMut(&mut Session) -> bool) {
    let at = std::panic::Location::caller();
    crate::common::wait_for(session, format!("condition at {at}"), |session| {
        done(session).then_some(())
    });
}

/// Run frames until `done(&Session)` holds.
#[track_caller]
pub fn until_ref(session: &mut Session, what: &str, mut done: impl FnMut(&Session) -> bool) {
    crate::common::wait_for(session, what, |session| done(session).then_some(()));
}

/// Send a single key press or release edge and step the session once.
pub fn key_edge(session: &mut Session, keycode: u32, pressed: bool) {
    session
        .compositor()
        .input(InputEvent::Key { keycode, pressed })
        .expect("the compositor takes the key");
    session.step(Duration::from_millis(1)).unwrap();
}

/// Press and release `keycode`.
pub fn tap(session: &mut Session, keycode: u32) {
    key_edge(session, keycode, true);
    key_edge(session, keycode, false);
}

/// Whether any accessible label in `session` contains `words`.
pub fn says(session: &Session, words: &str) -> bool {
    session
        .accessible_labels()
        .iter()
        .any(|label| label.contains(words))
}

/// Whether the row named `name` says `line` under it, as a reader hears the row's line after its
/// name.
pub fn row_says(session: &Session, name: &str, line: &str) -> bool {
    session
        .a11y_windows()
        .into_iter()
        .flat_map(|(_, _, tree)| tree.nodes.into_iter())
        .any(|(_, node)| node.label() == Some(name) && node.description() == Some(line))
}

/// Invoke `action` on `resource` with JSON object `arguments`, panicking on error.
#[track_caller]
pub fn invoke(session: &mut Session, resource: &str, action: &str, arguments: Value) {
    let Value::Object(arguments) = arguments else {
        panic!("arguments are an object");
    };
    session
        .invoke(resource, action, &arguments)
        .unwrap_or_else(|error| panic!("{resource} {action}: {error:?}"));
}

/// Invoke `action` on `resource` with empty arguments, panicking on error.
#[track_caller]
pub fn invoke_empty(session: &mut Session, resource: &str, action: &str) {
    session
        .invoke(resource, action, &Map::new())
        .unwrap_or_else(|error| panic!("{resource} {action}: {error:?}"));
}

/// Take a screenshot of `output`, panicking if unavailable.
#[track_caller]
pub fn shot_of(session: &mut Session, output: &str) -> Screenshot {
    session
        .compositor()
        .screenshot(output)
        .unwrap_or_else(|error| panic!("a frame of {output}: {error}"))
}

/// Construct a minimal [`Window`] entry with `id`, `app_id`, and `title`.
pub fn window_entry(id: u64, app: &str) -> Window {
    Window {
        id,
        app_id: Some(app.into()),
        title: Some(app.into()),
        ..Window::default()
    }
}

/// Find the tab id currently showing canonical `app` in `session`'s desktop tree.
pub fn tab_of_app(session: &Session, app: &str) -> Option<u64> {
    session.handle().read(|tree| {
        tree.workspaces
            .iter()
            .flat_map(|workspace| &workspace.strips)
            .flat_map(|strip| &strip.window_groups)
            .flat_map(|group| &group.tabs)
            .find(|tab| {
                tilo_desktop_model::apps::canonical_app_id(&tab.tile)
                    .is_some_and(|shown| shown == app)
            })
            .map(|tab| tab.id)
    })
}

/// Find the layout place key whose title equals `title`.
#[track_caller]
pub fn tab_of_title(session: &Session, title: &str) -> String {
    crate::common::layout(session)
        .places
        .into_iter()
        .find(|place| place.title == title)
        .unwrap_or_else(|| panic!("no place titled {title:?}"))
        .key
}

/// Look up the [`tilo_desktop_model::FloatPlace`] of the window group containing `tab`.
pub fn float_of(session: &Session, tab: u64) -> Option<tilo_desktop_model::FloatPlace> {
    session.handle().read(|tree| {
        tree.workspaces.iter().find_map(|workspace| {
            let group = workspace
                .strips
                .iter()
                .flat_map(|strip| &strip.window_groups)
                .find(|group| group.tabs.iter().any(|shown| shown.id == tab))?;
            workspace.layout.float_of(group.id)
        })
    })
}

/// Find the `(window_index, NodeId)` of an accessibility node with exact label `label`.
#[track_caller]
pub fn a11y_node(session: &Session, label: &str) -> (usize, ui::accesskit::NodeId) {
    let windows = session.a11y_windows();
    for (place, _, tree) in &windows {
        if let Some((node, _)) = tree
            .nodes
            .iter()
            .find(|(_, node)| node.label() == Some(label))
        {
            return (*place, *node);
        }
    }
    let said: Vec<&str> = windows
        .iter()
        .flat_map(|(_, _, tree)| tree.nodes.iter().filter_map(|(_, node)| node.label()))
        .collect();
    panic!("no node named {label:?}; the shell says {said:?}")
}

/// Read the attached display connectors and their [`DisplaySet`] from the compositor.
#[track_caller]
pub fn attached(session: &mut Session) -> (Vec<String>, DisplaySet) {
    let snapshot = session
        .compositor()
        .display_snapshot()
        .cloned()
        .expect("the displays are published");
    let descriptors: Vec<_> = snapshot
        .outputs
        .iter()
        .map(|output| output.descriptor.clone())
        .collect();
    let connectors = descriptors
        .iter()
        .map(|descriptor| descriptor.connector.clone())
        .collect();
    (connectors, DisplaySet::of_descriptors(&descriptors))
}

/// Create a strip named `name` in the active workspace and return its id.
pub fn add_strip(session: &Session, name: &str) -> u64 {
    let handle = session.handle();
    let mut tree = handle.read(Clone::clone);
    let made = tilo_desktop_model::commands::apply_to_active_workspace(
        &mut tree,
        &tilo_desktop_model::commands::DesktopCommand::CreateStrip { name: name.into() },
        &mut || Ok(handle.mint_id()),
    )
    .expect("a strip is made")
    .expect("the strip has an id");
    handle.replace_tree(tree);
    made.0
}

/// Place `resource` on the shell layout and wait until it appears, returning `(place_id, strip_id)`.
pub fn place_resource(session: &mut Session, resource: &str) -> (u64, u64) {
    let before: Vec<String> = crate::common::places(session)
        .into_iter()
        .map(|place| place.key)
        .collect();
    let arguments: Map<String, Value> = json!({
        "resource": resource,
        "x": 80,
        "y": 60,
        "width": 480,
        "height": 360,
    })
    .as_object()
    .unwrap()
    .clone();
    session
        .invoke("shell:layout", "place", &arguments)
        .unwrap_or_else(|error| panic!("place {resource}: {error:?}"));
    let made = crate::common::wait_for(session, "the place is in the record", |session| {
        crate::common::places(session)
            .into_iter()
            .find(|place| !before.contains(&place.key))
    });
    let id = crate::common::number(&made.key);
    (id, crate::common::number(&made.strip))
}

/// Place `resource` at an explicit minted id and rectangle in the active workspace's first row,
/// returning its place id.
pub fn place_at(
    session: &mut Session,
    resource: &str,
    x: i64,
    y: i64,
    width: i64,
    height: i64,
) -> u64 {
    let id = session.handle().mint_id();
    let (workspace, row, strip) = {
        let tree = session.handle().read(Clone::clone);
        let workspace = tree.active_workspace().expect("a workspace is in front");
        (
            workspace.id().to_string(),
            workspace.strips.first().expect("a row").id.0,
            session.handle().mint_id(),
        )
    };
    let arguments: Map<String, Value> = json!({
        "workspace": workspace,
        "row": row,
        "strip": strip,
        "place": id,
        "resource": resource,
        "x": x,
        "y": y,
        "width": width,
        "height": height,
    })
    .as_object()
    .unwrap()
    .clone();
    session
        .invoke("shell:layout", "place", &arguments)
        .unwrap_or_else(|error| panic!("place {resource}: {error:?}"));
    id
}

/// Place `resource` at an explicit minted id in the active workspace's first row, returning its id.
pub fn place_note(session: &mut Session, resource: &str) -> u64 {
    place_at(session, resource, 80, 60, 480, 360)
}

/// Count differing RGBA pixels between `before` and `after` in rows `from..to`.
pub fn changed_rows(before: &[u8], after: &[u8], width: u32, from: u32, to: u32) -> usize {
    let width = usize::try_from(width).expect("a display with columns");
    let stride = width * 4;
    let mut count = 0;
    for row in usize::try_from(from).expect("a row of the display")
        ..usize::try_from(to).expect("a row of the display")
    {
        let at = row * stride;
        for pixel in 0..width {
            let p = at + pixel * 4;
            if before[p..p + 4] != after[p..p + 4] {
                count += 1;
            }
        }
    }
    count
}

/// Whether a control target JSON object has a non-empty drawn `[x, y, w, h]` rectangle.
pub fn target_drawn(target: &Value) -> bool {
    target["rect"].as_array().is_some_and(|rect| {
        rect.len() == 4
            && rect[2].as_f64().is_some_and(|width| width > 0.0)
            && rect[3].as_f64().is_some_and(|height| height > 0.0)
    })
}

/// Whether `device`'s accessibility tree currently contains `words`.
#[track_caller]
pub fn device_says(device: &Device, words: &str) -> bool {
    let answer = device.ask(&json!({"op": "says", "text": words}));
    answer["answer"]["says"]
        .as_bool()
        .unwrap_or_else(|| panic!("{} answers `says` with {answer}", device.label))
}

/// List control targets on `device` whose names start with `name`.
#[track_caller]
pub fn device_named(device: &Device, name: &str) -> Vec<Value> {
    let answer = device.ask(&json!({"op": "list_targets", "prefixes": [name]}));
    answer["targets"]
        .as_array()
        .cloned()
        .unwrap_or_else(|| panic!("{} lists its controls: {answer}", device.label))
}

/// Wait until a control named `name` on `device` is drawn with non-zero bounds.
#[track_caller]
pub fn device_wait_drawn(device: &Device, name: &str) -> Value {
    let deadline = tilo_test_env::hang_deadline();
    loop {
        // A window title such as “Appearance — Settings” may precede the sidebar row.
        // Prefer the exact control while still allowing callers to wait for a prefix.
        if let Some(target) = device_named(device, name)
            .into_iter()
            .filter(target_drawn)
            .min_by_key(|target| target["name"].as_str() != Some(name))
        {
            return target;
        }
        assert!(
            Instant::now() < deadline,
            "{} never drew {name:?}\n{}",
            device.label,
            device.diagnostic()
        );
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// Click the center of `target`'s rect on `device`.
#[track_caller]
pub fn device_click_target(device: &Device, target: &Value) {
    let rect = target["rect"]
        .as_array()
        .unwrap_or_else(|| panic!("the control's rect: {target}"));
    let at = |index: usize| rect[index].as_f64().expect("a rect of numbers");
    let answer = device.ask(&json!({
        "op": "click_at",
        "x": at(0) + at(2) / 2.0,
        "y": at(1) + at(3) / 2.0,
    }));
    assert!(
        answer.get("error").is_none(),
        "{} clicks {}: {answer}\n{}",
        device.label,
        target["name"],
        device.diagnostic()
    );
}

/// Wait for `name` to be drawn on `device` and click it by name.
#[track_caller]
pub fn device_press(device: &Device, name: &str) {
    device_wait_drawn(device, name);
    let answer = device.ask(&json!({"op": "click_named", "name": name}));
    assert!(
        answer.get("error").is_none(),
        "{} presses {name:?}: {answer}\n{}",
        device.label,
        device.diagnostic()
    );
}

/// Find a window with `app_id == app` on `device`.
pub fn device_window(device: &Device, app: &str) -> Option<Value> {
    device.ask(&json!({"op": "windows"}))["answer"]["windows"]
        .as_array()
        .and_then(|rows| rows.iter().find(|row| row["app_id"] == app).cloned())
}

/// Install dev app `app` into the first workspace held by `device`.
#[track_caller]
pub fn install_in_workspace(device: &Device, app: &str) {
    let workspace = tilo_test_env::wait_for("the workspace the laptop holds", || {
        device.ask(&json!({"op": "state_dump"}))["state"]["held_workspaces"]
            .as_array()
            .and_then(|held| held.first())
            .and_then(|held| held["workspace"].as_str().map(str::to_owned))
    });
    let package = crate::common::dev_apps::package(app);
    tilo_runtime::device::install_package(&package, &mut |verb, arguments| {
        let target = RemoteActionTarget::workspace_governance(&workspace, verb);
        let answer = device.act_wait(&target, &arguments);
        if answer.get("error").is_some() || answer["update"]["state"] == "failed" {
            return Err(answer.to_string());
        }
        Ok(answer)
    })
    .unwrap_or_else(|error| panic!("the person installs {app} in the workspace: {error}"));
}

/// A password verifier that accepts `"sesame"` and rejects everything else.
pub struct Sesame;

impl tilo_session::unlock::PasswordVerifier for Sesame {
    fn verify(&self, _user: &str, password: &str) -> tilo_session::unlock::Verdict {
        if password == "sesame" {
            tilo_session::unlock::Verdict::Unlocks
        } else {
            tilo_session::unlock::Verdict::Wrong
        }
    }
}

/// The 32-byte owner id derived from a short device label.
pub fn owner_id(device: &str) -> [u8; 32] {
    let mut raw = [0; 32];
    raw[..device.len()].copy_from_slice(device.as_bytes());
    raw
}

/// Run frames until `done(&Session)` holds, naming the caller's source location on timeout.
#[track_caller]
pub fn until_ref_ok(session: &mut Session, mut done: impl FnMut(&Session) -> bool) {
    let at = std::panic::Location::caller();
    crate::common::wait_for(session, format!("condition at {at}"), |session| {
        done(session).then_some(())
    });
}

/// Wait for the sheet publishing `effect`, invoke it with JSON object `args`, and step once.
#[track_caller]
pub fn press_sheet(session: &mut Session, effect: &str, args: Value) {
    let Value::Object(args) = args else {
        panic!("not an object: {args}");
    };
    let sheet = crate::common::wait_for(
        session,
        format!("the sheet publishing {effect}"),
        |session| crate::common::publisher(session, effect),
    );
    session.invoke(&sheet, effect, &args).expect("press");
    session.step(Duration::from_millis(1)).expect("step");
}

/// Titles of tabs in every window group of the active workspace.
pub fn groups(session: &Session) -> Vec<Vec<String>> {
    session.handle().read(|tree| {
        tree.active_workspace().map_or_else(Vec::new, |workspace| {
            workspace
                .strips
                .iter()
                .flat_map(|strip| strip.window_groups.iter())
                .map(|group| group.tabs.iter().map(|tab| tab.title.clone()).collect())
                .collect()
        })
    })
}

/// Collect resource ids of all `.Note` resources published by `session`.
pub fn note_ids(session: &Session) -> Vec<String> {
    fn find(resources: &[tilo_actions::ResourceSpec], out: &mut Vec<String>) {
        for resource in resources {
            if resource.kind.ends_with(".Note") {
                out.push(resource.id.as_str().to_owned());
            }
            find(&resource.children, out);
        }
    }
    let mut out = Vec::new();
    find(&session.resources(), &mut out);
    out
}

/// Find the published root resource id for `app` in `session`.
#[track_caller]
pub fn root_of_session(session: &Session, app: &str) -> String {
    let prefix = format!("tl:{app}:root-");
    session
        .resources()
        .into_iter()
        .find(|spec| spec.id.as_str().starts_with(&prefix))
        .map_or_else(
            || panic!("{app}'s root is published"),
            |spec| spec.id.as_str().to_owned(),
        )
}

/// Wait for a root resource id of `app` to appear in `device`'s action catalogue.
#[track_caller]
pub fn root_of_device(device: &Device, app: &str) -> String {
    let wanted = format!("tl:{app}:root-");
    tilo_test_env::wait_for(format!("{}'s list of {app}'s roots", device.label), || {
        device
            .actions()
            .into_iter()
            .map(|row: tilo_actions::remote::CatalogueRow| row.resource.id)
            .find(|id| id.starts_with(&wanted))
    })
}

/// List target names on `device` ending with `suffix`.
pub fn targets_ending(device: &Device, suffix: &str) -> Vec<String> {
    let listed = device.ask(&json!({"op": "list_targets"}));
    listed["targets"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|target| target["name"].as_str())
        .filter(|name| name.ends_with(suffix))
        .map(str::to_owned)
        .collect()
}

/// Query the hosting record for `workspace` on `device`.
pub fn hosting_of(device: &Device, workspace: &str) -> Value {
    device.ask(&json!({"op": "keeping_devices"}))["answer"]["workspaces"]
        .as_array()
        .and_then(|held| {
            held.iter()
                .find(|row| row["workspace"].as_str() == Some(workspace))
                .cloned()
        })
        .unwrap_or(Value::Null)
}

/// Send a named key press to `device`, asserting no error.
#[track_caller]
pub fn press_key(device: &Device, key: &str) {
    let answer = device.ask(&json!({"op": "key", "key": key}));
    assert!(
        answer.get("error").is_none(),
        "{} presses {key}: {answer}\n{}",
        device.label,
        device.diagnostic()
    );
}

/// Take a screenshot on `device` to `path`, asserting no error.
#[track_caller]
pub fn device_snapshot(device: &Device, path: &std::path::Path) {
    let answer = device.ask(&json!({"op": "snapshot", "path": path.display().to_string()}));
    assert!(
        answer.get("error").is_none(),
        "{} takes a snapshot at {}: {answer}\n{}",
        device.label,
        path.display(),
        device.diagnostic()
    );
}

/// Move the pointer to `(x, y)` and click the primary button, stepping `step` after each edge.
pub fn click_point(session: &mut Session, x: f64, y: f64, step: Duration) {
    session
        .compositor()
        .input(InputEvent::PointerMotion { x, y })
        .expect("the pointer");
    for pressed in [true, false] {
        session
            .compositor()
            .input(InputEvent::PointerButton {
                button: 0x110,
                pressed,
            })
            .expect("the button");
        session.step(step).expect("a step");
    }
}

/// Click the centre of `(x, y, width, height)`, stepping `step` after each button edge.
pub fn click_rect(
    session: &mut Session,
    (x, y, width, height): (f64, f64, f64, f64),
    step: Duration,
) {
    click_point(session, x + width / 2.0, y + height / 2.0, step);
}

/// Press `keys` together, then release them in reverse order.
pub fn chord(session: &mut Session, keys: &[u32]) {
    for keycode in keys {
        key_edge(session, *keycode, true);
    }
    for keycode in keys.iter().rev() {
        key_edge(session, *keycode, false);
    }
}

/// Open a `LocalApp` window group for `app` titled `title` in the active workspace's first strip.
pub fn open_local_app(session: &mut Session, app: &str, title: &str) -> u64 {
    let handle = session.handle().clone();
    let mut tree = handle.read(Clone::clone);
    let tab = handle.mint_id();
    let group = handle.mint_id();
    let active = tree.active;
    let workspace = tree
        .workspaces
        .iter_mut()
        .find(|workspace| workspace.id() == active)
        .expect("a workspace is in front");
    let strip = workspace.strips.first_mut().expect("a strip is in front");
    strip
        .window_groups
        .push(local_app_group(group, tab, app, title));
    handle.replace_tree(tree);
    session.step(Duration::from_millis(1)).unwrap();
    tab
}

/// Build a single-tab [`tilo_desktop_model::WindowGroup`] for `LocalApp` `app` titled `title`.
pub fn local_app_group(
    group: u64,
    tab: u64,
    app: &str,
    title: &str,
) -> tilo_desktop_model::WindowGroup {
    tilo_desktop_model::WindowGroup {
        id: group,
        tabs: vec![tilo_desktop_model::Tab {
            id: tab,
            title: title.to_owned(),
            tile: tilo_desktop_model::TileContent::LocalApp {
                app_id: app.to_owned(),
                label: app.to_owned(),
                note: String::new(),
            },
            app_title: None,
            view: String::new(),
            pinned: false,
        }],
        active_tab: tab,
        width: tilo_desktop_model::WindowWidth::Normal,
        maximized: false,
        focus_history: Vec::new(),
    }
}

/// Save a compositor screenshot of `HEADLESS-1` to `dir/{name}.png` (and `.labels` when requested).
pub fn save_shot(session: &mut Session, dir: &std::path::Path, name: &str, with_labels: bool) {
    let shot = shot_of(session, "HEADLESS-1");
    image::save_buffer(
        dir.join(format!("{name}.png")),
        &shot.rgba,
        shot.width,
        shot.height,
        image::ColorType::Rgba8,
    )
    .expect("write the frame");
    if with_labels {
        std::fs::write(
            dir.join(format!("{name}.labels")),
            session.accessible_labels().join("\n"),
        )
        .expect("write the labels");
    }
}

/// Tab `place` into `strip` via `shell:place:{place} move` and wait until it lands there.
pub fn tab_into(session: &mut Session, place: u64, strip: u64) {
    let row = crate::common::strip(session, strip)
        .expect("the strip reads")
        .row;
    invoke(
        session,
        &format!("shell:place:{place}"),
        "move",
        json!({
            "row": format!("shell:row:{row}"),
            "strip": format!("shell:strip:{strip}"),
            "before": Value::Null,
        }),
    );
    until_ref(session, "the place is a tab of the strip", |session| {
        crate::common::strip_of(session, place).map(|s| crate::common::number(&s.key))
            == Some(strip)
    });
}

/// The name the shell shows the place under `title` by, as resolved in the layout reading.
#[track_caller]
pub fn shown_as(session: &Session, title: &str) -> String {
    crate::common::layout(session)
        .places
        .into_iter()
        .find(|place| place.title == title)
        .map_or_else(
            || panic!("the shell holds a place for {title}"),
            |place| place.name,
        )
}

/// Count pixels in `rect` whose channel difference between `a` and `b` exceeds `threshold`.
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "clamped non-negative pixel coordinates inside the screenshot bounds"
)]
pub fn changed_in(
    a: &image::RgbaImage,
    b: &image::RgbaImage,
    rect: [f64; 4],
    threshold: u8,
) -> usize {
    let x0 = rect[0].max(0.0) as u32;
    let y0 = rect[1].max(0.0) as u32;
    let x1 = ((rect[0] + rect[2]).max(0.0) as u32).min(a.width());
    let y1 = ((rect[1] + rect[3]).max(0.0) as u32).min(a.height());
    let mut changed = 0;
    for y in y0..y1 {
        for x in x0..x1 {
            let p = a.get_pixel(x, y).0;
            let q = b.get_pixel(x, y).0;
            if p.iter()
                .zip(q.iter())
                .any(|(p, q)| p.abs_diff(*q) > threshold)
            {
                changed += 1;
            }
        }
    }
    changed
}

/// Collect all published display resources in `session`.
pub fn displays(session: &Session) -> Vec<tilo_actions::ResourceSpec> {
    fn find(resources: &[tilo_actions::ResourceSpec], out: &mut Vec<tilo_actions::ResourceSpec>) {
        for resource in resources {
            if resource.kind == tilo_session_core::desktop::verbs::DISPLAY_KIND {
                out.push(resource.clone());
            }
            find(&resource.children, out);
        }
    }
    let mut out = Vec::new();
    find(&session.resources(), &mut out);
    out
}

/// Standard fixture-runner [`tilo_session::Options`] for `person` without collaboration.
pub fn shell_fixture_options(person: &str) -> tilo_session::Options {
    tilo_session::Options {
        presentation: ui::headless::fixture_runner_inputs,
        person: person.to_owned(),
        collab: false,
        ..tilo_session::Options::default()
    }
}

/// Wait until the shell has drawn at least once and performs no further work across `rest` steps.
pub fn until_at_rest(session: &mut Session, rest: usize) {
    crate::common::wait_for(session, "the shell to come to rest", |session| {
        let before = session.shell_work()?;
        for _ in 0..rest {
            session.settle_services();
            session.step(Duration::from_millis(1)).unwrap();
        }
        let after = session.shell_work()?;
        (after.drawn > 0
            && (after.turns, after.drawn) == (before.turns, before.drawn)
            && !session.compositor().owes_frame())
        .then_some(())
    });
}

/// Wait up to `deadline` for a control target on `device` matching `prefix`.
#[track_caller]
pub fn device_wait_prefix(device: &Device, prefix: &str, deadline: Duration) -> Value {
    let end = Instant::now() + deadline;
    loop {
        let answer = device.ask(&json!({"op": "list_targets", "prefixes": [prefix]}));
        if let Some(target) = answer["targets"].as_array().and_then(|rows| rows.first()) {
            return target.clone();
        }
        assert!(
            Instant::now() < end,
            "{} draws {prefix:?}:\n{}",
            device.label,
            device.diagnostic()
        );
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// The resource currently shown by `app` on `device`, if any.
pub fn device_shown_resource(device: &Device, app: &str) -> Option<String> {
    let windows = device.ask(&json!({"op": "windows"}));
    windows["answer"]["windows"]
        .as_array()?
        .iter()
        .find(|row| row["app_id"] == app && row["resource"].is_string())
        .and_then(|row| row["resource"].as_str())
        .map(str::to_owned)
}

/// Open `resource` via `shell:layout open` on `device`, waiting until it succeeds.
#[track_caller]
pub fn device_open_here(device: &Device, resource: &str) {
    let open = device
        .offered("shell:layout", "open")
        .unwrap_or_else(|| panic!("{} publishes the layout's open", device.label));
    tilo_test_env::wait_for(format!("{} to open {resource}", device.label), || {
        let opened = device.act(&open, &json!({ "resource": resource }));
        opened.get("error").is_none().then_some(())
    });
}

/// The tab id showing `resource` in `app` on `device`, if any.
pub fn device_tab_showing(device: &Device, app: &str, resource: &str) -> Option<String> {
    let windows = device.ask(&json!({"op": "windows"}));
    windows["answer"]["windows"]
        .as_array()?
        .iter()
        .find(|row| row["app_id"] == app && row["resource"] == resource)
        .map(|row| row["tab"].to_string())
}

/// Check that `xwayland-satellite` and `Xwayland` are present on `PATH`.
pub fn x_servers() -> Result<(), String> {
    let path = std::env::var_os("PATH").unwrap_or_default();
    for program in ["xwayland-satellite", "Xwayland"] {
        if !std::env::split_paths(&path).any(|dir| dir.join(program).is_file()) {
            return Err(format!("{program} is not on PATH"));
        }
    }
    Ok(())
}

/// Read the session's published notification centre.
pub fn notification_centre(session: &Session) -> tilo_session::hosted::NotificationCentre {
    serde_json::from_value(
        session
            .read("session:notifications")
            .expect("the session publishes its notifications"),
    )
    .expect("the notifications read as the centre")
}

/// Open `app` on `device` and create a task titled `title`.
#[track_caller]
pub fn device_make_issue(device: &Device, app: &str, title: &str) {
    device.open(app);
    device.wait_for_window(app);
    let made = device.app_act(app, "new_task", &json!({ "title": title }));
    assert!(
        made.get("error").is_none(),
        "{} made no task: {made}",
        device.label
    );
}

/// Lock the process-wide shortcut table mutex and reset it to defaults for a test.
pub fn take_shortcut_turns(
    lock: &'static std::sync::Mutex<()>,
) -> std::sync::MutexGuard<'static, ()> {
    let guard = lock
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    settings_store::register_outside();
    ui::shortcut_table::ShortcutConfig::default()
        .save()
        .expect("a fresh shortcut table");
    guard
}

/// Build a minimal sandboxed GUI app package manifest TOML with optional `extra` sections.
pub fn test_package_manifest(app: &str, name: &str, extra: &str) -> String {
    format!(
        "[package]\n\
         id = \"{app}\"\n\
         version = \"1.0.0\"\n\
         kind = \"app\"\n\
         name = \"{name}\"\n\
         \n\
         [publisher]\n\
         identity = \"ed25519:{key}\"\n\
         signature = \"\"\n\
         \n\
         [sandbox]\n\
         namespaces = [\"user\"]\n\
         seccomp = \"tilo-default\"\n\
         landlock = \"strict\"\n\
         \n\
         [sandbox.net]\n\
         mode = \"off\"\n\
         \n\
         [entrypoint]\n\
         bin = \"bin/app\"\n\
         type = \"gui\"\n\
         {extra}",
        key = "11".repeat(32),
    )
}

/// Install a signed GUI package with a real integrity record for the daemon to verify.
#[cfg(target_os = "linux")]
pub fn install_signed_probe(store: &std::path::Path, app: &str, name: &str, site: Option<&str>) {
    let network = match site {
        None => r#"mode = "off""#.to_owned(),
        Some(host) => format!(r#"mode = "allowlist", hosts = ["{host}"]"#),
    };
    let payload = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(payload.path().join("bin")).unwrap();
    std::fs::write(payload.path().join("bin").join("app"), "#!/bin/sh\n").unwrap();
    let publisher = tilo_app_package::pack::SigningIdentity::generate();
    let manifest = tilo_app_package::manifest::Manifest::from_toml_str(&format!(
        "package = {{ id = \"{app}\", version = \"1.0.0\", kind = \"app\", name = \"{name}\" }}\n\
         publisher = {{ identity = \"ed25519:{key}\", signature = \"\" }}\n\
         entrypoint = {{ bin = \"bin/app\", type = \"gui\" }}\n\
         [sandbox]\nnamespaces = [\"user\"]\nseccomp = \"tilo-default\"\nlandlock = \"strict\"\n\
         net = {{ {network} }}\n",
        key = hex::encode(publisher.public_key_bytes()),
    ))
    .unwrap();
    let packed = tilo_app_package::pack::pack(payload.path(), &manifest, &publisher).unwrap();
    let tapp = tilo_app_package::tapp::write(Vec::new(), &packed.meta, Some(&packed)).unwrap();
    package_store::PackageStore::at(store)
        .install(
            std::io::Cursor::new(tapp),
            |_| {
                Ok(package_store::Admission {
                    pinned: false,
                    attested_by: String::new(),
                    source: "a test's own package".to_owned(),
                    held: false,
                })
            },
            None,
        )
        .unwrap();
}

/// A copy of this test's program at `name` in `root`: a program of the login at a path of its own,
/// which nobody answers for as they answer for this test's own.
pub fn program_copy(root: &std::path::Path, name: &str) -> std::path::PathBuf {
    use std::os::unix::fs::PermissionsExt as _;
    let program = root.join(name);
    std::fs::copy(std::env::current_exe().expect("this test"), &program)
        .expect("a copy of this test's program");
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755))
        .expect("the copy runs");
    std::fs::canonicalize(&program).expect("the copy's path")
}
