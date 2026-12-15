//! Keys and focus in the window's tree: the level a key addresses, the control a press lands
//! on, and the field that takes the typing a person starts.

use super::{DETAIL, Level, UiNode, Value, Widget};

pub(super) fn rect_of(widget: &dyn Widget, key: &str) -> Option<ui::kurbo::Rect> {
    if widget.test_id() == Some(key) {
        let rect = widget.get_rect();
        return (rect.width() > 0.0 && rect.height() > 0.0).then_some(rect);
    }
    widget
        .children()
        .into_iter()
        .find_map(|child| rect_of(child, key))
}

pub(super) fn level_of(key: &str) -> (Level, String) {
    match key.strip_prefix(DETAIL) {
        Some(own) => (Level::Detail, own.to_owned()),
        None => (Level::Root, key.to_owned()),
    }
}

pub(super) fn field_after_enter(tree: &UiNode, key: &str) -> Option<String> {
    fn in_order<'a>(node: &'a UiNode, out: &mut Vec<&'a UiNode>) {
        out.push(node);
        for child in &node.children {
            in_order(child, out);
        }
    }
    let takes_typing = |node: &UiNode| {
        node.binding.is_some()
            && crate::adapter::description_of(node).is_some_and(|description| {
                description.bindings.iter().any(|binding| {
                    matches!(
                        binding.ty,
                        tilo_ui_base::component::Type::Text
                            | tilo_ui_base::component::Type::RichText
                    )
                })
            })
    };
    let mut nodes = Vec::new();
    in_order(tree, &mut nodes);
    let at = nodes.iter().position(|node| node.key == key)?;
    let field = nodes.get(at)?;
    if !one_line(field) || field.events.contains_key("submit") {
        return None;
    }
    let level = level_of(key).0;
    nodes
        .get(at.saturating_add(1)..)?
        .iter()
        .find(|node| takes_typing(node) && level_of(&node.key).0 == level)
        .map(|node| node.key.clone())
}

pub(super) enum Press {
    Lead {
        field: String,
        select: bool,
    },
    Commit,
    /// Fire this event of this control, with the value it carries (the key pressed, for a
    /// control that hears which of its keys it was).
    Run(String, String, Option<Value>),
    /// Run the action at this address, as the palette runs it: by its address, with the resource the
    /// window shows as its target and no other argument.
    RunAction(tilo_actions::ActionAddress),
}

/// The node key and event to fire for the control that answers a press, matched the way the toolkit
/// matches every shortcut ([`tilo_ui_base::platform::Shortcut::same_press`]): one key, in one spelling, with
/// the modifiers it names, and a command modifier that is the platform's own. So an app's `key:
/// "Ctrl+Enter"` is Command+Enter on a Mac and `key: "e"` is the unshifted E on every layout (a
/// `Button`'s `press`, a `MenuItem`'s `choose`, as the action's `key:` reaches them through
/// `std.header`). `None` when no control declares it. The control `focused` — the one the keyboard
/// is in — is where the answer starts: the actions of the item the person is on lead, then those of
/// what it is in, out to the window's. With no control to start from, the content after the
/// overview's list leads (the resource the person selected), then the whole shell.
pub(super) fn shortcut_action_where(
    node: &UiNode,
    focused: Option<&str>,
    pressed: &tilo_ui_base::platform::Shortcut,
) -> Option<Answer> {
    if let Some(path) = focused.and_then(|key| path_to(node, key)) {
        // Out from the control the keyboard is in: what it declares itself, then what else is
        // beside the way on at each level (the item's own controls, the header of the page it is
        // on), then what the item is in.
        for (at, stands) in path.iter().enumerate().rev() {
            if let Some(found) = declared_action(stands, pressed) {
                return Some(found);
            }
            let on_the_way = path.get(at.saturating_add(1)).map(|next| next.key.as_str());
            for child in &stands.children {
                if Some(child.key.as_str()) == on_the_way {
                    continue;
                }
                if let Some(found) = declared_within(child, pressed) {
                    return Some(found);
                }
            }
        }
    }
    for child in crate::shell::part_children(node, "content") {
        if let Some(found) = declared_within(child, pressed) {
            return Some(found);
        }
    }
    declared_within(node, pressed)
}

/// The control that answers a key, the event it fires, and the value that event carries.
pub(super) type Answer = (String, String, Option<Value>);

fn declared_action(node: &UiNode, pressed: &tilo_ui_base::platform::Shortcut) -> Option<Answer> {
    // A control that cannot be pressed now does not answer its key either: a click on it does
    // nothing.
    let disabled = node.props.contains_key("enabled") && !crate::reconcile::flag(node, "enabled");
    if disabled {
        return None;
    }
    // A command the control offers is one registration whether the view wrote it out as a menu
    // item's node or handed the control the actions it offers: its key and the event that runs
    // it travel in the value, and the press fires that event either way, while the control
    // stands or its menu is closed.
    if let Some(event) = offered_event(node, pressed) {
        return Some((node.key.clone(), event, None));
    }
    if let Some(chosen) = tab_keyed(node, pressed) {
        return Some(chosen);
    }
    if !declares(node, pressed) {
        return None;
    }
    // A control that hears which of its keys was pressed (a digit of the number a person types)
    // takes the key as the app declared it. A row hears its own keys where it is selected, not
    // for the window.
    if node.events.contains_key("shortcut")
        && !crate::shell::row_like(&node.kind)
        && let Some(key) = declared_key(node, pressed)
    {
        return Some((
            node.key.clone(),
            "shortcut".to_owned(),
            Some(Value::Text(key)),
        ));
    }
    ["press", "choose"]
        .into_iter()
        .find(|event| node.events.contains_key(*event))
        .map(|event| (node.key.clone(), event.to_owned(), None))
}

/// The tab of tabs `node` whose key is `pressed`, chosen as a press on it chooses it: the tabs'
/// `change`, carrying its index. A tab has no press of its own; the tabs report the one picked.
fn tab_keyed(node: &UiNode, pressed: &tilo_ui_base::platform::Shortcut) -> Option<Answer> {
    if node.kind != crate::adapter::kind("ViewTabs") || !node.events.contains_key("change") {
        return None;
    }
    let index = node
        .children
        .iter()
        .filter(|tab| tab.kind == crate::adapter::kind("Segment"))
        .position(|tab| declares(tab, pressed))?;
    Some((
        node.key.clone(),
        "change".to_owned(),
        Some(Value::Int(i64::try_from(index).ok()?)),
    ))
}

/// The key `node` declares that `pressed` is, as the app spelled it.
fn declared_key(node: &UiNode, pressed: &tilo_ui_base::platform::Shortcut) -> Option<String> {
    let same = |key: &Value| match key {
        Value::Text(key)
            if tilo_ui_base::platform::Shortcut::from(key.as_str()).same_press(pressed) =>
        {
            Some(key.clone())
        }
        _ => None,
    };
    node.props
        .get("key")
        .and_then(same)
        .or_else(|| match node.props.get("keys") {
            Some(Value::List(keys)) => keys.iter().find_map(same),
            _ => None,
        })
}

/// The event of a command `node` offers whose key is `pressed`: a control given the actions it
/// offers (`ui.MenuButton(actions: actions(r))`, a bar's commands, a row's) declares each one's
/// key and the event choosing it fires in the value itself, as a menu item's node declares its
/// own in its props.
fn offered_event(node: &UiNode, pressed: &tilo_ui_base::platform::Shortcut) -> Option<String> {
    // A row's own commands answer while that row is selected, not for the window: the row the
    // list holds offers them through its item (`ui.ListItem`), and its keyboard answers there.
    if crate::shell::row_like(&node.kind) {
        return None;
    }
    node.props
        .values()
        .find_map(|value| offered_within(value, pressed))
}

/// The event of the command `value` holds whose key is `pressed`, in a value or in the list of
/// values a control offers.
fn offered_within(value: &Value, pressed: &tilo_ui_base::platform::Shortcut) -> Option<String> {
    match value {
        Value::Action(offered) => offered
            .key
            .as_deref()
            .filter(|key| tilo_ui_base::platform::Shortcut::from(*key).same_press(pressed))
            .map(|_| offered.event.clone()),
        Value::List(items) => items.iter().find_map(|item| offered_within(item, pressed)),
        Value::Opt(Some(inner)) => offered_within(inner, pressed),
        _ => None,
    }
}

fn declared_within(node: &UiNode, pressed: &tilo_ui_base::platform::Shortcut) -> Option<Answer> {
    declared_action(node, pressed).or_else(|| {
        node.children
            .iter()
            .find_map(|child| declared_within(child, pressed))
    })
}

fn declares(node: &UiNode, pressed: &tilo_ui_base::platform::Shortcut) -> bool {
    let one = matches!(
        node.props.get("key"),
        Some(Value::Text(key))
            if tilo_ui_base::platform::Shortcut::from(key.as_str()).same_press(pressed)
    );
    one || match node.props.get("keys") {
        Some(Value::List(keys)) => keys.iter().any(|key| match key {
            Value::Text(key) => {
                tilo_ui_base::platform::Shortcut::from(key.as_str()).same_press(pressed)
            }
            _ => false,
        }),
        _ => false,
    }
}

fn path_to<'a>(node: &'a UiNode, key: &str) -> Option<Vec<&'a UiNode>> {
    if node.key == key {
        return Some(vec![node]);
    }
    node.children.iter().find_map(|child| {
        let mut path = path_to(child, key)?;
        path.insert(0, node);
        Some(path)
    })
}

fn keyed_field(node: &UiNode, pressed: &tilo_ui_base::platform::Shortcut) -> bool {
    (node.kind == crate::adapter::kind("TextInput")
        || node.kind == crate::adapter::kind("RichInput"))
        && declares(node, pressed)
}

fn one_line(node: &UiNode) -> bool {
    node.kind == crate::adapter::kind("TextInput")
        && matches!(
            node.props.get("lines"),
            None | Some(Value::Unit | Value::Opt(None))
        )
}

/// Prefer the focused field when several declare the same key. A field can ask the shortcut
/// to select its text each time, leaving submission to Enter.
pub(super) fn field_press(
    node: &UiNode,
    focused: Option<&str>,
    pressed: &tilo_ui_base::platform::Shortcut,
) -> Option<Press> {
    let field = focused
        .and_then(|key| node_at(node, key))
        .filter(|field| keyed_field(field, pressed))
        .or_else(|| focus_field(node, pressed))?;
    let select = crate::reconcile::flag(field, "select_on_key");
    if !select
        && focused == Some(field.key.as_str())
        && one_line(field)
        && field.events.contains_key("submit")
    {
        return Some(Press::Commit);
    }
    Some(Press::Lead {
        field: field.key.clone(),
        select,
    })
}

pub(super) fn node_at<'a>(node: &'a UiNode, key: &str) -> Option<&'a UiNode> {
    if node.key == key {
        return Some(node);
    }
    node.children.iter().find_map(|child| node_at(child, key))
}

pub(super) fn takes_typing(widget: &dyn Widget) -> bool {
    (widget.is_focused() && widget.ime_content().is_some())
        || widget.children().into_iter().any(takes_typing)
}

/// Whether `event` is one of the editing chords a text field takes for its own text: select all,
/// copy, cut, paste, undo and redo. A field the keyboard is in answers these before any command a
/// view declares on the same chord, and the command answers such a key only where the field leaves
/// it.
pub(super) fn edits_text(
    event: &ui::winit::event::WindowEvent,
    modifiers: ui::winit::keyboard::ModifiersState,
) -> bool {
    use tilo_ui_base::platform::Shortcut;
    use ui::winit::event::{ElementState, KeyEvent, WindowEvent};
    let WindowEvent::KeyboardInput {
        event:
            KeyEvent {
                logical_key,
                state: ElementState::Pressed,
                ..
            },
        ..
    } = event
    else {
        return false;
    };
    let Some(pressed) = Shortcut::pressed(
        logical_key,
        modifiers,
        tilo_ui_base::platform::PlatformConventions::default(),
    ) else {
        return false;
    };
    [
        Shortcut::command("A"),
        Shortcut::command("C"),
        Shortcut::command("X"),
        Shortcut::command("V"),
        Shortcut::command("Z"),
        Shortcut::command("Z").shift(),
        Shortcut::command("Y"),
    ]
    .iter()
    .any(|editing| editing.same_press(&pressed))
}

/// The text field in `node`'s tree that declares the press `pressed`: the entry at
/// the end of a list, where the app's key puts the person instead of making an empty item. It
/// answers before any control: a header or bar button that names the same key leads the person to
/// the entry the app wrote for it.
pub(super) fn focus_field<'a>(
    node: &'a UiNode,
    pressed: &tilo_ui_base::platform::Shortcut,
) -> Option<&'a UiNode> {
    if keyed_field(node, pressed) {
        return Some(node);
    }
    node.children
        .iter()
        .find_map(|child| focus_field(child, pressed))
}

pub(super) fn shortcut_declared(
    node: &UiNode,
    key: &str,
) -> Option<tilo_ui_base::platform::Shortcut> {
    let control = node.kind == crate::adapter::kind("Button")
        || node.kind == crate::adapter::kind("ToolbarButton")
        || node.kind == crate::adapter::kind("MenuItem");
    if control
        && node.key == key
        && let Some(Value::Text(declared)) = node.props.get("key")
    {
        return Some(tilo_ui_base::platform::Shortcut::from(declared.as_str()));
    }
    node.children
        .iter()
        .find_map(|child| shortcut_declared(child, key))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A control that cannot be pressed now does not answer its key: a click on it does nothing.
    #[test]
    fn a_disabled_control_takes_no_key() {
        let mut button = UiNode::empty("ui.Button", "save");
        button.props.insert("key".to_owned(), Value::text("Ctrl+S"));
        button.events.insert(
            "press".to_owned(),
            tilo_render_protocol::patch::Event::default(),
        );
        let pressed = tilo_ui_base::platform::Shortcut::from("Ctrl+S");
        for off in [Value::Bool(false), Value::Int(0)] {
            button.props.insert("enabled".to_owned(), off);
            assert!(
                declared_action(&button, &pressed).is_none(),
                "a dimmed control does not answer its key"
            );
        }
        button.props.insert("enabled".to_owned(), Value::Bool(true));
        assert!(
            declared_action(&button, &pressed).is_some(),
            "an enabled control answers it"
        );
    }
    /// A tab's key chooses that tab as a press on it does: the tabs report its index.
    #[test]
    fn a_tabs_key_chooses_it_through_the_tabs() {
        let mut tabs = UiNode::empty("ui.ViewTabs", "modes");
        tabs.events.insert(
            "change".to_owned(),
            tilo_render_protocol::patch::Event::default(),
        );
        for (at, key) in ["Ctrl+1", "Ctrl+2"].into_iter().enumerate() {
            let mut tab = UiNode::empty("ui.Segment", &format!("modes.{at}"));
            tab.props.insert("key".to_owned(), Value::text(key));
            tabs.children.push(tab);
        }
        let answer = declared_within(&tabs, &tilo_ui_base::platform::Shortcut::from("Ctrl+2"));
        assert_eq!(
            answer,
            Some(("modes".to_owned(), "change".to_owned(), Some(Value::Int(1)))),
        );
    }

    /// A command that hears which of its keys was pressed (a digit of a slide's number) is told
    /// the key as the app declared it; one that does not is pressed by any of them.
    #[test]
    fn a_command_that_hears_its_keys_is_told_which_one() {
        let mut go = UiNode::empty("ui.ToolbarButton", "go");
        go.props.insert("key".to_owned(), Value::text("Enter"));
        go.props.insert(
            "keys".to_owned(),
            Value::List(vec![Value::text("1"), Value::text("2")]),
        );
        go.events.insert(
            "press".to_owned(),
            tilo_render_protocol::patch::Event::default(),
        );
        go.events.insert(
            "shortcut".to_owned(),
            tilo_render_protocol::patch::Event::default(),
        );
        let told = |go: &UiNode, key: &str| {
            declared_action(go, &tilo_ui_base::platform::Shortcut::from(key))
                .map(|(_, event, value)| (event, value))
        };
        assert_eq!(
            told(&go, "2"),
            Some(("shortcut".to_owned(), Some(Value::text("2")))),
            "a digit is heard as itself"
        );
        assert_eq!(
            told(&go, "Enter"),
            Some(("shortcut".to_owned(), Some(Value::text("Enter")))),
            "its own key is heard as well"
        );
        assert_eq!(told(&go, "3"), None, "a key it does not declare is not its");
        go.events.remove("shortcut");
        assert_eq!(
            told(&go, "1"),
            Some(("press".to_owned(), None)),
            "without the event, any of its keys presses it"
        );
    }
}
