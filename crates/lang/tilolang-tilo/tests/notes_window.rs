//! Notes' window at the width the shell gives it beside another app: the controls of the
//! notebook's head stand in the sidebar's header row, where a person reaches them. A row too
//! narrow for a control names it in the row's overflow rather than leaving it nowhere.

#![cfg(target_os = "linux")]

use std::rc::Rc;

use tilo_app_window::AppWindow;
use tilo_render_protocol::patch::local::pair;
use tilolang_tilo::background::Waker;
use tilolang_tilo::host::{Host, RootView};
use tilolang_tilo::instance::{Config, Instance, Mode, Platform};
use tilolang_tilo::names::Installed;
use ui::headless::Driver;

const NOTES: &str = "so.tilo.notes";
const SOURCE: &str = include_str!("../../../../apps/tl/notes/app.tl");
const IDS: &str = include_str!("../../../../apps/tl/notes/app.ids");
/// The Discussion package Notes draws a note's thread from.
use crate::common::DISCUSSION_PKG as DISCUSSION;
/// The room the shell gives Notes when it opens beside another window: the surface the walk's
/// Notes window has on a 1280-wide desktop.
const SIZE: (u32, u32) = (629, 636);
/// A phone's width, where the sidebar is a screen of its own: the size a window may be laid out at
/// before the shell gives it the room it stands in.
const NARROW: (u32, u32) = (320, 640);
/// How many times the window and its instance may answer each other before the frames are taken
/// as they are.
const EXCHANGES: usize = 24;

fn opened() -> (Instance, Driver) {
    let (app_end, window_end) = pair();
    let mut instance = Instance::new(
        Config {
            app: NOTES.to_owned(),
            me: "ada".into(),
            mode: Mode::Live,
            device: None,
            store: tilolang_tilo::resources::ResourceStore::in_memory(),
            root: RootView::default(),
            sink: None,
            link_home: None,
        },
        Rc::new(
            crate::common::StaticPlatform::with_loader(|host| {
                host.load_builtin(DISCUSSION.0, DISCUSSION.1)
                    .expect("the Discussion package");
                host.load_builtin(SOURCE, IDS).expect("the Notes package");
                0
            })
            .with_now("2026-12-01T09:00:00Z"),
        ),
        Rc::new(Installed),
        Box::new(app_end),
    );
    instance.sync();
    let window = AppWindow::new(Box::new(window_end), Vec::new());
    let mut theme = tilo_ui_base::Theme::light();
    theme.reduce_motion = true;
    let mut harness = Driver::new_with_theme(ui::State::new(), Box::new(window), NARROW, theme);
    harness.send(&ui::winit::event::WindowEvent::Focused(true));
    let mut off = (instance, harness);
    exchange(&mut off.0, &mut off.1);
    // The shell gives the window the room it stands in beside another: the whole window lays out
    // again at the width the walk's Notes window has.
    off.1
        .relayout_at(SIZE)
        .expect("the window lays out at its room");
    exchange(&mut off.0, &mut off.1);
    off
}

fn exchange(instance: &mut Instance, harness: &mut Driver) {
    crate::common::exchange_driver(instance, harness, EXCHANGES);
}

/// Where the window draws what reads `name`, as assistive technology and the pointer find it.
fn drawn(harness: &Driver, name: &str) -> Option<(f64, f64, f64, f64)> {
    let id = harness.a11y_node_named(name)?;
    harness
        .a11y_nodes()
        .into_iter()
        .find(|(node, _)| *node == id)
        .and_then(|(_, node)| node.bounds())
        .map(|b| (b.x0, b.y0, b.x1, b.y1))
}

fn shown(harness: &Driver, name: &str) -> bool {
    drawn(harness, name).is_some_and(|(x0, y0, x1, y1)| x1 - x0 > 0.5 && y1 - y0 > 0.5)
}

/// The words the window draws, and the room each stands in.
fn labels(harness: &Driver) -> Vec<String> {
    harness
        .a11y_nodes()
        .into_iter()
        .filter_map(|(_, node)| {
            let label = node.label()?;
            let bounds = node.bounds().map_or_else(
                || "nowhere".to_owned(),
                |b| format!("{}x{} at {},{}", b.x1 - b.x0, b.y1 - b.y0, b.x0, b.y0),
            );
            Some(format!("{label:?} {bounds}"))
        })
        .collect()
}

/// The shape of the app's own view tree, as the host received it: every node's kind, key and the
/// name or label it carries.
fn shape(node: &tilolang_runtime::UiNode, depth: usize, out: &mut Vec<String>) {
    let named = ["name", "label", "title"]
        .into_iter()
        .filter_map(|prop| {
            node.props
                .get(prop)
                .map(|value| format!("{prop}={value:?}"))
        })
        .collect::<Vec<_>>()
        .join(" ");
    out.push(format!(
        "{}{} {} {named}",
        "  ".repeat(depth),
        node.kind,
        node.key
    ));
    for child in &node.children {
        shape(child, depth.saturating_add(1), out);
    }
}

/// Press `name` where the window draws it, as the pointer does.
fn press(instance: &mut Instance, harness: &mut Driver, name: &str) -> bool {
    let Some((x0, y0, x1, y1)) = drawn(harness, name) else {
        return false;
    };
    if x1 - x0 <= 0.5 || y1 - y0 <= 0.5 {
        return false;
    }
    harness.click_at(x0.midpoint(x1), y0.midpoint(y1));
    exchange(instance, harness);
    true
}

/// The notebook's first frame carries its head: the File menu stands with the notebook, not
/// after a read of it the store answers a frame or more later.
#[test]
fn the_notebooks_file_menu_stands_with_the_first_frame_that_shows_the_notebook() {
    let (app_end, window_end) = pair();
    let mut instance = Instance::new(
        Config {
            app: NOTES.to_owned(),
            me: "ada".into(),
            mode: Mode::Live,
            device: None,
            store: tilolang_tilo::resources::ResourceStore::in_memory(),
            root: RootView::default(),
            sink: None,
            link_home: None,
        },
        Rc::new(
            crate::common::StaticPlatform::with_loader(|host| {
                host.load_builtin(DISCUSSION.0, DISCUSSION.1)
                    .expect("the Discussion package");
                host.load_builtin(SOURCE, IDS).expect("the Notes package");
                0
            })
            .with_now("2026-12-01T09:00:00Z"),
        ),
        Rc::new(Installed),
        Box::new(app_end),
    );
    instance.sync();
    let window = AppWindow::new(Box::new(window_end), Vec::new());
    let mut theme = tilo_ui_base::Theme::light();
    theme.reduce_motion = true;
    let mut harness = Driver::new_with_theme(ui::State::new(), Box::new(window), SIZE, theme);
    harness.send(&ui::winit::event::WindowEvent::Focused(true));
    // One frame at a time, until the notebook itself stands in the window.
    // The harness reads the platform's words by their ids: this is the empty notebook's start.
    let start = "tilolang-empty-start";
    for _ in 0..EXCHANGES {
        if let Some(window) = harness
            .root_widget_mut()
            .as_any_mut()
            .and_then(|widget| widget.downcast_mut::<AppWindow>())
        {
            window.flush();
            window.receive();
        }
        instance.update();
        harness.relayout();
        if shown(&harness, start) {
            break;
        }
    }
    assert!(
        shown(&harness, start),
        "the notebook draws its start: {:?}",
        labels(&harness)
    );
    assert!(
        shown(&harness, "File"),
        "the head stands in the frame the notebook first shows in: {:?}",
        labels(&harness)
    );
}

/// The notebook's File menu stands in the sidebar's header row, where the walk's press finds it,
/// and opens the commands it holds.
#[test]
fn the_notebooks_file_menu_opens_from_its_sidebar_header() {
    let (mut instance, mut harness) = opened();
    // The row may fold the menu into its overflow, which names it and runs it.
    if !shown(&harness, "File") {
        let more = harness.a11y_nodes().into_iter().find_map(|(_, node)| {
            let label = node.label()?;
            (label == "More actions" || label.starts_with("More actions for "))
                .then(|| label.to_owned())
        });
        if let Some(more) = more {
            press(&mut instance, &mut harness, &more);
        }
    }
    assert!(
        shown(&harness, "File"),
        "the notebook's File menu stands in its sidebar header, or in the row's overflow: the window reads {:?}\nthe app's view is:\n{}",
        labels(&harness),
        view_shape(&instance)
    );
    assert!(
        press(&mut instance, &mut harness, "File"),
        "the File menu opens where the window draws it"
    );
    assert!(
        shown(&harness, "Import Markdown…"),
        "the File menu lists Import Markdown… where a person presses it: the window reads {:?}\nthe app's view is:\n{}",
        labels(&harness),
        view_shape(&instance)
    );
}

/// A single note's export is clear in a narrow window, in either language. Choosing it
/// still saves the same Markdown file.
#[test]
fn a_single_note_exports_from_a_narrow_menu_in_both_languages() {
    use crate::common::{ExportDevice, instance_call_as};
    use tilo_ui_base::i18n::I18nManager;
    use tilolang::messages::{module_catalogue, source_catalogue};
    use tilolang_runtime::Value;

    let german = module_catalogue(include_str!("../../../../apps/tl/notes/locales/de-DE.ftl"));
    for (locale, label, help, plain) in [
        ("en-US", "Markdown, 1 note", "notebook ZIP", "plain text"),
        (
            "de-DE",
            "Markdown, 1 Notiz",
            "ZIP-Datei des Notizbuchs",
            "als Text",
        ),
    ] {
        let (mut instance, far, device) =
            ExportDevice::open_window(NOTES, &[DISCUSSION, (SOURCE, IDS)]);
        let host = instance.host().unwrap();
        let package = host.package(NOTES).unwrap();
        let english = module_catalogue(&source_catalogue(&package.meta));
        I18nManager::install("en-US", locale, &[("en-US", &english), ("de-DE", &german)]).unwrap();
        host.set_words(crate::common::ToolkitWords);
        let word = |key| tilo_app_window::i18n::word(key, &[], "");
        assert_eq!(word("d-2e5dloct.export"), label);
        assert!(word("d-2e5dloct.doc").contains(help));
        assert!(word("d-xptsjaii.doc").contains(plain));

        let window = AppWindow::new(Box::new(far), Vec::new());
        let mut theme = tilo_ui_base::Theme::light();
        theme.reduce_motion = true;
        let mut driver = Driver::new_with_theme(ui::State::new(), Box::new(window), NARROW, theme);
        driver.send(&ui::winit::event::WindowEvent::Focused(true));
        exchange(&mut instance, &mut driver);
        let notebook = Value::resource(&host.root_of(NOTES).unwrap());
        let _ = instance_call_as(
            &instance,
            NOTES,
            "ada",
            "new_note",
            vec![
                notebook,
                Value::text("Orchid"),
                Value::text("Water weekly."),
            ],
        );
        exchange(&mut instance, &mut driver);
        if driver.window_sidebar_shown().is_ok_and(|s| !s.frame)
            && driver.shows_window_sidebar_button()
        {
            driver.click_window_sidebar_button().unwrap();
            exchange(&mut instance, &mut driver);
        }
        let (left, top, right, bottom) = drawn(&driver, "Orchid").expect("the note's row");
        driver.right_click_at(left.midpoint(right), top.midpoint(bottom));
        exchange(&mut instance, &mut driver);

        // A long menu also publishes rows below the viewport. Bring the command into view.
        if drawn(&driver, label).expect("the localized export").3 > f64::from(NARROW.1) {
            driver.scroll(0.0, -8.0);
            exchange(&mut instance, &mut driver);
        }
        let (left, top, right, bottom) = drawn(&driver, label).unwrap();
        assert!(left >= 0.0 && right <= f64::from(NARROW.0));
        assert!(top >= 0.0 && bottom <= f64::from(NARROW.1));
        assert!(press(&mut instance, &mut driver, label));
        let saved = device.saved.borrow();
        assert_eq!(saved.len(), 1);
        assert_eq!(saved[0].name, "Orchid.md");
        assert_eq!(saved[0].media, "text/markdown");
        assert_eq!(saved[0].content, "# Orchid\n\nWater weekly.");
    }
}

/// The shape of the app's own view tree as the host received it.
fn view_shape(instance: &Instance) -> String {
    let Some(tree) = instance.root_tree() else {
        return "the app has drawn no view".to_owned();
    };
    let mut out = Vec::new();
    shape(&tree, 0, &mut out);
    out.join("\n")
}

#[test]
fn a_phone_can_create_the_first_tag_without_leaving_the_note() {
    let (mut instance, mut driver) = opened();
    driver.relayout_at(NARROW).unwrap();
    exchange(&mut instance, &mut driver);
    let tap = |instance: &mut Instance, driver: &mut Driver, name: &str| {
        assert!(
            press(instance, driver, name),
            "missing {name}: {:?}",
            labels(driver)
        );
    };
    tap(&mut instance, &mut driver, "New note");
    tap(&mut instance, &mut driver, "Tag note");
    for name in ["Add tag", "Cancel"] {
        let (left, top, right, bottom) = drawn(&driver, name).unwrap();
        assert!(left >= 0.0 && right <= f64::from(NARROW.0));
        assert!(top >= 0.0 && bottom <= f64::from(NARROW.1));
    }
    driver.type_text("Discard");
    exchange(&mut instance, &mut driver);
    let fields = crate::common::drawn_names(&driver);
    assert!(
        fields
            .iter()
            .any(|(name, value)| name == "Tag name" && value.as_deref() == Some("Discard")),
        "{fields:?}"
    );
    driver.key("Escape");
    exchange(&mut instance, &mut driver);
    tap(&mut instance, &mut driver, "Tag note");
    driver.type_text("Garden");
    exchange(&mut instance, &mut driver);
    driver.key("Enter");
    exchange(&mut instance, &mut driver);
    assert!(shown(&driver, "Garden"), "{:?}", labels(&driver));
    tap(&mut instance, &mut driver, "Tag");
    tap(&mut instance, &mut driver, "New tag");
    driver.type_text("Plants");
    exchange(&mut instance, &mut driver);
    tap(&mut instance, &mut driver, "Add tag");
    for tag in ["Garden", "Plants"] {
        assert!(shown(&driver, tag), "{:?}", labels(&driver));
    }
    driver.key("Escape");
    exchange(&mut instance, &mut driver);
    assert!(shown(&driver, "Untitled"), "{:?}", labels(&driver));
}
