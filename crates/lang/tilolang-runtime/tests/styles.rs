//! A style is a view of the session's layout that any installed package declares
//! (`docs/designs/app-language/shell.md` §6). The shell's `style_shell` draws the person's chosen
//! style by `show(a, view: <style>)`, and the style is a view of a package other than the one
//! holding the layout type: `show` resolves it by the type its view takes, never by a list
//! in code. A style of the shell's own package is found by `views_of_type` as before; one of
//! another package is found here.

#[cfg(test)]
mod cases {
    use crate::support::*;
    use tilolang_runtime::{Meta, Runtime, ViewInstance};

    /// The session's layout type, as the shell's package declares it: the origin is what
    /// makes a view of it a style.
    const SESSION: &str = r#"{
        "app": "so.tilo.session",
        "types": [
            {"id": "Layout", "name": "Layout", "origin": "session.layout", "fields": [
                {"id": "Layout.places", "name": "places", "type": "Collection<LayoutPlace>"}
            ]},
            {"id": "LayoutPlace", "name": "LayoutPlace", "origin": "session.layout_place", "fields": [
                {"id": "LayoutPlace.key", "name": "key", "type": "Text"},
                {"id": "LayoutPlace.title", "name": "title", "type": "Text"}
            ]}
        ]
    }"#;

    /// The shell's package: it declares the layout type and one style of it of its own
    /// (`strips`), and the `style_shell` that draws the person's chosen style.
    const SHELL: &str = r#"app so.tilo.shell "Shell"

use so.tilo.session as session

type Layout (origin: session.layout) {
    places: Collection<LayoutPlace>
}

type LayoutPlace (origin: session.layout_place) {
    key: Text
    title: Text
}

root layout: Layout

default view style_shell for layout

/// The shipped strips style.
view strips(a: Layout) {
    stack {
        text("strips")
        for p in a.places {
            text(p.title)
        }
    }
}

/// What draws the shell: the style the person chose, by name. The `Viewing` record holds the
/// style as a package and a view (`me.styles:timeline`), and `show` finds it by that.
view style_shell(a: Layout) {
    show(a, view: "me.styles:timeline")
}

/// What a person's own style is drawn through, when its package is not loaded.
view unknown(a: Layout) {
    show(a, view: "me.styles:timeline")
}
"#;

    /// A person's own package, declaring a style of the shell's layout: a timeline of the
    /// places as cards. Its `ui.Card` never stands in the shell's own `strips`, so a tree with
    /// one proves the other package's view ran.
    const STYLE: &str = r#"app me.styles "My styles"

use so.tilo.shell as shell

/// My agents' work as a timeline.
view timeline(a: shell.Layout) {
    stack {
        text("timeline")
        for p in a.places {
            ui.Card(title: p.title) {
                text("a place")
            }
        }
    }
}
"#;

    fn session() -> Meta {
        meta(serde_json::from_str(SESSION).expect("the session's description"))
    }

    fn shell_app() -> App {
        App::compile(SHELL, &[session()])
    }

    fn style_app(shell: &App) -> App {
        App::compile(STYLE, &[session(), shell.meta().clone()])
    }

    /// The texts the tree draws, in order.
    fn drawn(view: &ViewInstance) -> Vec<String> {
        fn texts(node: &tilolang_runtime::UiNode, out: &mut Vec<String>) {
            if node.kind == "ui.Text"
                && let Some(tilolang_runtime::Value::Text(text)) = node.props.get("value")
            {
                out.push(text.clone());
            }
            for child in &node.children {
                texts(child, out);
            }
        }
        let mut out = Vec::new();
        texts(view.tree(), &mut out);
        out
    }

    use tilolang_runtime::Value;

    /// A style whose view traps when it runs: a division that is not a number, which the
    /// runtime refuses in the middle of the call (`shell.md` §6, "Nothing can lock a person
    /// out").
    const TRAPPING: &str = r#"app me.broken "A broken style"

use so.tilo.shell as shell

/// A style that fails.
view broken(a: shell.Layout) {
    let places = a.places.count()
    ui.Text("at {places / 0}")
}
"#;

    /// The same style after its package was fixed: a plain sentence, no trap.
    const WORKING: &str = r#"app me.broken "A working style"

use so.tilo.shell as shell

/// A style that works.
view broken(a: shell.Layout) {
    ui.Text("a working style")
}
"#;

    /// A shell whose `style_shell` names the style `view` of the package `app`.
    fn shell_naming(app: &str, view: &str) -> App {
        let source = format!(
            r#"app so.tilo.shell "Shell"

use so.tilo.session as session

type Layout (origin: session.layout) {{
    places: Collection<LayoutPlace>
}}

type LayoutPlace (origin: session.layout_place) {{
    key: Text
    title: Text
}}

root layout: Layout

default view style_shell for layout

/// The shipped strips style.
view strips(a: Layout) {{
    stack {{
        text("strips")
    }}
}}

/// What draws the shell: the style the person chose, by name.
view style_shell(a: Layout) {{
    show(a, view: "{app}:{view}")
}}
"#
        );
        App::compile(&source, &[session()])
    }

    /// The shell's `layout` root, made: what a style draws.
    fn layout_of(rt: &Runtime, shell: &App) -> tilolang_runtime::ResourceRef {
        let ty = shell
            .meta()
            .named_roots
            .iter()
            .find(|r| r.name == "layout")
            .map(|r| r.ty.clone())
            .expect("the shell declares its layout as a named root");
        rt.create_root(&ty).expect("the layout is made")
    }

    /// The shell a failed style shows: a failed state naming the view, drawn where the call
    /// stands, in place of a blank frame or an endless skeleton.
    fn failed_state(view: &ViewInstance) -> Option<String> {
        fn find(node: &tilolang_runtime::UiNode, out: &mut Option<String>) {
            if node.kind == "ui.EmptyState" {
                *out = Some(
                    node.props
                        .get("title")
                        .and_then(|t| match t {
                            tilolang_runtime::Value::Text(text) => Some(text.clone()),
                            _ => None,
                        })
                        .unwrap_or_default(),
                );
            }
            for child in &node.children {
                find(child, out);
            }
        }
        let mut out = None;
        find(view.tree(), &mut out);
        out
    }

    /// The prop `name` of the failed state the tree draws, as the runtime made it.
    fn failed_prop(view: &ViewInstance, name: &str) -> Option<tilolang_runtime::Value> {
        fn find(
            node: &tilolang_runtime::UiNode,
            name: &str,
            out: &mut Option<tilolang_runtime::Value>,
        ) {
            if node.kind == "ui.EmptyState" {
                *out = node.props.get(name).cloned();
            }
            for child in &node.children {
                find(child, name, out);
            }
        }
        let mut out = None;
        find(view.tree(), name, &mut out);
        out
    }

    /// What a failed view says under its title: why it could not be shown, which the person
    /// reads and a screen reader hears.
    fn failed_message(view: &ViewInstance) -> Option<String> {
        fn find(node: &tilolang_runtime::UiNode, out: &mut Option<String>) {
            if node.kind == "ui.EmptyState" {
                *out = node.props.get("message").and_then(|t| match t {
                    tilolang_runtime::Value::Text(text) => Some(text.clone()),
                    _ => None,
                });
            }
            for child in &node.children {
                find(child, out);
            }
        }
        let mut out = None;
        find(view.tree(), &mut out);
        out
    }
}
