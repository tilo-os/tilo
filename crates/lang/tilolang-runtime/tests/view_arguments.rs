//! What a view hands a call: a record as a view's argument, a number a map keeps and gives back,
//! and an action whose files the person's own chooser fills.

#[cfg(test)]
mod cases {
    use crate::support::*;
    use tilolang_runtime::{InvokeOutcome, Runtime, Value};

    /// The package `source` compiled and its view `view` opened over its root, as a window does:
    /// whether the view ran.
    fn opens(source: &str, view: &str) -> Result<(), String> {
        let app = App::compile(source, &[]);
        let rt = Runtime::new(ResourceStore::in_memory(), TestAuthority::new()).expect("a runtime");
        app.load(&rt);
        let root = rt.create_root("T").expect("a root");
        rt.open_view(&me(), &app.view(view), vec![Value::resource(&root)])
            .map(|_| ())
            .map_err(|error| error.to_string())
    }

    tilo_test_env::scenario! {
        fn view_arguments_1;

        phase a_map_read_of_a_number_gives_the_number_back;
        // A map keeps a number the way the handle imports carry it, and a read gives the number
        // back: `??` on a read is the entry, or the fallback where the key holds none.
        {
            let source = r#"app so.tilo.t "T"

type T {
    n: Float
}

root T

default view t for T

fn store() -> Map<Float> {
    let m = Map<Float>()
    m.put("a", 1.5)
    m
}

fn entry() -> Float {
    let m = store()
    m.get("a") ?? 0.0
}

fn absent() -> Float {
    let m = store()
    m.get("b") ?? 2.5
}

view t(r: T) {
    ui.Text("{entry()} {absent()}")
}
"#;
            opens(source, "t").expect("a map's entries read as the values they hold");
        }

        phase a_view_takes_a_record_made_in_the_caller;
        // A view called with a record made in the caller hands the record on: its arguments travel
        // as the node's `arg.<name>` properties, which the runtime gives the view itself.
        {
            let source = r#"app so.tilo.t "T"

type T {
    n: Int
}

type Count {
    n: Int
}

root T

default view t for T

view t(r: T) {
    let c = Count(n: 2)
    shown(c)
}

view shown(c: Count) {
    ui.Text("{c.n}")
}
"#;
            opens(source, "t").expect("the record reaches the view it is passed to");
        }

        phase a_loop_hands_its_rows_a_record_from_around_it;
        // A loop passes a record from around it to its rows' view: a row is a view too, and the
        // record reaches it as the loop's `arg.<name>` property.
        {
            let source = r#"app so.tilo.t "T"

type T {
    things: Collection<Thing>
}

type Thing {
    n: Int
}

type Count {
    n: Int
}

root T

default view t for T

default view entry for Thing

view entry(t: Thing) {
    ui.Text("{t.n}")
}

view t(r: T) {
    let c = Count(n: 2)
    std.list(r.things) { (item, at) ->
        ui.ListItem(item: item, presence: at) {
            ui.Text("{item.n} of {c.n}")
        }
    }
}
"#;
            opens(source, "t").expect("the record reaches the rows' view");
        }

        phase an_action_whose_files_a_chooser_fills_takes_the_rest;
        // An action whose `List<File>` the person's chooser fills runs from a button with the other
        // arguments bound: the reference is the action's, and no call fills the files.
        {
            let source = r#"app so.tilo.t "T"

type T {
    n: Int
}

root T

default view t for T

action import_all(t: T, files: List<File>) (did: "imported pictures") {
}

view t(r: T) {
    ui.Button("Import") {
        on press: file.choose_folder(import_all(r), accept: ["image/png", "image/jpeg"])
    }
}
"#;
            opens(source, "t").expect("the chooser fills the files, and the button binds the rest");
        }

        phase a_control_in_a_nested_view_is_reached_through_the_view_that_calls_it;
        // A control in a view the tested view calls is reached through the view it is called
        // through: a test presses what the window shows, not only what one view declares.
        {
            let source = r#"app so.tilo.t "T"

type T {
    label: Text
}

root T

default view t for T

action set_label(t: T) {
    t.label = "pressed"
}

view t(r: T) {
    controls(r)
}

view controls(r: T) {
    ui.Button("Press") {
        on press: set_label(r)
    } as press
}
"#;
            let app = App::compile(source, &[]);
            let rt = Runtime::new(ResourceStore::in_memory(), TestAuthority::new()).expect("a runtime");
            app.load(&rt);
            let root = rt.create_root("T").expect("a root");
            let view = rt
                .open_view(&me(), &app.view("t"), vec![Value::resource(&root)])
                .expect("the view opens");
            let press = app.anchor("t", "press");
            assert!(view.tree().find(&press).is_some(), "{}", dump(view.tree()));
            assert!(matches!(
                view.press(&press).expect("the button runs"),
                InvokeOutcome::Done(_)
            ));
            assert_eq!(rt.read(&root, "label").unwrap(), Value::text("pressed"));
        }

        phase a_template_expanded_in_a_part_is_reached_through_the_view_that_shows_it;
        // A view expanded where it is called (a template, here one taking the window's state) is a
        // view of the app: its metadata names the anchors its body declares and the views it calls,
        // and the view that shows it names the template, so a test presses what a part draws.
        {
            let source = r#"app so.tilo.t "T"

type T {
    label: Text
}

root T

default view t for T

action press(t: T) {
    t.label = "pressed"
}

view t(r: T) {
    state open: Bool = true
    ui.NavShell(content_kind: .canvas, title: "T") {
        content: {
            stack(fill) {
                tools(r, open)
            }
        }
    }
}

view tools(r: T, open: State<Bool>) {
    ui.Button("Press", toggled: open) {
        on press: press(r)
    } as press
}
"#;
            let app = App::compile(source, &[]);
            let meta = app.meta();
            let t = meta.views.iter().find(|v| v.name == "t").expect("view t");
            let tools = meta
                .template_views
                .iter()
                .find(|v| v.name == "tools")
                .expect("the template's metadata");
            assert_eq!(
                t.calls,
                vec![tools.id.clone()],
                "the view names the template it expands, not a key of its call site"
            );
            assert_eq!(
                tools
                    .anchors
                    .iter()
                    .map(|a| a.name.as_str())
                    .collect::<Vec<_>>(),
                ["press"],
                "the template's metadata carries the anchors its body declares"
            );

            let rt = Runtime::new(ResourceStore::in_memory(), TestAuthority::new()).expect("a runtime");
            app.load(&rt);
            let root = rt.create_root("T").expect("a root");
            let view = rt
                .open_view(&me(), &app.view("t"), vec![Value::resource(&root)])
                .expect("the view opens");
            let press = app.anchor("t", "press");
            assert!(view.tree().find(&press).is_some(), "{}", dump(view.tree()));
            assert!(matches!(
                view.press(&press).expect("the button runs"),
                InvokeOutcome::Done(_)
            ));
            assert_eq!(rt.read(&root, "label").unwrap(), Value::text("pressed"));
        }
    }
}
