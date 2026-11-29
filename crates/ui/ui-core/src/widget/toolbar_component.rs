//! [`Toolbar`] and its parts as described components.

use tilo_ui_base::icons::Icon;
use tilo_ui_base::{
    component::Accepts, component::Component, component::Described, component::Event,
    component::PartItem, component::Source,
};
use tilo_ui_controls::widget::MenuItemProps;

use super::{Orientation, Toolbar, ToolbarItem};

/// A strip of commands: plain buttons in a row, groups split by hairlines, toggles that stand
/// lifted while on, and any control of the view's own (a clock, a field) standing among them.
/// However narrow the window, every command stays reachable: those that do not fit go to a More
/// menu at the end, the least important first.
#[derive(Component, Default)]
#[component(name = "Toolbar", role = "Toolbar")]
pub struct ToolbarProps {
    /// Its commands, separators, spacers and controls, in order.
    #[component(part(default))]
    pub items: Vec<ToolbarPart>,
    /// Stand the commands in a column rather than a row.
    pub vertical: bool,
}

/// One command of a toolbar: pressing it does one thing, or opens its menu.
#[derive(Component)]
#[component(name = "ToolbarButton", role = "Button", label = "label")]
pub struct ToolbarButtonProps {
    /// The command's stable key.
    #[component(key)]
    pub id: String,
    /// What it does, in a word or two. A command with a glyph shows only the glyph, the label
    /// naming it to assistive technology, in its tooltip and in the More menu, unless it is
    /// `labelled`.
    #[component(required, positional)]
    pub label: String,
    /// A glyph instead of the label.
    pub icon: Option<Icon>,
    /// A command with a glyph shows its label beside the glyph too, where the glyph alone does
    /// not say what it does (Previous, Next, Notes).
    pub labelled: bool,
    /// The plain key that presses it while its window has the keyboard, as the app declared it
    /// (`key: "Right"`): shown beside its label as the keyboard in use spells it, and beside its
    /// row in the More menu.
    #[component(data)]
    pub key: Option<String>,
    /// More plain keys that press it while its window has the keyboard (`keys: ["Space"]`), each
    /// answering as `key` does. None of them is shown.
    #[component(data)]
    pub keys: Vec<String>,
    /// A command that is on or off (bold, a panel shown), and whether it is on: on, it stands
    /// lifted, and it is a checked row in the More menu.
    pub toggled: Option<bool>,
    /// Whether it can be pressed now. A command with nothing to do never can.
    pub enabled: bool,
    /// Why it cannot be pressed now, where the label does not say (an action whose requirement
    /// does not hold): spoken as its description beside the name, shown on hover, and carried by
    /// its row in the More menu.
    pub description: Option<String>,
    /// A dot at its corner: something new behind it.
    pub dot: bool,
    /// How long it stays in the row where the window is narrow: higher stays longer, and of
    /// equal ones the last goes to the More menu first.
    pub priority: i64,
    /// It goes with the command before it (zoom out, zoom in): the two go to the More menu
    /// together, never one alone.
    pub joined: bool,
    /// The commands of a menu it opens instead of doing one thing: Sort, Insert, View.
    #[component(part)]
    pub menu: Vec<MenuItemProps>,
    /// It was pressed (a click, Enter or Space, the More menu, an assistive technology).
    #[component(event(press))]
    pub press: Event,
    /// One of its keys was pressed, carrying the key as the app declared it, for a command that
    /// does something different for each (a digit of the slide to go to). A command that hears
    /// this is not pressed by its keys.
    #[component(event(value = String))]
    pub shortcut: Event,
}

impl Default for ToolbarButtonProps {
    fn default() -> Self {
        Self {
            id: String::new(),
            label: String::new(),
            icon: None,
            labelled: false,
            key: None,
            keys: Vec::new(),
            toggled: None,
            enabled: true,
            description: None,
            dot: false,
            priority: 0,
            joined: false,
            menu: Vec::new(),
            press: Event::None,
            shortcut: Event::None,
        }
    }
}

/// A control of the view's own standing among a toolbar's commands: a clock, a field, a meter.
/// It keeps its own size and stays in the row however narrow the window; it never goes to the
/// More menu.
#[derive(Component, Default)]
#[component(name = "ToolbarItem", role = "Group")]
pub struct ToolbarItemProps {
    /// The control's stable key.
    #[component(key)]
    pub id: String,
    /// What it shows.
    #[component(part(default))]
    pub body: Option<tilo_ui_base::widget::Element>,
}

/// A hairline between groups of a toolbar's commands. It never stands at the start or the end
/// of what is shown.
#[derive(Component, Default)]
#[component(name = "ToolbarSeparator", role = "Separator")]
pub struct ToolbarSeparatorProps {}

/// The width left in a toolbar, between the commands before it and those after it, which it
/// pushes to the far end.
#[derive(Component, Default)]
#[component(name = "ToolbarSpacer", role = "Generic")]
pub struct ToolbarSpacerProps {}

/// One part of a toolbar: a command, a separator, a spacer or a control of the view's own.
pub enum ToolbarPart {
    Button(ToolbarButtonProps),
    Separator,
    Spacer,
    Item(ToolbarItemProps),
}

/// The parts a toolbar holds.
const TOOLBAR_PARTS: [&str; 4] = [
    "ToolbarButton",
    "ToolbarSeparator",
    "ToolbarSpacer",
    "ToolbarItem",
];

/// A toolbar's parts, in order: commands, separators and spacers.
impl PartItem for ToolbarPart {
    fn accepts() -> Accepts {
        Accepts::OneOf(
            TOOLBAR_PARTS
                .iter()
                .map(|name| (*name).to_owned())
                .collect(),
        )
    }

    fn read_all(source: &mut dyn Source, part: &str) -> Result<Vec<Self>, String> {
        let kinds = source.part_kinds(part);
        let mut parts = Vec::with_capacity(kinds.len());
        let mut index = 0usize;
        source.components(part, &mut |child| {
            let kind = kinds.get(index).cloned().flatten().unwrap_or_default();
            index = index.saturating_add(1);
            parts.push(match kind.as_str() {
                "ToolbarButton" => ToolbarPart::Button(
                    ToolbarButtonProps::from_source(child).map_err(|e| e.to_string())?,
                ),
                "ToolbarSeparator" => ToolbarPart::Separator,
                "ToolbarSpacer" => ToolbarPart::Spacer,
                "ToolbarItem" => ToolbarPart::Item(
                    ToolbarItemProps::from_source(child).map_err(|e| e.to_string())?,
                ),
                other => {
                    return Err(format!(
                        "holds `{other}`; a toolbar holds `ui.ToolbarButton`, \
                         `ui.ToolbarSeparator`, `ui.ToolbarSpacer` and `ui.ToolbarItem`"
                    ));
                }
            });
            Ok(())
        })?;
        Ok(parts)
    }
}

/// `bar` with the command of `props` at its end.
fn push_command(bar: Toolbar, props: ToolbarButtonProps) -> Toolbar {
    let ToolbarButtonProps {
        id: _,
        label,
        icon,
        labelled,
        key,
        keys: _,
        toggled,
        enabled,
        description,
        dot,
        priority,
        joined,
        menu,
        press,
        shortcut: _,
    } = props;
    let bar = if menu.is_empty() {
        let enabled = enabled && !press.is_none();
        let run: Box<dyn FnMut()> = match &press {
            Event::View(intent) => Box::new(intent.sender()),
            Event::None | Event::Action(_) => Box::new(|| {}),
        };
        let bar = match (icon, toggled) {
            (Some(icon), Some(on)) => bar.push_icon_toggle(icon, &label, on, run),
            (Some(icon), None) => bar.push_icon(icon, &label, run),
            (None, Some(on)) => bar.push_toggle(&label, on, run),
            (None, None) => bar.push_button(&label, run),
        };
        let bar = match press {
            Event::None | Event::View(_) => bar,
            Event::Action(binding) => bar.with_action(binding),
        };
        bar.with_enabled(enabled)
    } else {
        let items = menu.into_iter().map(MenuItemProps::into_item).collect();
        let mut bar = bar.push_menu(&label, items).with_enabled(enabled);
        if let Some(command) = bar.last_command() {
            command.icon = icon;
        }
        bar
    };
    let mut bar = match description.filter(|why| !why.trim().is_empty()) {
        Some(why) => bar.with_description(why),
        None => bar,
    };
    if let Some(command) = bar.last_command() {
        command.dot = dot;
        command.joined = joined;
        command.priority = i32::try_from(priority).unwrap_or(0);
        command.labelled = labelled;
        command.shortcut = shortcut_of(key.as_deref());
    }
    bar
}

/// The shortcut a command's declared key names; a key computed to nothing is none.
fn shortcut_of(key: Option<&str>) -> Option<tilo_ui_base::platform::Shortcut> {
    key.filter(|key| !key.trim().is_empty())
        .map(tilo_ui_base::platform::Shortcut::from)
}

/// The control of `props` a toolbar hosts: its view, or nothing drawn where it has none.
fn hosted(props: ToolbarItemProps) -> Box<dyn tilo_ui_base::widget::Widget> {
    props
        .body
        .unwrap_or_else(|| Box::new(tilo_ui_base::widget::Spacer::new()))
}

impl Described for Toolbar {
    type Props = ToolbarProps;

    fn from_props(_key: &str, props: ToolbarProps) -> Self {
        let orientation = if props.vertical {
            Orientation::Vertical
        } else {
            Orientation::Horizontal
        };
        props
            .items
            .into_iter()
            .fold(Self::new(orientation), |bar, part| match part {
                ToolbarPart::Button(command) => push_command(bar, command),
                ToolbarPart::Separator => bar.push_separator(),
                ToolbarPart::Spacer => bar.push_spacer(),
                ToolbarPart::Item(item) => bar.push_element(hosted(item)),
            })
    }

    /// The same commands take a new label, toggle, dot, enabled state or menu in place, so a
    /// toggle flipped by its own press stays where it is.
    fn set_props(&mut self, props: ToolbarProps) -> bool {
        let vertical = self.orientation == Orientation::Vertical;
        if props.vertical != vertical || props.items.len() != self.items.len() {
            return false;
        }
        let same_shape =
            props
                .items
                .iter()
                .zip(&self.items)
                .all(|(part, held)| match (part, held) {
                    (ToolbarPart::Button(props), ToolbarItem::Button(command)) => {
                        let is_toggle = props.toggled.is_some();
                        let was_toggle = command.active.is_some();
                        let has_menu = !props.menu.is_empty();
                        let had_menu = command.menu.is_some();
                        props.icon == command.icon
                            && is_toggle == was_toggle
                            && has_menu == had_menu
                            && i64::from(command.priority) == props.priority
                            && props.joined == command.joined
                            && props.labelled == command.labelled
                    }
                    (ToolbarPart::Separator, ToolbarItem::Separator)
                    | (ToolbarPart::Spacer, ToolbarItem::Spacer)
                    | (ToolbarPart::Item(_), ToolbarItem::Element(_)) => true,
                    _ => false,
                });
        if !same_shape {
            return false;
        }
        for (index, part) in props.items.into_iter().enumerate() {
            let command = match part {
                ToolbarPart::Button(command) => command,
                // The control the view hosts takes its view as it now draws it.
                ToolbarPart::Item(item) => {
                    self.set_element(index, hosted(item));
                    continue;
                }
                ToolbarPart::Separator | ToolbarPart::Spacer => continue,
            };
            self.set_shortcut(index, shortcut_of(command.key.as_deref()));
            let has_menu = !command.menu.is_empty();
            let enabled = command.enabled && (has_menu || !command.press.is_none());
            self.set_label(index, &command.label);
            if let Some(on) = command.toggled {
                self.set_active(index, on);
            }
            self.set_enabled(index, enabled);
            self.set_description(
                index,
                command.description.filter(|why| !why.trim().is_empty()),
            );
            self.set_dot(index, command.dot);
            if has_menu {
                let items = command
                    .menu
                    .into_iter()
                    .map(MenuItemProps::into_item)
                    .collect();
                self.set_menu(index, items);
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bold(on: bool) -> ToolbarProps {
        ToolbarProps {
            items: vec![ToolbarPart::Button(ToolbarButtonProps {
                id: "bold".into(),
                label: "Bold".into(),
                toggled: Some(on),
                press: Event::View(tilo_ui_base::component::Intent::new(
                    &tilo_ui_base::Intents::default(),
                    "bold",
                    "press",
                )),
                ..ToolbarButtonProps::default()
            })],
            vertical: false,
        }
    }

    #[test]
    fn a_toggle_flipped_by_its_press_is_taken_in_place() {
        let mut toolbar = Toolbar::from_props("format", bold(false));
        assert!(toolbar.set_props(bold(true)));
        assert_eq!(toolbar.command(0).and_then(|c| c.active), Some(true));
    }

    /// A command the person cannot press now says why, as a button does: assistive technology
    /// reads the reason beside the command's name, wherever the command stands.
    #[test]
    fn a_command_says_why_it_cannot_be_pressed() {
        let mut toolbar = Toolbar::from_props(
            "format",
            ToolbarProps {
                items: vec![ToolbarPart::Button(ToolbarButtonProps {
                    label: "Send".into(),
                    enabled: false,
                    description: Some("It goes to nobody yet".into()),
                    ..ToolbarButtonProps::default()
                })],
                vertical: false,
            },
        );
        // Lay it out in a wide row, so the command shows in it rather than in the More menu.
        let theme = tilo_ui_base::theme::Theme::dark();
        let mut text = tilo_ui_base::text_render::TextRenderer::new();
        toolbar.lay_out_in(
            vello::kurbo::Rect::new(0.0, 0.0, 400.0, 80.0),
            &mut text,
            &theme,
        );
        let node = tilo_ui_base::widget::Widget::accessibility(&toolbar).expect("a toolbar speaks");
        let command = node
            .children
            .iter()
            .find(|child| child.name.as_deref() == Some("Send"))
            .expect("the command is read");
        assert_eq!(
            command.description.as_deref(),
            Some("It goes to nobody yet")
        );
        assert!(command.state.disabled, "the command cannot be pressed");
    }
    /// The width the toolbar of `items` gives its command at `index`, laid out in a wide row.
    fn width_of(items: Vec<ToolbarPart>, index: usize) -> f64 {
        let mut toolbar = Toolbar::from_props(
            "bar",
            ToolbarProps {
                items,
                vertical: false,
            },
        );
        let theme = tilo_ui_base::theme::Theme::dark();
        let mut text = tilo_ui_base::text_render::TextRenderer::new();
        toolbar.lay_out_in(
            vello::kurbo::Rect::new(0.0, 0.0, 1200.0, 80.0),
            &mut text,
            &theme,
        );
        toolbar
            .item_rect(index)
            .expect("the command is shown")
            .width()
    }

    fn next(icon: Option<Icon>, labelled: bool, key: Option<&str>) -> ToolbarPart {
        ToolbarPart::Button(ToolbarButtonProps {
            label: "Next".into(),
            icon,
            labelled,
            key: key.map(str::to_owned),
            ..ToolbarButtonProps::default()
        })
    }

    /// A command shows the key that presses it beside its label, and a labelled one its label
    /// beside its glyph, so each takes the room that needs; the others keep their size.
    #[test]
    fn a_command_shows_its_label_and_the_key_that_presses_it() {
        let glyph = width_of(vec![next(Some(Icon::ChevronRight), false, None)], 0);
        let labelled = width_of(vec![next(Some(Icon::ChevronRight), true, None)], 0);
        let keyed = width_of(vec![next(Some(Icon::ChevronRight), true, Some("Right"))], 0);
        let plain = width_of(vec![next(None, false, None)], 0);
        assert!(
            labelled > glyph,
            "the label stands beside the glyph: {labelled} > {glyph}"
        );
        assert!(
            keyed > labelled,
            "the key stands beside the label: {keyed} > {labelled}"
        );
        assert!(
            labelled > plain,
            "the glyph leads the label: {labelled} > {plain}"
        );
    }

    /// A control of the view's own stands among the commands at its own size, and a new view of
    /// it is taken in place.
    #[test]
    fn a_toolbar_hosts_a_control_of_the_view_among_its_commands() {
        let clock = |text: &str| {
            ToolbarPart::Item(ToolbarItemProps {
                id: "clock".into(),
                body: Some(Box::new(tilo_ui_controls::widget::Text::new(text))),
            })
        };
        let items = |text: &str| {
            vec![
                next(None, false, None),
                clock(text),
                next(None, false, None),
            ]
        };
        assert!(
            width_of(items("0:35"), 1) > 0.0,
            "the clock stands in the row"
        );
        let mut toolbar = Toolbar::from_props(
            "bar",
            ToolbarProps {
                items: items("0:35"),
                vertical: false,
            },
        );
        assert!(
            toolbar.set_props(ToolbarProps {
                items: items("12:40"),
                vertical: false,
            }),
            "the toolbar takes the clock's new view in place"
        );
    }
}
