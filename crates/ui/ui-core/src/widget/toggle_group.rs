//! The segmented control: a strip of segments of which one is chosen, its choice a thumb
//! one surface step off the track. `multiple` gives the multi-select form and `Tabs` the
//! page tabs. Given less room than its choices need, a strip folds into a picker of the choice
//! it shows, its menu offering the rest (`toggle_group_fold`).

use crate::widget::toolbar::Orientation;
use std::cell::Cell;
use std::collections::HashMap;
use taffy::{Dimension, NodeId, Size, Style, TaffyTree};
use tilo_ui_base::num::f32_of_f64;
use tilo_ui_base::num::f64_of_usize;
use tilo_ui_base::{widget::AppModel, widget::ModelPath};
use tilo_ui_base::{widget::binding::BoxedBinding, widget::binding::Pulled};
use vello::Scene;
use vello::kurbo::{Affine, Line, Point, Rect, RoundedRect, Stroke};
use vello::peniko::Color;
use winit::event::{ElementState, KeyEvent, MouseButton, MouseScrollDelta, WindowEvent};
use winit::keyboard::{Key, NamedKey};

use crate::color_compat::ColorCompat;
use tilo_ui_base::icons::Icon;
use tilo_ui_base::theme::Theme;
use tilo_ui_base::tokens::TextRole;
use tilo_ui_base::tokens::colors::{NON_TEXT_MIN_CONTRAST, ON_FILL_MIN_CONTRAST};
use tilo_ui_base::{chrome::SelectionState, chrome::SelectionTier, chrome::selection_tier_on};
use tilo_ui_base::{text_render::TextRenderer, text_render::TextStyle};
#[path = "toggle_group_component.rs"]
mod component;
pub use component::{SegmentProps, ToggleGroupProps, ViewTabsProps};
use tilo_ui_base::{
    widget::ActionEmitter, widget::ControlBindingMetadata, widget::TaffyTreeExt, widget::Widget,
};
use tilo_ui_controls::widget::ControlSize;

#[path = "toggle_group_fold.rs"]
mod fold;
#[path = "toggle_group_layout.rs"]
mod layout;
use layout::{flow, packed, partition, partition_sized, shared, stack, tab_fit};

/// No segment chosen, as [`ToggleGroup::selected`] says it ([`ToggleGroup::selection`]
/// says it as `None`).
pub const NONE_CHOSEN: usize = usize::MAX;

/// What a press on one choice runs, where the choices are a setting's own actions at its cases
/// rather than one report of the strip's index: the action the person's app published, queued the
/// way every control's action is, or the view's own intent.
#[derive(Default)]
pub enum Press {
    /// Nothing: the strip reports the press as the index it chose.
    #[default]
    Nothing,
    /// An action the app published, invoked through the API.
    Action(ActionEmitter<()>),
    /// The view's own handler, and the action it named where the window could not bind one of its
    /// own for it (the call gives the action arguments): the segment is that action's place. Last,
    /// what the host says the choice does ([`tilo_ui_base::component::Intent::identity`]).
    View(
        Box<dyn FnMut()>,
        Option<crate::tilo_actions::ActionAddress>,
        Option<String>,
    ),
}

impl Press {
    /// The press `event` runs.
    #[must_use]
    pub fn of(event: tilo_ui_base::component::Event) -> Self {
        match event {
            tilo_ui_base::component::Event::None => Self::Nothing,
            tilo_ui_base::component::Event::Action(binding) => {
                Self::Action(ActionEmitter::new(tilo_ui_controls::Bind::bound(binding)))
            }
            tilo_ui_base::component::Event::View(intent) => Self::View(
                Box::new(intent.sender()),
                intent.names().cloned(),
                intent.identity().map(str::to_owned),
            ),
        }
    }

    /// Run it.
    pub fn run(&mut self) {
        match self {
            Self::Nothing => {}
            Self::Action(emitter) => {
                if let Err(error) = emitter.emit(()) {
                    tracing::warn!(%error, "a chosen case's action refused its arguments");
                }
            }
            Self::View(handler, ..) => handler(),
        }
    }

    /// What the choice says it does, as the identity anyone presses it by
    /// ([`tilo_ui_base::component::Event::identity`]): its action, else what the host said of
    /// it, else the action the view named.
    #[must_use]
    pub fn said(&self) -> Option<String> {
        match self {
            Self::Nothing => None,
            Self::Action(emitter) => Some(emitter.binding().identity().encode()),
            Self::View(_, names, said) => said.clone().or_else(|| {
                names
                    .as_ref()
                    .map(crate::tilo_actions::ActionAddress::encode)
            }),
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct SegmentedTouchGroup<'a> {
    id: usize,
    rects: &'a [Rect],
    selected: usize,
    swipe: bool,
}

impl<'a> SegmentedTouchGroup<'a> {
    #[must_use]
    pub const fn new(id: usize, rects: &'a [Rect], selected: usize) -> Self {
        Self {
            id,
            rects,
            selected,
            swipe: true,
        }
    }

    // Vertical and multi-select strips accept taps, not mode swipes.
    #[must_use]
    pub const fn tap_only(mut self) -> Self {
        self.swipe = false;
        self
    }

    #[must_use]
    pub fn contains(self, point: Point) -> bool {
        self.rects.iter().any(|rect| rect.contains(point))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SegmentedTouchResult {
    Unhandled,
    Captured,
    Selected { group: usize, index: usize },
}

impl SegmentedTouchResult {
    #[must_use]
    pub fn handled(self) -> bool {
        self != Self::Unhandled
    }
}

#[derive(Clone, Copy, Debug)]
struct SegmentTouchStart {
    finger: u64,
    group: usize,
    point: Point,
    selected: usize,
    count: usize,
}

#[derive(Debug, Default)]
pub struct SegmentedTouch {
    contacts: std::collections::BTreeSet<u64>,
    start: Option<SegmentTouchStart>,
}

impl SegmentedTouch {
    #[must_use]
    pub fn is_active(&self) -> bool {
        !self.contacts.is_empty()
    }

    pub fn cancel(&mut self) {
        self.contacts.clear();
        self.start = None;
    }

    pub fn handle(
        &mut self,
        touch: &winit::event::Touch,
        scale_factor: f64,
        groups: &[SegmentedTouchGroup<'_>],
    ) -> SegmentedTouchResult {
        use winit::event::TouchPhase;
        let point = Point::new(
            touch.location.x / scale_factor,
            touch.location.y / scale_factor,
        );
        match touch.phase {
            TouchPhase::Started => {
                if self.is_active() {
                    self.contacts.insert(touch.id);
                    self.start = None;
                    return SegmentedTouchResult::Captured;
                }
                let Some(group) = groups.iter().find(|group| group.contains(point)) else {
                    return SegmentedTouchResult::Unhandled;
                };
                self.contacts.insert(touch.id);
                self.start = Some(SegmentTouchStart {
                    finger: touch.id,
                    group: group.id,
                    point,
                    selected: group.selected,
                    count: group.rects.len(),
                });
                SegmentedTouchResult::Captured
            }
            TouchPhase::Moved if self.contacts.contains(&touch.id) => {
                SegmentedTouchResult::Captured
            }
            TouchPhase::Cancelled if self.contacts.remove(&touch.id) => {
                self.start = None;
                SegmentedTouchResult::Captured
            }
            TouchPhase::Ended if self.contacts.remove(&touch.id) => {
                let start = self.start.take();
                let Some(start) =
                    start.filter(|start| start.finger == touch.id && !self.is_active())
                else {
                    return SegmentedTouchResult::Captured;
                };
                let Some(group) = groups.iter().find(|group| {
                    (group.id, group.selected, group.rects.len())
                        == (start.group, start.selected, start.count)
                }) else {
                    return SegmentedTouchResult::Captured;
                };
                let delta = point - start.point;
                let height = group
                    .rects
                    .iter()
                    .map(|rect| rect.height())
                    .fold(0.0, f64::max);
                let swipe = group
                    .swipe
                    .then(|| {
                        ToggleGroup::swipe_selection(
                            delta,
                            height,
                            group.selected,
                            group.rects.len(),
                        )
                    })
                    .flatten();
                let tap = (delta.hypot() <= tilo_ui_base::gesture::TouchGestureArena::TAP_SLOP)
                    .then(|| group.rects.iter().position(|rect| rect.contains(point)))
                    .flatten();
                swipe
                    .or(tap)
                    .map_or(SegmentedTouchResult::Captured, |index| {
                        SegmentedTouchResult::Selected {
                            group: group.id,
                            index,
                        }
                    })
            }
            _ => SegmentedTouchResult::Unhandled,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Segment {
    pub label: String,
    pub short: Option<String>,
    pub icon: Option<Icon>,
    pub hint: Option<String>,
    pub disabled: bool,
    /// Why it cannot be chosen now, where the label does not say (an action whose requirement
    /// does not hold): spoken as its description beside its name, and shown as its tooltip.
    pub description: Option<String>,
}

impl Segment {
    pub fn new(label: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            short: None,
            icon: None,
            hint: None,
            disabled: false,
            description: None,
        }
    }

    pub fn icon(icon: Icon, name: impl Into<String>) -> Self {
        Self {
            label: name.into(),
            short: None,
            icon: Some(icon),
            hint: None,
            disabled: false,
            description: None,
        }
    }

    #[must_use]
    pub fn with_enabled(mut self, enabled: bool) -> Self {
        self.disabled = !enabled;
        self
    }

    #[must_use]
    pub fn with_description(mut self, why: impl Into<String>) -> Self {
        self.description = Some(why.into());
        self
    }

    #[must_use]
    pub fn with_icon(mut self, icon: Icon) -> Self {
        self.icon = Some(icon);
        self
    }

    #[must_use]
    pub fn with_hint(mut self, hint: impl Into<String>) -> Self {
        self.hint = Some(hint.into());
        self
    }

    fn tooltip(&self) -> String {
        if let Some(why) = self
            .description
            .as_deref()
            .filter(|why| !why.trim().is_empty())
        {
            return why.to_owned();
        }
        match &self.hint {
            Some(hint) => format!("{}  {hint}", self.label),
            None => self.label.clone(),
        }
    }

    #[must_use]
    pub fn short(mut self, label: impl Into<String>) -> Self {
        self.short = Some(label.into());
        self
    }
}

struct Choice {
    pull: Box<dyn FnMut() -> Option<usize>>,
    push: Box<dyn FnMut(usize)>,
}

struct Chosen {
    pull: Box<dyn FnMut() -> Option<Vec<bool>>>,
    push: Box<dyn FnMut(&[bool])>,
}

type ChangeCallback = Box<dyn FnMut(usize)>;

#[allow(
    clippy::struct_excessive_bools,
    reason = "independent cached interaction/layout flags are orthogonal states, not one state machine"
)]
pub struct ToggleGroup {
    id: Option<String>,
    segments: Vec<Segment>,
    selected: usize,
    chosen: Option<Vec<bool>>,
    /// What a press on each segment runs, where a choice is a setting's own action at its case
    /// rather than the strip's index: the strip then shows the case the setting holds and never
    /// chooses one itself.
    presses: Vec<Press>,
    cursor: usize,
    /// What a person's selection, by pointer, key or screen reader, runs.
    viewed: Option<ChangeCallback>,
    /// Whether what is chosen is its owner's to say: a person's choice is reported and shown
    /// only once the owner gives it back ([`Self::held`]).
    held: bool,
    action: Option<ActionEmitter<usize>>,
    chosen_action: Option<ActionEmitter<Vec<usize>>>,
    chosen_state: Option<Chosen>,
    binding: Option<BoxedBinding<usize>>,
    segment_rects: Vec<Rect>,
    outer: Rect,
    rect: Rect,
    caption: Option<String>,
    caption_height: f64,
    accessible_name: Option<String>,
    name_resolved: bool,
    enabled: bool,
    last_cursor: Cell<Point>,
    hovered: Option<usize>,
    painted: tilo_ui_base::widget::CachedPaint,
    cache_dirty: bool,
    last_selected: usize,
    is_focused: bool,
    last_focused: bool,
    last_hovered: Option<usize>,
    drawn_palette: Option<[Color; 4]>,
    fill: bool,
    /// The places the strip keeps for its choices, so strips of different lengths line up under
    /// each other: `0` keeps one per choice.
    columns: usize,
    style: SegmentedStyle,
    control_size: ControlSize,
    metrics: StripMetrics,
    naturals: Vec<(f64, f64)>,
    use_short: Vec<bool>,
    measured_width: Option<f32>,
    rows: usize,
    scroll_x: f64,
    /// The trailing control a strip of page tabs whose choices do not fit stand whole opens the
    /// rest from: the choices it cannot hold whole wait in its menu, never cut to fit.
    more_rect: Option<Rect>,
    /// The first choice the strip could not hold whole (`segments.len()` where it holds them
    /// all): the row that shares its line may name them in its one menu instead.
    hidden_from: usize,
    /// Whether the strip paints its own trailing control: a row whose menu stands on the same
    /// line names the choices the strip could not hold there, so there is one overflow only.
    overflow_shown: bool,
    touch: SegmentedTouch,
    layout_dirty: bool,
    pressed_into_focus: bool,
    orientation: Orientation,
    stacked: (f64, f64),
    choice: Option<Choice>,
    thumb: tilo_ui_base::motion::MotionValue<Rect>,
    thumb_for: usize,
    last_thumb: Option<Rect>,
    /// Whether this frame drew the group, for [`Widget::mark_drawn`]: one that left it out of
    /// view drew none of it.
    drew: bool,
    folded: bool,
    menu: tilo_ui_controls::widget::ContextMenu,
    viewport: Option<Rect>,
    interaction: tilo_ui_base::interaction::InteractionEnvironment,
}

impl ToggleGroup {
    #[must_use]
    pub fn into_widget(self) -> Box<dyn tilo_ui_base::widget::Widget> {
        Box::new(self)
    }

    pub fn new(segments: Vec<Segment>, selected: usize) -> Self {
        let len = segments.len();
        // Saturate rather than panic on an out-of-bounds index: construction stays infallible.
        let selected = if selected == NONE_CHOSEN {
            NONE_CHOSEN
        } else {
            selected.min(len.saturating_sub(1))
        };
        Self {
            id: None,
            segments,
            selected,
            chosen: None,
            presses: Vec::new(),
            cursor: 0,
            viewed: None,
            held: false,
            action: None,
            chosen_action: None,
            chosen_state: None,
            binding: None,
            segment_rects: Vec::new(),
            outer: Rect::ZERO,
            rect: Rect::ZERO,
            caption: None,
            caption_height: 0.0,
            accessible_name: None,
            name_resolved: false,
            enabled: true,
            last_cursor: Cell::new(Point::ZERO),
            hovered: None,
            painted: tilo_ui_base::widget::CachedPaint::default(),
            cache_dirty: true,
            last_selected: usize::MAX - 1,
            is_focused: false,
            last_focused: false,
            last_hovered: None,
            drawn_palette: None,
            fill: false,
            columns: 0,
            style: SegmentedStyle::Segmented,
            control_size: ControlSize::Regular,
            metrics: StripMetrics::stock(ControlSize::Regular),
            naturals: Vec::new(),
            use_short: Vec::new(),
            measured_width: None,
            rows: 1,
            scroll_x: 0.0,
            more_rect: None,
            hidden_from: 0,
            overflow_shown: true,
            touch: SegmentedTouch::default(),
            layout_dirty: true,
            pressed_into_focus: false,
            orientation: Orientation::Horizontal,
            stacked: (0.0, 0.0),
            choice: None,
            thumb: tilo_ui_base::motion::MotionValue::new(Rect::ZERO),
            thumb_for: NONE_CHOSEN,
            last_thumb: None,
            drew: false,
            folded: false,
            menu: Self::fold_menu(),
            interaction: tilo_ui_base::interaction::InteractionEnvironment::default(),
            viewport: None,
        }
    }

    pub fn from_state<T: Clone + PartialEq + 'static>(
        choices: Vec<(T, Segment)>,
        state: &tilo_ui_base::LocalState<T>,
    ) -> Self {
        let (values, segments): (Vec<T>, Vec<Segment>) = choices.into_iter().unzip();
        let values = std::rc::Rc::new(values);
        let (current, binding) = tilo_ui_base::local_state::LocalBinding::new(state);
        let binding = std::rc::Rc::new(std::cell::RefCell::new(binding));
        let selected = values.iter().position(|value| *value == current);
        let mut group = Self::new(segments, selected.unwrap_or(NONE_CHOSEN));
        let (pull_values, pull_binding) =
            (std::rc::Rc::clone(&values), std::rc::Rc::clone(&binding));
        group.choice = Some(Choice {
            pull: Box::new(move || {
                let value = pull_binding.borrow_mut().poll()?;
                pull_values.iter().position(|candidate| *candidate == value)
            }),
            push: Box::new(move |index| {
                if let Some(value) = values.get(index) {
                    binding.borrow_mut().publish(value);
                }
            }),
        });
        group
    }

    #[must_use]
    pub fn vertical(mut self) -> Self {
        self.orientation = Orientation::Vertical;
        self.style = SegmentedStyle::Quiet;
        self.cache_dirty = true;
        self
    }

    pub fn unchosen(segments: Vec<Segment>) -> Self {
        Self::new(segments, NONE_CHOSEN)
    }

    pub fn multiple(segments: Vec<Segment>, chosen: Vec<bool>) -> Self {
        let mut chosen = chosen;
        chosen.resize(segments.len(), false);
        let mut group = Self::new(segments, NONE_CHOSEN);
        group.chosen = Some(chosen);
        group
    }

    pub fn multiple_from_state<T: Clone + Ord + 'static>(
        choices: Vec<(T, Segment)>,
        state: &tilo_ui_base::LocalState<std::collections::BTreeSet<T>>,
    ) -> Self {
        let (values, segments): (Vec<T>, Vec<Segment>) = choices.into_iter().unzip();
        let values = std::rc::Rc::new(values);
        let (current, binding) = tilo_ui_base::local_state::LocalBinding::new(state);
        let binding = std::rc::Rc::new(std::cell::RefCell::new(binding));
        let flags = {
            let values = std::rc::Rc::clone(&values);
            move |set: &std::collections::BTreeSet<T>| -> Vec<bool> {
                values.iter().map(|value| set.contains(value)).collect()
            }
        };
        let mut group = Self::multiple(segments, flags(&current));
        let pull_binding = std::rc::Rc::clone(&binding);
        group.chosen_state = Some(Chosen {
            pull: Box::new(move || pull_binding.borrow_mut().poll().map(|set| flags(&set))),
            push: Box::new(move |chosen| {
                let set = values
                    .iter()
                    .zip(chosen)
                    .filter(|(_, on)| **on)
                    .map(|(value, _)| value.clone())
                    .collect();
                binding.borrow_mut().publish(&set);
            }),
        });
        group
    }

    #[must_use]
    pub fn fill(mut self) -> Self {
        self.fill = true;
        self.layout_dirty = true;
        self
    }

    /// Keep `columns` places for the choices, each choice in the place it has among them from
    /// the end, and the strip as wide as that many choices: a row offering fewer choices than
    /// the rows beside it keeps its choices in the same places, so they line up under each
    /// other.
    #[must_use]
    pub fn with_columns(mut self, columns: usize) -> Self {
        self.columns = columns;
        self.layout_dirty = true;
        self
    }

    #[must_use]
    pub fn with_style(mut self, style: SegmentedStyle) -> Self {
        self.style = style;
        self.cache_dirty = true;
        self.layout_dirty = true;
        self
    }

    #[must_use]
    pub fn control_size(mut self, size: ControlSize) -> Self {
        self.control_size = size;
        self.metrics = StripMetrics::stock(size);
        self.cache_dirty = true;
        self.layout_dirty = true;
        self
    }

    #[must_use]
    pub fn caption(mut self, caption: impl Into<String>) -> Self {
        self.caption = Some(caption.into());
        self.layout_dirty = true;
        self
    }

    #[must_use]
    pub fn with_accessible_name(mut self, name: impl Into<String>) -> Self {
        self.accessible_name = Some(name.into());
        self.name_resolved = false;
        self
    }

    #[must_use]
    pub fn with_resolved_accessible_name(mut self, name: impl Into<String>) -> Self {
        self.accessible_name = Some(name.into());
        self.name_resolved = true;
        self
    }

    #[must_use]
    pub fn with_enabled(mut self, enabled: bool) -> Self {
        self.set_enabled(enabled);
        self
    }

    pub fn set_enabled(&mut self, enabled: bool) {
        if self.enabled != enabled {
            self.enabled = enabled;
            self.cache_dirty = true;
            if !enabled {
                self.hovered = None;
            }
        }
    }

    #[must_use]
    pub fn bind_selection(mut self, state: &tilo_ui_base::LocalState<usize>) -> Self {
        let (selected, binding) = tilo_ui_base::widget::binding::local(state);
        self.set_selected(selected);
        self.binding = Some(binding);
        self
    }

    #[must_use]
    pub fn on_chosen_action(
        mut self,
        binding: crate::tilo_actions::ActionBinding<Vec<usize>>,
    ) -> Self {
        self.chosen_action = Some(ActionEmitter::new(tilo_ui_controls::Bind::bound(binding)));
        self.chosen_state = None;
        self
    }

    pub fn set_chosen(&mut self, chosen: Vec<bool>) {
        let mut chosen = chosen;
        chosen.resize(self.segments.len(), false);
        if self.chosen.as_ref() != Some(&chosen) {
            self.chosen = Some(chosen);
            self.cache_dirty = true;
        }
    }

    /// Each segment's own action, in order: a strip of a setting's cases, where a press runs the
    /// setting at that case and the case it holds is what the strip fills. [`None`] for a segment
    /// leaves that choice to the strip, which reports the press as its index.
    pub fn set_presses(&mut self, presses: Vec<Press>) {
        let kinds = |presses: &[Press]| {
            presses
                .iter()
                .map(|press| {
                    let kind = match press {
                        Press::Nothing => 0,
                        Press::Action(_) => 1,
                        Press::View(..) => 2,
                    };
                    (kind, press.said())
                })
                .collect::<Vec<_>>()
        };
        if kinds(&self.presses) != kinds(&presses) {
            self.presses = presses;
            self.cache_dirty = true;
        }
    }

    /// Why each segment cannot be chosen now, in order: what a segment with an action of its own
    /// says when that action's requirement does not hold.
    pub fn set_descriptions(&mut self, descriptions: Vec<Option<String>>) {
        let changed = descriptions.into_iter().zip(self.segments.iter_mut()).fold(
            false,
            |changed, (why, segment)| {
                if segment.description == why {
                    changed
                } else {
                    segment.description = why;
                    true
                }
            },
        );
        if changed {
            self.cache_dirty = true;
        }
    }

    #[must_use]
    pub fn on_action(mut self, binding: crate::tilo_actions::ActionBinding<usize>) -> Self {
        self.action = Some(ActionEmitter::new(tilo_ui_controls::Bind::bound(binding)));
        self.viewed = None;
        self
    }

    #[must_use]
    pub fn with_id(mut self, id: impl Into<String>) -> Self {
        self.id = Some(id.into());
        self
    }

    /// Called with the segment a person chooses; the strip is known as `id`.
    #[must_use]
    pub fn on_choose<F: FnMut(usize) + 'static>(mut self, id: &str, f: F) -> Self {
        self.id = Some(id.to_owned());
        self.action = None;
        self.viewed = Some(Box::new(f));
        self
    }

    /// What is chosen is the owner's: a person's choice is reported to [`Self::on_choose`] and
    /// shown only once the owner says it ([`Self::set_selected`]), so the strip never shows a
    /// choice the owner did not make.
    #[must_use]
    pub fn held(mut self) -> Self {
        self.held = true;
        self
    }

    /// The person pressed choice `index` of a strip whose action they may not run here: nothing is
    /// chosen, and the press is sent, to be refused with why
    /// ([`tilo_ui_base::widget::ActionEmitter::press`]).
    fn press_refused(&mut self, index: usize) {
        let pressed = if let Some(action) = &mut self.action {
            action.press(index)
        } else if let (Some(action), Some(chosen)) = (&mut self.chosen_action, &self.chosen) {
            let indices = chosen
                .iter()
                .enumerate()
                .filter(|(at, on)| (*at == index) != **on)
                .map(|(at, _)| at)
                .collect();
            action.press(indices)
        } else {
            Ok(())
        };
        if let Err(error) = pressed {
            tracing::warn!(%error, "segmented action refused its choice");
        }
    }

    /// What choosing segment `index` does now: the one decision a press, a key and a pick from
    /// the strip's menu act on, and the window reads to know whether the strip's change fires.
    fn choosing(&self, index: usize) -> Choosing {
        if !self.is_enabled() || self.segments.get(index).is_none_or(|s| s.disabled) {
            return Choosing::Nothing;
        }
        // A choice that runs its own action runs it: what the strip shows is the case the setting
        // holds, which the app sets, so the strip chooses nothing here.
        if self
            .presses
            .get(index)
            .is_some_and(|press| !matches!(press, Press::Nothing))
        {
            return Choosing::Press;
        }
        if self.chosen.is_some() {
            return Choosing::Toggle;
        }
        if self.selected == index {
            return Choosing::Nothing;
        }
        if self.held {
            return Choosing::View;
        }
        if self.action.is_some() {
            return Choosing::Emit;
        }
        Choosing::Apply
    }

    /// Whether choosing segment `index` now fires the strip's change: the strip reports what it
    /// chose ([`Self::on_choose`]), which a strip that runs an action for it does not.
    fn fires_change(&self, index: usize) -> bool {
        matches!(self.choosing(index), Choosing::View | Choosing::Apply)
    }

    fn request_selection(&mut self, index: usize) {
        match self.choosing(index) {
            Choosing::Nothing => {}
            Choosing::Press => {
                if let Some(press) = self.presses.get_mut(index) {
                    press.run();
                }
            }
            Choosing::Toggle => self.toggle_chosen(index),
            Choosing::View => {
                if let Some(callback) = self.viewed.as_mut() {
                    callback(index);
                }
            }
            Choosing::Emit => {
                if let Some(action) = &mut self.action
                    && let Err(error) = action.emit(index)
                {
                    tracing::warn!(%error, "segmented action refused its index");
                }
            }
            Choosing::Apply => self.apply_selection(index),
        }
    }

    fn apply_selection(&mut self, index: usize) {
        self.selected = index;
        self.cache_dirty = true;
        self.reveal(index);
        if let Some(binding) = &mut self.binding {
            binding.publish(&index);
        }
        if let Some(choice) = self.choice.as_mut() {
            (choice.push)(index);
        }
        if let Some(callback) = self.viewed.as_mut() {
            callback(index);
        }
    }

    fn toggle_chosen(&mut self, index: usize) {
        let Some(mut next) = self.chosen.clone() else {
            return;
        };
        let Some(slot) = next.get_mut(index) else {
            return;
        };
        *slot = !*slot;
        self.cursor = index;
        self.cache_dirty = true;
        if let Some(action) = &mut self.chosen_action {
            let indices = next
                .iter()
                .enumerate()
                .filter(|(_, on)| **on)
                .map(|(index, _)| index)
                .collect();
            if let Err(error) = action.emit(indices) {
                tracing::warn!(%error, "segmented action refused its choices");
            }
            return;
        }
        if let Some(state) = self.chosen_state.as_mut() {
            (state.push)(&next);
        }
        self.chosen = Some(next);
    }

    fn segment_prefix(&self) -> String {
        self.id
            .as_ref()
            .map_or_else(|| "segment:".to_owned(), |id| format!("{id}:segment:"))
    }

    fn segment_id(&self, index: usize) -> String {
        format!("{}{index}", self.segment_prefix())
    }

    /// The width its choices take standing side by side, the gaps between them and the strip's
    /// own inset counted: what the switch stands at when the row holds it whole. `None` until its
    /// segments are measured, and for a strip stacked in a column.
    #[must_use]
    pub fn whole_width(&self) -> Option<f64> {
        if self.orientation != Orientation::Horizontal || self.naturals.len() != self.segments.len()
        {
            return None;
        }
        let widths: f64 = self.naturals.iter().map(|(full, _)| *full).sum();
        let gaps = self.metrics.gap * f64_of_usize(self.segments.len().saturating_sub(1));
        Some((widths + gaps + 2.0 * self.metrics.inset).ceil())
    }

    /// The least width the strip shows every choice in without folding into its picker: each
    /// choice at its shorter words, as the strip itself decides whether its labels fit. A line
    /// that gives the switch this much shows all of its choices. `None` until its segments are
    /// measured, and for a strip stacked in a column.
    #[must_use]
    pub fn least_whole_width(&self) -> Option<f64> {
        if self.orientation != Orientation::Horizontal || self.naturals.len() != self.segments.len()
        {
            return None;
        }
        Some(
            self.naturals
                .iter()
                .map(|(full, short)| full.min(*short))
                .sum::<f64>()
                .ceil(),
        )
    }

    #[must_use]
    pub fn count(&self) -> usize {
        self.segments.len()
    }

    pub fn selected(&self) -> usize {
        self.selected
    }

    pub fn selection(&self) -> Option<usize> {
        (self.selected < self.segments.len()).then_some(self.selected)
    }

    pub fn chosen(&self) -> Option<&[bool]> {
        self.chosen.as_deref()
    }

    /// Every choice, as the index it stands at and its words: a row with no room for the strip
    /// names them all in its menu.
    #[must_use]
    pub fn choices(&self) -> Vec<(usize, String)> {
        self.segments
            .iter()
            .enumerate()
            .map(|(index, segment)| (index, segment.label.clone()))
            .collect()
    }

    /// The choices the strip could not hold whole, as the index they stand at and their words:
    /// a row whose menu stands on the strip's line names them there, so one overflow serves both.
    #[must_use]
    pub fn hidden_tabs(&self) -> Vec<(usize, String)> {
        self.segments
            .iter()
            .enumerate()
            .skip(self.hidden_from)
            .map(|(index, segment)| (index, segment.label.clone()))
            .collect()
    }

    /// Whether the strip paints its own overflow control: the row whose menu shares its line
    /// names the choices it could not hold, so the strip paints none beside that one.
    pub fn set_overflow_shown(&mut self, shown: bool) {
        if self.overflow_shown != shown {
            self.overflow_shown = shown;
            self.cache_dirty = true;
            // The strip reserves no room for a control it does not paint: its choices take
            // that width, and the row names the ones it cannot hold.
            self.layout_dirty = true;
        }
    }

    /// Choose `index` as a person pressing its segment does: the choice's own change runs, never
    /// a silent state set, so the window shows the view the person picked in the strip's menu.
    pub fn choose_segment(&mut self, index: usize) {
        if index < self.segments.len() {
            self.request_selection(index);
        }
    }

    /// Does **not** run the `on_choose` callback, which is for user-driven changes. [`NONE_CHOSEN`] clears
    /// the choice.
    pub fn set_selected(&mut self, selected: usize) {
        let clamped = if selected == NONE_CHOSEN {
            NONE_CHOSEN
        } else {
            selected.min(self.segments.len().saturating_sub(1))
        };
        if self.selected != clamped {
            self.selected = clamped;
            self.cache_dirty = true;
            self.reveal(clamped);
        }
    }

    pub fn set_selection(&mut self, selection: Option<usize>) {
        self.set_selected(selection.unwrap_or(NONE_CHOSEN));
    }

    pub fn apply_layout_external(&mut self, rect: Rect) {
        self.place(rect);
    }

    #[must_use]
    pub fn segment_rect(&self, index: usize) -> Option<Rect> {
        self.segment_rects.get(index).copied()
    }

    fn place(&mut self, outer: Rect) {
        self.outer = outer;
        let caption = if self.caption.is_some() {
            self.caption_height
        } else {
            0.0
        };
        let y0 = (outer.y0 + caption).min(outer.y1);
        self.set_rect_and_partition(Rect::new(outer.x0, y0, outer.x1, outer.y1));
    }

    fn set_rect_and_partition(&mut self, rect: Rect) {
        self.rect = rect;
        let measured = self.naturals.len() == self.segments.len();
        let (rects, use_short) = if self.orientation == Orientation::Vertical {
            (
                stack(rect, self.segments.len()),
                vec![false; self.segments.len()],
            )
        } else if self.chosen.is_some() && measured {
            let (rects, rows) = flow(rect, &self.naturals, self.face_height(), self.metrics.gap);
            self.rows = rows;
            (rects, vec![false; self.segments.len()])
        } else if self.style == SegmentedStyle::Tabs && measured {
            self.place_tabs(rect)
        } else if measured {
            // A strip given the whole row shares it equally: one segment per choice, each the
            // same width, whichever of its words fit that share.
            let sharing = if self.fill {
                shared(rect, &self.naturals)
            } else {
                None
            };
            sharing.unwrap_or_else(|| self.places(rect))
        } else {
            self.places(rect)
        };
        if rects != self.segment_rects || use_short != self.use_short {
            self.cache_dirty = true;
        }
        self.segment_rects = rects;
        self.use_short = use_short;
        self.refold(measured);
        if self.painted.resized(self.rect) {
            self.cache_dirty = true;
        }
    }

    /// Where a page-tab strip's choices stand: each at its whole words, and, where they do not
    /// all fit, a trailing control that opens the rest from its menu. A choice the strip cannot
    /// hold whole waits there, never cut short to fit.
    fn place_tabs(&mut self, rect: Rect) -> (Vec<Rect>, Vec<bool>) {
        let (widths, use_short) = tab_fit(rect.width(), &self.naturals);
        let content: f64 = widths.iter().map(|(width, _)| width).sum();
        self.scroll_x = 0.0;
        if content <= rect.width() + 0.5 {
            self.more_rect = None;
            self.hidden_from = self.segments.len();
            return (packed(rect, &widths, 0.0), use_short);
        }
        // Every choice says its whole words or waits in the strip's menu: a tab is never cut to
        // fit, nor shortened to a form of its own.
        let full: Vec<f64> = self.naturals.iter().map(|(full, _)| *full).collect();
        // The strip's overflow is a narrow control at the line's end, never a tab of its own:
        // the choices keep the width, and the ellipsis says there are more. A row whose own menu
        // names them leaves the strip that width too.
        let more_w = if self.overflow_shown {
            (self.metrics.pad_x + self.metrics.icon)
                .min(rect.width())
                .max(0.0)
        } else {
            0.0
        };
        let room = (rect.width() - more_w).max(0.0);
        let mut x = rect.x0;
        let mut shown = 0usize;
        for width in &full {
            if x + width > rect.x0 + room + 0.5 {
                break;
            }
            x += width;
            shown += 1;
        }
        self.more_rect = Some(Rect::new(rect.x1 - more_w, rect.y0, rect.x1, rect.y1));
        self.hidden_from = shown;
        let mut x = rect.x0;
        let rects = full
            .iter()
            .enumerate()
            .map(|(index, width)| {
                if index >= shown {
                    return Rect::ZERO;
                }
                let at = Rect::new(x, rect.y0, x + width, rect.y1);
                x += width;
                at
            })
            .collect();
        let use_short = vec![false; self.segments.len()];
        (rects, use_short)
    }

    /// Where each choice stands: as wide as its words where the strip holds its own choices, or
    /// one equal place per column where it keeps places for more, its own in the last of them.
    fn places(&self, rect: Rect) -> (Vec<Rect>, Vec<bool>) {
        let columns = self.columns.max(self.segments.len());
        if self.naturals.len() == self.segments.len() && columns == self.segments.len() {
            return partition_sized(rect, &self.naturals);
        }
        let places = partition(rect, columns);
        (
            places
                .into_iter()
                .skip(columns - self.segments.len())
                .collect(),
            vec![false; self.segments.len()],
        )
    }

    fn reveal(&mut self, index: usize) {
        if self.style != SegmentedStyle::Tabs || self.naturals.len() != self.segments.len() {
            return;
        }
        let (widths, _) = tab_fit(self.rect.width(), &self.naturals);
        let start: f64 = widths.iter().take(index).map(|(width, _)| width).sum();
        let Some(&(width, _)) = widths.get(index) else {
            return;
        };
        let spare = self.rect.width();
        let scroll = if start < self.scroll_x {
            start
        } else if start + width > self.scroll_x + spare {
            start + width - spare
        } else {
            self.scroll_x
        };
        if (scroll - self.scroll_x).abs() > f64::EPSILON {
            self.scroll_x = scroll;
            self.set_rect_and_partition(self.rect);
        }
    }

    fn overflows(&self) -> bool {
        self.style == SegmentedStyle::Tabs
            && tab_fit(self.rect.width(), &self.naturals)
                .0
                .iter()
                .map(|(width, _)| width)
                .sum::<f64>()
                > self.rect.width() + 0.5
    }

    pub fn separator_count(&self) -> usize {
        separators(self.segments.len(), self.selected, self.style).count()
    }

    pub fn adopt_theme(&mut self, theme: &Theme) -> bool {
        let metrics = StripMetrics::of(self.control_size, theme);
        let caption = if self.caption.is_some() {
            f64::from(theme.text(TextRole::Caption).line_height_px())
                + f64::from(theme.tokens.spacing.s1)
        } else {
            0.0
        };
        let changed =
            metrics != self.metrics || (caption - self.caption_height).abs() > f64::EPSILON;
        self.metrics = metrics;
        self.caption_height = caption;
        changed
    }

    pub fn focus_visible(&self) -> bool {
        self.is_focused && !self.pressed_into_focus && tilo_ui_base::focus_visible::shown()
    }

    fn strip_height(&self) -> f64 {
        if self.chosen.is_some() {
            let rows = f64_of_usize(self.rows.max(1));
            rows * self.face_height() + (rows - 1.0) * self.metrics.gap
        } else {
            self.face_height()
        }
    }

    fn face_height(&self) -> f64 {
        if self.interaction.supports_hover() {
            self.metrics.height
        } else {
            self.metrics
                .height
                .max(f64::from(self.interaction.minimum_target()))
        }
    }

    fn target_rect(&self, rect: Rect) -> Rect {
        let side = f64::from(self.interaction.minimum_target());
        let h = rect.height().max(side);
        Rect::new(
            rect.x0,
            rect.center().y - h / 2.0,
            rect.x1,
            rect.center().y + h / 2.0,
        )
    }
}

fn separators(n: usize, selected: usize, style: SegmentedStyle) -> impl Iterator<Item = usize> {
    (0..n.saturating_sub(1)).filter(move |i| {
        style == SegmentedStyle::Segmented && *i != selected && i.saturating_add(1) != selected
    })
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum SegmentedStyle {
    #[default]
    Segmented,
    Tabs,
    Quiet,
}

#[derive(Clone, Debug, PartialEq)]
struct StripMetrics {
    height: f64,
    inset: f64,
    pad_x: f64,
    gap: f64,
    icon: f64,
    icon_gap: f64,
    track_radius: f64,
    thumb_radius: f64,
    label: TextStyle,
    /// The face the strip folds into when its words do not fit (a picker): the padding around
    /// them, the gap before its chevron, and the chevron itself.
    picker_pad: f64,
    picker_gap: f64,
    picker_icon: f64,
    /// The smallest a control may stand and stay a press: the theme's measure.
    min_target: f64,
}

impl StripMetrics {
    fn of(size: ControlSize, theme: &Theme) -> Self {
        let radii = &theme.tokens.radii;
        let inset = (radii.control - radii.item).max(0.0);
        let label = size.label_style(theme);
        Self {
            height: size.height(theme),
            inset: f64::from(inset),
            pad_x: f64::from(theme.tokens.spacing.s3),
            gap: f64::from(theme.tokens.spacing.s2),
            icon: f64::from(label.line_height_px()).round(),
            icon_gap: f64::from(theme.tokens.spacing.s1),
            track_radius: f64::from(radii.control),
            thumb_radius: f64::from(radii.concentric(radii.control, inset)),
            label,
            picker_pad: f64::from(theme.tokens.spacing.s2),
            picker_gap: f64::from(theme.tokens.spacing.s1),
            picker_icon: super::picker_face::LOCATION_ICON_PX,
            min_target: f64::from(theme.tokens.metrics.min_pointer_target),
        }
    }

    fn stock(size: ControlSize) -> Self {
        static STOCK: std::sync::LazyLock<[StripMetrics; 3]> = std::sync::LazyLock::new(|| {
            let theme = Theme::dark();
            [
                StripMetrics::of(ControlSize::Small, &theme),
                StripMetrics::of(ControlSize::Regular, &theme),
                StripMetrics::of(ControlSize::Large, &theme),
            ]
        });
        let index = match size {
            ControlSize::Small => 0,
            ControlSize::Regular => 1,
            ControlSize::Large => 2,
        };
        STOCK
            .get(index)
            .cloned()
            .unwrap_or_else(|| Self::of(size, &Theme::dark()))
    }

    fn natural(&self, label: &str, icon: bool, text: &mut TextRenderer) -> f64 {
        if icon {
            return self.height.ceil();
        }
        let w = f64::from(
            text.measure_style(label, None, &self.label.clone().strong())
                .0,
        );
        (w + 2.0 * self.pad_x).max(self.height).ceil()
    }

    fn tab_natural(&self, label: &str, icon: bool, text: &mut TextRenderer) -> f64 {
        let w = f64::from(
            text.measure_style(label, None, &self.label.clone().strong())
                .0,
        );
        let lead = if icon { self.icon + self.icon_gap } else { 0.0 };
        (lead + w + 2.0 * self.pad_x).ceil()
    }

    fn naturals(
        &self,
        segments: &[Segment],
        style: SegmentedStyle,
        text: &mut TextRenderer,
    ) -> Vec<(f64, f64)> {
        segments
            .iter()
            .map(|segment| {
                if style == SegmentedStyle::Tabs {
                    let icon = segment.icon.is_some();
                    let full = self.tab_natural(&segment.label, icon, text);
                    let short = segment
                        .short
                        .as_deref()
                        .map_or(full, |short| self.tab_natural(short, icon, text));
                    return (full, short);
                }
                let icon = segment.icon.is_some();
                let full = self.natural(&segment.label, icon, text);
                let short = segment
                    .short
                    .as_deref()
                    .filter(|_| !icon)
                    .map_or(full, |short| self.natural(short, false, text));
                (full, short)
            })
            .collect()
    }

    fn intrinsic_width(
        &self,
        segments: &[Segment],
        style: SegmentedStyle,
        columns: usize,
        text: &mut TextRenderer,
    ) -> f64 {
        let naturals = self.naturals(segments, style, text);
        if style == SegmentedStyle::Tabs {
            return naturals.iter().map(|(full, _)| full).sum::<f64>().ceil();
        }
        let widest = naturals.iter().map(|(full, _)| *full).fold(0.0, f64::max);
        (widest * f64_of_usize(columns.max(segments.len())) + 2.0 * self.inset).ceil()
    }
}

pub fn segment_colors(
    theme: &Theme,
    style: SegmentedStyle,
    selected: bool,
    hovered: bool,
) -> (Option<Color>, Color) {
    let colors = &theme.tokens.colors;
    let ground = segment_ground(theme, style);
    let tier = segment_tier(theme, style, SelectionState::new(selected, hovered, false));
    let chosen = segment_tier(theme, style, SelectionState::active(true)).fill;
    let hover = segment_tier(theme, style, SelectionState::new(false, true, false)).fill;
    let quiet_ink = colors.ink_on_any(
        &[
            ground,
            tilo_ui_base::tokens::colors::composite(hover, ground),
        ],
        colors.text_dim,
        ON_FILL_MIN_CONTRAST,
    );
    let fill = (selected || hovered).then_some(tier.fill);
    let ink = if selected {
        colors.ink_on_any(&[chosen], colors.text_primary, ON_FILL_MIN_CONTRAST)
    } else {
        quiet_ink
    };
    (fill, ink)
}

fn segment_ground(theme: &Theme, style: SegmentedStyle) -> Color {
    let surfaces = &theme.tokens.colors.surfaces;
    match style {
        SegmentedStyle::Segmented => surfaces.raised,
        SegmentedStyle::Tabs | SegmentedStyle::Quiet => surfaces.content,
    }
}

fn segment_tier(
    theme: &Theme,
    style: SegmentedStyle,
    state: SelectionState,
) -> tilo_ui_base::chrome::SelectionTier {
    let ground = segment_ground(theme, style);
    let colors = &theme.tokens.colors;
    match style {
        // The chosen pill is the control's state, so it is found against its track by its
        // boundary (3:1, WCAG 1.4.11) while its fill stays one light step off the track. The
        // boundary is a step in lightness, so it shows where colour does not: in greyscale and
        // on an icon-only strip, which has no bold label to tell its choice.
        SegmentedStyle::Segmented if state.active => {
            let tier = tilo_ui_base::chrome::selector_tier(theme, state, ground);
            SelectionTier {
                fill: if colors.palette.dark || colors.palette.high_contrast {
                    tier.fill
                } else {
                    colors.surfaces.overlay
                },
                // The track's own colour stepped out only as far as the floor, so the boundary
                // stays a quiet line rather than taking a label's ink.
                border: Some(colors.ink_on(ground, ground, NON_TEXT_MIN_CONTRAST)),
                ..tier
            }
        }
        SegmentedStyle::Segmented | SegmentedStyle::Tabs => {
            tilo_ui_base::chrome::selector_tier(theme, state, ground)
        }
        SegmentedStyle::Quiet => SelectionTier {
            border: None,
            inner_glow: None,
            ..selection_tier_on(theme, state, ground)
        },
    }
}

#[derive(Clone, Copy, Debug)]
struct FaceItem<'a> {
    disabled: bool,
    label: &'a str,
    short: Option<&'a str>,
    icon: Option<Icon>,
}

pub struct SegmentedFace<'a> {
    segments: &'a [Rect],
    items: Vec<FaceItem<'a>>,
    selected: usize,
    chosen: Option<&'a [bool]>,
    hovered: Option<usize>,
    focused: bool,
    disabled: bool,
    style: SegmentedStyle,
    control_size: ControlSize,
    thumb: Option<Rect>,
    stacked: bool,
    fold: Option<super::picker_face::LocationLift>,
}

struct StackedMetrics {
    pad_y: f64,
    gap: f64,
    icon: f64,
    label: TextStyle,
}

impl StackedMetrics {
    fn of(size: ControlSize, theme: &Theme) -> Self {
        let strip = StripMetrics::of(size, theme);
        Self {
            pad_y: f64::from(theme.tokens.spacing.s2),
            gap: f64::from(theme.tokens.spacing.s1),
            icon: strip.icon,
            label: theme.text(TextRole::Caption),
        }
    }

    fn line(&self) -> f64 {
        f64::from(self.label.line_height_px()).ceil()
    }

    fn height(&self) -> f64 {
        (2.0 * self.pad_y + self.icon + self.gap + self.line()).ceil()
    }
}

impl<'a> SegmentedFace<'a> {
    pub fn new(segments: &'a [Rect], labels: &'a [&'a str], selected: usize) -> Self {
        Self {
            segments,
            items: labels
                .iter()
                .map(|label| FaceItem {
                    disabled: false,
                    label,
                    short: None,
                    icon: None,
                })
                .collect(),
            selected,
            chosen: None,
            hovered: None,
            focused: false,
            disabled: false,
            style: SegmentedStyle::Segmented,
            control_size: ControlSize::Regular,
            thumb: None,
            stacked: false,
            fold: None,
        }
    }

    #[must_use]
    pub fn stacked(mut self, stacked: bool) -> Self {
        self.stacked = stacked;
        self
    }

    pub fn stacked_height(size: ControlSize, theme: &Theme) -> f64 {
        StackedMetrics::of(size, theme).height()
    }

    pub fn stacked_segment_width(
        labels: &[&str],
        size: ControlSize,
        text: &mut TextRenderer,
        theme: &Theme,
    ) -> f64 {
        let strip = StripMetrics::of(size, theme);
        let stacked = StackedMetrics::of(size, theme);
        let strong = stacked.label.clone().strong();
        let widest = labels
            .iter()
            .map(|label| f64::from(text.measure_style(label, None, &strong).0))
            .fold(stacked.icon, f64::max);
        (widest + 2.0 * strip.pad_x)
            .max(stacked.height() - 2.0 * strip.inset)
            .ceil()
    }

    #[must_use]
    pub fn thumb_at(mut self, rect: Option<Rect>) -> Self {
        self.thumb = rect;
        self
    }

    pub fn of_segments(segments: &'a [Rect], items: &'a [Segment], selected: usize) -> Self {
        let mut face = Self::new(segments, &[], selected);
        face.items = items
            .iter()
            .map(|segment| FaceItem {
                disabled: segment.disabled,
                label: &segment.label,
                short: segment.short.as_deref(),
                icon: segment.icon,
            })
            .collect();
        face
    }

    #[must_use]
    pub fn selection(mut self, selection: Option<usize>) -> Self {
        self.selected = selection.unwrap_or(NONE_CHOSEN);
        self
    }

    #[must_use]
    pub fn chosen(mut self, chosen: &'a [bool]) -> Self {
        self.chosen = Some(chosen);
        self
    }

    #[must_use]
    pub fn style(mut self, style: SegmentedStyle) -> Self {
        self.style = style;
        self
    }
    #[must_use]
    pub fn hovered(mut self, idx: Option<usize>) -> Self {
        self.hovered = idx;
        self
    }
    #[must_use]
    pub fn focused(mut self, focused: bool) -> Self {
        self.focused = focused;
        self
    }
    #[must_use]
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
    #[must_use]
    pub fn control_size(mut self, size: ControlSize) -> Self {
        self.control_size = size;
        self
    }
    pub fn height(size: ControlSize, theme: &Theme) -> f64 {
        StripMetrics::of(size, theme).height
    }
    pub fn intrinsic_width(
        labels: &[&str],
        size: ControlSize,
        text: &mut TextRenderer,
        theme: &Theme,
    ) -> f64 {
        let segments: Vec<Segment> = labels.iter().map(|label| Segment::new(*label)).collect();
        StripMetrics::of(size, theme).intrinsic_width(
            &segments,
            SegmentedStyle::Segmented,
            labels.len(),
            text,
        )
    }

    pub fn tab_widths(
        labels: &[&str],
        size: ControlSize,
        text: &mut TextRenderer,
        theme: &Theme,
    ) -> Vec<f64> {
        let segments: Vec<Segment> = labels.iter().map(|label| Segment::new(*label)).collect();
        StripMetrics::of(size, theme)
            .naturals(&segments, SegmentedStyle::Tabs, text)
            .into_iter()
            .map(|(full, _)| full)
            .collect()
    }
    pub fn partition(
        rect: Rect,
        labels: &[&str],
        size: ControlSize,
        text: &mut TextRenderer,
        theme: &Theme,
    ) -> Vec<Rect> {
        let segments: Vec<Segment> = labels.iter().map(|label| Segment::new(*label)).collect();
        Self::partition_segments(
            rect,
            &segments,
            SegmentedStyle::Segmented,
            size,
            text,
            theme,
        )
    }
    pub fn partition_segments(
        rect: Rect,
        segments: &[Segment],
        style: SegmentedStyle,
        size: ControlSize,
        text: &mut TextRenderer,
        theme: &Theme,
    ) -> Vec<Rect> {
        let metrics = StripMetrics::of(size, theme);
        let naturals = metrics.naturals(segments, style, text);
        if style == SegmentedStyle::Tabs {
            packed(rect, &naturals, 0.0)
        } else {
            partition_sized(rect, &naturals).0
        }
    }
}

impl ToggleGroup {
    fn paint_ground(
        scene: &mut Scene,
        transform: Affine,
        theme: &Theme,
        face: &SegmentedFace<'_>,
        metrics: &StripMetrics,
        outer: Rect,
    ) {
        let colors = &theme.tokens.colors;
        match face.style {
            SegmentedStyle::Segmented if face.chosen.is_none() => {
                let track = colors.surfaces.raised;
                let edge = tilo_ui_base::surface::edge_on(track);
                let bordered = tilo_ui_base::surface::control_face(
                    scene,
                    transform,
                    &RoundedRect::from_rect(outer, metrics.track_radius),
                    track,
                    theme,
                );
                if !face.focused && !bordered {
                    scene.stroke(
                        &Stroke::new(1.0),
                        transform,
                        edge,
                        None,
                        &tilo_ui_base::surface::edge_outline(outer, metrics.track_radius),
                    );
                }
                // Separators stop short of the edge so they clear the corner radius, and vanish beside
                // the thumb.
                let inset = f64::from(theme.tokens.spacing.s2);
                for i in separators(face.segments.len(), face.selected, face.style) {
                    let Some(seg) = face.segments.get(i) else {
                        continue;
                    };
                    let x = seg.x1.round() - 0.5;
                    scene.stroke(
                        &Stroke::new(1.0),
                        transform,
                        edge,
                        None,
                        &Line::new(
                            Point::new(x, outer.y0 + inset),
                            Point::new(x, outer.y1 - inset),
                        ),
                    );
                }
            }
            SegmentedStyle::Segmented => {
                let track = colors.surfaces.raised;
                let edge = tilo_ui_base::surface::edge_on(track);
                for seg in face.segments {
                    scene.fill(
                        vello::peniko::Fill::NonZero,
                        transform,
                        track,
                        None,
                        &RoundedRect::from_rect(*seg, metrics.track_radius),
                    );
                    scene.stroke(
                        &Stroke::new(1.0),
                        transform,
                        edge,
                        None,
                        &tilo_ui_base::surface::edge_outline(*seg, metrics.track_radius),
                    );
                }
            }
            SegmentedStyle::Tabs | SegmentedStyle::Quiet => {}
        }
    }

    pub fn paint(
        scene: &mut Scene,
        transform: Affine,
        text_renderer: &mut TextRenderer,
        theme: &Theme,
        face: &SegmentedFace<'_>,
    ) {
        if face.paint_folded(scene, transform, (text_renderer, theme)) {
            return;
        }
        let segs = face.segments;
        let metrics = StripMetrics::of(face.control_size, theme);
        // The strip's face spans the choices it holds whole: one it could not paints nothing,
        // and names itself in the strip's menu.
        let Some(outer) = segs
            .iter()
            .filter(|seg| seg.width() > 0.0)
            .fold(None, |acc: Option<Rect>, seg| {
                Some(acc.map_or(*seg, |outer| outer.union(*seg)))
            })
        else {
            return;
        };
        if face.disabled {
            tilo_ui_controls::widget::paint_disabled(scene, transform, &outer);
        }
        let hovered = face.hovered.filter(|index| {
            !face.disabled && face.items.get(*index).is_some_and(|item| !item.disabled)
        });
        let is_on = |i: usize| match face.chosen {
            Some(chosen) => chosen.get(i).copied().unwrap_or(false),
            None => i == face.selected,
        };
        Self::paint_ground(scene, transform, theme, face, &metrics, outer);

        let lifts_hover = face.chosen.is_some();
        for (i, seg) in segs.iter().enumerate() {
            // A choice the strip could not hold whole waits in its menu, and paints nothing.
            if seg.width() <= 0.0 {
                continue;
            }
            let selected = is_on(i);
            let hovered = lifts_hover && hovered == Some(i) && !selected;
            if !(selected || hovered) {
                continue;
            }
            let tier = segment_tier(
                theme,
                face.style,
                SelectionState::new(selected, hovered, false),
            );
            let seg = match face.thumb {
                Some(thumb) if selected && face.chosen.is_none() => thumb,
                _ => *seg,
            };
            let body = RoundedRect::from_rect(seg.inset(-metrics.inset), metrics.thumb_radius);
            tilo_ui_base::chrome::paint_selector(scene, transform, &body, &tier, theme);
        }

        let selected_style = metrics.label.clone().strong();
        for (i, seg) in segs.iter().enumerate() {
            let Some(item) = face.items.get(i) else {
                continue;
            };
            let selected = is_on(i);
            let (_, ink) = segment_colors(theme, face.style, selected, hovered == Some(i));
            let ink = if item.disabled {
                ink.with_alpha_factor(tilo_ui_base::widget::DISABLED_ALPHA)
            } else {
                ink
            };
            if face.stacked
                && let Some(icon) = item.icon
            {
                let stacked = StackedMetrics::of(face.control_size, theme);
                let label_style = if selected {
                    stacked.label.clone().strong()
                } else {
                    stacked.label.clone()
                };
                let content = stacked.icon + stacked.gap + stacked.line();
                let top = seg.center().y - content / 2.0;
                tilo_ui_base::icons::draw_icon(
                    scene,
                    transform,
                    Rect::new(
                        seg.center().x - stacked.icon / 2.0,
                        top,
                        seg.center().x + stacked.icon / 2.0,
                        top + stacked.icon,
                    ),
                    icon,
                    ink,
                    tilo_ui_base::icons::LUCIDE_DEFAULT_STROKE_PX,
                );
                let spare = (seg.width() - 2.0 * metrics.pad_x.min(seg.width() / 4.0)).max(1.0);
                let shown = text_renderer.elide_to_width_style(
                    item.label,
                    f32_of_f64(spare + 0.5),
                    &label_style,
                );
                let (tw, _) = text_renderer.measure_style(&shown, None, &label_style);
                #[allow(
                    clippy::arithmetic_side_effects,
                    reason = "Affine composition is float matrix multiplication; it cannot \
                              overflow or panic"
                )]
                let label_transform = transform
                    * Affine::translate((
                        seg.center().x - f64::from(tw) / 2.0,
                        top + stacked.icon + stacked.gap,
                    ));
                text_renderer.draw_style(scene, &shown, ink, label_transform, None, &label_style);
                continue;
            }
            let tabs = face.style == SegmentedStyle::Tabs;
            let pad = metrics.pad_x.min(seg.width() / 4.0);
            let mut lead = pad;
            if let Some(icon) = item.icon {
                let edge = metrics.icon.min(seg.height());
                let at = if tabs {
                    Rect::new(
                        seg.x0 + pad,
                        seg.center().y - edge / 2.0,
                        seg.x0 + pad + edge,
                        seg.center().y + edge / 2.0,
                    )
                } else {
                    Rect::from_center_size(seg.center(), (edge, edge))
                };
                tilo_ui_base::icons::draw_icon(
                    scene,
                    transform,
                    at,
                    icon,
                    ink,
                    tilo_ui_base::icons::LUCIDE_DEFAULT_STROKE_PX,
                );
                if !tabs {
                    continue;
                }
                lead = pad + metrics.icon + metrics.icon_gap;
            }
            if item.label.is_empty() {
                continue;
            }
            let style = if selected {
                &selected_style
            } else {
                &metrics.label
            };
            let spare = (seg.width() - lead - pad).max(1.0);
            let full_w = f64::from(text_renderer.measure_style(item.label, None, style).0);
            let label = match item.short {
                Some(short) if full_w > spare + 0.5 => short,
                _ => item.label,
            };
            let shown = text_renderer.elide_to_width_style(label, f32_of_f64(spare + 0.5), style);
            let (tw, th) = text_renderer.measure_style(&shown, None, style);
            let text_x = if tabs {
                seg.x0 + lead
            } else {
                seg.center().x - f64::from(tw) / 2.0
            };
            let text_y = seg.y0 + (seg.height() - f64::from(th)) / 2.0;
            #[allow(
                clippy::arithmetic_side_effects,
                reason = "Affine composition is float matrix multiplication; it cannot \
                          overflow or panic"
            )]
            let label_transform = transform * Affine::translate((text_x, text_y));
            text_renderer.draw_style(scene, &shown, ink, label_transform, None, style);
        }

        if face.disabled {
            scene.pop_layer();
        }
        if face.focused && !face.disabled {
            let ring = match face.style {
                SegmentedStyle::Tabs => segs.get(face.selected).copied().unwrap_or(outer),
                SegmentedStyle::Segmented | SegmentedStyle::Quiet => outer,
            };
            scene.stroke(
                &Stroke::new(2.0),
                transform,
                theme.tokens.colors.intent.accent_ink,
                None,
                &tilo_ui_base::surface::edge_outline(ring, metrics.track_radius),
            );
        }
    }

    fn shown_segments(&self) -> Vec<Segment> {
        self.segments
            .iter()
            .enumerate()
            .map(|(i, segment)| match &segment.short {
                Some(short) if self.use_short.get(i).copied().unwrap_or(false) => Segment {
                    label: short.clone(),
                    short: None,
                    icon: segment.icon,
                    hint: segment.hint.clone(),
                    disabled: segment.disabled,
                    description: segment.description.clone(),
                },
                _ => Segment {
                    label: segment.label.clone(),
                    short: None,
                    icon: segment.icon,
                    hint: segment.hint.clone(),
                    disabled: segment.disabled,
                    description: segment.description.clone(),
                },
            })
            .collect()
    }

    pub fn measure_naturals(&mut self, text: &mut TextRenderer) -> bool {
        let naturals = self.metrics.naturals(&self.segments, self.style, text);
        if naturals == self.naturals {
            return false;
        }
        self.naturals = naturals;
        true
    }

    fn handle_key_event(&mut self, key: &KeyEvent, handled: &mut bool) {
        if !self.is_focused || key.state != ElementState::Pressed {
            return;
        }
        let Some(outcome) = self.key_outcome(&key.logical_key, key.repeat) else {
            return;
        };
        self.pressed_into_focus = false;
        *handled = true;
        match outcome {
            KeyOutcome::OpenFold => self.open_fold_menu(),
            KeyOutcome::Cursor(index) => {
                self.cursor = index;
                self.cache_dirty = true;
            }
            KeyOutcome::Toggle(index) => self.toggle_chosen(index),
            KeyOutcome::Select(index) => self.request_selection(index),
        }
    }

    /// What `key` does on the strip while it holds the keyboard: the one decision its key handler
    /// acts on and the window reads to know which segment the person's key reached. A disabled
    /// strip does nothing, and a key held down chooses once, as it was first pressed.
    fn key_outcome(&self, key: &Key, repeat: bool) -> Option<KeyOutcome> {
        if repeat || !self.is_enabled() {
            return None;
        }
        let activates = matches!(key, Key::Named(NamedKey::Enter | NamedKey::Space));
        if self.folded && activates {
            return Some(KeyOutcome::OpenFold);
        }
        let len = self.segments.len();
        let current = if self.chosen.is_some() {
            self.cursor
        } else {
            self.selected
        };
        let none = current >= len;
        let step = |forward: bool| {
            let mut at = if none { len.saturating_sub(1) } else { current };
            for _ in 0..len {
                at = if forward {
                    if at.saturating_add(1) >= len {
                        0
                    } else {
                        at.saturating_add(1)
                    }
                } else {
                    at.checked_sub(1).unwrap_or_else(|| len.saturating_sub(1))
                };
                if self
                    .segments
                    .get(at)
                    .is_some_and(|segment| !segment.disabled)
                {
                    return Some(at);
                }
            }
            None
        };
        let moved = match key {
            Key::Named(NamedKey::ArrowLeft | NamedKey::ArrowUp) if len > 0 => step(false),
            Key::Named(NamedKey::ArrowRight | NamedKey::ArrowDown) if len > 0 => step(true),
            Key::Named(NamedKey::Home) => {
                self.segments.iter().position(|segment| !segment.disabled)
            }
            Key::Named(NamedKey::End) => {
                self.segments.iter().rposition(|segment| !segment.disabled)
            }
            _ => None,
        };
        if self.chosen.is_some() {
            return moved.map(KeyOutcome::Cursor).or_else(|| {
                (activates && self.cursor < len).then_some(KeyOutcome::Toggle(self.cursor))
            });
        }
        moved
            .or((activates && !none).then_some(self.selected))
            .map(KeyOutcome::Select)
    }

    fn handle_pointer_press(
        &mut self,
        state: ElementState,
        handled: &mut bool,
        focus_target: &mut Option<NodeId>,
        node_id: NodeId,
    ) {
        if state != ElementState::Pressed || !self.enabled {
            return;
        }
        // Its action is not the person's to run here: it looks it, takes no focus and keeps its
        // choice, and their press is still sent, to be refused with why, never dropped unseen.
        let refused = !self.is_enabled();
        let pos = self.last_cursor.get();
        if !self.rect.contains(pos) {
            return;
        }
        if self.folded {
            *handled = true;
            if refused {
                self.press_refused(self.selected);
                return;
            }
            self.pressed_into_focus |= !self.is_focused;
            *focus_target = Some(node_id);
            self.open_fold_menu();
            return;
        }
        // The choices the strip could not hold whole open from its trailing control, each whole
        // in that menu (a row whose own menu shares the line names them instead).
        if let Some(more) = self.more_rect.filter(|_| self.overflow_shown)
            && more.contains(pos)
        {
            *handled = true;
            if refused {
                return;
            }
            self.pressed_into_focus |= !self.is_focused;
            *focus_target = Some(node_id);
            self.open_fold_menu();
            return;
        }
        if let Some(index) = self
            .segment_rects
            .iter()
            .position(|segment| segment.contains(pos))
        {
            *handled = true;
            if refused {
                self.press_refused(index);
                return;
            }
            self.pressed_into_focus |= !self.is_focused;
            *focus_target = Some(node_id);
            self.request_selection(index);
        }
    }

    // One deliberate horizontal swipe advances a mode; vertical scrolling and sub-target
    // drags do not change the choice.
    #[must_use]
    pub fn swipe_selection(
        delta: vello::kurbo::Vec2,
        target_size: f64,
        selected: usize,
        count: usize,
    ) -> Option<usize> {
        if count == 0
            || selected >= count
            || delta.x.abs()
                < target_size.max(f64::from(
                    tilo_ui_base::InteractionEnvironment::TOUCH.minimum_target(),
                ))
            || delta.x.abs() < delta.y.abs() * 1.5
        {
            return None;
        }
        let next = if delta.x < 0.0 {
            selected.saturating_add(1).min(count - 1)
        } else {
            selected.saturating_sub(1)
        };
        (next != selected).then_some(next)
    }

    fn handle_touch_event(
        &mut self,
        touch: &winit::event::Touch,
        scale_factor: f64,
        handled: &mut bool,
        focus_target: &mut Option<NodeId>,
        node_id: NodeId,
    ) {
        if !self.is_enabled() {
            self.touch.cancel();
            return;
        }
        if self.folded {
            let at = Point::new(
                touch.location.x / scale_factor,
                touch.location.y / scale_factor,
            );
            if self.target_rect(self.rect).contains(at) {
                *handled = true;
                if touch.phase == winit::event::TouchPhase::Ended {
                    self.pressed_into_focus |= !self.is_focused;
                    *focus_target = Some(node_id);
                    self.open_fold_menu();
                }
            }
            return;
        }
        let targets: Vec<Rect> = self
            .segment_rects
            .iter()
            .map(|rect| self.target_rect(*rect))
            .collect();
        let group = SegmentedTouchGroup::new(0, &targets, self.selected);
        let group = if self.orientation == Orientation::Horizontal && self.chosen.is_none() {
            group
        } else {
            group.tap_only()
        };
        let result = self.touch.handle(touch, scale_factor, &[group]);
        if result.handled() {
            *handled = true;
            if touch.phase == winit::event::TouchPhase::Started {
                self.pressed_into_focus |= !self.is_focused;
                *focus_target = Some(node_id);
            }
        }
        if let SegmentedTouchResult::Selected { index, .. } = result {
            self.request_selection(index);
        }
    }

    fn handle_wheel(&mut self, delta: &MouseScrollDelta, handled: &mut bool) {
        if !self.overflows() || !self.rect.contains(self.last_cursor.get()) {
            return;
        }
        let (dx, dy) = match delta {
            MouseScrollDelta::LineDelta(x, y) => {
                let line = self.metrics.height;
                (f64::from(*x) * line, f64::from(*y) * line)
            }
            MouseScrollDelta::PixelDelta(p) => (p.x, p.y),
        };
        let step = if dx.abs() > dy.abs() { dx } else { dy };
        self.scroll_x -= step;
        self.set_rect_and_partition(self.rect);
        self.cache_dirty = true;
        *handled = true;
    }
}

impl ToggleGroup {
    fn pin_measured_width(&self, taffy: &mut TaffyTree<()>, node: NodeId) -> bool {
        let Some(width) = self
            .measured_width
            .filter(|_| !self.fill && self.chosen.is_none())
        else {
            return false;
        };
        let Ok(style) = taffy.style(node) else {
            return false;
        };
        let width = Dimension::length(width);
        if style.size.width == width {
            return false;
        }
        let mut style = style.clone();
        style.size.width = width;
        taffy.set_style(node, style).is_ok()
    }
}

impl ToggleGroup {
    fn follow_thumb(&mut self, motion: tilo_ui_base::tokens::EffectiveMotion) -> Option<Rect> {
        use tilo_ui_base::{motion::Direction, motion::ListChange};
        let now = tilo_ui_base::motion::frame_now();
        let target = self
            .chosen
            .is_none()
            .then(|| self.segment_rects.get(self.selected).copied())
            .flatten();
        let Some(target) = target else {
            self.thumb_for = NONE_CHOSEN;
            return None;
        };
        let chose_another = self.thumb_for != self.selected
            && self.thumb_for != NONE_CHOSEN
            && self.thumb_for < self.segment_rects.len()
            && self.thumb.target().area() > 0.0;
        if chose_another {
            let timing = ListChange::MOVE.timing(
                Direction::Enter,
                motion,
                tilo_ui_base::motion::input_source(),
            );
            self.thumb.set(target, timing, now);
            if let Some(until) = self.thumb.settles_at() {
                tilo_ui_base::motion::want_frames_until(until);
            }
        } else if self.thumb_for == NONE_CHOSEN || self.thumb.target() != target {
            self.thumb.snap(target);
        }
        self.thumb_for = self.selected;
        self.thumb.is_moving(now).then(|| self.thumb.get(now))
    }
}

impl tilo_ui_base::widget::capability::Narrows for ToggleGroup {
    fn narrow_width(&self) -> Option<f64> {
        (self.can_fold() && self.naturals.len() == self.segments.len()).then(|| self.folded_width())
    }
}

impl Widget for ToggleGroup {
    tilo_ui_base::described!();

    tilo_ui_base::provides!(
        dyn tilo_ui_base::widget::controls::ActionControls,
        dyn tilo_ui_base::widget::capability::Narrows
    );

    fn sync(&mut self, state: &AppModel, root: &ModelPath) {
        if let Some(binding) = &mut self.binding
            && let Pulled::Value(selected) = binding.pull(state, root)
        {
            self.set_selected(selected);
        }
        if let Some(index) = self.choice.as_mut().and_then(|choice| (choice.pull)()) {
            self.set_selected(index);
        }
        if let Some(chosen) = self.chosen_state.as_mut().and_then(|state| (state.pull)()) {
            self.set_chosen(chosen);
        }
    }

    fn set_interaction_environment(
        &mut self,
        environment: tilo_ui_base::interaction::InteractionEnvironment,
    ) {
        if self.interaction != environment {
            self.layout_dirty |= !self.interaction.sizes_alike(environment);
            self.interaction = environment;
            self.cache_dirty = true;
        }
    }

    fn tooltip_target_at(&self, point: Point) -> Option<(Rect, String)> {
        let index = self
            .segment_rects
            .iter()
            .position(|segment| segment.contains(point))?;
        let segment = self.segments.get(index)?;
        let rect = *self.segment_rects.get(index)?;
        (segment.icon.is_some() || segment.hint.is_some() || segment.description.is_some())
            .then(|| (rect, segment.tooltip()))
    }

    fn build_layout(
        &mut self,
        taffy: &mut TaffyTree<()>,
        theme: &Theme,
        node_map: &mut HashMap<NodeId, *mut dyn Widget>,
    ) -> NodeId {
        if self.adopt_theme(theme) {
            self.cache_dirty = true;
        }
        self.measured_width = None;
        if self.orientation == Orientation::Vertical {
            let side = self
                .face_height()
                .max(f64::from(theme.tokens.metrics.min_pointer_target));
            let gap = f64::from(theme.tokens.spacing.s1);
            self.stacked = (side, gap);
            let n = f64_of_usize(self.segments.len().max(1));
            let node = taffy.leaf_node(Style {
                size: Size::from_lengths(f32_of_f64(side), f32_of_f64(side * n + gap * (n - 1.0))),
                flex_shrink: 0.0,
                ..Default::default()
            });
            node_map.insert(node, std::ptr::from_mut::<dyn Widget>(self));
            return node;
        }
        let height = self.strip_height() + self.caption_height;
        let style = Style {
            size: Size {
                width: if self.fill || self.chosen.is_some() {
                    Dimension::percent(1.0)
                } else {
                    Dimension::auto()
                },
                height: if self.chosen.is_some() {
                    Dimension::auto()
                } else {
                    Dimension::length(f32_of_f64(height))
                },
            },
            max_size: Size {
                width: Dimension::percent(1.0),
                height: Dimension::auto(),
            },
            // The press a person hits is never smaller than the toolkit's smallest, whatever room
            // a row offers: a strip measured into its picker is laid out at that picker's width,
            // and a layout asked to fit it into fewer points keeps it at the size a press takes.
            min_size: Size {
                width: Dimension::length(f32_of_f64(self.metrics.min_target)),
                height: Dimension::auto(),
            },
            flex_shrink: if self.style == SegmentedStyle::Tabs {
                1.0
            } else {
                0.0
            },
            ..Default::default()
        };
        taffy.widget_leaf(style, node_map, self)
    }

    fn measure(
        &mut self,
        known: Size<Option<f32>>,
        available: Size<taffy::AvailableSpace>,
        text: &mut TextRenderer,
    ) -> Size<f32> {
        if self.orientation == Orientation::Vertical {
            let (side, gap) = self.stacked;
            let n = f64_of_usize(self.segments.len().max(1));
            return Size {
                width: known.width.unwrap_or(f32_of_f64(side)),
                height: known
                    .height
                    .unwrap_or(f32_of_f64(side * n + gap * (n - 1.0))),
            };
        }
        let intrinsic = f32_of_f64(self.metrics.intrinsic_width(
            &self.segments,
            self.style,
            self.columns,
            text,
        ));
        self.measure_naturals(text);
        if self.chosen.is_some() {
            let width = known.width.unwrap_or(match available.width {
                taffy::AvailableSpace::Definite(width) => width,
                _ => intrinsic,
            });
            let (_, rows) = flow(
                Rect::new(0.0, 0.0, f64::from(width), self.face_height()),
                &self.naturals,
                self.face_height(),
                self.metrics.gap,
            );
            self.rows = rows;
            return Size {
                width,
                height: f32_of_f64(self.strip_height() + self.caption_height),
            };
        }
        let fitted = match available.width {
            taffy::AvailableSpace::Definite(spare) => intrinsic.min(spare.max(0.0)),
            _ => intrinsic,
        };
        // A strip with no room for its words folds into its own picker, and stands in the
        // picker's width rather than in the room it was offered: the row that holds it then makes
        // place for what it paints, and a picker never shrinks under the smallest press a
        // control may take. A strip with room keeps its words.
        let standing =
            if !self.fill && f64::from(fitted) + 0.5 < f64::from(intrinsic) && self.can_fold() {
                f32_of_f64(self.folded_width().max(self.metrics.min_target))
            } else {
                fitted
            };
        // What it answers here is for the room it was offered now, never the width it keeps: a
        // strip measured before its window has a size would otherwise pin that squeezed width
        // and stand at the smallest press, its tabs hidden, once the room comes.
        Size {
            width: known.width.unwrap_or(standing),
            height: known
                .height
                .unwrap_or(f32_of_f64(self.strip_height() + self.caption_height)),
        }
    }

    fn size_before_solve(
        &mut self,
        taffy: &mut TaffyTree<()>,
        node: NodeId,
        text: &mut TextRenderer,
    ) {
        if self.orientation == Orientation::Vertical {
            return;
        }
        self.measure_naturals(text);
        if self.fill || self.chosen.is_some() {
            return;
        }
        // A strip whose choices do not fit folds into its own picker, and the room it is given
        // decides that: its width is what its own measure answers, never a width pinned for it.
        if self.can_fold() {
            return;
        }
        if self.measured_width.is_none() {
            self.measured_width = Some(f32_of_f64(self.metrics.intrinsic_width(
                &self.segments,
                self.style,
                self.columns,
                text,
            )));
        }
        self.pin_measured_width(taffy, node);
    }

    fn apply_layout(&mut self, taffy: &TaffyTree<()>, node: NodeId, origin: Point) {
        self.place(tilo_ui_base::widget::layout_rect(taffy, node, origin));
    }

    fn draw(&mut self, ctx: &mut tilo_ui_base::draw::DrawCtx<'_>) {
        #[allow(
            unused_variables,
            unused_mut,
            reason = "a draw binds only the parts it uses"
        )]
        let (out_scene, out_transform, text_renderer, theme, mut env) = ctx.parts();
        self.drew = true;
        if self.segments.is_empty() || self.segment_rects.len() != self.segments.len() {
            return;
        }

        if self.selected != self.last_selected {
            self.cache_dirty = true;
            self.last_selected = self.selected;
        }
        let thumb = self.follow_thumb(theme.motion());
        if thumb != self.last_thumb {
            self.cache_dirty = true;
            self.last_thumb = thumb;
        }
        if self.focus_visible() != self.last_focused {
            self.cache_dirty = true;
            self.last_focused = self.focus_visible();
        }
        if self.hovered != self.last_hovered {
            self.cache_dirty = true;
            self.last_hovered = self.hovered;
        }
        if self.adopt_theme(theme) {
            self.cache_dirty = true;
            self.measure_naturals(text_renderer);
            self.place(self.outer);
        }
        let colors = &theme.tokens.colors;
        let palette = [
            colors.surfaces.raised,
            colors.surfaces.content,
            colors.text_primary,
            colors.intent.accent_ink,
        ];
        if self.drawn_palette != Some(palette) {
            self.drawn_palette = Some(palette);
            self.cache_dirty = true;
        }
        if !self.cache_dirty && !self.painted.is_empty() {
            self.painted.append(out_scene, out_transform, self.rect);
            return;
        }
        if self.measure_naturals(text_renderer) {
            self.place(self.outer);
        }
        let mut painted = std::mem::take(&mut self.painted);
        let cached = painted.repaint(self.rect);
        if let Some(caption) = &self.caption {
            let style = theme.text(TextRole::Caption);
            let shown = text_renderer.elide_to_width_style(
                caption,
                f32_of_f64(self.outer.width().max(1.0)),
                &style,
            );
            let at = Affine::translate((self.outer.x0, self.outer.y0));
            text_renderer.draw_style(cached, &shown, theme.text_dim, at, None, &style);
        }
        let shown = self.shown_segments();
        let clip = self.overflows();
        if clip {
            cached.push_layer(
                vello::peniko::Fill::NonZero,
                vello::peniko::BlendMode::default(),
                1.0,
                Affine::IDENTITY,
                &self.rect,
            );
        }
        let mut face = SegmentedFace::of_segments(&self.segment_rects, &shown, self.selected)
            .style(self.style)
            .control_size(self.control_size)
            .hovered(self.hovered)
            .focused(self.focus_visible() && self.chosen.is_none())
            .disabled(!self.is_enabled())
            .thumb_at(thumb);
        if let Some(chosen) = &self.chosen {
            face = face.chosen(chosen);
        }
        if self.folded {
            face = face.folded(self.hovered.is_some(), self.menu.is_open());
        }
        Self::paint(cached, Affine::IDENTITY, text_renderer, theme, &face);
        if let Some(more) = self.more_rect.filter(|_| self.overflow_shown) {
            // The strip's own overflow is the toolkit's one overflow control: the choice it
            // could not hold whole opens from here, as every other overflow does.
            let edge = self.metrics.icon.min(more.height());
            tilo_ui_base::icons::draw_icon(
                cached,
                Affine::IDENTITY,
                Rect::from_center_size(more.center(), (edge, edge)),
                tilo_ui_base::icons::Icon::MoreHorizontal,
                theme.text_dim,
                tilo_ui_base::icons::LUCIDE_DEFAULT_STROKE_PX,
            );
        }
        if clip {
            cached.pop_layer();
        }
        if self.chosen.is_some()
            && self.is_focused
            && let Some(seg) = self.segment_rects.get(self.cursor)
        {
            cached.stroke(
                &Stroke::new(2.0),
                Affine::IDENTITY,
                theme.tokens.colors.intent.accent_ink,
                None,
                &tilo_ui_base::surface::edge_outline(*seg, self.metrics.track_radius),
            );
        }
        painted.append(out_scene, out_transform, self.rect);
        self.painted = painted;
    }

    fn needs_animation_frame(&self) -> bool {
        self.thumb.is_moving(tilo_ui_base::motion::frame_now()) || self.menu.needs_animation_frame()
    }

    fn needs_redraw(&self) -> bool {
        self.cache_dirty
            || self.thumb.is_moving(tilo_ui_base::motion::frame_now())
            || self.last_thumb.is_some()
            || self.selected != self.last_selected
            || self.focus_visible() != self.last_focused
            || self.hovered != self.last_hovered
    }

    /// A group the frame left out (scrolled out of its view) rests as it stands: it shows nothing
    /// that could be stale, and its kept paint is of an earlier state, so the draw that brings it
    /// back into view paints it anew.
    fn mark_drawn(&mut self) {
        self.cache_dirty = false;
        if !std::mem::take(&mut self.drew) {
            self.last_selected = self.selected;
            self.last_focused = self.focus_visible();
            self.last_hovered = self.hovered;
            self.last_thumb = None;
            self.painted = tilo_ui_base::widget::CachedPaint::default();
        }
    }

    fn is_layout_dirty(&self) -> bool {
        self.rect == Rect::ZERO || self.layout_dirty
    }

    fn layout_measured(&mut self) {
        self.layout_dirty = false;
    }

    fn handle_event(&mut self, event: &WindowEvent, ctx: &mut tilo_ui_base::widget::EventCtx<'_>) {
        if let WindowEvent::CursorMoved { position, .. } = event {
            self.last_cursor.set(ctx.logical(position));
        }
        if self.fold_menu_event(event, ctx) {
            return;
        }
        match event {
            WindowEvent::KeyboardInput { event, .. } => self.handle_key_event(event, ctx.handled),
            WindowEvent::CursorMoved { position, .. } => {
                let logical_pos = ctx.logical(position);
                self.hovered = if !self.is_enabled() || !self.rect.contains(logical_pos) {
                    None
                } else if self.folded {
                    Some(self.selected)
                } else {
                    self.segment_rects
                        .iter()
                        .position(|segment| segment.contains(logical_pos))
                };
            }
            WindowEvent::CursorLeft { .. } => self.hovered = None,
            WindowEvent::MouseInput {
                state: element_state,
                button: MouseButton::Left,
                ..
            } => self.handle_pointer_press(
                *element_state,
                ctx.handled,
                ctx.focus_target,
                ctx.node_id,
            ),
            WindowEvent::MouseWheel { delta, .. } => self.handle_wheel(delta, ctx.handled),
            WindowEvent::Touch(touch) => {
                self.handle_touch_event(
                    touch,
                    ctx.scale_factor,
                    ctx.handled,
                    ctx.focus_target,
                    ctx.node_id,
                );
            }
            _ => {}
        }
    }

    fn name(&self) -> &'static str {
        "ToggleGroup"
    }

    fn wants_pointer_capture(&self) -> bool {
        self.touch.is_active() || self.menu.is_open()
    }

    /// The folded strip's menu while it is open: it stands over the page as every open menu does.
    fn modal_capture(&self) -> Option<Rect> {
        self.menu.modal_capture()
    }

    fn draw_overlay(&mut self, ctx: &mut tilo_ui_base::draw::DrawCtx<'_>) {
        #[allow(
            unused_variables,
            unused_mut,
            reason = "a draw binds only the parts it uses"
        )]
        let (scene, transform, text_renderer, theme, mut env) = ctx.parts();
        self.draw_fold_menu(scene, transform, (text_renderer, theme, &env));
    }

    fn claims_raw_touch(&self, point: Point) -> bool {
        self.target_rect(self.rect).contains(point)
    }

    fn get_rect(&self) -> Rect {
        if self.caption.is_some() {
            self.outer
        } else {
            self.rect
        }
    }

    fn cursor_shape(&self, point: Point) -> Option<winit::window::CursorIcon> {
        self.segment_rects
            .iter()
            .any(|segment| segment.contains(point))
            .then_some(winit::window::CursorIcon::Pointer)
    }

    fn tooltip_side(&self) -> tilo_ui_base::widget::TooltipSide {
        if self.orientation == Orientation::Vertical {
            tilo_ui_base::widget::TooltipSide::Beside
        } else {
            tilo_ui_base::widget::TooltipSide::Below
        }
    }

    fn is_focusable(&self) -> bool {
        self.is_enabled()
    }
    fn set_focus(&mut self, focused: bool) {
        self.pressed_into_focus &= focused;
        self.is_focused = focused;
    }
    fn is_focused(&self) -> bool {
        self.is_focused
    }

    fn is_enabled(&self) -> bool {
        self.enabled
            && self.action.as_ref().is_none_or(ActionEmitter::is_available)
            && self
                .chosen_action
                .as_ref()
                .is_none_or(ActionEmitter::is_available)
    }

    fn test_id(&self) -> Option<&str> {
        self.id.as_deref()
    }

    fn accessibility(&self) -> Option<tilo_ui_base::a11y::AccessNode> {
        use tilo_ui_base::{a11y::AccessNode, a11y::AccessState, a11y::Role};
        let name = self
            .accessible_name
            .as_deref()
            .and_then(|name| tilo_ui_base::i18n::spoken_name(name, self.name_resolved))
            .or_else(|| self.caption.clone());
        // A folded strip paints one picker, so a reader meets one picker too: the choices are
        // its menu's, and only while that menu is open. The segment shares a folded strip keeps
        // are not hit targets anything can press.
        if self.folded {
            return Some(self.folded_accessibility(name));
        }
        // Segment labels are runtime strings the host gives, not FTL keys, so no lookup.
        let value = if self.chosen.is_some() {
            None
        } else {
            self.segments.get(self.selected).map(|s| s.label.clone())
        };
        // Segments are drawn, not child widgets: each is a synthetic child so assistive
        // technology enumerates the choices, not just the active one.
        let count = self.segments.len();
        let seg_children: Vec<AccessNode> = self
            .segments
            .iter()
            .enumerate()
            .map(|(i, s)| {
                let on = match &self.chosen {
                    Some(chosen) => chosen.get(i).copied().unwrap_or(false),
                    None => i == self.selected,
                };
                let mut node = AccessNode::new(Role::ToggleButton)
                    .with_action_target(self.segment_id(i))
                    .with_name(s.label.clone())
                    .with_icon(s.icon)
                    .with_state(
                        AccessState::new()
                            .checked(on)
                            .disabled(!self.is_enabled() || s.disabled),
                    )
                    .with_position(i.saturating_add(1), count);
                // A choice with a press of its own says what it does, as every control does.
                if let Some(does) = self.presses.get(i).and_then(Press::said) {
                    node = node.with_action(does);
                }
                let node = match s.description.as_deref() {
                    Some(why) => node.with_description(why.to_owned()),
                    None => node,
                };
                // A choice that waits in the strip's own menu behind its overflow stands nowhere
                // to press: it is named, and reaches the person through that menu, never a
                // zero-width node read as a target the row gave no room.
                match self.segment_rects.get(i) {
                    Some(rect) if rect.width() > 0.0 && rect.height() > 0.0 => {
                        node.with_bounds(self.target_rect(*rect))
                    }
                    _ => node,
                }
            })
            .collect();
        let mut state = AccessState::new()
            .focusable(self.is_focusable())
            .focused(self.is_focused())
            .disabled(!self.is_enabled());
        state.expanded = self.folded.then(|| self.menu.is_open());
        Some(
            AccessNode::new(Role::Group)
                .with_optional_name(name)
                .with_optional_value(value)
                .with_state(state)
                .with_children(seg_children),
        )
    }

    fn perform_semantic_action(
        &mut self,
        target: &str,
        action: &tilo_ui_base::a11y::Action,
        _state: &mut tilo_ui_base::widget::Edits<'_>,
        _path: &ModelPath,
    ) -> bool {
        if !self.is_enabled() {
            return false;
        }
        if self.folded && target == self.fold_target() {
            return self.fold_semantic_action(action);
        }
        let prefix = self.segment_prefix();
        let Some(index) = target
            .strip_prefix(&prefix)
            .and_then(|value| value.parse::<usize>().ok())
            .filter(|index| *index < self.segments.len())
        else {
            return false;
        };
        if !matches!(
            action,
            tilo_ui_base::a11y::Action::Activate | tilo_ui_base::a11y::Action::ToggleCheck
        ) {
            return false;
        }
        self.request_selection(index);
        if self.folded {
            self.menu.close();
            self.cache_dirty = true;
        }
        true
    }
}

/// What a key does on a strip holding the keyboard ([`ToggleGroup::key_outcome`]).
#[derive(Clone, Copy)]
enum KeyOutcome {
    /// Opens the menu a folded strip keeps its segments in.
    OpenFold,
    /// Moves the keyboard to a segment of a strip that chooses several.
    Cursor(usize),
    /// Turns a segment of a strip that chooses several on or off.
    Toggle(usize),
    /// Chooses a segment.
    Select(usize),
}

/// What a press on the strip lands on ([`ToggleGroup::pressed_at`]).
#[derive(Clone, Copy)]
enum StripPress {
    /// A segment, or the row of the open menu that chooses it.
    Segment(usize),
    /// The strip, where it chooses nothing.
    Nothing,
}

/// What choosing a segment does ([`ToggleGroup::choosing`]).
#[derive(Clone, Copy)]
enum Choosing {
    /// Nothing: the segment is off, or already the one chosen.
    Nothing,
    /// Runs the segment's own action.
    Press,
    /// Turns the segment of a strip that chooses several on or off.
    Toggle,
    /// Reports the choice to the strip's owner, who shows it ([`ToggleGroup::held`]).
    View,
    /// Runs the strip's action with the segment.
    Emit,
    /// Chooses the segment, and reports it.
    Apply,
}

/// The key `key` names, as a key event carries it.
fn key_of(key: tilo_ui_base::widget::controls::ActivationKey) -> Key {
    use tilo_ui_base::widget::controls::ActivationKey;
    Key::Named(match key {
        ActivationKey::Enter => NamedKey::Enter,
        ActivationKey::Space => NamedKey::Space,
        ActivationKey::Named(named) => named,
    })
}

impl tilo_ui_base::widget::controls::ActionControls for ToggleGroup {
    fn attach_controls(
        &mut self,
        domain: &tilo_ui_base::ControlDomain,
        attachment: tilo_ui_base::control_domain::DomainAttachment,
    ) {
        if let Some(action) = &mut self.action {
            let _ = action.attach(domain, attachment);
        }
        if let Some(action) = &mut self.chosen_action {
            let _ = action.attach(domain, attachment);
        }
        for press in &mut self.presses {
            if let Press::Action(action) = press {
                let _ = action.attach(domain, attachment);
            }
        }
    }
    fn take_control_invocation(&mut self) -> Option<crate::tilo_actions::ControlInvocation> {
        self.action
            .as_mut()
            .and_then(ActionEmitter::take)
            .or_else(|| self.chosen_action.as_mut().and_then(ActionEmitter::take))
            .or_else(|| {
                self.presses.iter_mut().find_map(|press| match press {
                    Press::Action(action) => action.take(),
                    Press::Nothing | Press::View(..) => None,
                })
            })
    }
    fn refresh_control_action_availability(
        &mut self,
        allowed: &std::collections::HashSet<crate::tilo_actions::ActionAddress>,
    ) {
        if let Some(action) = &mut self.action {
            action.refresh_availability(allowed);
        }
        if let Some(action) = &mut self.chosen_action {
            action.refresh_availability(allowed);
        }
        for press in &mut self.presses {
            if let Press::Action(action) = press {
                action.refresh_availability(allowed);
            }
        }
    }
    /// A press on a segment reaches that segment's choice and no other; one on the folded
    /// strip's open menu, the choice of the row under it, which stands outside the strip. The
    /// folded picker and the gaps between segments run nothing of their own.
    fn action_addresses_at(&self, point: Point) -> Option<Vec<crate::tilo_actions::ActionAddress>> {
        Some(match self.pressed_at(point)? {
            StripPress::Segment(row) => self.segment_actions(row),
            StripPress::Nothing => Vec::new(),
        })
    }

    /// A press that chooses another segment, or another row of the folded strip's open menu,
    /// fires the strip's change.
    fn fires_event_at(&self, event: &str, point: Point) -> bool {
        event == "change"
            && matches!(
                self.pressed_at(point),
                Some(StripPress::Segment(row)) if self.fires_change(row)
            )
    }

    /// A key on the strip runs the segment it reaches, as its key handler decides it: Enter or
    /// Space the one the keyboard is on, an arrow, Home or End the one it moves to (a strip that
    /// chooses one runs it there; one that chooses several only moves the keyboard). On the open
    /// menu of a folded strip, Enter runs the row the keyboard is on.
    fn focused_action_addresses(
        &self,
        key: tilo_ui_base::widget::controls::ActivationKey,
    ) -> Option<Vec<crate::tilo_actions::ActionAddress>> {
        Some(match self.keyed(key) {
            Some(row) => self.segment_actions(row),
            None => Vec::new(),
        })
    }

    /// A key that chooses another segment, or picks another row of the folded strip's open
    /// menu, fires the strip's change.
    fn fires_event_on_activation(
        &self,
        event: &str,
        key: tilo_ui_base::widget::controls::ActivationKey,
    ) -> bool {
        event == "change" && self.keyed(key).is_some_and(|row| self.fires_change(row))
    }

    fn control_action_bindings(&self) -> Vec<ControlBindingMetadata> {
        let segments = self.segment_bindings();
        if !self.folded {
            return segments;
        }
        // A folded strip is one picker: the picker is the control in sight, and the choices are
        // its menu's — effect-capable controls themselves only while that menu is open.
        let mut bindings = vec![ControlBindingMetadata::semantic(self.fold_target())];
        if self.menu.is_open() {
            bindings.extend(segments);
        }
        bindings
    }
}

impl ToggleGroup {
    /// What a press at `point` lands on: the row of the open menu under it, else the segment
    /// under it, else nothing the strip chooses (the folded picker, a gap between segments).
    /// `None` off the strip.
    fn pressed_at(&self, point: Point) -> Option<StripPress> {
        if let Some(row) = self.menu.item_at([point.x, point.y]) {
            return Some(StripPress::Segment(row));
        }
        if !self.rect.contains(point) {
            return None;
        }
        if self.folded {
            return Some(StripPress::Nothing);
        }
        Some(
            self.segment_rects
                .iter()
                .position(|rect| rect.contains(point))
                .map_or(StripPress::Nothing, StripPress::Segment),
        )
    }

    /// The segment `key` chooses on the strip holding the keyboard: the row the keyboard is on in
    /// the folded strip's open menu, which Enter picks; else the one the key handler selects or
    /// turns on or off. None for a key that only opens the menu or moves the keyboard.
    fn keyed(&self, key: tilo_ui_base::widget::controls::ActivationKey) -> Option<usize> {
        if self.menu.is_open() {
            return self
                .menu
                .hovered()
                .filter(|_| key == tilo_ui_base::widget::controls::ActivationKey::Enter);
        }
        match self.key_outcome(&key_of(key), false)? {
            KeyOutcome::Select(row) | KeyOutcome::Toggle(row) => Some(row),
            KeyOutcome::OpenFold | KeyOutcome::Cursor(_) => None,
        }
    }

    /// The actions choosing segment `row` runs: none for one that is off.
    fn segment_actions(&self, row: usize) -> Vec<crate::tilo_actions::ActionAddress> {
        if !self.enabled
            || self
                .segments
                .get(row)
                .is_none_or(|segment| segment.disabled)
        {
            return Vec::new();
        }
        let segment = self.segment_id(row);
        tilo_ui_base::widget::controls::bound_addresses(
            self.segment_bindings()
                .into_iter()
                .filter(|binding| binding.control_id == segment),
        )
    }

    /// The binding of each segment's own action, where the strip has one.
    fn segment_bindings(&self) -> Vec<ControlBindingMetadata> {
        let per_segment: Vec<ControlBindingMetadata> = self
            .presses
            .iter()
            .enumerate()
            .filter_map(|(index, press)| match press {
                Press::Action(action) => Some(action.metadata(self.segment_id(index))),
                Press::View(_, Some(address), _) => Some(ControlBindingMetadata {
                    control_id: self.segment_id(index),
                    kind: tilo_ui_base::widget::ControlBindingKind::Action(address.clone()),
                }),
                Press::Nothing | Press::View(_, None, _) => None,
            })
            .collect();
        if !per_segment.is_empty() {
            return per_segment;
        }
        if let Some(action) = &self.chosen_action {
            return (0..self.segments.len())
                .map(|index| action.metadata(self.segment_id(index)))
                .collect();
        }
        let Some(action) = &self.action else {
            if self.choice.is_none() {
                return Vec::new();
            }
            return (0..self.segments.len())
                .map(|index| ControlBindingMetadata {
                    control_id: self.segment_id(index),
                    kind: tilo_ui_base::widget::ControlBindingKind::SemanticAction(
                        self.segment_id(index),
                    ),
                })
                .collect();
        };
        (0..self.segments.len())
            .map(|index| action.metadata(self.segment_id(index)))
            .collect()
    }
}

#[cfg(any(test, feature = "test-support"))]
pub mod test_support {
    #![allow(
        dead_code,
        unused_imports,
        clippy::arithmetic_side_effects,
        clippy::disallowed_methods,
        clippy::expect_used,
        clippy::float_cmp,
        clippy::implicit_hasher,
        clippy::indexing_slicing,
        clippy::must_use_candidate,
        clippy::needless_pass_by_value,
        clippy::panic,
        clippy::unused_self,
        clippy::unwrap_used,
        clippy::wildcard_imports,
        reason = "test-support helpers are compiled for every test build whether or not a test uses this one"
    )]
    use super::*;
    use std::cell::*;
    use std::collections::*;
    use std::path::*;
    use std::rc::*;
    use std::sync::atomic::*;
    use std::sync::*;
    use std::time::*;
    use taffy::{AvailableSpace, Size};
    use tilo_ui::widget::*;
    use tilo_ui::*;
    use tilo_ui_base::a11y::*;
    use tilo_ui_base::component::Event;
    use tilo_ui_base::component::*;
    use tilo_ui_base::icons::*;
    use tilo_ui_base::interaction::*;
    use tilo_ui_base::paint::*;
    use tilo_ui_base::presence::*;
    use tilo_ui_base::tokens::*;
    use tilo_ui_base::widget::*;
    use tilo_ui_base::*;
    use tilo_ui_controls::testing::Dispatch;
    use vello::kurbo::*;
    use vello::*;
    use winit::event::*;
    use winit::keyboard::*;
    /// The appearance setting's choose action, which a strip of its cases runs.
    pub fn appearance_binding() -> crate::tilo_actions::ActionBinding<usize> {
        let spec = crate::tilo_actions::ActionSpec::typed_operation(
            "choose",
            "Appearance",
            "Choose the appearance",
            crate::tilo_actions::OperationKind::Effect,
            "fixture.appearance",
            vec![],
            |_| {
                crate::tilo_actions::EncodedAction::encode_operation("fixture.appearance", &())
                    .unwrap()
            },
        );
        let resource = crate::tilo_actions::ResourceSpec::new("fixture", "fixture", "Fixture")
            .with_action(spec.clone());
        crate::tilo_actions::ActionBinding::new(&resource, &spec, |_: usize| serde_json::Map::new())
            .unwrap()
    }
    pub fn group_at(segments: Vec<Segment>, selected: usize, rect: Rect) -> ToggleGroup {
        let mut g = ToggleGroup::new(segments, selected);
        g.rect = rect;
        g.outer = rect;
        let n = g.segments.len();
        if n > 0 {
            let w = rect.width() / f64_of_usize(n);
            let last = n.saturating_sub(1);
            g.segment_rects = (0..n)
                .map(|i| {
                    let x0 = rect.x0 + f64_of_usize(i) * w;
                    let x1 = if i == last {
                        rect.x1
                    } else {
                        rect.x0 + f64_of_usize(i.saturating_add(1)) * w
                    };
                    Rect::new(x0, rect.y0, x1, rect.y1)
                })
                .collect();
        }
        g
    }
    pub fn touch(phase: winit::event::TouchPhase, point: Point) -> WindowEvent {
        WindowEvent::Touch(winit::event::Touch {
            device_id: winit::event::DeviceId::dummy(),
            phase,
            location: winit::dpi::PhysicalPosition::new(point.x, point.y),
            force: None,
            id: 7,
        })
    }
}

#[cfg(test)]
#[path = "toggle_group_tests.rs"]
mod tests;

/// What a strip's tests read of it from outside the module.
#[cfg(feature = "test-support")]
impl ToggleGroup {
    /// Where each segment stands on the strip.
    #[must_use]
    pub fn test_segment_rects(&self) -> &[vello::kurbo::Rect] {
        &self.segment_rects
    }

    /// Stand the segments where a test wants them.
    pub fn test_set_segment_rects(&mut self, rects: Vec<vello::kurbo::Rect>) {
        self.segment_rects = rects;
    }

    /// The thumb that slides between segments.
    #[must_use]
    pub fn test_thumb(&self) -> &tilo_ui_base::motion::MotionValue<vello::kurbo::Rect> {
        &self.thumb
    }
}
