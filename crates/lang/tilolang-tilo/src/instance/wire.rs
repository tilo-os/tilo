//! A view's tree as its window receives it, and the patches that bring the window's copy of it
//! to the view's tree now.
//!
//! The runtime's tree holds values the window cannot read (handles, the module that wrote a
//! binding) and lacks what the window needs and cannot look up (what the workspace calls a person,
//! what a bound field is called, an enum's cases). [`Convert`] makes the window's node of each
//! of the runtime's; [`diff`] the patches from the tree the window holds to the one it should.

use tilo_render_protocol::patch as wire;

/// The prop of a list row naming the field its title shows.
const EDITS: &str = "edits";

use crate::runtime::rich::{Reference, RichValue};
use crate::runtime::{Binding, NameHost, ResourceRef, UiNode, Value};
use tilo_render_protocol::patch::rich::{self as rich_wire, InlineView};

/// The kind of a node holding a component's named part.
pub const PART: &str = "part";

/// The prop of a `choice` node the window shows its cases from: `[name, label, icon]` each.
pub const CASES: &str = "cases";

/// A case of an enum as a control shows it: its name, what it says, and its icon's name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Case {
    pub name: String,
    pub label: String,
    pub icon: Option<String>,
}

/// The resource and the field an action toggles.
pub type Toggled = Option<(ResourceRef, String)>;

/// What an event runs: the resource the app publishes it on, the action as the app publishes it
/// there, and what tells it apart from another control of the same action (`approve` or
/// `decline`, for an answer to a question).
pub struct Invoked {
    pub resource: String,
    pub key: Option<String>,
    pub action: String,
    /// The call a press of the control makes, as JSON ([`super::press::call`]).
    pub press: Option<String>,
    /// The press fires the control's whole event, of which `action` is the first step.
    pub whole: bool,
}

/// What a conversion reads beside the tree.
pub struct Convert<'a> {
    pub names: &'a dyn NameHost,
    /// What the field or view state a binding edits is called.
    pub field_name: &'a dyn Fn(&Binding) -> String,
    /// The cases of the enum `id`.
    pub cases: &'a dyn Fn(&str) -> Vec<Case>,
    /// The resource and field the event `event` of the node `key` toggles, when it does.
    pub toggles: &'a dyn Fn(&str, &str) -> Toggled,
    /// What the event `event` of the node `key` runs, when it runs an action on a resource.
    pub invokes: &'a dyn Fn(&str, &str) -> Option<Invoked>,
    /// How a reference in rich text reads for the person reading.
    pub embeds: &'a dyn Fn(&Reference) -> InlineView,
    /// What a reference the text projects shows of its own content, one level deep: asked for
    /// the references the text projects, and no other.
    pub preview: &'a dyn Fn(&Reference) -> Option<Vec<rich_wire::Run>>,
    /// The catalogue's reference to a document, and how it reads for the person reading: what a
    /// component offered it as a link shows.
    pub link: &'a dyn Fn(&ResourceRef) -> (String, String),
    /// The kind of a document and the id its app publishes it under: what a control that edits or
    /// toggles a field of it names it by, as an action on it is named.
    pub published: &'a dyn Fn(&ResourceRef) -> Option<(String, String)>,
}

impl Convert<'_> {
    /// The window's node of `node`. A virtual list's rows are left out: the window reads them
    /// as the list shows them.
    #[must_use]
    pub fn node(&self, node: &UiNode) -> wire::Node {
        let virtual_list = wire::is_virtual_list(&node.kind);
        let mut props: std::collections::BTreeMap<String, wire::Value> = node
            .props
            .iter()
            .map(|(name, value)| (name.clone(), self.prop(&node.kind, name, value)))
            .collect();
        if node.kind == "choice"
            && let Some(Value::Text(id)) = node.props.get("enum")
        {
            let cases = (self.cases)(id)
                .into_iter()
                .map(|case| {
                    wire::Value::List(vec![
                        wire::Value::Text(case.name),
                        wire::Value::Text(case.label),
                        wire::Value::Opt(case.icon.map(|icon| Box::new(wire::Value::Text(icon)))),
                    ])
                })
                .collect();
            props.insert(CASES.to_owned(), wire::Value::List(cases));
        }
        // A list row's title that shows a field of a resource names that field as a field bound to
        // it is named: the resource's published id and the field's. A title read from a record
        // that is no resource (an item of a list a resource holds) names no field anyone edits,
        // so the row carries none.
        if let Some(Value::Tuple(shown)) = node.props.get(EDITS) {
            let address = match shown.as_slice() {
                [Value::Ref(of), Value::Text(field)] => (self.published)(&of.target)
                    .and_then(|(_, id)| tilo_actions::ActionAddress::checked(&id, field)),
                _ => None,
            };
            match address {
                Some(address) => {
                    props.insert(EDITS.to_owned(), wire::Value::Text(address.encode()))
                }
                None => props.remove(EDITS),
            };
        }
        props.remove(crate::runtime::view::BEGIN_BIND);
        wire::Node {
            kind: node.kind.clone(),
            key: node.key.clone(),
            props,
            binding: node.binding.as_ref().map(|binding| self.binding(binding)),
            events: node
                .events
                .keys()
                .map(|event| {
                    let toggles = (self.toggles)(&node.key, event)
                        .and_then(|(target, field)| Some(((self.published)(&target)?.1, field)));
                    let invokes =
                        (self.invokes)(&node.key, event).map(|invoked| wire::Invocation {
                            resource: invoked.resource,
                            key: invoked.key,
                            action: invoked.action,
                            press: invoked.press,
                            whole: invoked.whole,
                        });
                    (event.clone(), wire::Event { toggles, invokes })
                })
                .collect(),
            anchor: node.anchor.clone(),
            children: node
                .children
                .iter()
                .filter(|child| !virtual_list || child.kind == PART)
                .map(|child| self.node(child))
                .collect(),
        }
    }

    /// The window's value of the prop `name` of a node of the component `kind`: a document the
    /// component offers as a link is named as the catalogue names it and reads as it reads for
    /// the person now, which the view names by the document itself.
    fn prop(&self, kind: &str, name: &str, value: &Value) -> wire::Value {
        let ty = wire::description(kind)
            .and_then(|description| description.prop(name))
            .map(|prop| &prop.ty);
        match ty {
            Some(ty) => self.typed(value, ty),
            None => self.value(value),
        }
    }

    /// The window's value of `value` as a value of the prop's `ty`: a document as what names it
    /// and how it reads now, in a list too.
    fn typed(&self, value: &Value, ty: &wire::PropType) -> wire::Value {
        use wire::PropType as Type;
        match (ty, value) {
            (Type::Link, Value::Ref(reference)) => {
                let (reference, title) = (self.link)(&reference.target);
                wire::Value::Link { reference, title }
            }
            (Type::List(inner) | Type::Set(inner), Value::List(items)) => {
                wire::Value::List(items.iter().map(|item| self.typed(item, inner)).collect())
            }
            (Type::Option(inner), Value::Opt(Some(held))) => {
                wire::Value::Opt(Some(Box::new(self.typed(held, inner))))
            }
            // A prop of an option type holds the value itself when it has one: the checker sets
            // the prop only when the option is some, so the node carries the inner value. Read it
            // as that type, or the record `link_to` names never becomes the link it shows.
            (Type::Option(inner), held) => self.typed(held, inner),
            _ => self.value(value),
        }
    }

    /// The window's binding of `binding`.
    #[must_use]
    pub fn binding(&self, binding: &Binding) -> wire::Binding {
        let edits = binding
            .field()
            .and_then(|(target, field)| Some(((self.published)(target)?, field.clone())));
        wire::Binding {
            kind: edits.as_ref().map(|((kind, _), _)| kind.clone()),
            field: edits.map(|((_, id), field)| (id, field)),
            name: (self.field_name)(binding),
        }
    }

    /// The window's value of `value`.
    #[must_use]
    pub fn value(&self, value: &Value) -> wire::Value {
        match value {
            Value::Int(number) => wire::Value::Int(*number),
            Value::Float(number) => wire::Value::Float(*number),
            Value::Bool(flag) => wire::Value::Bool(*flag),
            Value::Text(text) => wire::Value::Text(text.clone()),
            Value::Rich(rich) => wire::Value::Rich(self.rich(rich)),
            Value::List(items) | Value::Tuple(items) => {
                wire::Value::List(items.iter().map(|item| self.value(item)).collect())
            }
            Value::Opt(held) => {
                wire::Value::Opt(held.as_deref().map(|held| Box::new(self.value(held))))
            }
            Value::Enum(case) if case.fields.is_empty() => wire::Value::Enum(case.variant.clone()),
            Value::Enum(case) => wire::Value::Case {
                case: case.variant.clone(),
                fields: case
                    .fields
                    .iter()
                    .map(|(field, held)| (field.clone(), self.value(held)))
                    .collect(),
            },
            Value::Ref(reference) => wire::Value::Ref(resource(&reference.target)),
            Value::Actor(who) => wire::Value::Actor(wire::Actor {
                id: who.clone(),
                // Unnamed reads as no name, which the control that shows it words itself.
                name: self.names.name(who).unwrap_or_default(),
                hue: self.names.hue(who),
                picture: self.names.picture(who),
            }),
            Value::Error(text) => wire::Value::Error(text.clone()),
            Value::Map(entries) => wire::Value::Map(
                entries
                    .iter()
                    .map(|(key, value)| (self.value(key), self.value(value)))
                    .collect(),
            ),
            Value::Offered(offered) => wire::Value::Action((**offered).clone()),
            Value::Picture(src) => wire::Value::Picture(wire::Picture { src: src.clone() }),
            Value::File(file) => wire::Value::File(wire::File {
                name: file.name.clone(),
                media: file.media.clone(),
                size: file.size,
                url: file.url(),
            }),
            // A view shows what a file says (`name`, `url` as a picture) rather than the value.
            Value::Unit
            | Value::Coll(_)
            | Value::Action(_)
            | Value::Node(_)
            | Value::Rec(_)
            | Value::Event
            | Value::EventPart(_)
            | Value::EventPress
            | Value::State { .. }
            | Value::Bytes(_)
            | Value::Response(_)
            | Value::Json(_)
            | Value::AtEvent { .. }
            | Value::Missing => wire::Value::Unit,
        }
    }
}

impl Convert<'_> {
    /// The window's rich text of `rich`: its paragraphs (a list's items after the list), and
    /// how each reference in it reads for the person reading.
    #[must_use]
    pub fn rich(&self, rich: &RichValue) -> rich_wire::RichText {
        fn push(block: &tilo_doc::snapshot::BlockView, out: &mut Vec<rich_wire::Block>) {
            let attr = |value: &tilo_doc::AttrVal| match value {
                tilo_doc::AttrVal::Int(number) => rich_wire::Attr::Int(*number),
                tilo_doc::AttrVal::Bool(flag) => rich_wire::Attr::Bool(*flag),
                tilo_doc::AttrVal::Str(text) => rich_wire::Attr::Text(text.clone()),
                tilo_doc::AttrVal::Float(number) => rich_wire::Attr::Float(*number),
            };
            out.push(rich_wire::Block {
                kind: block.kind.clone(),
                text: block.text.clone(),
                marks: block
                    .marks
                    .iter()
                    .map(|mark| rich_wire::Mark {
                        start: mark.start,
                        end: mark.end,
                        name: mark.name.clone(),
                        value: match &mark.value {
                            tilo_doc::document::MarkValue::Bool(flag) => {
                                rich_wire::Attr::Bool(*flag)
                            }
                            tilo_doc::document::MarkValue::Int(number) => {
                                rich_wire::Attr::Int(*number)
                            }
                            tilo_doc::document::MarkValue::Str(text) => {
                                rich_wire::Attr::Text(text.clone())
                            }
                        },
                    })
                    .collect(),
                attrs: block
                    .attrs
                    .iter()
                    .map(|(key, value)| (key.clone(), attr(value)))
                    .collect(),
            });
            for child in &block.children {
                push(child, out);
            }
        }
        let mut blocks = Vec::with_capacity(rich.blocks.len());
        for block in &rich.blocks {
            push(block, &mut blocks);
        }
        let projections = rich.projections();
        let embeds = rich
            .references()
            .iter()
            .map(|reference| rich_wire::Embed {
                reference: reference.mark_value(),
                view: (self.embeds)(reference),
                preview: projections
                    .contains(reference)
                    .then(|| (self.preview)(reference))
                    .flatten(),
            })
            .collect();
        let attr = |value: &tilo_doc::AttrVal| match value {
            tilo_doc::AttrVal::Int(number) => rich_wire::Attr::Int(*number),
            tilo_doc::AttrVal::Bool(flag) => rich_wire::Attr::Bool(*flag),
            tilo_doc::AttrVal::Str(text) => rich_wire::Attr::Text(text.clone()),
            tilo_doc::AttrVal::Float(number) => rich_wire::Attr::Float(*number),
        };
        let styles = rich
            .styles
            .iter()
            .flatten()
            .map(|(name, look)| {
                let look = look.iter().map(|(k, v)| (k.clone(), attr(v))).collect();
                (name.clone(), look)
            })
            .collect();
        rich_wire::RichText {
            blocks,
            embeds,
            styles,
        }
    }
}

/// The runtime's rich text of what a rich field in the window now holds: its paragraphs with
/// their marks and attributes. How the window read its references is the window's; the text
/// keeps only what each refers to.
#[must_use]
pub fn runtime_rich(rich: &rich_wire::RichText) -> RichValue {
    let attr = |value: &rich_wire::Attr| match value {
        rich_wire::Attr::Int(number) => tilo_doc::AttrVal::Int(*number),
        rich_wire::Attr::Bool(flag) => tilo_doc::AttrVal::Bool(*flag),
        rich_wire::Attr::Text(text) => tilo_doc::AttrVal::Str(text.clone()),
        rich_wire::Attr::Float(number) => tilo_doc::AttrVal::Float(*number),
    };
    let mark = |value: &rich_wire::Attr| match value {
        rich_wire::Attr::Bool(flag) => tilo_doc::document::MarkValue::Bool(*flag),
        rich_wire::Attr::Int(number) => tilo_doc::document::MarkValue::Int(*number),
        rich_wire::Attr::Text(text) => tilo_doc::document::MarkValue::Str(text.clone()),
        rich_wire::Attr::Float(number) => tilo_doc::document::MarkValue::Str(number.to_string()),
    };
    RichValue {
        // What a view wrote back is its words; the style table is the document's, and stays.
        styles: None,
        blocks: rich
            .blocks
            .iter()
            .map(|block| tilo_doc::snapshot::BlockView {
                id: String::new(),
                kind: block.kind.clone(),
                text: block.text.clone(),
                marks: block
                    .marks
                    .iter()
                    .map(|m| tilo_doc::document::MarkSpan {
                        start: m.start,
                        end: m.end,
                        name: m.name.clone(),
                        value: mark(&m.value),
                    })
                    .collect(),
                attrs: block
                    .attrs
                    .iter()
                    .map(|(key, value)| (key.clone(), attr(value)))
                    .collect(),
                children: Vec::new(),
            })
            .collect(),
    }
}

/// The window's reference to `target`.
#[must_use]
pub fn resource(target: &ResourceRef) -> wire::ResourceRef {
    wire::ResourceRef {
        id: target.id_string(),
        ty: target.ty.clone(),
    }
}

/// The runtime's reference to what the window named.
#[must_use]
pub fn runtime_resource(target: &wire::ResourceRef) -> Option<ResourceRef> {
    ResourceRef::parse_id(&target.id, target.ty.clone())
}

/// The runtime's value of what a window's event carries.
#[must_use]
pub fn runtime_value(value: &wire::Value) -> Option<Value> {
    Some(match value {
        wire::Value::Text(text) | wire::Value::Enum(text) => Value::Text(text.clone()),
        wire::Value::Int(number) => Value::Int(*number),
        wire::Value::Float(number) => Value::Float(*number),
        wire::Value::Bool(flag) => Value::Bool(*flag),
        // Keep a drag's publisher until the receiving runtime has a chance
        // to resolve it. Parsing as a local id here would discard the app.
        wire::Value::Ref(target)
            if target.ty.is_empty() && crate::publish::split_published(&target.id).is_some() =>
        {
            Value::resource(&ResourceRef::root(&target.id, ""))
        }
        wire::Value::Ref(target) => Value::resource(&runtime_resource(target)?),
        wire::Value::Actor(who) => Value::Actor(who.id.clone()),
        // A file a person handed the window: its name, its media type, its size and the hash its
        // bytes are kept at, as the device's content store answers them.
        wire::Value::File(file) => {
            Value::File(std::rc::Rc::new(tilolang_runtime::blob::FileValue::new(
                file.name.clone(),
                file.media.clone(),
                file.size,
                file.url
                    .strip_prefix(tilolang_runtime::blob::SCHEME)
                    .unwrap_or(&file.url)
                    .to_owned(),
            )))
        }
        // What a drop carries: the card and its place (where the place may be absent for top-level
        // drops, encoded as `Value::Opt`).
        wire::Value::List(items) => {
            Value::List(items.iter().map(runtime_value).collect::<Option<_>>()?)
        }
        wire::Value::Opt(inner) => Value::Opt(match inner {
            Some(inner) => Some(Box::new(runtime_value(inner)?)),
            None => None,
        }),
        wire::Value::Unit
        | wire::Value::Rich(_)
        | wire::Value::Error(_)
        | wire::Value::Map(_)
        | wire::Value::Action(_)
        | wire::Value::Picture(_)
        | wire::Value::Link { .. }
        | wire::Value::Case { .. } => {
            return None;
        }
    })
}

/// The patches that bring `old`, the tree the window holds, to `new`, appended to `out` (the
/// protocol's diff, shared with every app's views).
pub use tilo_render_protocol::patch::diff::{at, at_mut, diff, diff_at};

#[cfg(test)]
mod tests {
    use super::*;

    fn text(key: &str, value: &str) -> wire::Node {
        let mut node = wire::Node::empty("ui.Text", key);
        node.props
            .insert("value".to_owned(), wire::Value::text(value));
        node
    }

    fn stack(key: &str, children: Vec<wire::Node>) -> wire::Node {
        wire::Node {
            children,
            ..wire::Node::empty("stack", key)
        }
    }

    /// A person no workspace named.
    struct Names;

    impl crate::runtime::NameHost for Names {
        fn name(&self, _: &crate::runtime::Actor) -> Option<String> {
            Some(String::new())
        }
    }

    /// The converter over a workspace of nothing.
    fn converter<'a>(
        names: &'a Names,
        link: &'a dyn Fn(&crate::runtime::ResourceRef) -> (String, String),
    ) -> Convert<'a> {
        Convert {
            names,
            field_name: &|_| String::new(),
            cases: &|_| Vec::new(),
            toggles: &|_, _| None,
            invokes: &|_, _| None,
            embeds: &|_| rich_wire::InlineView::Elsewhere,
            preview: &|_| None,
            link,
            published: &|_| None,
        }
    }

    /// A prop of an option type holds its value itself when it has one: the checker sets the prop
    /// only when the option is some. The record there is read as the type the prop declares, so
    /// `link_to` reaches the window as the link it shows rather than as a bare reference the
    /// window refuses.
    #[test]
    fn an_optional_link_prop_holding_a_record_reaches_the_window_as_its_link() {
        let names = Names;
        let link = |_: &crate::runtime::ResourceRef| {
            ("tl.it.pages:the-page".to_owned(), "The page".to_owned())
        };
        let convert = converter(&names, &link);
        let mut node = crate::runtime::UiNode::empty("ui.BlockEditor", "editor");
        node.props.insert(
            "link_to".to_owned(),
            Value::Ref(crate::runtime::RefValue {
                target: std::rc::Rc::new(crate::runtime::ResourceRef {
                    doc: "root".to_owned(),
                    item: Some("the-page".to_owned()),
                    ty: "a-page".to_owned(),
                }),
                author: None,
            }),
        );
        assert_eq!(
            convert.node(&node).props.get("link_to"),
            Some(&wire::Value::Link {
                reference: "tl.it.pages:the-page".to_owned(),
                title: "The page".to_owned(),
            }),
            "the record the view named, read as the link the window shows"
        );
    }

    /// A document's named styles reach the window beside its paragraphs, so the editor draws a
    /// paragraph set in one with its look; what the window writes back leaves the table to the
    /// document.
    #[test]
    fn a_documents_styles_reach_the_window_and_are_never_written_back() {
        let names = Names;
        let link = |_: &crate::runtime::ResourceRef| (String::new(), String::new());
        let convert = converter(&names, &link);
        let rich = RichValue::from_text("aside")
            .style_set("Aside", "font", "serif")
            .expect("a face is a style's");
        let shown = convert.rich(&rich);
        assert_eq!(
            shown.styles.get("Aside").and_then(|look| look.get("font")),
            Some(&rich_wire::Attr::Text("serif".to_owned()))
        );
        assert_eq!(runtime_rich(&shown).styles, None);
    }

    /// `old` patched by the diff to `new` is `new`.
    fn round_trip(old: &wire::Node, new: &wire::Node) -> Vec<wire::Patch> {
        let mut patches = Vec::new();
        diff(old, new, &mut patches);
        let mut applied = old.clone();
        for patch in patches.clone() {
            patch.apply(&mut applied).expect("the diff's patches apply");
        }
        assert_eq!(&applied, new, "{patches:#?}");
        patches
    }

    tilo_test_env::scenario! {
        fn the_wire_diff_sends_a_tree_by_key;

        phase the_diff_brings_the_windows_tree_to_the_views_by_key;
        {
            let old = stack(
                "s",
                vec![
                    text("a", "a"),
                    text("b", "b"),
                    stack("c", vec![text("c1", "1")]),
                ],
            );
            let new = stack(
                "s",
                vec![
                    text("n", "n"),
                    stack("c", vec![text("c1", "2"), text("c2", "3")]),
                    text("a", "a"),
                ],
            );
            let patches = round_trip(&old, &new);
            assert!(
                !patches
                    .iter()
                    .any(|patch| matches!(patch, wire::Patch::SetRoot(_))),
                "a change by key, not the tree anew: {patches:#?}"
            );
            assert!(round_trip(&new, &new).is_empty(), "no change, no patch");
            // A child that changes kind under the same key is replaced.
            let swapped = stack("s", vec![wire::Node::empty("divider", "a")]);
            round_trip(&old, &swapped);
            // A root of another kind is the tree anew.
            let other = wire::Node::empty("page", "s");
            assert_eq!(
                round_trip(&old, &other),
                vec![wire::Patch::SetRoot(other.clone())]
            );
        }

        phase siblings_sharing_a_key_are_sent_whole;
        {
            let old = stack("s", vec![text("a", "1"), text("a", "2")]);
            let new = stack("s", vec![text("a", "3")]);
            assert_eq!(
                round_trip(&old, &new),
                vec![wire::Patch::SetRoot(new.clone())]
            );
        }
    }

    #[test]
    fn runtime_value_preserves_optional_drop_targets() {
        let moved = wire::ResourceRef {
            id: "notes:a".to_owned(),
            ty: "Note".to_owned(),
        };
        let target = wire::ResourceRef {
            id: "notes:b".to_owned(),
            ty: "Note".to_owned(),
        };
        let into_payload = wire::Value::List(vec![
            wire::Value::Ref(moved.clone()),
            wire::Value::Opt(Some(Box::new(wire::Value::Ref(target)))),
        ]);
        let Some(Value::List(parts)) = runtime_value(&into_payload) else {
            panic!("expected List for [moved, Some(target)]");
        };
        assert_eq!(parts.len(), 2);
        assert!(matches!(parts[0], Value::Ref(_)));
        assert!(matches!(parts[1], Value::Opt(Some(_))));

        let top_level_payload =
            wire::Value::List(vec![wire::Value::Ref(moved), wire::Value::Opt(None)]);
        let Some(Value::List(top_parts)) = runtime_value(&top_level_payload) else {
            panic!("expected List for [moved, None]");
        };
        assert_eq!(top_parts.len(), 2);
        assert!(matches!(top_parts[0], Value::Ref(_)));
        assert_eq!(top_parts[1], Value::Opt(None));
    }
}
