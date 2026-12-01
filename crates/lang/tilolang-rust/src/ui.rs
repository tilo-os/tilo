//! A view of Tilo's own components, as a package's Rust draws one.
//!
//! A node is a toolkit component, named as tilolang names it (`ui.Text`, `ui.Button`,
//! `ui.Card`), with the props, events, parts and binding its description declares, or one of the
//! layouts a view writes (`stack`, `row`, `grid`, `scroll`, `spacer`, `divider`). Every component
//! of the toolkit's catalogue has a builder here ([`Button`], [`Toggle`], [`TextInput`], ...),
//! generated from that catalogue, so a prop, an event or a part it does not declare does not
//! compile. The window draws a node as it draws every view: themed, animated, accessible, in the
//! person's language.
//!
//! A control runs one of the package's actions ([`Run`], which `#[tilolang_rust::package]` writes
//! a builder of for each action, in the module's `run`), on the resources the view shows
//! ([`Viewed`]); one bound to a field of a resource ([`Viewed::bind`]) shows it and writes what
//! the person changes, as a tilolang control bound to the field does.

use std::marker::PhantomData;
use std::ops::Deref;

use serde_json::{Map as JsonMap, Value};

/// The builders of the toolkit's components, written from its catalogue as this crate is built.
#[allow(
    clippy::doc_markdown,
    clippy::too_many_lines,
    reason = "the catalogue's own docs, as the toolkit writes them"
)]
mod components {
    use super::{Bound, JsonMap, Moment, Node, Picture, Prop, Run, Viewed, Words};
    use serde_json::Value;

    tilolang_rust_macros::components!();
}

pub use components::*;

/// One node of a view and the nodes it holds.
#[derive(Clone, Debug, PartialEq)]
pub struct Node {
    kind: String,
    key: Option<String>,
    props: JsonMap<String, Value>,
    children: Vec<Node>,
    on: JsonMap<String, Value>,
    bind: Option<Value>,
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

impl Prop {
    /// The resource the view shows `viewed`, as a prop that presents it.
    fn place<T>(viewed: &Viewed<T>) -> Self {
        Self(serde_json::json!({ "place": viewed.place }))
    }
}

impl From<Moment> for Prop {
    fn from(moment: Moment) -> Self {
        Self(serde_json::json!({ "time": moment.0 }))
    }
}

impl From<Picture> for Prop {
    fn from(picture: Picture) -> Self {
        Self(serde_json::json!({ "picture": picture.0 }))
    }
}

impl From<Words> for Prop {
    fn from(words: Words) -> Self {
        match words {
            Words::Text(text) => Self(Value::from(text)),
            Words::Said(said) => {
                let args: JsonMap<String, Value> = said
                    .args
                    .into_iter()
                    .map(|(name, value)| (name, Value::from(value)))
                    .collect();
                Self(serde_json::json!({ "say": said.text, "args": args }))
            }
        }
    }
}

impl<T: Into<Self>> From<Vec<T>> for Prop {
    fn from(items: Vec<T>) -> Self {
        Self(Value::Array(
            items.into_iter().map(|item| item.into().0).collect(),
        ))
    }
}

impl Node {
    /// A node of `kind`: `ui.<Component>` or a layout.
    #[must_use]
    pub fn new(kind: impl Into<String>) -> Self {
        Self {
            kind: kind.into(),
            key: None,
            props: JsonMap::new(),
            children: Vec::new(),
            on: JsonMap::new(),
            bind: None,
        }
    }

    /// What tells this node from its siblings when the view is drawn again: give it to nodes of
    /// a list that changes, so each keeps its place, focus and motion.
    #[must_use]
    pub fn keyed(mut self, key: impl Into<String>) -> Self {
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
    pub fn child(mut self, child: impl Into<Self>) -> Self {
        self.children.push(child.into());
        self
    }

    /// Each of `children` is a node this one holds, in order.
    #[must_use]
    pub fn children<C: Into<Self>>(mut self, children: impl IntoIterator<Item = C>) -> Self {
        self.children.extend(children.into_iter().map(Into::into));
        self
    }

    /// The event `event` (`press`, `check`, `submit`) runs `run`.
    #[must_use]
    pub fn run(mut self, event: &str, run: &Run) -> Self {
        self.on.insert(event.to_owned(), run.to_value());
        self
    }

    /// The node shows the field `bound` and writes what the person changes to it.
    #[must_use]
    pub fn bind<V>(mut self, bound: &Bound<V>) -> Self {
        self.bind = Some(serde_json::json!({ "place": bound.place, "field": bound.field }));
        self
    }

    /// `child` is the next node this one holds in its part `part`, one its description declares.
    #[must_use]
    pub fn part(mut self, part: &str, child: impl Into<Self>) -> Self {
        let named = Value::from(part);
        match self
            .children
            .iter_mut()
            .find(|held| held.kind == "part" && held.props.get("name") == Some(&named))
        {
            Some(held) => held.children.push(child.into()),
            None => self
                .children
                .push(Self::new("part").prop("name", part).child(child)),
        }
        self
    }

    /// The node as the runtime reads it: `{kind, key, props, children, on}`.
    #[must_use]
    pub fn to_value(&self) -> Value {
        let mut node = JsonMap::new();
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
        if let Some(bind) = &self.bind {
            node.insert("bind".to_owned(), bind.clone());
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

/// What a prop of words shows: text as it is (a name, a count, what a resource holds), or words
/// the view says ([`say`]), which the person reads in their language.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Words {
    Text(String),
    Said(Say),
}

impl From<&str> for Words {
    fn from(text: &str) -> Self {
        Self::Text(text.to_owned())
    }
}

impl From<String> for Words {
    fn from(text: String) -> Self {
        Self::Text(text)
    }
}

impl From<Say> for Words {
    fn from(said: Say) -> Self {
        Self::Said(said)
    }
}

/// A moment, as a component shows one: the instant, as ISO 8601 text
/// (`2026-12-01T09:30:00Z`), or a time of day (`09:30`) where the component takes one. The
/// component says it the person's way.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Moment(String);

impl Moment {
    /// The moment `iso` names.
    #[must_use]
    pub fn at(iso: impl Into<String>) -> Self {
        Self(iso.into())
    }
}

/// A picture a component shows: where its bytes are read from (a content address, a
/// `data:` URL, an app's asset).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Picture(String);

impl Picture {
    /// The picture read from `src`.
    #[must_use]
    pub fn from_src(src: impl Into<String>) -> Self {
        Self(src.into())
    }
}

/// Words a view says, with what each `{name}` in them stands for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Say {
    text: &'static str,
    args: Vec<(String, String)>,
}

impl Say {
    /// `{name}` in the words stands for `value`.
    #[must_use]
    pub fn arg(mut self, name: &str, value: &impl ToString) -> Self {
        self.args.push((name.to_owned(), value.to_string()));
        self
    }
}

/// The words `text` (`"Add one"`, `"{count} left"`), which the person reads in their language.
///
/// They are the view's messages, as the literals of a tilolang view are: `#[view]` finds each
/// `say("...")` in the view's body, and `tilolang build` declares them, so the package's
/// catalogue holds them and a translation (`locales/<language>.ftl`) translates them. Text that is
/// no words — a name, a number, what a resource holds — is given as it is.
#[must_use]
pub const fn say(text: &'static str) -> Say {
    Say {
        text,
        args: Vec::new(),
    }
}

/// A resource the view shows, the `place`th it was handed, read as its type: what its fields
/// hold, and what its controls run actions on and are bound to.
#[derive(Clone, Debug, PartialEq)]
pub struct Viewed<T> {
    place: usize,
    value: T,
}

impl<T> Viewed<T> {
    #[doc(hidden)]
    pub const fn new(place: usize, value: T) -> Self {
        Self { place, value }
    }

    /// Which of the view's resources it is.
    #[must_use]
    pub const fn place(&self) -> usize {
        self.place
    }

    /// Its field `field`, for a control to show and change.
    #[must_use]
    pub const fn bind<V>(&self, field: Field<T, V>) -> Bound<V> {
        Bound {
            place: self.place,
            field: field.name,
            value: PhantomData,
        }
    }
}

impl<T> Deref for Viewed<T> {
    type Target = T;

    fn deref(&self) -> &T {
        &self.value
    }
}

/// A field of the resource type `T`, holding a `V`: what `#[resource]` declares as a constant of
/// the type for each field (`Tally::WORDS`).
pub struct Field<T, V> {
    name: &'static str,
    of: PhantomData<fn() -> (T, V)>,
}

impl<T, V> Field<T, V> {
    #[doc(hidden)]
    #[must_use]
    pub const fn new(name: &'static str) -> Self {
        Self {
            name,
            of: PhantomData,
        }
    }
}

impl<T, V> Clone for Field<T, V> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T, V> Copy for Field<T, V> {}

/// A field of one of the view's resources, holding a `V`, which a control is bound to.
#[derive(Debug, PartialEq, Eq)]
pub struct Bound<V> {
    place: usize,
    field: &'static str,
    value: PhantomData<fn() -> V>,
}

/// One of the package's actions with its arguments, as a control runs it: what the module's
/// `run::<action>(...)` builds.
#[derive(Clone, Debug, PartialEq)]
pub struct Run {
    action: &'static str,
    args: Vec<Value>,
}

impl Run {
    #[doc(hidden)]
    #[must_use]
    pub const fn new(action: &'static str) -> Self {
        Self {
            action,
            args: Vec::new(),
        }
    }

    #[doc(hidden)]
    #[must_use]
    pub fn place<T>(mut self, viewed: &Viewed<T>) -> Self {
        self.args.push(serde_json::json!({ "place": viewed.place }));
        self
    }

    #[doc(hidden)]
    #[must_use]
    pub fn value<V: crate::binding::Value>(mut self, arg: Arg<V>) -> Self {
        self.args.push(match arg {
            Arg::Value(value) => value.to_json(),
            Arg::Event => serde_json::json!({ "event": true }),
        });
        self
    }

    fn to_value(&self) -> Value {
        serde_json::json!({ "run": self.action, "args": self.args })
    }
}

/// An argument of an action a control runs: a value, or what the control's event carries
/// ([`event`]).
#[derive(Clone, Debug, PartialEq)]
pub enum Arg<V> {
    Value(V),
    Event,
}

impl<V> From<V> for Arg<V> {
    fn from(value: V) -> Self {
        Self::Value(value)
    }
}

/// What the control's event carries, as the argument it fills: the text a field submits, whether
/// a toggle is on now.
#[must_use]
pub const fn event<V>() -> Arg<V> {
    Arg::Event
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_node_reads_as_the_tree_the_runtime_builds() {
        struct Tally;
        const WORDS: Field<Tally, String> = Field::new("words");
        let t = Viewed::new(0, Tally);
        let board = stack()
            .child(Text::new("3").role(TextRole::Display).numeric(true))
            .child(
                Button::new(say("Add {n}").arg("n", &5))
                    .on_press(Run::new("add").place(&t).value(Arg::Value(5_i64)))
                    .keyed("add"),
            )
            .child(
                TextInput::new()
                    .bind(&t.bind(WORDS))
                    .on_submit(Run::new("rename").place(&t).value(event::<String>())),
            );
        assert_eq!(
            board.to_value(),
            serde_json::json!({
                "kind": "stack",
                "children": [
                    {"kind": "ui.Text", "props": {"value": "3", "role": "display", "numeric": true}},
                    {"kind": "ui.Button", "key": "add",
                     "props": {"label": {"say": "Add {n}", "args": {"n": "5"}}},
                     "on": {"press": {"run": "add", "args": [{"place": 0}, 5]}}},
                    {"kind": "ui.TextInput", "bind": {"place": 0, "field": "words"},
                     "on": {"submit": {"run": "rename", "args": [{"place": 0}, {"event": true}]}}},
                ],
            })
        );
    }

    /// A component that needs what only a view's resources, a moment, a picture or a chart's
    /// cases give is built as every other is, its values written as the runtime reads them.
    #[test]
    fn every_value_a_component_takes_is_written() {
        struct Card;
        let shown = Viewed::new(1, Card);
        let pie = PieChart::new([Slice::new(say("Rent"), 1200.0), Slice::new("Food", 400.0)]);
        assert_eq!(
            Node::from(pie).to_value()["props"]["slices"][0],
            serde_json::json!({
                "case": "slice", "of": "Slice",
                "fields": {"label": {"say": "Rent", "args": {}}, "value": 1200.0},
            })
        );
        let card = CardGridCard::new(&shown);
        assert_eq!(
            Node::from(card).to_value()["props"]["item"],
            serde_json::json!({ "place": 1 })
        );
        let countdown = Countdown::new(Moment::at("2026-12-24T18:00:00Z"));
        assert_eq!(
            Node::from(countdown).to_value()["props"]["at"],
            serde_json::json!({ "time": "2026-12-24T18:00:00Z" })
        );
        let viewer = ImageViewer::new(Picture::from_src("data:image/png;base64,"), "A tally");
        assert_eq!(
            Node::from(viewer).to_value()["props"]["image"],
            serde_json::json!({ "picture": "data:image/png;base64," })
        );
    }
}
