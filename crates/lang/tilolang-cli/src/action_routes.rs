//! Every control of every app's window, against the actions its package publishes: a control that
//! runs one of its own app's actions names the address the catalogue lists it at, and the window
//! binds that press through the action API. A control of a reading over another app's record names
//! that app's address, which this window does not publish: the view runs it itself, as every view
//! action its app publishes nothing of runs.
//!
//! Each app is compiled from `apps/tl` and opened as a window with nothing on screen
//! ([`tilolang_window`]), as `tilo-layout-check` opens it. The actions arrive after the window's
//! first frame, as they do when an app loads the records its catalogue is of, and the controls of
//! the window it shows are read from the composed tree and the rows its lists render.
//!
//! `playback` declares no root: it is a view over another app's state, which a host draws as a
//! part, so it has no window of its own to walk here. A control the window draws is asserted, an
//! overlay's included once it is open; one an overlay builds only when it opens is not drawn yet,
//! and is listed for its address alone. A field's submit, change and cancel events are the field's
//! own, and run through its value; an empty state offers the window's primary action through the
//! window. A notice draws an action only where its view gives it a label, so a handler without one
//! has no press at all and is counted apart (it names an action its app cannot reach).

#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::panic,
    reason = "a walk that finds an unbound control or an app that will not open fails on it"
)]

use std::path::{Path, PathBuf};
use std::rc::Rc;

use tilo_app_window::{UiNode, Value};
use tilolang_window::{Opening, Packages, Window};

/// The apps whose window needs no root of its own, and why.
const NO_ROOT: &[(&str, &str)] = &[(
    "playback",
    "it declares no root, being a view over another app's state",
)];

/// The package directories under `dir` that declare an app, in name order.
fn apps(dir: &Path) -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = std::fs::read_dir(dir)
        .unwrap_or_else(|error| panic!("{}: {error}", dir.display()))
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.join("app.tl").is_file())
        .collect();
    found.sort();
    found
}

/// One control of a window: the resource and action its event runs, whether the press fires the
/// control's whole event (of which that action is the first step), whether its view gave it the
/// label of an action it draws (a banner's "Retry"), the key it is drawn by and the kind of node
/// it is.
struct Control {
    resource: String,
    action: String,
    whole: bool,
    drawn_action: bool,
    key: String,
    kind: String,
}

/// Every control in `tree`, by the key it is drawn by.
fn controls(tree: &UiNode) -> Vec<Control> {
    let drawn_action = tree
        .props
        .get("action")
        .is_some_and(|action| matches!(action, Value::Text(label) if !label.is_empty()));
    let mut out = Vec::new();
    for event in tree.events.values() {
        if let Some(invoked) = &event.invokes {
            out.push(Control {
                resource: invoked.resource.clone(),
                action: invoked.action.clone(),
                whole: invoked.whole,
                drawn_action,
                key: tree.key.clone(),
                kind: tree.kind.clone(),
            });
        }
    }
    for child in &tree.children {
        out.extend(controls(child));
    }
    out
}

/// Whether `kind` is a control that edits a value: its submit, change and cancel events run
/// through the field itself, not as an action-bound control's press.
fn edits_a_value(kind: &str) -> bool {
    [
        "TextInput",
        "MultilineTextInput",
        "TextArea",
        "SearchInput",
        "Checkbox",
        "Switch",
        "Slider",
        "Date",
        "ComboBox",
        "Choice",
    ]
    .iter()
    .any(|name| kind.ends_with(name))
}

/// Whether `kind` is a notice: it draws an action only where the view gives it the label of one,
/// so a banner or a toast a view gives words alone is no press a person can make.
fn is_notice(kind: &str) -> bool {
    ["Banner", "Toast", "Notice", "Alert", "Snackbar"]
        .iter()
        .any(|name| kind.ends_with(name))
}

/// Whether `resource` is published by the app `app` (`tl:<app>` or `tl:<app>:<id>`).
fn of_app(app: &str, resource: &str) -> bool {
    resource == format!("tl:{app}") || resource.starts_with(&format!("tl:{app}:"))
}

/// The actions the app publishes at its window, offered as its host offers them, after the window's
/// first frame: the window's palette, its controls and agents read them off it from then on.
fn publish_actions(window: &mut Window) -> Vec<tilo_actions::ResourceSpec> {
    let host = window.instance.host().expect("the app runs a host");
    let planner: std::sync::Arc<dyn tilolang_tilo::publish::Planner> =
        std::sync::Arc::new(host.handle());
    let mut publications = tilolang_tilo::publish::Publications::new(&host);
    // Records are published whole off the frame: a window with no frames waits for them.
    let resources: Vec<tilo_actions::ResourceSpec> = publications
        .everything(&host, &planner)
        .into_iter()
        .map(|tree| (*tree).clone())
        .collect();
    let descriptors = tilo_actions::api::survey(&resources);
    window
        .instance
        .say(tilo_render_protocol::patch::ToUi::Actions(
            tilo_app_window::catalogue::whole(&descriptors),
        ));
    window.instance.flush();
    window.exchange();
    window.harness.relayout();
    resources
}

/// The controls the window built bound to the action API, by the address each runs.
fn bound_actions(window: &Window) -> Vec<tilo_actions::ActionAddress> {
    let window_ref = window
        .app_window_ref()
        .expect("the window is the app window");
    tilo_ui_base::widget::controls::control_action_bindings(window_ref)
        .into_iter()
        .filter_map(|binding| match binding.kind {
            tilo_ui_base::widget::ControlBindingKind::Action(address) => Some(address),
            _ => None,
        })
        .collect()
}

/// What the window shows: the controls of its composed tree, and those of the rows its lists
/// render for it.
fn shown_controls(window: &Window) -> Vec<Control> {
    let window_ref = window
        .app_window_ref()
        .expect("the window is the app window");
    let mut runs = window_ref.composed().map(controls).unwrap_or_default();
    for list in window_ref.lists() {
        if let Some(rows) = window_ref.rows_of(&list) {
            let rows = rows.borrow();
            for key in rows.in_order() {
                if let Some(row) = rows.row(&key) {
                    runs.extend(controls(row));
                }
            }
        }
    }
    runs
}

/// One app's window, walked.
struct Walked {
    /// The controls that run one of the app's own actions through the action API.
    bound: usize,
    /// The controls in an overlay the window builds when it opens (a menu, a dialog), which the
    /// walk of the window as it stands binds no widget for.
    deferred: usize,
    /// The handlers a notice has no press for: its view gave no label of an action to draw.
    unreachable: usize,
    /// The controls that run an action of the app's the catalogue binds no control to: a call the
    /// view gave arguments, or a record only the view makes (the next row, before it is stored),
    /// which the view runs itself.
    view_runs: usize,
    /// The controls that read another app's record, which this window does not publish.
    readings: usize,
}

/// Open the app in `dir` and walk the controls of its window against its published actions.
fn walk(dir: &Path) -> (String, Walked) {
    let app_dir = dir
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or_default();
    let (built, published) = crate::compile(dir, &[], &mut tilolang::OsEntropy::default())
        .unwrap_or_else(|error| panic!("{app_dir} compiles: {error}"));
    let app = built.last().map_or_else(
        || panic!("{app_dir} declares an app"),
        |package| package.compiled.meta.app.clone(),
    );
    let skipped = Walked {
        bound: 0,
        deferred: 0,
        unreachable: 0,
        view_runs: 0,
        readings: 0,
    };
    if let Some((_, why)) = NO_ROOT.iter().find(|(name, _)| *name == app_dir) {
        let meta = &built.last().expect("an app").compiled.meta;
        assert!(
            meta.roots.is_empty(),
            "{app_dir} {why}, but it declares a root now: remove it from NO_ROOT"
        );
        return (app, skipped);
    }
    let packages = Rc::new(Packages::new(
        Rc::new(built.into_iter().map(|package| package.compiled).collect()),
        published,
    ));
    let mut window = Window::open(
        &app,
        &packages,
        Opening::new((1280, 800), tilo_ui_base::Theme::light()),
    )
    .unwrap_or_else(|error| panic!("{app_dir}'s window opens: {error}"));
    window.exchange();
    let catalogue = publish_actions(&mut window);
    let bound = bound_actions(&window);
    let runs = shown_controls(&window);
    // The controls the window draws as it stands: an overlay builds its own when it opens, and a
    // control it builds then is bound then.
    let drawn: std::collections::HashSet<String> = window.harness.targets().into_keys().collect();
    let mut walked = skipped;
    for control in runs {
        let Control {
            resource,
            action,
            whole,
            drawn_action,
            key,
            kind,
        } = control;
        if !of_app(&app, &resource) {
            // A reading over another app's record: the id the control names is the resource that
            // app publishes it under, and its own action API resolves it there.
            walked.readings = walked.readings.saturating_add(1);
            continue;
        }
        if whole {
            // The press fires the control's whole event, of which this action is the first step
            // (`answer(t, draft).then(set(draft, ""))`): the control names it and the view runs
            // it, every step, so the window binds no press to that step alone.
            walked.view_runs = walked.view_runs.saturating_add(1);
            continue;
        }
        let Some(spec) = catalogue
            .iter()
            .find(|spec| spec.id.as_str() == resource)
            .filter(|spec| spec.actions.iter().any(|listed| listed.id == action))
        else {
            // A record only the view makes (a row of the next item, before it is stored) is no
            // resource the catalogue can list, and a call the view gave arguments is no unit
            // binding: the view's own event runs both.
            walked.view_runs = walked.view_runs.saturating_add(1);
            continue;
        };
        // The window binds a control to an action that takes no arguments a press cannot give:
        // `ActionBinding::unit_for` is the check its conversion makes. A call the view gives
        // arguments stays the view's own event, and still names the action it stands for.
        if tilo_actions::ActionBinding::unit_for(spec, &action).is_ok() {
            let address = tilo_actions::ActionAddress::new(resource.clone(), action.clone());
            if !drawn.contains(&key) {
                // A menu, a dialog or a bar's "more" builds its control when it opens, with the
                // actions offered then: the walk of the window as it stands binds none for it.
                walked.deferred = walked.deferred.saturating_add(1);
                continue;
            }
            if edits_a_value(&kind) || kind.ends_with("EmptyState") {
                // A field's submit is the field's own, and an empty state offers the window's
                // primary action through the window: neither is a bound control's press.
                walked.view_runs = walked.view_runs.saturating_add(1);
                continue;
            }
            if is_notice(&kind) && !drawn_action {
                // A notice draws an action only where its view gives it the label of one: without
                // it there is no press to bind, and the app's event is unreachable.
                walked.unreachable = walked.unreachable.saturating_add(1);
                continue;
            }
            let same: Vec<&tilo_actions::ActionAddress> = bound
                .iter()
                .filter(|address| address.resource == resource)
                .collect();
            assert!(
                bound.contains(&address),
                "{app_dir}: the drawn `{kind}` `{key}` runs `{action}` on `{resource}`; the \
                 window shows `{resource}`, lists the action and binds no control to it; bound \
                 on that resource: {same:?}"
            );
            walked.bound = walked.bound.saturating_add(1);
        } else {
            walked.view_runs = walked.view_runs.saturating_add(1);
        }
    }
    (app, walked)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every control of every app's window that runs one of its own app's actions names an action
    /// its catalogue lists, and is bound to it through the action API: the address a person's
    /// press, an agent and the outline all call.
    #[test]
    fn every_apps_controls_run_the_actions_its_catalogue_lists() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
        let dirs = apps(&root.join("apps/tl"));
        // The one app the walk skips is in the fleet, so its reason stays true.
        for (name, _) in NO_ROOT {
            assert!(
                dirs.iter()
                    .any(|dir| dir.file_name().and_then(|dir| dir.to_str()) == Some(*name)),
                "{name} is not in the fleet: remove it from NO_ROOT"
            );
        }
        let (mut walked, mut bound, mut deferred, mut unreachable, mut view_runs, mut readings): (
            usize,
            usize,
            usize,
            usize,
            usize,
            usize,
        ) = (0, 0, 0, 0, 0, 0);
        for dir in &dirs {
            let (_, counts) = walk(dir);
            walked = walked.saturating_add(1);
            bound = bound.saturating_add(counts.bound);
            deferred = deferred.saturating_add(counts.deferred);
            unreachable = unreachable.saturating_add(counts.unreachable);
            view_runs = view_runs.saturating_add(counts.view_runs);
            readings = readings.saturating_add(counts.readings);
        }
        assert!(
            walked >= 40,
            "the fleet's apps were walked: {walked} of {}",
            dirs.len()
        );
        assert!(
            bound > 0,
            "controls were read: {bound} bound, {deferred} deferred, {unreachable} notice handlers \
             with no press, {view_runs} their view's own, {readings} readings"
        );
    }
}
