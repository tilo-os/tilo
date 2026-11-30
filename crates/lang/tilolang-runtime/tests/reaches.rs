//! What a view depends on when it reads a record that is not the one it stands on: a root the
//! package names (`root shell: Shell`), read through a function call or inside a `match`, and
//! changed from outside the view, here or by another connection. The view runs again and
//! patches, and a view whose `is_stale` says yes always has something to run. A record a view
//! builds (`DockItem(...)`) is a value of its type wherever it is handed.

#[cfg(test)]
mod cases {
    use crate::support::*;
    use tilolang_runtime::{ResourceRef, Runtime, Value};

    /// The shell's shape, as the shell's is: a root view on one root (`layout`) that reads
    /// another root (`shell`) through a function call and an `if`, choosing one of several
    /// views by it. The preset the person picks is a field of the shell's record.
    const SOURCE: &str = r#"app so.tilo.shell "Shell"

type Shell {
    preset: Preset = .strips
    tuned: Bool = false
    bar: Bool = true
}

enum Preset {
    strips
    frames
    spaces
    desktop
}

root shell: Shell

default view shell_settings for Shell

view shell_settings(s: Shell) {
    section("Shell") {
        text("a shell")
    }
}

type Layout {
    places: Int
}

root layout: Layout

default view style_shell for layout

fn is_traditional(s: Shell) -> Bool {
    return s.preset == .desktop and s.bar
}

action apply(s: Shell, to: Preset) {
    s.preset = to
    s.tuned = false
}

action set_bar(s: Shell, on: Bool) {
    s.bar = on
}

view style_shell(a: Layout) {
    stack {
        screen(a)
    }
}

view screen(a: Layout) {
    let v = shell
    if is_traditional(shell) {
        text("the desktop")
    } else if v.preset == .frames {
        text("the frames")
    } else if v.preset == .spaces {
        text("the spaces")
    } else {
        text("the strips")
    }
}

view shown(a: Layout) {
    let v = shell
    text(match v.preset {
        .frames => "the frames",
        .spaces => "the spaces",
        .desktop => "the desktop",
        .strips => "the strips",
    })
}

/// The shell's dock, in miniature: a view that builds its items (`DockItem(...)`, as the dock
/// builds one for an app running but never pinned) and hands each to another view's record
/// parameter, beside the field reads above.
type DockItem {
    key: Text
    title: Text
    pinned: Bool = true
}

fn pinned_item(i: Int) -> DockItem {
    return DockItem(key: "app{i}", title: "App {i}", pinned: true)
}

fn pinned_items() -> List<DockItem> {
    return [pinned_item(0), pinned_item(1)]
}

view dock_run(a: Layout) {
    stack {
        for item in pinned_items() {
            dock_tile(item)
        }
    }
}

view dock_tile(item: DockItem) {
    text(item.title)
}

/// Changes the item it is given: an action's record parameter is a resource it writes.
action unpin(item: DockItem) {
    item.pinned = false
}
"#;

    struct Shell {
        rt: Runtime,
        app: App,
        layout: ResourceRef,
    }

    impl Shell {
        fn new() -> Self {
            let app = App::compile(SOURCE, &[]);
            let rt = Runtime::new(ResourceStore::in_memory(), TestAuthority::new()).unwrap();
            app.load(&rt);
            let _shell = rt.create_root("Shell").unwrap();
            let layout = rt.create_root("Layout").unwrap();
            Self { rt, app, layout }
        }

        /// The person's shell record, as the package's named root, `root shell: Shell`.
        fn shell(&self) -> ResourceRef {
            let ty = self
                .app
                .compiled
                .meta
                .named_roots
                .iter()
                .find(|root| root.name == "shell")
                .map(|root| root.ty.clone())
                .expect("the package names its shell root");
            ResourceRef::root(format!("root-{ty}"), ty)
        }

        fn call(&self, action: &str, args: Vec<Value>) {
            let id = self.app.action(action);
            self.rt
                .invoke_action(&me(), (id.as_str(), args))
                .unwrap_or_else(|e| panic!("{action}: {e}"));
        }

        /// The case `variant` of the enum `ty`, as an action argument takes it.
        fn pick(&self, ty: &str, variant: &str) -> Value {
            let ids = &self.app.compiled.ids;
            let id = |name: &str| {
                ids.get(name)
                    .unwrap_or_else(|| panic!("no id {name}"))
                    .to_owned()
            };
            Value::Enum(tilolang_runtime::EnumValue {
                ty: id(ty),
                variant: id(&format!("{ty}.{variant}")),
                fields: std::collections::BTreeMap::new(),
            })
        }

        fn view(&self, name: &str) -> tilolang_runtime::ViewInstance {
            self.rt
                .open_view(
                    &me(),
                    &self.app.view(name),
                    vec![Value::resource(&self.layout)],
                )
                .unwrap_or_else(|e| panic!("{name}: {e}"))
        }
    }

    fn texts(view: &tilolang_runtime::ViewInstance) -> Vec<String> {
        of_kind(view.tree(), "ui.Text")
            .into_iter()
            .map(|t| text_prop(t, "value"))
            .collect()
    }
}
