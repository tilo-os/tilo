//! The save status every window's bar shares: a change under way, one the store took, and one
//! the workspace refused, which stands with "Try again" and runs the act that wrote it once more.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::{Arc, OnceLock};

use collab_types::store::wire::{Command, Reply};
use tilo_render_protocol::patch::local::{End, pair};
use tilo_render_protocol::patch::{Level, SaveStatus, ToApp, ToUi};
use tilolang_runtime::Actor;
use tilolang_tilo::background::Waker;
use tilolang_tilo::host::{Host, RootView};
use tilolang_tilo::instance::{Config, Instance, Mode, Platform};
use tilolang_tilo::resources::ResourceStore;
use tilolang_tilo::runtime::NameHost;

use crate::window_reads::{tell, told};

const APP: &str = "t.save";

/// Why the workspace says it keeps nothing, in its own words.
const REFUSED: &str = "The workspace refused the change";

/// How a refusal reaches the app: the workspace's words, under the refusal its actions answer.
fn refused_on_the_wire() -> String {
    format!("refused: {REFUSED}")
}

/// A note with a direct write and a write that asks for a missing argument.
const SOURCE: &str = r#"app t.save "Save"

type Note {
    body: Text
}

root note: Note

default view note_page for Note

view note_page(n: Note) {
    page {
        ui.TextInput(bind: n.body, placeholder: "Body")
        ui.Button("Write") {
            on press: write_note(n)
        }
        ui.Button("Number") {
            on press: number_note(n)
        }
    }
}

/// Number the note.
action number_note(n: Note, number: Int) {
    n.body = "Bay {number}"
}

/// Write the note.
action write_note(n: Note) {
    n.body = "written"
}
"#;

fn ids() -> &'static str {
    static IDS: OnceLock<String> = OnceLock::new();
    IDS.get_or_init(|| crate::common::compiled_ids(SOURCE, 41))
}

use crate::common::Alone;

/// Whether the workspace takes writes now, and how many it was offered: one per act that wrote,
/// and one more for each retry the person asked for.
#[derive(Default)]
pub(crate) struct Writes {
    interrupt_read: Cell<bool>,
    pub(crate) refuse: Cell<bool>,
    /// Whether a write fails on its way rather than being refused: a store error, which says
    /// nothing a person reads.
    pub(crate) break_off: Cell<bool>,
    pub(crate) offered: Cell<u32>,
}

/// The workspace's store as a person meets it: it takes writes until it does not, and then says
/// why in its own words, as its actions answer a refusal.
struct Refusing {
    store: tilo_resource_store::LocalPort,
    writes: Rc<Writes>,
}

impl tilo_resource_store::Port for Refusing {
    fn command(&self, command: Command) -> Result<Reply, String> {
        if matches!(command, Command::Get { .. }) && self.writes.interrupt_read.replace(false) {
            return Err("interrupted text read".into());
        }
        if command.writes() {
            self.writes
                .offered
                .set(self.writes.offered.get().saturating_add(1));
            if self.writes.refuse.get() {
                return Err(refused_on_the_wire());
            }
            if self.writes.break_off.get() {
                return Err("the connection closed: Os { code: 32, kind: BrokenPipe }".to_owned());
            }
        }
        tilo_resource_store::Port::command(&self.store, command)
    }
}

/// An isolated store whose next writes can be refused by a window test.
pub(crate) fn refusing_store() -> (ResourceStore, Rc<Writes>) {
    let writes = Rc::new(Writes::default());
    let store = ResourceStore::new(Rc::new(Refusing {
        store: tilo_resource_store::LocalPort::in_memory(),
        writes: Rc::clone(&writes),
    }));
    (store, writes)
}

/// Ada's window of the note, its end of the connection, and the workspace it writes into.
fn window() -> (Instance, End, Rc<Writes>) {
    let (app_end, far) = pair();
    let (store, writes) = refusing_store();
    let mut instance = Instance::new(
        Config {
            app: APP.to_owned(),
            me: "ada".into(),
            mode: Mode::Live,
            device: None,
            store,
            root: RootView::default(),
            sink: Some(Box::new(tilolang_tilo::runtime::MemorySink::new())),
            link_home: None,
        },
        Rc::new(
            crate::common::StaticPlatform::with_loader(|host| {
                host.load_builtin(SOURCE, ids()).unwrap();
                0
            })
            .with_now("2026-11-28T09:00:00Z"),
        ),
        Rc::new(Alone),
        Box::new(app_end),
    );
    instance.sync();
    (instance, far, writes)
}

/// The key of the note's one button, from the page the window was sent.
fn button(far: &mut End) -> String {
    for message in told(far) {
        let ToUi::Open {
            level: Level::Root,
            tree,
            ..
        } = message
        else {
            continue;
        };
        let buttons = tree.of_kind("ui.Button");
        let [button, _] = buttons.as_slice() else {
            panic!("the direct and form buttons: {tree:#?}");
        };
        return button.key.clone();
    }
    panic!("the window opens on the note's page");
}

/// What the window heard of the save, in order.
fn saves(messages: &[ToUi]) -> Vec<SaveStatus> {
    messages
        .iter()
        .filter_map(|message| match message {
            ToUi::Save(status) => Some(status.clone()),
            _ => None,
        })
        .collect()
}

/// The press of the note's button.
fn press(key: &str) -> ToApp {
    ToApp::Fire {
        level: Level::Root,
        key: key.to_owned(),
        event: "press".to_owned(),
        value: None,
        gesture: None,
    }
}

#[test]
fn a_change_is_saving_while_it_is_written_and_saved_once_the_store_took_it() {
    let (mut instance, mut far, _writes) = window();
    let key = button(&mut far);
    tell(&mut instance, &mut far, press(&key));
    assert_eq!(
        saves(&told(&mut far)),
        [SaveStatus::Saving, SaveStatus::Saved],
        "the window hears the save begin, and that it landed"
    );
    // A frame that changed nothing says nothing more: the same status again is no news.
    instance.update();
    assert_eq!(saves(&told(&mut far)), []);
}

#[test]
fn a_refused_change_says_not_saved_with_try_again_which_runs_it_once_more() {
    let (mut instance, mut far, writes) = window();
    let key = button(&mut far);
    writes.refuse.set(true);
    let before = writes.offered.get();
    tell(&mut instance, &mut far, press(&key));
    assert_eq!(
        saves(&told(&mut far)),
        [SaveStatus::Saving, SaveStatus::Failed(REFUSED.to_owned())],
        "the window hears it begin and that the workspace refused it"
    );
    assert_eq!(
        writes.offered.get() - before,
        1,
        "the press wrote once, and the refusal kept that write"
    );

    // Try again while the workspace still refuses: the act runs once more, and the refusal
    // stands as it did.
    let before = writes.offered.get();
    tell(&mut instance, &mut far, ToApp::SaveAgain);
    assert_eq!(
        saves(&told(&mut far)),
        [SaveStatus::Saving, SaveStatus::Failed(REFUSED.to_owned())],
        "a second refusal is said again"
    );
    assert_eq!(
        writes.offered.get() - before,
        1,
        "one retry per press, never a loop"
    );

    // The workspace takes it: the retry lands and the failure goes.
    writes.refuse.set(false);
    tell(&mut instance, &mut far, ToApp::SaveAgain);
    assert_eq!(
        saves(&told(&mut far)),
        [SaveStatus::Saving, SaveStatus::Saved],
        "the retry lands, and the save status says so"
    );
    // Nothing is left to retry: a later press is the person's own act, and saves as any other.
    tell(&mut instance, &mut far, press(&key));
    assert_eq!(
        saves(&told(&mut far)),
        [SaveStatus::Saving, SaveStatus::Saved]
    );
}

#[test]
fn a_change_lost_on_its_way_says_nothing_of_the_plumbing() {
    let (mut instance, mut far, writes) = window();
    let key = button(&mut far);
    writes.break_off.set(true);
    tell(&mut instance, &mut far, press(&key));
    assert_eq!(
        saves(&told(&mut far)),
        [SaveStatus::Saving, SaveStatus::Failed(String::new())],
        "the window hears the save failed with no words of the store's, and says its own"
    );
    writes.break_off.set(false);
    tell(&mut instance, &mut far, ToApp::SaveAgain);
    assert_eq!(
        saves(&told(&mut far)),
        [SaveStatus::Saving, SaveStatus::Saved],
        "the retry lands"
    );
}

#[test]
fn undo_or_cancel_retires_a_failed_press() {
    for next in [ToApp::Undo, ToApp::FormCancel { form: 1 }] {
        let (mut instance, mut far, writes) = window();
        let key = button(&mut far);
        writes.break_off.set(true);
        tell(&mut instance, &mut far, press(&key));
        assert!(matches!(
            saves(&told(&mut far)).last(),
            Some(SaveStatus::Failed(_))
        ));
        tell(&mut instance, &mut far, next);
        let _ = told(&mut far);
        writes.break_off.set(false);
        let before = writes.offered.get();
        tell(&mut instance, &mut far, ToApp::SaveAgain);
        assert_eq!(writes.offered.get(), before);
        assert!(
            told(&mut far)
                .iter()
                .any(|m| matches!(m, ToUi::Notice { words, .. }
            if *words == tilo_render_protocol::patch::Words::phrase("tilolang-retry-stale")))
        );
    }
}

#[test]
fn a_later_save_wins_over_a_queued_retry() {
    let (mut instance, mut far, writes) = window();
    let key = button(&mut far);
    writes.break_off.set(true);
    tell(&mut instance, &mut far, press(&key));
    assert!(matches!(
        saves(&told(&mut far)).last(),
        Some(SaveStatus::Failed(_))
    ));
    writes.break_off.set(false);
    tell(&mut instance, &mut far, press(&key));
    assert_eq!(saves(&told(&mut far)).last(), Some(&SaveStatus::Saved));
    let before = writes.offered.get();
    tell(&mut instance, &mut far, ToApp::SaveAgain);
    assert_eq!(writes.offered.get(), before);
    assert!(saves(&told(&mut far)).is_empty());
}

#[cfg(target_os = "linux")]
mod sheets_retry {
    use super::*;
    use crate::common::{StaticPlatform, ada, drawn_names, exchange_driver};
    use tilolang_runtime::{InvokeOutcome, Value};
    use ui::headless::Driver;

    const SHEETS: &str = "so.tilo.sheets";
    const FORMULA: &str = "Value or formula (start with =)";

    fn click(app: &mut Instance, window: &mut Driver, label: &str) {
        let b = window
            .a11y_nodes()
            .into_iter()
            .find(|(_, n)| n.label() == Some(label) && !n.is_hidden())
            .and_then(|(_, n)| n.bounds())
            .unwrap_or_else(|| panic!("missing {label}"));
        window.click_at(b.x0.midpoint(b.x1), b.y0.midpoint(b.y1));
        exchange_driver(app, window, 24);
    }

    enum Change {
        None,
        Focus,
        Adjacent,
        Replace,
    }

    fn sheets_window() -> (Instance, Driver, Rc<Writes>) {
        let (store, writes) = refusing_store();
        let (client, server) = pair();
        let mut app = Instance::new(
            Config {
                app: SHEETS.into(),
                me: "ada".into(),
                mode: Mode::Live,
                device: None,
                store,
                root: RootView::default(),
                sink: None,
                link_home: None,
            },
            Rc::new(StaticPlatform::with_loader(|host| {
                host.load_builtin(
                    concat!(
                        include_str!("../../../../apps/tl/sheets/app.tl"),
                        "\n",
                        include_str!("../../../../apps/tl/sheets/views.tl")
                    ),
                    include_str!("../../../../apps/tl/sheets/app.ids"),
                )
                .unwrap();
                0
            })),
            Rc::new(tilolang_tilo::names::Installed),
            Box::new(client),
        );
        app.sync();
        let mut theme = tilo_ui_base::Theme::light();
        theme.reduce_motion = true;
        let mut window = Driver::new_with_theme(
            ui::State::new(),
            Box::new(tilo_app_window::AppWindow::new(
                Box::new(server),
                Vec::new(),
            )),
            (1280, 800),
            theme,
        );
        window.send(&ui::winit::event::WindowEvent::Focused(true));
        window.present_in_window_bar();
        window.host_window_controls();
        exchange_driver(&mut app, &mut window, 24);
        (app, window, writes)
    }

    fn shown(window: &Driver, label: &str, text: &str) {
        assert!(
            drawn_names(window).contains(&(label.into(), Some(text.into()))),
            "{label} expected {text}"
        );
    }

    fn edit_workbook(
        host: &tilolang_tilo::host::Host,
        book: &tilolang_runtime::ResourceRef,
        replaced: bool,
    ) {
        let meta = host.package(SHEETS).unwrap().meta;
        let invoke = |name: &str, args| {
            let action = meta.actions.iter().find(|a| a.name == name).unwrap();
            let InvokeOutcome::Done(result) = host
                .runtime()
                .invoke_action(&ada(), (action.id.as_str(), args))
                .unwrap()
            else {
                panic!("expected {name} to complete");
            };
            result
        };
        if replaced {
            let Value::List(tabs) = host.runtime().read(book, "sheets").unwrap() else {
                panic!("expected sheets")
            };
            let sheet = tabs[0].clone();
            invoke(
                "rename_sheet",
                vec![
                    Value::resource(book),
                    sheet.clone(),
                    Value::text("Original"),
                ],
            );
            let made = invoke(
                "new_sheet_after",
                vec![Value::resource(book), sheet.clone(), Value::text("Sheet1")],
            );
            assert_ne!(
                crate::fixtures::target(&sheet),
                crate::fixtures::target(&made)
            );
        } else {
            invoke(
                "write_cells",
                vec![
                    Value::resource(book),
                    Value::text("Sheet1"),
                    Value::List(vec![Value::text("D7")]),
                    Value::List(vec![Value::text("19")]),
                    Value::text(""),
                ],
            );
        }
    }

    fn read_cell(
        host: &tilolang_tilo::host::Host,
        book: &tilolang_runtime::ResourceRef,
        id: &str,
        sheet: &str,
        at: &str,
        raw: bool,
    ) -> String {
        let args = vec![
            Value::resource(book),
            Value::text(sheet),
            Value::text(at),
            Value::Bool(raw),
        ];
        let InvokeOutcome::Done(Value::List(items)) =
            host.runtime().invoke_action(&ada(), (id, args)).unwrap()
        else {
            panic!("read failed")
        };
        items[0].as_text().unwrap().to_owned()
    }

    fn run(tab: &str, cell: &str, draft: &str, change: Change) {
        let (mut app, mut window, writes) = sheets_window();
        let host = app.host().unwrap();
        let book = host.root_of(SHEETS).unwrap();
        let meta = host.package(SHEETS).unwrap().meta;
        let read = meta
            .actions
            .iter()
            .find(|a| a.name == "read_cells")
            .unwrap();
        let value =
            |sheet: &str, at: &str, raw: bool| read_cell(&host, &book, &read.id, sheet, at, raw);
        click(&mut app, &mut window, "Add sheet");
        click(&mut app, &mut window, "A2");
        window.type_text("42");
        window.key("Enter");
        exchange_driver(&mut app, &mut window, 24);
        click(&mut app, &mut window, "C7");
        click(&mut app, &mut window, FORMULA);
        window.type_text("=A2+1");
        exchange_driver(&mut app, &mut window, 24);
        window.key("Enter");
        exchange_driver(&mut app, &mut window, 24);
        shown(&window, "C7", "43");
        assert_eq!(value("Sheet1", "C7", true), "=A2+1");
        window.key("Ctrl+A");
        window.type_text("=A2+8");
        exchange_driver(&mut app, &mut window, 24);
        shown(&window, FORMULA, "=A2+8");
        writes.break_off.set(true);
        window.key("Enter");
        exchange_driver(&mut app, &mut window, 24);
        shown(&window, "Sheet1", "Active cell C7");
        shown(&window, "C7", "43");
        shown(&window, FORMULA, "=A2+8");
        assert_eq!(value("Sheet1", "C7", true), "=A2+1");
        assert_eq!(value("Sheet1", "C7", false), "43");
        assert!(window.a11y_node_named("Try again").is_some());
        if tab != "Sheet1" {
            click(&mut app, &mut window, tab);
        }
        if cell != "C7" {
            click(&mut app, &mut window, cell);
        }
        if !draft.is_empty() {
            click(&mut app, &mut window, FORMULA);
            window.key("Ctrl+A");
            window.type_text(draft);
            exchange_driver(&mut app, &mut window, 24);
            shown(&window, FORMULA, draft);
        }
        shown(&window, tab, &format!("Active cell {cell}"));
        writes.break_off.set(false);
        if matches!(change, Change::Focus) {
            click(&mut app, &mut window, FORMULA);
            shown(&window, FORMULA, "=A2+8");
        } else if !matches!(change, Change::None) {
            let replaced = matches!(change, Change::Replace);
            edit_workbook(&host, &book, replaced);
            // The window still shows Retry when the other edit lands.
            let before = writes.offered.get();
            click(&mut app, &mut window, "Try again");
            assert_eq!(writes.offered.get(), before);
            let old = if replaced { "Original" } else { "Sheet1" };
            assert_eq!(value(old, "A2", true), "42");
            assert_eq!(value(old, "C7", true), "=A2+1");
            assert_eq!(value(old, "C7", false), "43");
            if replaced {
                assert_eq!(value("Sheet1", "C7", true), "");
            } else {
                assert_eq!(value("Sheet1", "D7", true), "19");
            }
            return;
        }
        let offered = writes.offered.get();
        click(&mut app, &mut window, "Try again");
        let original = value("Sheet1", "C7", true);
        let other = value(tab, cell, true);
        assert_eq!(value("Sheet1", "A2", true), "42");
        if cell != "C7" || tab != "Sheet1" {
            assert_eq!(other, "");
        }
        if tab != "Sheet1" || cell != "C7" || !draft.is_empty() {
            assert_eq!(original, "=A2+1");
            assert_eq!(value("Sheet1", "C7", false), "43");
            assert_eq!(writes.offered.get(), offered);
            shown(&window, tab, &format!("Active cell {cell}"));
            if !draft.is_empty() {
                shown(&window, FORMULA, draft);
            }
            return;
        }
        assert_eq!(original, "=A2+8");
        assert_eq!(value("Sheet1", "C7", false), "50");
        assert_eq!(
            writes.offered.get(),
            offered.checked_add(1).expect("one more write must fit")
        );
        shown(&window, tab, &format!("Active cell {cell}"));
        shown(&window, "C7", "50");
    }

    #[test]
    fn unchanged() {
        run("Sheet1", "C7", "", Change::None);
    }
    #[test]
    fn focusing_the_unchanged_formula_keeps_retry() {
        run("Sheet1", "C7", "", Change::Focus);
    }
    #[test]
    fn moved() {
        run("Sheet1", "D8", "", Change::None);
    }
    #[test]
    fn another_sheet() {
        run("Sheet2", "D8", "77", Change::None);
    }
    #[test]
    fn new_typing() {
        run("Sheet1", "C7", "=A2+9", Change::None);
    }
    #[test]
    fn adjacent_edit() {
        run("Sheet1", "C7", "", Change::Adjacent);
    }

    #[test]
    fn name_reused() {
        run("Sheet1", "C7", "", Change::Replace);
    }
}

#[test]
fn unavailable_text_splice_keeps_the_saved_body() {
    let (mut instance, mut far, writes) = window();
    let (target, key, write) = told(&mut far)
        .into_iter()
        .find_map(|m| match m {
            ToUi::Open { target, tree, .. } => Some((
                target,
                tree.of_kind("ui.TextInput")[0].key.clone(),
                tree.of_kind("ui.Button")[0].key.clone(),
            )),
            _ => None,
        })
        .unwrap();
    let host = instance.host().unwrap();
    let view = instance.view(Level::Root).unwrap();
    let record = view.borrow().bound_field_target(&key).unwrap();
    let check = |text: &str| {
        host.store().moved();
        let saved = host.runtime().read(&record, "body").unwrap();
        assert_eq!(saved.as_text(), Some(text));
        assert_eq!(view.borrow().bound_value(&key), Some(saved));
    };
    let append = |seq, shown: &str| ToApp::Splice {
        target: target.clone(),
        key: key.clone(),
        level: Level::Root,
        seq,
        at: u32::try_from(shown.chars().count()).unwrap(),
        delete: 0,
        insert: "!".into(),
        shown: shown.into(),
        taken_at: None,
    };
    check("");
    tell(&mut instance, &mut far, append(1, ""));
    check("!");
    tell(&mut instance, &mut far, press(&write));
    let _ = told(&mut far);
    check("written");
    let before = host.runtime().history(&record.doc).unwrap().len();
    let offered = writes.offered.get();
    host.store().moved();
    writes.interrupt_read.set(true);
    tell(&mut instance, &mut far, append(2, "written"));
    let reply = told(&mut far);
    assert!(!writes.interrupt_read.get());
    check("written");
    assert_eq!(writes.offered.get(), offered);
    assert_eq!(host.runtime().history(&record.doc).unwrap().len(), before);
    assert!(reply.iter().any(|m| matches!(m, ToUi::Notice { words, .. }
        if *words == tilo_render_protocol::patch::Words::phrase("close-save-failed"))));
    assert!(!saves(&reply).contains(&SaveStatus::Saved));
    let acks: Vec<_> = reply
        .iter()
        .filter_map(|m| match m {
            ToUi::Bound { key: k, acked, .. } if k == &key => Some(*acked),
            _ => None,
        })
        .collect();
    assert_eq!(acks, [1], "the rejected second splice stays unacknowledged");
    tell(&mut instance, &mut far, append(3, "written"));
    check("written!");

    // An older displayed value does not grant permission to overwrite
    // the newer text. A rejected write leaves the accepted edit in place.
    let saved = host.runtime().history(&record.doc).unwrap().len();
    let _ = told(&mut far);
    writes.refuse.set(true);
    tell(&mut instance, &mut far, append(4, "written"));
    assert!(matches!(
        saves(&told(&mut far)).last(),
        Some(SaveStatus::Failed(_))
    ));
    check("written!");
    assert_eq!(host.runtime().history(&record.doc).unwrap().len(), saved);
}

#[test]
fn retry_a_bound_splice_once_even_after_a_second_failure() {
    let (mut instance, mut far, writes) = window();
    let (target, key) = told(&mut far)
        .into_iter()
        .find_map(|m| match m {
            ToUi::Open { target, tree, .. } => {
                Some((target, tree.of_kind("ui.TextInput")[0].key.clone()))
            }
            _ => None,
        })
        .unwrap();
    let before = writes.offered.get();
    writes.break_off.set(true);
    tell(
        &mut instance,
        &mut far,
        ToApp::Splice {
            target,
            key,
            level: Level::Root,
            seq: 1,
            at: 0,
            delete: 0,
            insert: "Bay 7".into(),
            shown: String::new(),
            taken_at: None,
        },
    );
    assert!(matches!(
        saves(&told(&mut far)).last(),
        Some(SaveStatus::Failed(_))
    ));
    assert_eq!(writes.offered.get(), before + 1);
    tell(&mut instance, &mut far, ToApp::SaveAgain);
    assert_eq!(writes.offered.get(), before + 2);
    let _ = told(&mut far);
    writes.break_off.set(false);
    tell(&mut instance, &mut far, ToApp::SaveAgain);
    assert_eq!(saves(&told(&mut far)).last(), Some(&SaveStatus::Saved));
    tell(&mut instance, &mut far, ToApp::SaveAgain);
    assert_eq!(writes.offered.get(), before + 3);
}

#[test]
fn retry_a_form_only_while_the_same_completed_arguments_are_present() {
    for cancel in [false, true] {
        let (mut instance, mut far, writes) = window();
        let key = instance.root_tree().unwrap().of_kind("ui.Button")[1]
            .key
            .clone();
        let _ = told(&mut far);
        tell(&mut instance, &mut far, press(&key));
        let opened = told(&mut far)
            .into_iter()
            .find_map(|m| match m {
                ToUi::Form(Some(form)) => Some(form),
                _ => None,
            })
            .expect("the number is missing");
        let form = opened.id;
        let field = opened.fields[0].0.clone();
        tell(
            &mut instance,
            &mut far,
            ToApp::FormEdit {
                form,
                field,
                text: "7".into(),
            },
        );
        let _ = told(&mut far);
        writes.break_off.set(true);
        tell(&mut instance, &mut far, ToApp::FormSubmit { form });
        assert!(matches!(
            saves(&told(&mut far)).last(),
            Some(SaveStatus::Failed(_))
        ));
        let before = writes.offered.get();
        if cancel {
            tell(&mut instance, &mut far, ToApp::FormCancel { form });
            let _ = told(&mut far);
        }
        writes.break_off.set(false);
        tell(&mut instance, &mut far, ToApp::SaveAgain);
        let reply = told(&mut far);
        if cancel {
            assert_eq!(writes.offered.get(), before);
            assert!(reply.iter().any(|m|matches!(m,ToUi::Notice{words,..} if *words==tilo_render_protocol::patch::Words::phrase("tilolang-retry-stale"))));
        } else {
            assert_eq!(writes.offered.get(), before + 1);
            assert_eq!(saves(&reply).last(), Some(&SaveStatus::Saved));
            assert!(reply.iter().any(|m| matches!(m, ToUi::Form(None))));
        }
    }
}

const TASKS: &str = "so.tilo.tasks";

fn priority_window() -> (Instance, End, Rc<Writes>) {
    use crate::fixtures::TASKS_SET;
    let (near, far) = pair();
    let (store, writes) = refusing_store();
    let mut instance = Instance::new(
        Config {
            app: TASKS.into(),
            me: "ada".into(),
            mode: Mode::Live,
            device: None,
            store,
            root: RootView::default(),
            sink: None,
            link_home: None,
        },
        Rc::new(
            crate::common::StaticPlatform::with_loader(|host| {
                crate::fixtures::load_packages(host, TASKS_SET);
                0
            })
            .with_now("2026-11-28T09:00:00Z"),
        ),
        Rc::new(tilolang_tilo::names::Installed),
        Box::new(near),
    );
    instance.sync();
    (instance, far, writes)
}

fn priority_key(node: &tilolang_runtime::UiNode) -> Option<String> {
    if node
        .binding
        .as_ref()
        .and_then(|b| b.field())
        .is_some_and(|(_, id)| id == "4sriymst")
    {
        return Some(node.key.clone());
    }
    node.children.iter().find_map(priority_key)
}

#[test]
fn retry_priority_keeps_the_normalized_argument() {
    use crate::fixtures::{action_id, target};
    use tilo_render_protocol::patch::ResourceRef;
    use tilolang_runtime::{InvokeOutcome, Value};
    let (mut instance, mut far, writes) = priority_window();
    let host = instance.host().unwrap();
    let mut args = vec![Value::resource(&host.root_of(TASKS).unwrap())];
    args.resize(6, Value::none());
    args.push(Value::text("Receive crates"));
    let id = action_id(&host.package(TASKS).unwrap().meta, "new_task");
    let InvokeOutcome::Done(v) = host
        .runtime()
        .invoke_action(&crate::common::ada(), (id.as_str(), args))
        .unwrap()
    else {
        panic!("task")
    };
    let task = target(&v);
    let at = ResourceRef {
        id: task.id_string(),
        ty: task.ty.clone(),
    };
    instance.update();
    tell(
        &mut instance,
        &mut far,
        ToApp::Open {
            resource: at.clone(),
        },
    );
    let (level, key) = [
        (Level::Detail, instance.detail_tree()),
        (Level::Root, instance.root_tree()),
    ]
    .into_iter()
    .find_map(|(level, tree)| Some((level, priority_key(&tree?)?)))
    .expect("priority menu");
    instance.record_press_calls();
    let _ = instance.take_pressed();
    let mut high = None;
    for (choice, name, fail) in [
        ("clxahlh2", "high", false),
        ("mq2uqfpl", "low", false),
        ("clxahlh2", "high", true),
    ] {
        let before = writes.offered.get();
        let _ = told(&mut far);
        writes.break_off.set(fail);
        tell(
            &mut instance,
            &mut far,
            ToApp::Edit {
                level,
                target: at.clone(),
                key: key.clone(),
                text: choice.to_owned(),
                taken_at: None,
            },
        );
        if fail {
            assert!(matches!(
                saves(&told(&mut far)).last(),
                Some(SaveStatus::Failed(_))
            ));
            assert!(instance.take_pressed().is_empty());
            writes.break_off.set(false);
            tell(&mut instance, &mut far, ToApp::SaveAgain);
            assert_eq!(saves(&told(&mut far)).last(), Some(&SaveStatus::Saved));
        }
        let mut calls = instance.take_pressed();
        assert_eq!(calls.len(), 1);
        let call = calls.pop().unwrap();
        let tilo_actions::remote::InvokeArgument::Json(map) = call.argument else {
            panic!("argument")
        };
        assert_eq!(
            serde_json::Value::Object(map.clone()),
            serde_json::json!({"field":"4sriymst","value":name})
        );
        if fail {
            assert_eq!(high, Some((call.address, map)));
        } else if name == "high" {
            high = Some((call.address, map));
        }
        let Value::Enum(case) = host.runtime().read(&task, "priority").unwrap() else {
            panic!("priority")
        };
        assert_eq!(case.variant, choice);
        let expected = before
            .checked_add(1)
            .and_then(|n| n.checked_add(u32::from(fail)))
            .expect("the edit and any retry must fit the write count");
        assert_eq!(writes.offered.get(), expected);
        tell(&mut instance, &mut far, ToApp::SaveAgain);
        assert_eq!(writes.offered.get(), expected);
        assert!(instance.take_pressed().is_empty());
    }
}

// Observe the real Writer, window and device boundary independently.
mod writer_confirmation {
    use super::*;
    use std::cell::RefCell;
    use tilo_app_window::{AppWindow, Value as Display, reconcile::UiEvent};
    use tilo_render_protocol::{
        WireError,
        patch::{self as wire, Transport, rich},
    };
    use tilo_resource_store::{LocalPort, Port};

    #[derive(Default)]
    struct Trace {
        inbound: RefCell<Vec<ToUi>>,
        sent: RefCell<Vec<ToApp>>,
        states: RefCell<Vec<String>>,
        last_bound: RefCell<Option<Vec<u8>>>,
        duplicate: Cell<bool>,
        delivery: RefCell<Option<Vec<u8>>>,
    }

    struct Client(End, Rc<Trace>);
    impl Transport for Client {
        fn send(&mut self, batch: Vec<u8>) -> Result<(), WireError> {
            self.1
                .sent
                .borrow_mut()
                .extend(wire::decode_batch::<ToApp>(&batch).unwrap());
            self.0.send(batch)
        }
        fn recv(&mut self) -> Result<Option<Vec<u8>>, WireError> {
            if let Some(bytes) = self.1.delivery.take() {
                return Ok(Some(bytes));
            }
            if self.1.duplicate.replace(false) {
                return Ok(self.1.last_bound.borrow().clone());
            }
            let result = self.0.recv()?;
            if let Some(bytes) = &result {
                if wire::decode_batch::<ToUi>(bytes)
                    .unwrap()
                    .iter()
                    .any(|m| matches!(m, ToUi::Bound { acked: 2, .. }))
                {
                    self.1.last_bound.replace(Some(bytes.clone()));
                }
                self.1
                    .inbound
                    .borrow_mut()
                    .extend(wire::decode_batch::<ToUi>(bytes).unwrap());
            }
            Ok(result)
        }
    }

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum Field {
        Title,
        Body,
    }

    struct Device {
        local: LocalPort,
        observe: bool,
        interrupt: Cell<Option<Field>>,
        refuse: Cell<bool>,
        offers: Cell<usize>,
        completed: Cell<usize>,
        lose_reply: Cell<bool>,
        document: RefCell<Option<(String, String)>>,
    }

    impl Port for Device {
        fn observe_rich(&self) -> bool {
            self.observe
        }
        fn command(&self, cmd: Command) -> Result<Reply, String> {
            let read = match &cmd {
                Command::Get { kind, id } if kind.ends_with(".Document") => {
                    self.document.replace(Some((kind.clone(), id.clone())));
                    Some(Field::Title)
                }
                Command::ObserveRich { kind, .. } | Command::Content { kind, .. }
                    if kind.ends_with(".Document") =>
                {
                    Some(Field::Body)
                }
                _ => None,
            };
            if read.is_some() && self.interrupt.get() == read {
                self.interrupt.set(None);
                return Err("document read interrupted".into());
            }
            let writing = cmd.writes();
            if writing {
                self.offers.set(self.offers.get().checked_add(1).unwrap());
                if self.refuse.get() {
                    return Err(refused_on_the_wire());
                }
            }
            let result = self.local.command(cmd);
            if writing && result.is_ok() {
                self.completed
                    .set(self.completed.get().checked_add(1).unwrap());
                if self.lose_reply.replace(false) {
                    return Err("connection closed before reply".into());
                }
            }
            result
        }
    }

    // Go directly to the independent in-memory device, bypassing the view cache.
    impl Device {
        fn record(&self) -> (String, String) {
            let (kind, id) = self
                .document
                .borrow()
                .clone()
                .expect("Writer read its Document");
            let Reply::Resource(Some(row)) = self
                .local
                .command(Command::Get {
                    kind: kind.clone(),
                    id: id.clone(),
                })
                .unwrap()
            else {
                panic!("missing document");
            };
            let Reply::Content(content) =
                self.local.command(Command::Content { kind, id }).unwrap()
            else {
                panic!("unexpected content");
            };
            let content = content.unwrap_or_default();
            let title = match row.scalar("title") {
                collab_types::store::Value::Text(s) => s,
                _ => content["title"].as_str().unwrap_or_default().to_owned(),
            };
            let body = content["body"]["blocks"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|b| b["text"].as_str().unwrap().to_owned())
                .collect::<Vec<_>>()
                .join("\n");
            (title, body)
        }
    }

    struct Pair {
        app: Instance,
        pane: AppWindow,
        trace: Rc<Trace>,
        device: Rc<Device>,
        title: String,
        body: String,
    }
    impl Pair {
        fn open(observe: bool) -> Self {
            let (app, client) = pair();
            let trace = Rc::new(Trace::default());
            let device = Rc::new(Device {
                local: LocalPort::in_memory(),
                observe,
                interrupt: Cell::new(None),
                refuse: Cell::new(false),
                offers: Cell::new(0),
                completed: Cell::new(0),
                lose_reply: Cell::new(false),
                document: RefCell::new(None),
            });
            let mut app = Instance::new(
                Config {
                    app: "so.tilo.word-processor".into(),
                    me: "ada".into(),
                    mode: Mode::Live,
                    device: None,
                    store: ResourceStore::new(device.clone()),
                    root: RootView::default(),
                    sink: Some(Box::new(tilolang_tilo::runtime::MemorySink::new())),
                    link_home: None,
                },
                Rc::new(crate::common::StaticPlatform::with_loader(|host| {
                    let (src, ids) = crate::common::DISCUSSION_PKG;
                    let discussion = host.load_builtin(src, ids).unwrap();
                    let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                        .join("../../../apps/tl/word-processor");
                    let src = tilolang::PackageSource::read_dir(&folder).unwrap();
                    let lock = tilolang::IdsLock::parse(include_str!(
                        "../../../../apps/tl/word-processor/app.ids"
                    ))
                    .unwrap();
                    let mut imports =
                        tilolang_tilo::platform::named_platform_packages_of(&src).unwrap();
                    imports.push(discussion.meta);
                    let compiled = tilolang::compile_package_source(&src, &lock, &imports).unwrap();
                    host.load_compiled(&compiled).unwrap();
                    0
                })),
                Rc::new(Alone),
                Box::new(app),
            );
            app.sync();
            let mut pane = AppWindow::new(Box::new(Client(client, trace.clone())), Vec::new());
            let seen = trace.clone();
            pane.report_saves_to(Rc::new(move |s| {
                seen.states.borrow_mut().push(format!("{s:?}"));
            }));
            for _ in 0..4 {
                pane.receive();
                pane.flush();
                app.update();
            }
            pane.receive();
            let tree = pane.root_tree().expect("Writer opened");
            let title = tree.of_kind("ui.TextInput")[0].key.clone();
            let body = tree.of_kind("ui.BlockEditor")[0].key.clone();
            let mut view = Self {
                app,
                pane,
                trace,
                device,
                title,
                body,
            };
            let host = view.app.host().unwrap();
            let target = view
                .app
                .view(Level::Root)
                .unwrap()
                .borrow()
                .bound_field_target(&view.body)
                .unwrap();
            host.store().moved();
            let _ = host.runtime().read(&target, "title").unwrap();
            view.send_edit(Field::Title, "Orchard");
            view.finish();
            view.send_edit(Field::Body, "Garden");
            view.finish();
            assert_eq!(
                view.device.record(),
                ("Orchard".into(), "Garden".into()),
                "{}",
                view.report()
            );
            assert_eq!(view.visible(Field::Title), "Orchard");
            assert_eq!(view.visible(Field::Body), "Garden");
            assert_eq!(view.state(), "Saved", "{}", view.report());
            assert_eq!((view.acked(Field::Title), view.acked(Field::Body)), (1, 1));
            view
        }

        fn key(&self, f: Field) -> &str {
            if f == Field::Title {
                &self.title
            } else {
                &self.body
            }
        }
        fn visible(&self, f: Field) -> String {
            match self
                .pane
                .bound_value(self.key(f))
                .expect("bound Writer control")
            {
                Display::Text(s) => s,
                Display::Rich(doc) => doc
                    .blocks
                    .into_iter()
                    .map(|b| b.text)
                    .collect::<Vec<_>>()
                    .join("\n"),
                _ => panic!("unexpected bound value"),
            }
        }
        fn state(&self) -> String {
            self.trace
                .states
                .borrow()
                .last()
                .cloned()
                .unwrap_or_default()
        }
        fn acked(&self, f: Field) -> u64 {
            self.trace
                .inbound
                .borrow()
                .iter()
                .rev()
                .find_map(|m| match m {
                    ToUi::Bound { key, acked, .. } if key == self.key(f) => Some(*acked),
                    _ => None,
                })
                .unwrap_or_default()
        }
        fn report(&self) -> String {
            let requests: Vec<_> = self
                .trace
                .sent
                .borrow()
                .iter()
                .filter_map(|m| match m {
                    ToApp::Splice { seq, .. } => Some(format!("text-{seq}")),
                    ToApp::EditRich { .. } => Some("rich".to_string()),
                    ToApp::SpliceRich { .. } => Some("rich-splice".to_string()),
                    ToApp::SaveAgain => Some("retry".to_string()),
                    _ => None,
                })
                .collect();
            let received: Vec<_> = self
                .trace
                .inbound
                .borrow()
                .iter()
                .filter_map(|m| match m {
                    ToUi::Bound { key, acked, .. } if key == &self.title => {
                        Some(format!("title-{acked}"))
                    }
                    ToUi::Bound { key, acked, .. } if key == &self.body => {
                        Some(format!("body-{acked}"))
                    }
                    ToUi::Save(s) => Some(format!("{s:?}")),
                    ToUi::Notice { .. } => Some("notice".to_string()),
                    _ => None,
                })
                .collect();
            format!(
                "sent={requests:?} received={received:?} reported={:?} device={:?} visible={:?} writes={}/{}",
                self.trace.states.borrow(),
                self.device.record(),
                (self.visible(Field::Title), self.visible(Field::Body)),
                self.device.completed.get(),
                self.device.offers.get()
            )
        }
        fn history(&self) -> usize {
            let item = self
                .app
                .view(Level::Root)
                .unwrap()
                .borrow()
                .bound_field_target(&self.body)
                .unwrap();
            self.app
                .host()
                .unwrap()
                .runtime()
                .history(&item.doc)
                .unwrap()
                .len()
        }
        fn send_edit(&mut self, f: Field, text: &str) {
            let event = if f == Field::Title {
                UiEvent::Edit(self.title.clone(), text.into())
            } else {
                let Display::Rich(base) = self.pane.bound_value(&self.body).unwrap() else {
                    panic!("body")
                };
                let mut now = base.clone();
                if now.blocks.is_empty() {
                    now.blocks.push(rich::Block {
                        kind: "paragraph".into(),
                        ..Default::default()
                    });
                }
                now.blocks[0].text = text.into();
                UiEvent::EditRich(
                    self.body.clone(),
                    rich::RichEdits {
                        base,
                        now,
                        record: false,
                        accepted: false,
                    },
                    None,
                )
            };
            self.pane.act(event);
            self.pane.flush();
        }
        fn finish(&mut self) {
            for _ in 0..4 {
                self.app.update();
                self.pane.receive();
                self.pane.flush();
            }
        }
        fn request_retry(&mut self) {
            self.pane.save_again();
            self.pane.flush();
            self.finish();
        }
        fn refused(&mut self, f: Field, read: bool) {
            self.pending(f, read, "Pear");
        }
        fn pending(&mut self, f: Field, read: bool, draft: &str) {
            let old = self.device.record();
            let offered = self.device.offers.get();
            let committed = self.device.completed.get();
            let hist = self.history();
            if read {
                self.app.host().unwrap().store().moved();
                self.device.interrupt.set(Some(f));
            } else {
                self.device.refuse.set(true);
            }
            let mark = self.trace.states.borrow().len();
            self.send_edit(f, draft);
            assert_eq!(self.state(), "Saving", "{}", self.report());
            assert_eq!(self.device.record(), old);
            assert_eq!(self.acked(f), 1);
            self.finish();
            assert_eq!(self.device.interrupt.get(), None, "{}", self.report());
            assert_eq!(self.device.record(), old, "{}", self.report());
            assert_eq!(self.history(), hist);
            assert_eq!(
                self.device.offers.get(),
                offered.checked_add(usize::from(!read)).unwrap(),
                "{}",
                self.report()
            );
            assert_eq!(self.device.completed.get(), committed);
            assert_eq!(self.acked(f), 1, "{}", self.report());
            assert_eq!(self.visible(f), draft, "{}", self.report());
            assert!(
                !self.trace.states.borrow()[mark..]
                    .iter()
                    .any(|s| s == "Saved"),
                "{}",
                self.report()
            );
            if !read {
                assert!(self.state().starts_with("Failed"), "{}", self.report());
            }
            self.device.refuse.set(false);
        }
        fn expect_saved(&self, f: Field, v: &str, ack: u64) {
            let saved = self.device.record();
            assert_eq!(
                if f == Field::Title { saved.0 } else { saved.1 },
                v,
                "{}",
                self.report()
            );
            assert_eq!(self.visible(f), v, "{}", self.report());
            assert_eq!(self.acked(f), ack, "{}", self.report());
            assert_eq!(self.state(), "Saved", "{}", self.report());
        }
    }

    fn acknowledged(f: Field) {
        let mut p = Pair::open(true);
        let before = p.device.record();
        p.send_edit(f, "Pear");
        assert_eq!(p.state(), "Saving");
        assert_eq!(p.device.record(), before);
        p.app.update();
        assert_ne!(p.device.record(), before, "{}", p.report());
        assert_eq!(p.acked(f), 1);
        assert_eq!(p.state(), "Saving", "no reply received yet");
        p.pane.receive();
        p.finish();
        p.expect_saved(f, "Pear", 2);
        p.send_edit(f, "Pear!");
        p.finish();
        p.expect_saved(f, "Pear!", 3);
    }
    fn retry(f: Field, observe: bool) {
        let mut p = Pair::open(observe);
        p.refused(f, false);
        let previous = p.device.completed.get();
        p.request_retry();
        p.expect_saved(f, "Pear", 2);
        assert_eq!(p.device.completed.get(), previous.checked_add(1).unwrap());
        p.request_retry();
        assert_eq!(p.device.completed.get(), previous.checked_add(1).unwrap());
        p.send_edit(f, "Pear!");
        p.finish();
        p.expect_saved(f, "Pear!", 3);
    }
    fn interrupted(f: Field, observe: bool) {
        let mut p = Pair::open(observe);
        p.refused(f, true);
        let previous = p.device.completed.get();
        assert!(
            p.trace
                .inbound
                .borrow()
                .iter()
                .any(|m| matches!(m, ToUi::Notice { .. }))
        );
        assert!(!p.state().starts_with("Failed"));
        // A read error offers no Retry. Even a stale command cannot create a write.
        p.request_retry();
        assert_eq!(p.device.completed.get(), previous);
        assert_eq!(p.acked(f), 1);
        assert_eq!(p.visible(f), "Pear");
        p.send_edit(f, "Pear!");
        p.finish();
        p.expect_saved(f, "Pear!", 3);
        assert_eq!(p.device.completed.get(), previous.checked_add(1).unwrap());
    }
    fn newer_field(f: Field, observe: bool) {
        let mut p = Pair::open(observe);
        p.refused(f, false);
        let other = if f == Field::Title {
            Field::Body
        } else {
            Field::Title
        };
        let previous = p.device.completed.get();
        let mark = p.trace.states.borrow().len();
        p.send_edit(other, "Plum");
        p.finish();
        let wanted = if other == Field::Title {
            ("Plum".to_owned(), "Garden".to_owned())
        } else {
            ("Orchard".to_owned(), "Plum".to_owned())
        };
        assert_eq!(p.device.record(), wanted, "{}", p.report());
        assert_eq!(p.acked(other), 2);
        assert_eq!(p.acked(f), 1);
        assert_eq!(p.visible(f), "Pear");
        p.request_retry();
        assert_eq!(p.device.record(), wanted, "{}", p.report());
        assert_eq!(p.device.completed.get(), previous.checked_add(1).unwrap());
        assert_eq!(p.acked(f), 1);
        assert!(
            !p.trace.states.borrow()[mark..].iter().any(|s| s == "Saved"),
            "{}",
            p.report()
        );
    }
    fn replace_after_refusal(f: Field, observe: bool, read: bool) {
        let mut p = Pair::open(observe);
        p.refused(f, read);
        let before = p.device.completed.get();
        p.send_edit(f, "Plum");
        p.finish();
        let snapshot = p.device.record();
        let latest = p.acked(f);
        let observed = p.report();
        p.request_retry();
        assert_eq!(p.device.record(), snapshot, "{}", p.report());
        assert_eq!(p.acked(f), latest);
        assert_eq!(
            p.device.completed.get(),
            before.checked_add(1).unwrap(),
            "{observed}"
        );
        p.expect_saved(f, "Plum", 3);
    }
    #[test]
    fn title_waits_for_device() {
        acknowledged(Field::Title);
    }
    #[test]
    fn body_waits_for_device() {
        acknowledged(Field::Body);
    }
    #[test]
    fn title_retry_original() {
        retry(Field::Title, false);
    }
    #[test]
    fn body_retry_original() {
        retry(Field::Body, false);
    }
    #[test]
    fn observed_body_retry_original() {
        retry(Field::Body, true);
    }
    #[test]
    fn interrupted_title_retry() {
        interrupted(Field::Title, false);
    }
    #[test]
    fn interrupted_body_retry() {
        interrupted(Field::Body, false);
    }
    #[test]
    fn interrupted_observed_body_retry() {
        interrupted(Field::Body, true);
    }
    #[test]
    fn refused_body_then_title() {
        newer_field(Field::Body, false);
    }
    #[test]
    fn refused_observed_body_then_title() {
        newer_field(Field::Body, true);
    }
    #[test]
    fn refused_title_then_body() {
        newer_field(Field::Title, false);
    }
    #[test]
    fn refused_body_then_new_body() {
        replace_after_refusal(Field::Body, false, false);
    }
    #[test]
    fn refused_observed_body_then_new_body() {
        replace_after_refusal(Field::Body, true, false);
    }
    #[test]
    fn refused_title_then_new_title() {
        replace_after_refusal(Field::Title, false, false);
    }
    #[test]
    fn interrupted_title_then_new_title() {
        replace_after_refusal(Field::Title, false, true);
    }
    #[test]
    fn interrupted_body_then_new_body() {
        replace_after_refusal(Field::Body, false, true);
    }
    #[test]
    fn interrupted_observed_body_then_new_body() {
        replace_after_refusal(Field::Body, true, true);
    }

    #[test]
    fn another_writer_changes_the_prefix_while_the_suffix_is_pending() {
        let mut p = Pair::open(true);
        p.device.refuse.set(true);
        p.send_edit(Field::Title, "Orchard?");
        p.finish();
        assert_eq!(p.visible(Field::Title), "Orchard?");
        assert_eq!(p.device.record().0, "Orchard");
        p.device.refuse.set(false);
        let view = p.app.view(Level::Root).unwrap();
        assert_eq!(
            view.borrow()
                .edit(&p.title, &tilolang_runtime::Value::text("Old Orchard"))
                .unwrap(),
            tilolang_runtime::EditOutcome::Applied
        );
        p.finish();
        p.request_retry();
        assert_eq!(p.device.record().0, "Old Orchard");
        assert_eq!(p.visible(Field::Title), "Orchard?");
        p.send_edit(Field::Title, "Orchard?!");
        p.finish();
        p.expect_saved(Field::Title, "Old Orchard?!", 3);
    }

    #[test]
    fn retiring_the_document_invalidates_its_retry() {
        let mut p = Pair::open(true);
        p.refused(Field::Body, false);
        let target = p
            .app
            .view(Level::Root)
            .unwrap()
            .borrow()
            .bound_field_target(&p.body)
            .unwrap();
        let original = p.device.record();
        p.app.mark_resources_gone(&[target.id_string()], &[]);
        p.app.sync();
        p.finish();
        assert!(p.app.view(Level::Root).is_none());
        assert_eq!(p.device.record(), original);
        let offers = p.device.offers.get();
        p.request_retry();
        assert_eq!(p.device.offers.get(), offers);
        assert_eq!(p.device.record().1, "Garden");
    }

    #[test]
    fn rich_formatting_survives_a_refusal_and_later_typing() {
        let mut p = Pair::open(true);
        let Display::Rich(base) = p.pane.bound_value(&p.body).unwrap() else {
            panic!("body")
        };
        let mut now = base.clone();
        let block = now.blocks.first_mut().unwrap();
        block.text.push('?');
        block.marks.push(rich::Mark {
            name: "bold".into(),
            value: rich::Attr::Bool(true),
            start: 0,
            end: 3,
        });
        p.device.refuse.set(true);
        p.pane.act(UiEvent::EditRich(
            p.body.clone(),
            rich::RichEdits {
                base,
                now,
                record: false,
                accepted: false,
            },
            None,
        ));
        p.pane.flush();
        p.finish();
        assert_eq!(p.visible(Field::Body), "Garden?");
        assert_eq!(p.device.record().1, "Garden");
        p.device.refuse.set(false);
        p.send_edit(Field::Body, "Garden?!");
        p.finish();
        p.expect_saved(Field::Body, "Garden?!", 3);
        let Display::Rich(saved) = p.pane.bound_value(&p.body).unwrap() else {
            panic!("body")
        };
        assert!(saved.blocks.first().unwrap().marks.iter().any(|m| {
            m.name == "bold" && m.value == rich::Attr::Bool(true) && (m.start, m.end) == (0, 3)
        }));
    }

    #[test]
    fn a_replacement_is_not_the_base_of_the_failed_title() {
        let mut p = Pair::open(true);
        p.refused(Field::Title, false);
        let view = p.app.view(Level::Root).unwrap();
        view.borrow()
            .edit(&p.title, &tilolang_runtime::Value::text("Forest"))
            .unwrap();
        p.finish();
        let offers = p.device.offers.get();
        p.send_edit(Field::Title, "Plum");
        p.finish();
        p.request_retry();
        assert_eq!(p.device.offers.get(), offers);
        assert_eq!(p.device.record().0, "Forest");
        assert_eq!(p.visible(Field::Title), "Plum");
        assert_eq!(p.acked(Field::Title), 1);
        assert_ne!(p.state(), "Saved");
    }

    #[test]
    fn another_exclamation_in_the_editor_is_not_a_restatement() {
        let mut p = Pair::open(true);
        p.pending(Field::Title, true, "Orchard!");
        p.send_edit(Field::Title, "Orchard!!");
        p.finish();
        p.expect_saved(Field::Title, "Orchard!!", 3);
    }

    #[test]
    fn saved_base_cannot_replay_or_change_an_unresolved_edit() {
        for case in [
            "refusal",
            "unknown",
            "different",
            "moved",
            "gap",
            "read_again",
        ] {
            let mut p = Pair::open(true);
            if case == "unknown" {
                p.device.lose_reply.set(true);
                p.send_edit(Field::Title, "Orchard!");
                p.finish();
            } else {
                p.pending(Field::Title, case != "refusal", "Orchard!");
            }
            if case == "moved" {
                let view = p.app.view(Level::Root).unwrap();
                view.borrow()
                    .edit(&p.title, &tilolang_runtime::Value::text("New Orchard"))
                    .unwrap();
                p.finish();
            }
            let old = p.device.record();
            let offers = p.device.offers.get();
            let target = p.pane.root_target().unwrap().clone();
            let first = if case == "gap" { 4 } else { 3 };
            let last = if case == "read_again" { 4 } else { first };
            for seq in first..=last {
                if case == "read_again" && seq == 3 {
                    p.app.host().unwrap().store().moved();
                    p.device.interrupt.set(Some(Field::Title));
                }
                p.pane.tell(ToApp::Splice {
                    level: Level::Root,
                    target: target.clone(),
                    key: p.title.clone(),
                    seq,
                    at: 7,
                    delete: 0,
                    insert: if case == "different" { "?" } else { "!" }.into(),
                    shown: "Orchard".into(),
                    taken_at: None,
                });
                p.pane.flush();
                p.finish();
                assert_eq!(p.device.interrupt.get(), None);
                assert_eq!(p.device.record(), old, "{case}");
                assert_eq!(p.device.offers.get(), offers, "{case}");
                assert_eq!(p.acked(Field::Title), 1, "{case}");
                assert_ne!(p.state(), "Saved", "{case}");
            }
        }
    }

    #[test]
    fn append_continues_the_visible_draft_once() {
        for (field, observe, seed) in [
            (Field::Title, false, "Orchard"),
            (Field::Body, false, "Garden"),
            (Field::Body, true, "Garden"),
        ] {
            for read in [false, true] {
                let mut p = Pair::open(observe);
                p.pending(field, read, &format!("{seed}?"));
                let offers = p.device.offers.get();
                let wanted = format!("{}!", p.visible(field));
                assert_eq!(wanted, format!("{seed}?!"));
                p.send_edit(field, &wanted);
                p.finish();
                p.expect_saved(field, &wanted, 3);
                p.request_retry();
                assert_eq!(p.device.offers.get(), offers.checked_add(1).unwrap());
                p.expect_saved(field, &wanted, 3);
            }
        }
    }

    #[test]
    fn a_failed_continuation_retries_the_whole_visible_gesture_once() {
        let mut p = Pair::open(true);
        p.refused(Field::Body, false);
        p.device.refuse.set(true);
        p.send_edit(Field::Body, "Plum");
        p.finish();
        assert_eq!(p.device.record().1, "Garden");
        assert_eq!(p.acked(Field::Body), 1);
        assert_eq!(p.visible(Field::Body), "Plum");
        assert!(p.state().starts_with("Failed"));
        p.device.refuse.set(false);
        let offers = p.device.offers.get();
        p.request_retry();
        p.expect_saved(Field::Body, "Plum", 3);
        p.request_retry();
        assert_eq!(p.device.offers.get(), offers.checked_add(1).unwrap());
    }
    mod recovery {
        use super::*;

        fn unknown(f: Field, seed: &str, retry: bool) {
            let mut p = Pair::open(true);
            let first = format!("{seed}?");
            p.device.lose_reply.set(true);
            p.send_edit(f, &first);
            p.finish();
            let record = p.device.record();
            assert_eq!(
                if f == Field::Title {
                    &record.0
                } else {
                    &record.1
                },
                &first
            );
            assert_eq!(p.visible(f), first);
            assert_eq!(p.acked(f), 1);
            assert_ne!(p.state(), "Saved");
            let count = p.device.completed.get();
            let offers = p.device.offers.get();
            let mark = p.trace.inbound.borrow().len();
            if retry {
                p.request_retry();
            } else {
                let next = format!("{}!", p.visible(f));
                p.send_edit(f, &next);
                p.finish();
                assert_eq!(p.visible(f), next, "{}", p.report());
            }
            assert_eq!(p.device.record(), record, "{}", p.report());
            assert_eq!(p.device.completed.get(), count);
            assert_eq!(p.device.offers.get(), offers);
            assert_ne!(p.state(), "Saved");
            assert_eq!(p.acked(f), 1);
            assert!(
                p.trace.inbound.borrow()[mark..]
                    .iter()
                    .any(|m| matches!(m, ToUi::Notice { .. }))
            );
        }

        #[test]
        fn unknown_title_retry() {
            unknown(Field::Title, "Orchard", true);
        }
        #[test]
        fn unknown_body_retry() {
            unknown(Field::Body, "Garden", true);
        }
        #[test]
        fn unknown_title_append() {
            unknown(Field::Title, "Orchard", false);
        }
        #[test]
        fn unknown_body_append() {
            unknown(Field::Body, "Garden", false);
        }

        #[test]
        fn a_delayed_success_does_not_displace_a_grapheme_edit() {
            for field in [Field::Title, Field::Body] {
                let mut p = Pair::open(true);
                p.send_edit(field, "Cafe\u{301}🦊");
                p.finish();
                p.expect_saved(field, "Cafe\u{301}🦊", 2);
                assert!(p.trace.last_bound.borrow().is_some());
                let before = p.device.record();
                p.send_edit(field, "Cafe\u{301}🍐");
                p.trace.duplicate.set(true);
                p.pane.receive();
                assert_eq!(p.visible(field), "Cafe\u{301}🍐");
                assert_eq!(p.device.record(), before);
                assert_eq!(p.state(), "Saving");
                p.finish();
                p.expect_saved(field, "Cafe\u{301}🍐", 3);
                p.trace.duplicate.set(true);
                p.pane.receive();
                p.expect_saved(field, "Cafe\u{301}🍐", 3);
            }
        }

        #[test]
        fn continuing_denial_keeps_the_draft_and_the_old_record() {
            let mut p = Pair::open(true);
            p.refused(Field::Title, false);
            p.device.refuse.set(true);
            let count = p.device.completed.get();
            p.request_retry();
            p.send_edit(Field::Title, "Plum");
            p.finish();
            assert_eq!(p.device.completed.get(), count);
            assert_eq!(p.device.record().0, "Orchard");
            assert_eq!(p.visible(Field::Title), "Plum");
            assert_eq!(p.acked(Field::Title), 1);
            assert!(p.state().starts_with("Failed"));
        }

        #[test]
        fn undo_after_recovery_takes_back_one_accepted_change() {
            let mut p = Pair::open(true);
            p.refused(Field::Title, false);
            p.send_edit(Field::Title, "Plum");
            p.finish();
            p.expect_saved(Field::Title, "Plum", 3);
            p.pane.tell(ToApp::Undo);
            p.pane.flush();
            p.app.update();
            assert!(matches!(
                p.app.take_history(),
                Some(tilolang_tilo::instance::HistoryAsk::Undo)
            ));
            let host = p.app.host().unwrap();
            assert_eq!(
                host.store()
                    .undo_steps(1, Some(&crate::common::ada()))
                    .unwrap(),
                1
            );
            p.app.asked_ran();
            p.app.sync();
            p.finish();
            p.request_retry();
            assert_eq!(p.device.record().0, "Orchard", "{}", p.report());
            assert_eq!(p.visible(Field::Title), "Orchard");
        }

        fn competing(field: Field, seed: &str, incoming: &str) {
            let mut p = Pair::open(true);
            p.pending(field, false, &format!("{seed}?"));
            let view = p.app.view(Level::Root).unwrap();
            let applied = match field {
                Field::Title => view
                    .borrow()
                    .edit(&p.title, &tilolang_runtime::Value::text(incoming)),
                Field::Body => {
                    let Some(tilolang_runtime::Value::Rich(value)) =
                        view.borrow().bound_value(&p.body)
                    else {
                        panic!("missing document body")
                    };
                    let base = tilolang_runtime::rich::wire_of(&value);
                    let mut now = base.clone();
                    now.blocks.first_mut().unwrap().text = incoming.into();
                    view.borrow().edit_rich(
                        &p.body,
                        &rich::RichEdits {
                            base,
                            now,
                            record: false,
                            accepted: false,
                        },
                    )
                }
            };
            assert_eq!(applied.unwrap(), tilolang_runtime::EditOutcome::Applied);
            p.finish();
            let before = p.device.record();
            assert_eq!(
                if field == Field::Title {
                    &before.0
                } else {
                    &before.1
                },
                incoming
            );
            let offers = p.device.offers.get();
            let next = format!("{}!", p.visible(field));
            assert_eq!(next, format!("{seed}?!"));
            p.send_edit(field, &next);
            p.finish();
            p.request_retry();
            assert_eq!(p.device.record(), before, "{}", p.report());
            assert_eq!(p.device.offers.get(), offers);
            assert_eq!(p.visible(field), next);
            assert_eq!(p.acked(field), 1);
            assert_ne!(p.state(), "Saved");
        }

        #[test]
        fn matching_insertion() {
            competing(Field::Title, "Orchard", "Orchard?");
            competing(Field::Body, "Garden", "Garden?");
        }

        #[test]
        fn replacement_title() {
            competing(Field::Title, "Orchard", "Courtyard");
        }

        #[test]
        fn replacement_body() {
            competing(Field::Body, "Garden", "Gable");
        }

        #[test]
        fn a_reused_detail_key_cannot_replay_the_first_document() {
            let mut p = Pair::open(true);
            let host = p.app.host().unwrap();
            let ty = p
                .app
                .view(Level::Root)
                .unwrap()
                .borrow()
                .bound_field_target(&p.title)
                .unwrap()
                .ty;
            let a = host.runtime().create(&ty).unwrap();
            let b = host.runtime().create(&ty).unwrap();
            let original = host.runtime().read(&a, "title").unwrap();
            let mut key = None;
            for (target, text) in [(&a, "First draft"), (&b, "Second title")] {
                let resource = tilolang_tilo::instance::wire::resource(target);
                p.pane.tell(ToApp::Open {
                    resource: resource.clone(),
                });
                p.pane.flush();
                p.finish();
                assert_eq!(p.pane.detail_target(), Some(&resource));
                let tree = p.pane.detail_tree().unwrap();
                let title = format!("{}{}", wire::DETAIL, tree.of_kind("ui.TextInput")[0].key);
                if let Some(first) = &key {
                    assert_eq!(first, &title);
                    let offers = p.device.offers.get();
                    p.request_retry();
                    assert_eq!(p.device.offers.get(), offers);
                    assert!(
                        !matches!(p.pane.bound_value(&title), Some(Display::Text(s)) if s == "First draft")
                    );
                }
                if target == &a {
                    super::departure::settle_layout(&mut p);
                }
                p.device.refuse.set(target == &a);
                p.pane.act(UiEvent::Edit(title.clone(), text.into()));
                p.pane.flush();
                p.finish();
                p.device.refuse.set(false);
                assert!(matches!(p.pane.bound_value(&title), Some(Display::Text(s)) if s == text));
                if target == &a {
                    assert!(p.state().starts_with("Failed"));
                    p.pane.tell(ToApp::Back);
                    p.pane.flush();
                    p.finish();
                    assert_eq!(p.pane.detail_target(), Some(&resource));
                    super::departure::answer(&mut p, true);
                    assert!(p.pane.detail_target().is_none());
                    assert!(p.state().starts_with("Failed"), "{}", p.report());
                }
                key = Some(title);
            }
            host.store().moved();
            assert_eq!(host.runtime().read(&a, "title").unwrap(), original);
            assert_eq!(
                host.runtime().read(&b, "title").unwrap(),
                tilolang_runtime::Value::text("Second title")
            );
        }
    }

    mod departure {
        use super::*;

        pub(super) fn answer(p: &mut Pair, discard: bool) {
            choose(p, discard);
            p.pane.flush();
            p.finish();
        }

        // Writer publishes selection and change information on first layout.
        // Let those gestures run before the refusal and the decision about it.
        pub(super) fn settle_layout(p: &mut Pair) {
            let spare = AppWindow::new(Box::new(pair().0), Vec::new());
            let pane = std::mem::replace(&mut p.pane, spare);
            let mut driver =
                ui::headless::Driver::new(ui::State::new(), Box::new(pane), (960, 720));
            driver.relayout();
            std::mem::swap(&mut p.pane, window(&mut driver));
            p.pane.flush();
            p.finish();
        }

        fn choose(p: &mut Pair, discard: bool) {
            let spare = AppWindow::new(Box::new(pair().0), Vec::new());
            let pane = std::mem::replace(&mut p.pane, spare);
            let mut driver =
                ui::headless::Driver::new(ui::State::new(), Box::new(pane), (960, 720));
            driver.relayout();
            let button = driver
                .a11y_node_named("Discard local edits")
                .expect("discard offer");
            if discard {
                driver
                    .perform_a11y_action(button, &tilo_ui_base::a11y::Action::Activate)
                    .unwrap();
            } else {
                driver.key("Escape");
            }
            let window = driver
                .root_widget_mut()
                .as_any_mut()
                .unwrap()
                .downcast_mut::<AppWindow>()
                .unwrap();
            std::mem::swap(&mut p.pane, window);
        }

        #[derive(Clone, Copy)]
        enum Leave {
            Back,
            Switch,
            Close,
        }

        fn back_during_preedit(p: &mut Pair, ask: &impl Fn(&mut Pair)) {
            use ui::winit::event::{Ime, WindowEvent};
            let spare = AppWindow::new(Box::new(pair().0), Vec::new());
            let pane = std::mem::replace(&mut p.pane, spare);
            let mut driver =
                ui::headless::Driver::new(ui::State::new(), Box::new(pane), (960, 720));
            driver.relayout();
            driver.send(&WindowEvent::Ime(Ime::Preedit("é".into(), None)));
            std::mem::swap(&mut p.pane, window(&mut driver));
            ask(p);
            p.pane.flush();
            close_request(p);
            std::mem::swap(&mut p.pane, window(&mut driver));
            driver.relayout();
            assert!(driver.a11y_node_named("Discard local edits").is_none());
            driver.send(&WindowEvent::Ime(Ime::Preedit(String::new(), None)));
            std::mem::swap(&mut p.pane, window(&mut driver));
            p.pane.flush();
            p.finish();
            assert!(!ui::component_lifecycle::take_window_close_intent(
                &mut p.pane
            ));
        }

        fn unresolved(leave: Leave) {
            let mut p = Pair::open(true);
            let host = p.app.host().unwrap();
            let ty = p
                .app
                .view(Level::Root)
                .unwrap()
                .borrow()
                .bound_field_target(&p.title)
                .unwrap()
                .ty;
            let a = host.runtime().create(&ty).unwrap();
            let b = host.runtime().create(&ty).unwrap();
            let first = tilolang_tilo::instance::wire::resource(&a);
            let next = tilolang_tilo::instance::wire::resource(&b);
            p.pane.act(UiEvent::Open(first.clone()));
            p.pane.flush();
            p.finish();
            assert_eq!(p.pane.detail_target(), Some(&first));
            let tree = p.pane.detail_tree().unwrap();
            let key = format!("{}{}", wire::DETAIL, tree.of_kind("ui.TextInput")[0].key);
            p.device.refuse.set(true);
            p.pane
                .act(UiEvent::Edit(key.clone(), "Keep this title".into()));
            p.pane.flush();
            p.finish();
            p.device.refuse.set(false);
            assert!(p.state().starts_with("Failed"));
            let offers = p.device.offers.get();
            let opens = Rc::new(Cell::new(0_u32));
            let observed = opens.clone();
            p.pane.sign_presses(Box::new(move |press| {
                if press.contains_key("open") {
                    observed.set(observed.get().saturating_add(1));
                }
                None
            }));
            let ask = |p: &mut Pair| match leave {
                Leave::Back => {
                    let shell = p.pane.composed().unwrap();
                    assert!(shell.events.contains_key("back"));
                    p.pane
                        .act(UiEvent::Fire(shell.key.clone(), "back".into(), None, None));
                }
                Leave::Switch => p.pane.act(UiEvent::Open(next.clone())),
                Leave::Close => assert!(matches!(
                    ui::component_lifecycle::on_window_close_requested(&mut p.pane),
                    tilo_ui_base::widget::WindowCloseAdmission::Defer
                )),
            };
            if matches!(leave, Leave::Back) {
                back_during_preedit(&mut p, &ask);
                assert_eq!(p.pane.detail_target(), Some(&first));
            }
            ask(&mut p);
            p.pane.flush();
            p.finish();
            assert_eq!(p.device.offers.get(), offers);
            assert_eq!(p.pane.detail_target(), Some(&first));
            assert!(
                matches!(p.pane.bound_value(&key), Some(Display::Text(s)) if s == "Keep this title")
            );
            answer(&mut p, false);
            assert_eq!(p.pane.detail_target(), Some(&first));
            assert!(
                matches!(p.pane.bound_value(&key), Some(Display::Text(s)) if s == "Keep this title")
            );
            assert!(!ui::component_lifecycle::take_window_close_intent(
                &mut p.pane
            ));
            ask(&mut p);
            p.pane.flush();
            p.finish();
            assert_eq!(opens.get(), 0);
            if matches!(leave, Leave::Back) {
                close_request(&mut p);
            }
            answer(&mut p, true);
            assert_eq!(opens.get(), u32::from(matches!(leave, Leave::Switch)));
            match leave {
                Leave::Back => {
                    assert!(p.pane.detail_target().is_none());
                    assert!(!ui::component_lifecycle::take_window_close_intent(
                        &mut p.pane
                    ));
                }
                Leave::Switch => assert_eq!(p.pane.detail_target(), Some(&next)),
                Leave::Close => {
                    assert!(ui::component_lifecycle::take_window_close_intent(
                        &mut p.pane
                    ));
                    assert!(matches!(
                        ui::component_lifecycle::on_window_close_requested(&mut p.pane),
                        tilo_ui_base::widget::WindowCloseAdmission::Allow
                    ));
                    assert!(!ui::component_lifecycle::take_window_close_intent(
                        &mut p.pane
                    ));
                }
            }
            assert_eq!(p.device.offers.get(), offers);
        }

        #[test]
        fn saving_one_field_does_not_release_the_other() {
            let mut p = Pair::open(true);
            p.send_edit(Field::Title, "Ripe");
            p.send_edit(Field::Body, "Bloom");
            let key = p.title.clone();
            deliver(
                &mut p,
                vec![
                    ToUi::Save(SaveStatus::Saving),
                    ToUi::Bound {
                        level: Level::Root,
                        key,
                        value: Display::Text("Ripe".into()),
                        acked: 2,
                    },
                    ToUi::Save(SaveStatus::Saved),
                ],
            );
            close_request(&mut p);
            assert_ne!(p.state(), "Saved");
            assert_eq!(p.visible(Field::Body), "Bloom");
            p.finish();
            assert_eq!(p.device.record(), ("Ripe".into(), "Bloom".into()));
            assert!(!ui::component_lifecycle::take_window_close_intent(
                &mut p.pane
            ));
            assert!(matches!(
                ui::component_lifecycle::on_window_close_requested(&mut p.pane),
                tilo_ui_base::widget::WindowCloseAdmission::Allow
            ));
        }

        #[test]
        fn binding_precedes_persistence() {
            let mut p = Pair::open(true);
            p.send_edit(Field::Title, "Ripe");
            let key = p.title.clone();
            // Simulate the peer reporting its field before persistence.
            deliver(
                &mut p,
                vec![
                    ToUi::Save(SaveStatus::Saving),
                    ToUi::Bound {
                        level: Level::Root,
                        key,
                        value: Display::Text("Ripe".into()),
                        acked: 2,
                    },
                ],
            );
            close_request(&mut p);
            assert_eq!(p.device.record().0, "Orchard");
            p.finish();
            assert_eq!(p.device.record().0, "Ripe");
            assert_eq!(p.acked(Field::Title), 2);
            assert_eq!(p.state(), "Saving");
            close_request(&mut p);
            // Complete the simulated two-stage delivery only after device readback.
            deliver(&mut p, vec![ToUi::Save(SaveStatus::Saved)]);
            p.expect_saved(Field::Title, "Ripe", 2);
            for _ in 0..2 {
                assert!(matches!(
                    ui::component_lifecycle::on_window_close_requested(&mut p.pane),
                    tilo_ui_base::widget::WindowCloseAdmission::Allow
                ));
            }
        }

        fn deliver(p: &mut Pair, batch: Vec<ToUi>) {
            p.trace
                .delivery
                .replace(Some(wire::encode_batch(&batch).unwrap()));
            p.pane.receive();
        }

        #[test]
        fn earlier_save_does_not_release_a_later_field() {
            for (first, second) in [(Field::Title, Field::Body), (Field::Body, Field::Title)] {
                let mut p = Pair::open(true);
                settle_layout(&mut p);
                p.send_edit(first, "Ripe");
                p.app.update();
                let committed = p.device.record();
                assert_eq!(
                    committed,
                    if first == Field::Title {
                        ("Ripe".into(), "Garden".into())
                    } else {
                        ("Orchard".into(), "Ripe".into())
                    }
                );
                // The first reply is waiting on the link as the second edit leaves.
                p.send_edit(second, "Bloom");
                p.pane.receive();
                assert_eq!(p.acked(first), 2);
                assert_eq!(p.acked(second), 1);
                assert_ne!(p.state(), "Saved");
                close_request(&mut p);
                p.device.refuse.set(true);
                p.finish();
                assert_eq!(p.device.record(), committed);
                assert_eq!(p.visible(second), "Bloom");
                assert!(p.state().starts_with("Failed"));
                close_request(&mut p);
                answer(&mut p, false);
                p.device.refuse.set(false);
                p.request_retry();
                p.expect_saved(second, "Bloom", 2);
                assert_eq!(p.visible(first), "Ripe");
            }
        }

        #[test]
        fn queued_navigation_belongs_to_the_original_presentation() {
            let mut stale = Vec::new();
            for back in [false, true] {
                for replace_signer in [false, true] {
                    let mut p = Pair::open(true);
                    let target = p.pane.root_target().unwrap().clone();
                    p.pane.act(UiEvent::Open(target.clone()));
                    p.pane.flush();
                    p.finish();
                    let before = p.trace.sent.borrow().len();
                    let signed = Rc::new(Cell::new(false));
                    let seen = signed.clone();
                    if back {
                        let key = p.pane.composed().unwrap().key.clone();
                        p.pane.act(UiEvent::Fire(key, "back".into(), None, None));
                    } else {
                        p.pane.act(UiEvent::Open(target));
                    }
                    if replace_signer {
                        p.pane.sign_presses(Box::new(move |press| {
                            if press.contains_key("open") {
                                seen.set(true);
                            }
                            None
                        }));
                    } else {
                        deliver(&mut p, vec![ToUi::Close]);
                        assert!(p.pane.detail_target().is_none());
                    }
                    p.pane.flush();
                    if signed.get()
                        || p.trace
                            .sent
                            .borrow()
                            .iter()
                            .skip(before)
                            .any(|m| matches!(m, ToApp::Back | ToApp::Open { .. }))
                    {
                        stale.push((back, replace_signer));
                    }
                }
            }
            assert!(stale.is_empty(), "stale (back, signer): {stale:?}");
        }

        #[test]
        fn announced_view_and_replaced_signer() {
            let mut p = Pair::open(true);
            let target = p.pane.root_target().unwrap().clone();
            p.pane.act(UiEvent::Open(target.clone()));
            p.pane.flush();
            p.finish();
            let key = format!(
                "{}{}",
                wire::DETAIL,
                p.pane.detail_tree().unwrap().of_kind("ui.TextInput")[0].key
            );
            p.device.refuse.set(true);
            p.pane.act(UiEvent::Edit(key.clone(), "Keep".into()));
            p.pane.flush();
            p.finish();
            p.device.refuse.set(false);
            let plain = open_count(&p);
            p.pane.act(UiEvent::Open(target.clone()));
            p.pane.flush();
            p.finish();
            assert_eq!(open_count(&p), plain.checked_add(1).unwrap());
            assert!(matches!(p.pane.bound_value(&key), Some(Display::Text(s)) if s == "Keep"));
            let before = open_count(&p);
            let view = p
                .app
                .host()
                .unwrap()
                .runtime()
                .default_view(&target.ty)
                .unwrap();
            p.app
                .opens_aside(tilolang_tilo::effects::OpenEffect::OpenWith {
                    anchor: target.id.clone(),
                    view,
                });
            p.finish();
            assert!(
                p.trace.inbound.borrow().iter().any(|m| {
                    matches!(m, ToUi::Opened { target: shown, .. } if shown == &target)
                })
            );
            for _ in 0..2 {
                p.pane.act(UiEvent::Open(target.clone()));
                p.pane.flush();
            }
            choose(&mut p, true);
            p.pane.sign_presses(Box::new(|_| None));
            p.pane.flush();
            p.finish();
            assert_eq!(open_count(&p), before);
            assert!(matches!(p.pane.bound_value(&key), Some(Display::Text(s)) if s == "Keep"));
            p.pane.act(UiEvent::Open(target));
            p.pane.flush();
            answer(&mut p, true);
            assert_eq!(open_count(&p), before.checked_add(1).unwrap());
            assert!(matches!(p.pane.bound_value(&key), Some(Display::Text(s)) if s == "Orchard"));
        }

        fn open_count(p: &Pair) -> usize {
            p.trace
                .sent
                .borrow()
                .iter()
                .filter(|m| matches!(m, ToApp::Open { .. }))
                .count()
        }

        #[test]
        fn close_while_typing_waits_for_a_press() {
            use tilo_ui_base::widget::WindowCloseAdmission;
            use ui::component_lifecycle::on_window_close_requested;
            let (_app, far, writes) = super::super::window();
            let offered = writes.offered.get();
            let trace = Rc::new(Trace::default());
            let mut pane = AppWindow::new(Box::new(Client(far, trace.clone())), Vec::new());
            pane.receive();
            let tree = pane.root_tree().unwrap();
            let field = tree.of_kind("ui.TextInput")[0].key.clone();
            let button = tree.of_kind("ui.Button")[0].key.clone();
            assert!(matches!(
                on_window_close_requested(&mut pane),
                WindowCloseAdmission::Allow
            ));
            pane.act(UiEvent::Fire(button, "press".into(), None, None));
            pane.flush();
            pane.act(UiEvent::Edit(field.clone(), "Waiting".into()));
            pane.flush();
            assert!(matches!(pane.bound_value(&field), Some(Display::Text(s)) if s == "Waiting"));
            assert_eq!(writes.offered.get(), offered);
            assert!(
                !trace
                    .sent
                    .borrow()
                    .iter()
                    .any(|m| matches!(m, ToApp::Splice { .. }))
            );
            let mut driver =
                ui::headless::Driver::new(ui::State::new(), Box::new(pane), (960, 720));
            driver.relayout();
            assert!(matches!(
                on_window_close_requested(driver.root_widget_mut()),
                WindowCloseAdmission::Defer
            ));
            driver.relayout();
            assert!(driver.a11y_node_named("Discard local edits").is_some());
            driver.key("Escape");
            window(&mut driver).flush();
            driver.relayout();
            assert!(driver.a11y_node_named("Discard local edits").is_none());
            let value = window(&mut driver).bound_value(&field);
            assert!(matches!(value, Some(Display::Text(s)) if s == "Waiting"));
            assert!(matches!(
                on_window_close_requested(driver.root_widget_mut()),
                WindowCloseAdmission::Defer
            ));
            driver.relayout();
            let discard = driver.a11y_node_named("Discard local edits").unwrap();
            driver
                .perform_a11y_action(discard, &tilo_ui_base::a11y::Action::Activate)
                .unwrap();
            window(&mut driver).flush();
            let root = driver.root_widget_mut();
            assert!(ui::component_lifecycle::take_window_close_intent(root));
            assert!(matches!(
                on_window_close_requested(root),
                WindowCloseAdmission::Allow
            ));
            assert!(!ui::component_lifecycle::take_window_close_intent(root));
            assert!(matches!(
                on_window_close_requested(root),
                WindowCloseAdmission::Defer
            ));
            assert_eq!(writes.offered.get(), offered);
            assert!(
                !trace
                    .sent
                    .borrow()
                    .iter()
                    .any(|m| matches!(m, ToApp::Splice { .. }))
            );
        }

        #[test]
        fn back() {
            unresolved(Leave::Back);
        }

        #[test]
        fn switch() {
            unresolved(Leave::Switch);
        }

        #[test]
        fn close() {
            unresolved(Leave::Close);
        }

        fn close_request(p: &mut Pair) {
            assert!(matches!(
                ui::component_lifecycle::on_window_close_requested(&mut p.pane),
                tilo_ui_base::widget::WindowCloseAdmission::Defer
            ));
        }

        #[cfg(target_os = "linux")]
        #[test]
        fn cancel_and_retry_require_the_device_answer() {
            use crate::common::exchange_driver;
            let mut p = Pair::open(true);
            let pane =
                std::mem::replace(&mut p.pane, AppWindow::new(Box::new(pair().0), Vec::new()));
            let mut driver =
                ui::headless::Driver::new(ui::State::new(), Box::new(pane), (960, 720));
            exchange_driver(&mut p.app, &mut driver, 24);
            std::mem::swap(&mut p.pane, window(&mut driver));
            p.refused(Field::Body, false);
            close_request(&mut p);
            close_request(&mut p);
            std::mem::swap(&mut p.pane, window(&mut driver));
            driver.relayout();
            assert!(driver.a11y_node_named("Discard local edits").is_some());
            let cancel = driver.a11y_node_named("Cancel").unwrap();
            driver
                .perform_a11y_action(cancel, &tilo_ui_base::a11y::Action::Activate)
                .unwrap();
            exchange_driver(&mut p.app, &mut driver, 24);
            assert!(driver.a11y_node_named("Discard local edits").is_none());
            std::mem::swap(&mut p.pane, window(&mut driver));
            assert_eq!(p.visible(Field::Body), "Pear");
            assert_eq!(p.device.record().1, "Garden");
            p.request_retry();
            p.expect_saved(Field::Body, "Pear", 2);
            assert!(matches!(
                ui::component_lifecycle::on_window_close_requested(&mut p.pane),
                tilo_ui_base::widget::WindowCloseAdmission::Allow
            ));
        }

        #[test]
        fn interrupted_read_and_unanswered_write_are_not_resubmitted() {
            for read in [true, false] {
                let mut p = Pair::open(true);
                if read {
                    p.refused(Field::Title, true);
                } else {
                    p.device.lose_reply.set(true);
                    p.send_edit(Field::Title, "Orchard?");
                    p.finish();
                }
                let record = p.device.record();
                let offers = p.device.offers.get();
                close_request(&mut p);
                answer(&mut p, false);
                p.request_retry();
                assert_eq!(p.device.record(), record);
                assert_eq!(p.device.offers.get(), offers);
                assert_eq!(p.acked(Field::Title), 1);
                assert_eq!(
                    p.visible(Field::Title),
                    if read { "Pear" } else { "Orchard?" }
                );
                assert_ne!(p.state(), "Saved");
            }
        }

        #[test]
        fn another_gesture_retires_the_discard_of_two_pending_fields() {
            let mut p = Pair::open(true);
            p.refused(Field::Title, false);
            p.device.refuse.set(true);
            p.send_edit(Field::Body, "Peach");
            p.finish();
            assert!(p.state().starts_with("Failed"));
            assert_eq!(p.visible(Field::Body), "Peach");
            close_request(&mut p);
            choose(&mut p, true);
            p.device.refuse.set(true);
            p.send_edit(Field::Title, "Plum");
            p.finish();
            assert!(!ui::component_lifecycle::take_window_close_intent(
                &mut p.pane
            ));
            assert_eq!(p.visible(Field::Title), "Plum");
            assert_eq!(p.visible(Field::Body), "Peach");
            assert_eq!(p.device.record(), ("Orchard".into(), "Garden".into()));
            close_request(&mut p);
            answer(&mut p, false);
            assert_eq!(p.visible(Field::Body), "Peach");
            assert_eq!(p.visible(Field::Title), "Plum");
        }

        #[test]
        fn a_landing_acknowledgement_retires_the_old_question() {
            let mut p = Pair::open(true);
            p.send_edit(Field::Title, "Ripe");
            close_request(&mut p);
            p.finish();
            p.expect_saved(Field::Title, "Ripe", 2);
            assert!(!ui::component_lifecycle::take_window_close_intent(
                &mut p.pane
            ));
            assert!(matches!(
                ui::component_lifecycle::on_window_close_requested(&mut p.pane),
                tilo_ui_base::widget::WindowCloseAdmission::Allow
            ));
        }

        #[test]
        fn removal_while_asking_retires_the_original_editor() {
            let mut p = Pair::open(true);
            p.refused(Field::Body, false);
            let target = p
                .app
                .view(Level::Root)
                .unwrap()
                .borrow()
                .bound_field_target(&p.body)
                .unwrap();
            let original = p.device.record();
            close_request(&mut p);
            p.app.mark_resources_gone(&[target.id_string()], &[]);
            p.app.sync();
            p.finish();
            assert!(p.app.view(Level::Root).is_none());
            assert!(p.pane.bound_value(&p.body).is_none());
            assert!(!ui::component_lifecycle::take_window_close_intent(
                &mut p.pane
            ));
            assert_eq!(p.device.record(), original);
            let offers = p.device.offers.get();
            p.request_retry();
            assert_eq!(p.device.record(), original);
            assert_eq!(p.device.offers.get(), offers);
        }

        #[cfg(target_os = "linux")]
        #[test]
        fn keyboard_returns_to_the_refused_title() {
            use crate::common::exchange_driver;
            use ui::winit::event::{Ime, WindowEvent};
            let Pair {
                mut app,
                pane,
                device,
                title,
                ..
            } = Pair::open(true);
            let mut theme = tilo_ui_base::Theme::light();
            theme.reduce_motion = true;
            let mut driver = ui::headless::Driver::new_with_theme(
                ui::State::new(),
                Box::new(pane),
                (1280, 800),
                theme,
            );
            driver.send(&ui::winit::event::WindowEvent::Focused(true));
            driver.present_in_window_bar();
            driver.host_window_controls();
            exchange_driver(&mut app, &mut driver, 24);
            driver.click_named(&title).expect("visible bound title");
            exchange_driver(&mut app, &mut driver, 24);
            let focused = driver.focused().expect("keyboard in the title");
            let shown = |driver: &ui::headless::Driver| {
                driver
                    .a11y_focus()
                    .and_then(|(_, n)| n.value().map(str::to_owned))
            };
            assert_eq!(shown(&driver).as_deref(), Some("Orchard"));
            driver.send(&WindowEvent::Ime(Ime::Preedit("é".into(), None)));
            assert!(matches!(
                ui::component_lifecycle::on_window_close_requested(driver.root_widget_mut()),
                tilo_ui_base::widget::WindowCloseAdmission::Defer
            ));
            driver.send(&WindowEvent::Ime(Ime::Preedit(String::new(), None)));
            exchange_driver(&mut app, &mut driver, 24);
            assert_eq!(driver.focused(), Some(focused));
            assert_eq!(shown(&driver).as_deref(), Some("Orchard"));
            device.refuse.set(true);
            driver.key("End");
            driver.key("s");
            assert_eq!(shown(&driver).as_deref(), Some("Orchards"));
            exchange_driver(&mut app, &mut driver, 24);
            assert_eq!(device.record().0, "Orchard");
            assert_eq!(shown(&driver).as_deref(), Some("Orchards"));
            assert!(
                matches!(window(&mut driver).bound_value(&title), Some(Display::Text(s)) if s == "Orchards")
            );
            assert!(matches!(
                ui::component_lifecycle::on_window_close_requested(driver.root_widget_mut()),
                tilo_ui_base::widget::WindowCloseAdmission::Defer
            ));
            driver.relayout();
            assert!(driver.a11y_node_named("Discard local edits").is_some());
            driver.key("Escape");
            exchange_driver(&mut app, &mut driver, 24);
            assert!(driver.a11y_node_named("Discard local edits").is_none());
            assert_eq!(driver.focused(), Some(focused));
            assert_eq!(shown(&driver).as_deref(), Some("Orchards"));
            device.refuse.set(false);
            driver.key("End");
            driver.type_text("!");
            exchange_driver(&mut app, &mut driver, 24);
            assert_eq!(device.record(), ("Orchards!".into(), "Garden".into()));
        }

        fn window(driver: &mut ui::headless::Driver) -> &mut AppWindow {
            driver
                .root_widget_mut()
                .as_any_mut()
                .unwrap()
                .downcast_mut::<AppWindow>()
                .unwrap()
        }
    }
}

#[test]
fn task_entry_refusal_and_retry() {
    use tilolang_runtime::Value;
    for interrupted in [false, true] {
        let (mut instance, mut far, writes) = priority_window();
        let view = instance.view(Level::Root).unwrap();
        let key = instance
            .root_tree()
            .unwrap()
            .of_kind("ui.TextInput")
            .into_iter()
            .find(|n| n.props.get("entry") == Some(&Value::Bool(true)))
            .unwrap()
            .key
            .clone();
        let text = "Sort parcels";
        view.borrow_mut().edit(&key, &Value::text(text)).unwrap();
        instance.update();
        assert_eq!(view.borrow().bound_value(&key), Some(Value::text(text)));
        let count = |instance: &Instance| {
            let host = instance.host().unwrap();
            let Value::List(rows) = host
                .runtime()
                .read(&host.root_of(TASKS).unwrap(), "items")
                .unwrap()
            else {
                panic!("items")
            };
            rows.len()
        };
        assert_eq!(count(&instance), 0);
        let _ = told(&mut far);
        writes.refuse.set(!interrupted);
        writes.break_off.set(interrupted);
        tell(
            &mut instance,
            &mut far,
            ToApp::Fire {
                level: Level::Root,
                key: key.clone(),
                event: "submit".into(),
                value: Some(tilo_render_protocol::patch::Value::Text(text.into())),
                gesture: None,
            },
        );
        assert!(matches!(
            saves(&told(&mut far)).as_slice(),
            [SaveStatus::Saving, SaveStatus::Failed(_)]
        ));
        assert_eq!(count(&instance), 0);
        let draft = view.borrow().bound_value(&key);
        writes.refuse.set(false);
        writes.break_off.set(false);
        tell(&mut instance, &mut far, ToApp::SaveAgain);
        assert_eq!(
            saves(&told(&mut far)),
            [SaveStatus::Saving, SaveStatus::Saved]
        );
        assert_eq!(count(&instance), 1);
        assert_eq!(draft, Some(Value::text(text)));
    }
}
