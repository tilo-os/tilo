//! A view of Tilo's own components, as a package's Rust draws one.
//!
//! A node is a toolkit component, named as tilolang names it (`ui.Text`, `ui.Button`,
//! `ui.Card`), with the props and events its description declares, or one of the layouts a view
//! writes (`stack`, `row`, `grid`, `scroll`, `spacer`, `divider`). The runtime checks each against
//! the toolkit's catalogue and the window draws it as it draws every view: themed, animated,
//! accessible. A control's event runs one of the actions the tilolang view handed
//! `engine.view`, by the action's name.

use serde_json::{Map, Value};

/// One node of a view and the nodes it holds.
#[derive(Clone, Debug, PartialEq)]
pub struct Node {
    kind: String,
    key: Option<String>,
    props: Map<String, Value>,
    children: Vec<Node>,
    on: Map<String, Value>,
}

/// A value a prop takes: text (a choice is its case's name, such as `"title"`), a whole number,
/// a number or a flag.
#[derive(Clone, Debug, PartialEq)]
pub struct Prop(Value);

impl From<&str> for Prop {
    fn from(text: &str) -> Self {
        Self(Value::from(text))
    }
}

impl From<String> for Prop {
    fn from(text: String) -> Self {
        Self(Value::from(text))
    }
}

impl From<i64> for Prop {
    fn from(whole: i64) -> Self {
        Self(Value::from(whole))
    }
}

impl From<f64> for Prop {
    fn from(number: f64) -> Self {
        Self(Value::from(number))
    }
}

impl From<bool> for Prop {
    fn from(flag: bool) -> Self {
        Self(Value::from(flag))
    }
}

impl Node {
    /// A node of `kind`: `ui.<Component>` or a layout.
    #[must_use]
    pub fn new(kind: impl Into<String>) -> Self {
        Self {
            kind: kind.into(),
            key: None,
            props: Map::new(),
            children: Vec::new(),
            on: Map::new(),
        }
    }

    /// What tells this node from its siblings when the view is drawn again: give it to nodes of
    /// a list that changes, so each keeps its place, focus and motion.
    #[must_use]
    pub fn key(mut self, key: impl Into<String>) -> Self {
        self.key = Some(key.into());
        self
    }

    /// The prop `name` is `value`.
    #[must_use]
    pub fn prop(mut self, name: &str, value: impl Into<Prop>) -> Self {
        self.props.insert(name.to_owned(), value.into().0);
        self
    }

    /// `child` is the next node this one holds.
    #[must_use]
    pub fn child(mut self, child: Self) -> Self {
        self.children.push(child);
        self
    }

    /// Each of `children` is a node this one holds, in order.
    #[must_use]
    pub fn children(mut self, children: impl IntoIterator<Item = Self>) -> Self {
        self.children.extend(children);
        self
    }

    /// The event `event` (`press`, `activate`, `toggle`) runs the action `action`, one the view
    /// handed `engine.view`, named as the package declares it.
    #[must_use]
    pub fn on(mut self, event: &str, action: &str) -> Self {
        self.on.insert(event.to_owned(), Value::from(action));
        self
    }

    /// The node as the runtime reads it: `{kind, key, props, children, on}`.
    #[must_use]
    pub fn to_value(&self) -> Value {
        let mut node = Map::new();
        node.insert("kind".to_owned(), Value::from(self.kind.clone()));
        if let Some(key) = &self.key {
            node.insert("key".to_owned(), Value::from(key.clone()));
        }
        if !self.props.is_empty() {
            node.insert("props".to_owned(), Value::Object(self.props.clone()));
        }
        if !self.children.is_empty() {
            node.insert(
                "children".to_owned(),
                Value::Array(self.children.iter().map(Self::to_value).collect()),
            );
        }
        if !self.on.is_empty() {
            node.insert("on".to_owned(), Value::Object(self.on.clone()));
        }
        Value::Object(node)
    }

    /// [`Self::to_value`], as text.
    #[must_use]
    pub fn to_json(&self) -> String {
        self.to_value().to_string()
    }
}

/// A column of what it holds.
#[must_use]
pub fn stack() -> Node {
    Node::new("stack")
}

/// A row of what it holds.
#[must_use]
pub fn row() -> Node {
    Node::new("row")
}

/// A column that scrolls.
#[must_use]
pub fn scroll() -> Node {
    Node::new("scroll")
}

/// Space that takes what a row or a column has left.
#[must_use]
pub fn spacer() -> Node {
    Node::new("spacer")
}

/// A line between parts.
#[must_use]
pub fn divider() -> Node {
    Node::new("divider")
}

/// Text: `ui.Text` saying `value`.
#[must_use]
pub fn text(value: impl Into<String>) -> Node {
    Node::new("ui.Text").prop("value", value.into())
}

/// A button: `ui.Button` labelled `label`; give it `.on("press", action)`.
#[must_use]
pub fn button(label: impl Into<String>) -> Node {
    Node::new("ui.Button").prop("label", label.into())
}

/// A section titled `title`: `ui.Section`.
#[must_use]
pub fn section(title: impl Into<String>) -> Node {
    Node::new("ui.Section").prop("title", title.into())
}

/// A card titled `title`: `ui.Card`.
#[must_use]
pub fn card(title: impl Into<String>) -> Node {
    Node::new("ui.Card").prop("title", title.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_node_reads_as_the_tree_the_runtime_builds() {
        let board = stack()
            .child(text("3").prop("role", "title").prop("numeric", true))
            .child(button("Add one").on("press", "increment").key("add"));
        assert_eq!(
            board.to_value(),
            serde_json::json!({
                "kind": "stack",
                "children": [
                    {"kind": "ui.Text", "props": {"value": "3", "role": "title", "numeric": true}},
                    {"kind": "ui.Button", "key": "add", "props": {"label": "Add one"},
                     "on": {"press": "increment"}},
                ],
            })
        );
    }
}
