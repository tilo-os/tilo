//! [`ToggleGroup`] and [`ViewTabs`] as described components.

use tilo_ui_base::icons::Icon;
use tilo_ui_base::{
    component::Component, component::Described, component::Event, component::Value,
};
use tilo_ui_controls::widget::ControlSize;

use super::{Press, Segment, ToggleGroup};
use crate::widget::ViewTabs;

tilo_ui_base::part_type!(SegmentProps);

/// A small set of choices, one of which is made: an alignment, a density, a unit. The chosen one is
/// a thumb lifted off the track.
#[derive(Component)]
#[component(name = "ToggleGroup", role = "Group", label = "caption")]
pub struct ToggleGroupProps {
    /// The choices, in order.
    #[component(part(default))]
    pub options: Vec<SegmentProps>,
    /// Which choice is made, counted from 0: none until the person makes one.
    pub selected: Option<i64>,
    /// A label over the strip naming what it chooses between.
    pub caption: Option<String>,
    /// Its spoken name, for a strip its caption does not name.
    pub label: Option<String>,
    /// How large its segments are: `regular` unless said.
    pub size: ControlSize,
    /// Share the row's width equally instead of fitting each label.
    pub fill: bool,
    /// Whether it can be chosen from now.
    pub enabled: bool,
    /// A choice was made: carries the index of the chosen option, counted from 0.
    #[component(event(value = i64))]
    pub change: Event,
}

/// A choosable strip is enabled until something says otherwise, like the segments in it.
impl Default for ToggleGroupProps {
    fn default() -> Self {
        Self {
            options: Vec::new(),
            selected: None,
            caption: None,
            label: None,
            size: ControlSize::default(),
            fill: false,
            enabled: true,
            change: Event::default(),
        }
    }
}

/// One choice of a [`ToggleGroup`] or a [`ViewTabs`]: what it says, and how it shows.
#[derive(Clone, Component)]
#[component(name = "Segment", role = "RadioButton", label = "label")]
pub struct SegmentProps {
    /// What it says.
    #[component(required, positional)]
    pub label: String,
    /// What it shows when its full label does not fit its share: "Mon" for "Monday".
    pub short: Option<String>,
    /// A glyph: before the label on a tab ([`ViewTabs`]), and instead of it on
    /// any other strip, named by the label either way.
    pub icon: Option<Icon>,
    /// Its keyboard shortcut, named in its tooltip: "B", "Shift+R".
    pub hint: Option<String>,
    /// The key that chooses it while the strip's window has the keyboard, as the app declared it
    /// (`key: "Ctrl+1"`): the host answers it as a press on the choice.
    #[component(data)]
    pub key: Option<String>,
    /// Whether it can be chosen now.
    pub enabled: bool,
    /// Why it cannot be chosen now, where the label does not say (an action whose requirement
    /// does not hold): spoken as its description beside the name, and shown on hover.
    pub description: Option<String>,
    /// Whether it is the choice the strip shows as made: what a setting holds, where the strip's
    /// choices run their own actions and hold no index of their own. A [`ToggleGroup`]'s only:
    /// tabs say which shows with their `selected`.
    pub chosen: bool,
    /// It was pressed: what a choice runs when each choice is a setting's own action at its case.
    /// A strip whose choices say this one shows what they say and never chooses for them. A
    /// [`ToggleGroup`]'s only: tabs report the one chosen with their `change`.
    #[component(event(press))]
    pub press: Event,
}

impl Default for SegmentProps {
    fn default() -> Self {
        Self {
            label: String::new(),
            short: None,
            icon: None,
            hint: None,
            key: None,
            enabled: true,
            description: None,
            chosen: false,
            press: Event::default(),
        }
    }
}

impl From<SegmentProps> for Segment {
    fn from(props: SegmentProps) -> Self {
        let mut segment = match props.icon {
            Some(icon) => Segment::icon(icon, props.label),
            None => Segment::new(props.label),
        };
        if let Some(short) = props.short {
            segment = segment.short(short);
        }
        if let Some(hint) = props.hint {
            segment = segment.with_hint(hint);
        }
        if let Some(why) = props.description.filter(|why| !why.trim().is_empty()) {
            segment = segment.with_description(why);
        }
        segment.with_enabled(props.enabled)
    }
}

/// What a press on each choice runs, in order: a choice of its own where it has one, and nothing
/// where the strip answers with its index.
fn presses(options: &mut [SegmentProps]) -> Vec<Press> {
    options
        .iter_mut()
        .map(|option| Press::of(std::mem::take(&mut option.press)))
        .collect()
}

/// The choice a strip shows as made: the one it was given, or the one a choice says is the
/// setting's.
pub(crate) fn chosen_at(selected: Option<i64>, options: &[SegmentProps]) -> usize {
    selected
        .map(|index| place(index, options.len()))
        .or_else(|| options.iter().position(|option| option.chosen))
        .unwrap_or(crate::widget::toggle_group::NONE_CHOSEN)
}

/// Tabs that switch what a window's content shows: a request's Params, Headers and Body, a
/// container's Logs and Stats. Assistive technology meets them as a tab list whose chosen tab
/// is selected, not checked.
#[derive(Component)]
#[component(name = "ViewTabs", role = "TabBar", label = "label")]
pub struct ViewTabsProps {
    /// The tabs, in order.
    #[component(part(default))]
    pub tabs: Vec<SegmentProps>,
    /// Which tab shows, counted from 0: the owner's, which a press asks to change through
    /// `change` and never changes itself. The first unless said.
    pub selected: Option<i64>,
    /// Its spoken name for assistive technology.
    pub label: Option<String>,
    /// How large the tabs are: `regular` unless said.
    pub size: ControlSize,
    /// Share the row's width equally instead of fitting each label.
    pub fill: bool,
    /// Whether it can be chosen from now.
    pub enabled: bool,
    /// A person chose another tab: carries its index, counted from 0. The tabs' one report; a
    /// tab has no press of its own.
    #[component(event(value = i64))]
    pub change: Event,
}

/// Tabs are enabled until something says otherwise: a bar draws them to be chosen from.
impl Default for ViewTabsProps {
    fn default() -> Self {
        Self {
            tabs: Vec::new(),
            selected: None,
            label: None,
            size: ControlSize::default(),
            fill: false,
            enabled: true,
            change: Event::default(),
        }
    }
}

/// `index` as a choice among `count` options: the last one for an index past the end.
fn place(index: i64, count: usize) -> usize {
    usize::try_from(index.max(0))
        .unwrap_or_default()
        .min(count.saturating_sub(1))
}

/// A chosen index as the number an event carries.
fn carried(index: usize) -> Value {
    Value::Int(i64::try_from(index).unwrap_or(i64::MAX))
}

impl Described for ToggleGroup {
    type Props = ToggleGroupProps;

    fn from_props(key: &str, props: ToggleGroupProps) -> Self {
        let ToggleGroupProps {
            mut options,
            selected,
            caption,
            label,
            size,
            fill,
            enabled,
            change,
        } = props;
        let chosen = chosen_at(selected, &options);
        let presses = presses(&mut options);
        let segments: Vec<Segment> = options.into_iter().map(Segment::from).collect();
        let mut group = Self::new(segments, chosen);
        group.set_presses(presses);
        if let Some(caption) = caption {
            group = group.caption(caption);
        }
        if let Some(label) = label {
            group = group.with_accessible_name(label);
        }
        if size != ControlSize::default() {
            group = group.control_size(size);
        }
        if fill {
            group = group.fill();
        }
        if !change.is_none() {
            let reported = change;
            group = group.on_choose(key, move |index| reported.fire(Some(carried(index))));
        }
        group.with_enabled(enabled).with_id(key)
    }

    /// What is chosen changes in place; a strip of other choices is built again.
    fn set_props(&mut self, props: ToggleGroupProps) -> bool {
        if props.options.len() != self.count() {
            return false;
        }
        let ToggleGroupProps {
            mut options,
            selected,
            enabled,
            ..
        } = props;
        self.set_enabled(enabled);
        self.set_selected(chosen_at(selected, &options));
        self.set_presses(presses(&mut options));
        self.set_descriptions(
            options
                .iter()
                .map(|option| {
                    option
                        .description
                        .clone()
                        .filter(|why| !why.trim().is_empty())
                })
                .collect(),
        );
        true
    }
}

impl Described for ViewTabs {
    type Props = ViewTabsProps;

    fn from_props(key: &str, props: ViewTabsProps) -> Self {
        let ViewTabsProps {
            tabs,
            selected,
            label,
            size,
            fill,
            enabled,
            change,
        } = props;
        let segments: Vec<Segment> = tabs.into_iter().map(Segment::from).collect();
        let chosen = selected.map_or(0, |index| place(index, segments.len()));
        // The tab showing is the owner's: a press asks for another through `change`, and the
        // owner's `selected` coming back is what shows it, so the strip never shows a tab
        // whose page is not the one below it.
        let mut tabs = Self::new(segments, chosen).held();
        if let Some(label) = label {
            tabs = tabs.with_accessible_name(label);
        }
        tabs = tabs.control_size(size);
        if fill {
            tabs = tabs.fill();
        }
        if !change.is_none() {
            let reported = change;
            tabs = tabs.on_choose(key, move |index| reported.fire(Some(carried(index))));
        }
        tabs.with_enabled(enabled).with_id(key)
    }

    /// The tab showing changes in place; other tabs are built again.
    fn set_props(&mut self, props: ViewTabsProps) -> bool {
        if props.tabs.len() != self.count() {
            return false;
        }
        self.set_selected(props.selected.map_or(0, |index| place(index, self.count())));
        true
    }
}
