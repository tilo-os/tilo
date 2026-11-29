//! The calculator's record, as its window reads it on the device's store: every calculation a
//! person works out appends to the pane of the ones before it, newest first, while the window is
//! open.

use tilolang_runtime::{UiNode, Value, ViewInstance};

use crate::fixtures::{Replica, Workspace};

const SOURCE: &str = include_str!("../../../../apps/tl/calculator/app.tl");
const IDS: &str = include_str!("../../../../apps/tl/calculator/app.ids");
const APP: &str = "so.tilo.calculator";

fn history(view: &ViewInstance) -> String {
    view.tree()
        .first_of_kind("ui.VirtualList")
        .expect("the window holds the history list")
        .key
        .clone()
}

fn text(node: &UiNode, prop: &str) -> String {
    node.props
        .get(prop)
        .and_then(Value::as_text)
        .unwrap_or_default()
        .to_owned()
}

fn find<'a>(node: &'a UiNode, kind: &str) -> Option<&'a UiNode> {
    if node.kind == kind {
        return Some(node);
    }
    node.children.iter().find_map(|child| find(child, kind))
}

/// The rows the pane draws, in order: each row's own `ui.ListRow`, inside the fragment that
/// stands for it.
fn rows(view: &mut ViewInstance, list: &str) -> Vec<(String, String)> {
    let len = view.list_len(list).expect("the history list has a length");
    let mut built = Vec::new();
    for index in 0..len {
        if let Some(row) = view.row(list, index).unwrap().cloned() {
            match find(&row, "ui.ListRow") {
                Some(list_row) => built.push((text(list_row, "title"), text(list_row, "value"))),
                None => built.push((format!("<no row: {}>", row.kind), String::new())),
            }
        }
    }
    built
}

#[test]
fn each_calculation_appends_to_the_windows_history() {
    let (ada, _) = Replica::new("ada", Workspace::new(), &[(SOURCE, IDS)]);
    ada.commit();
    // The window is open before the first calculation, as a person's is.
    let mut view = ada.view(APP);
    view.poll_patches().unwrap();
    let root = Value::resource(&ada.root(APP));
    for (index, (expr, result)) in [("7*8", "56"), ("sin(pi/6)", "0.5"), ("5!", "120")]
        .into_iter()
        .enumerate()
    {
        ada.call(APP, "calculate", vec![root.clone(), Value::text(expr)]);
        view.poll_patches().unwrap();
        // The record holds every calculation so far: the window was open before the first.
        match ada.read(&ada.root(APP), "calculations") {
            Value::List(items) => assert_eq!(items.len(), index + 1, "after {expr} ({result})"),
            other => panic!("the record reads {other:?} after {expr}"),
        }
        if view.tree().first_of_kind("ui.VirtualList").is_some() {
            let list = history(&view);
            assert_eq!(
                rows(&mut view, &list).len(),
                index + 1,
                "the pane lists every calculation after {expr}"
            );
        } else {
            panic!("the window draws no history list after {expr}");
        }
    }
    let list = history(&view);
    assert_eq!(
        rows(&mut view, &list),
        vec![
            ("5!".to_owned(), "120".to_owned()),
            ("sin(pi/6)".to_owned(), "0.5".to_owned()),
            ("7*8".to_owned(), "56".to_owned()),
        ],
        "every calculation stands in the pane, newest first"
    );
}

/// The same walk a person makes at a real window: the calculator opened, then the keys pressed,
/// while the pane of earlier calculations grows beside the display.
#[cfg(target_os = "linux")]
mod window {
    use std::rc::Rc;

    use tilo_app_window::AppWindow;
    use tilo_render_protocol::patch::local::pair;
    use tilolang_tilo::background::Waker;
    use tilolang_tilo::host::{Host, RootView};
    use tilolang_tilo::instance::{Config, Instance, Mode, Platform};
    use tilolang_tilo::names::Installed;
    use ui::headless::Driver;

    const SOURCE: &str = include_str!("../../../../apps/tl/calculator/app.tl");
    const IDS: &str = include_str!("../../../../apps/tl/calculator/app.ids");
    const APP: &str = "so.tilo.calculator";
    const SIZE: (u32, u32) = (1280, 800);
    /// How many times the window and its instance may answer each other before the frames are
    /// taken as they are.
    const EXCHANGES: usize = 24;

    struct Calculator;

    impl Platform for Calculator {
        fn load(&self, host: &Host) -> u64 {
            host.load_builtin(SOURCE, IDS)
                .expect("the Calculator package");
            0
        }

        fn phrase(&self, id: &str, _: &[(String, String)]) -> String {
            id.to_owned()
        }

        fn now(&self) -> String {
            "2026-11-29T09:00:00Z".to_owned()
        }

        fn waker(&self) -> Waker {
            std::sync::Arc::new(|| {})
        }
    }

    fn opened() -> (Instance, Driver) {
        let (app_end, window_end) = pair();
        let mut instance = Instance::new(
            Config {
                app: APP.to_owned(),
                me: "ada".into(),
                mode: Mode::Live,
                device: None,
                store: tilolang_tilo::resources::ResourceStore::in_memory(),
                root: RootView::default(),
                sink: None,
                link_home: None,
            },
            Rc::new(Calculator),
            Rc::new(Installed),
            Box::new(app_end),
        );
        instance.sync();
        let window = AppWindow::new(Box::new(window_end), Vec::new());
        let mut theme = tilo_ui_base::Theme::light();
        theme.reduce_motion = true;
        let mut harness = Driver::new_with_theme(ui::State::new(), Box::new(window), SIZE, theme);
        harness.send(&ui::winit::event::WindowEvent::Focused(true));
        harness.present_in_window_bar();
        harness.host_window_controls();
        let mut off = (instance, harness);
        exchange(&mut off.0, &mut off.1);
        off
    }

    fn exchange(instance: &mut Instance, harness: &mut Driver) {
        for _ in 0..EXCHANGES {
            instance.settle_pending();
            let (moved, received, owing) = {
                let Some(window) = harness
                    .root_widget_mut()
                    .as_any_mut()
                    .and_then(|widget| widget.downcast_mut::<AppWindow>())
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

    /// Whether the window draws `name` with room on the window: a control its tree names but
    /// lays out nowhere is not one a person presses or reads.
    fn drawn(harness: &Driver, name: &str) -> bool {
        let Some(id) = harness.a11y_node_named(name) else {
            return false;
        };
        harness
            .a11y_nodes()
            .into_iter()
            .find(|(node, _)| *node == id)
            .and_then(|(_, node)| node.bounds())
            .is_some_and(|b| b.x1 > b.x0 && b.y1 > b.y0)
    }

    fn press(instance: &mut Instance, harness: &mut Driver, name: &str) {
        let Some(id) = harness.a11y_node_named(name) else {
            let said: Vec<String> = harness
                .a11y_nodes()
                .into_iter()
                .filter_map(|(_, node)| node.label().map(str::to_owned))
                .collect();
            panic!("the window draws {name}: it reads {said:?}");
        };
        let at = harness
            .a11y_nodes()
            .into_iter()
            .find(|(node, _)| *node == id)
            .and_then(|(_, node)| node.bounds())
            .map(|b| (b.x0.midpoint(b.x1), b.y0.midpoint(b.y1)))
            .expect("the control stands somewhere");
        harness.click_at(at.0, at.1);
        exchange(instance, harness);
    }

    fn work_out(instance: &mut Instance, harness: &mut Driver, keys: &[&str]) {
        for key in keys {
            press(instance, harness, key);
        }
        exchange(instance, harness);
    }

    #[test]
    fn the_keys_fill_the_pane_of_earlier_calculations() {
        let (mut instance, mut harness) = opened();
        work_out(&mut instance, &mut harness, &["AC", "7", "×", "8", "="]);
        assert!(
            drawn(&harness, "Earlier"),
            "the pane of earlier calculations stands on the window"
        );
        assert!(
            drawn(&harness, "7*8"),
            "the worked out calculation stands in the Earlier pane"
        );
        work_out(&mut instance, &mut harness, &["AC", "5", "!", "="]);
        assert!(drawn(&harness, "7*8"), "the first calculation stays");
        assert!(drawn(&harness, "5!"), "the newest joins it");
    }
}
