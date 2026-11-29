//! The app's parts in a window's bar ([`crate::window_toolbar`]): back and forward, the location,
//! and the actions, laid out across one row and drawn with the window's own icon button
//! ([`super::window_controls::paint_icon_button`]). At most
//! [`MAX_ACTIONS`](crate::window_toolbar::MAX_ACTIONS) actions stand in the row, fewer when the
//! location would be squeezed; the rest are in the menu of a trailing overflow button. Every button
//! names its outcome in a tooltip ([`ToolbarRow::tooltip_at`]).
use vello::Scene;
use vello::kurbo::{Affine, Point, Rect};
use winit::event::{ElementState, WindowEvent};
use winit::keyboard::{Key, NamedKey};

use super::breadcrumb::Breadcrumb;
use super::window_controls::{ButtonFace, CONTROL_GAP, CONTROL_PX, paint_icon_button};
use tilo_ui::{widget::toggle_group::SegmentedFace, widget::toggle_group::ToggleGroup};
use tilo_ui_base::icons::Icon;
use tilo_ui_base::motion::CrossFade;
use tilo_ui_base::widget::Widget;
use tilo_ui_controls::{widget::autocomplete::Suggestion, widget::autocomplete::SuggestionList};
use tilo_ui_controls::{widget::context_menu::ContextMenu, widget::context_menu::MenuItem};
use tilo_ui_controls::{
    widget::text_input::AccessoryAction, widget::text_input::FieldFace,
    widget::text_input::TextInput,
};

use tilo_process_services::time::Instant;
use tilo_ui::{window_toolbar::ToolbarEvent, window_toolbar::WindowToolbar};
use tilo_ui_base::text_render::TextRenderer;
use tilo_ui_base::theme::Theme;
use tilo_ui_base::{tokens::MotionSource, tokens::TextRole};

mod access;
pub(crate) mod layout;
mod paint;
mod part_change;
mod reactions;
mod strip;
use layout::{
    LocationForms, LocationLead, MeasureKey, Measured, Part, Parts, ViewsMeasure, location_chrome,
};
pub(crate) use paint::labelled_face;
#[cfg(test)]
use paint::shows_on;
#[cfg(test)]
use tilo_ui::widget::location_label::edited_word;
use tilo_ui::{widget::location_label::LocationLabel, widget::location_label::trailing_word};
use tilo_ui::{
    widget::picker_face::LOCATION_ICON_PX, widget::picker_face::LocationLift,
    widget::picker_face::PickerText, widget::picker_face::paint_picker,
    widget::picker_face::picker_width,
};

pub const SIDEBAR_TARGET: &str = "window-toolbar-sidebar";
pub const BACK_TARGET: &str = "window-toolbar-back";
pub const FORWARD_TARGET: &str = "window-toolbar-forward";
pub const LOCATION_TARGET: &str = "window-toolbar-location";
pub const ACTION_TARGET_PREFIX: &str = "window-toolbar-action:";
pub const OVERFLOW_TARGET: &str = "window-toolbar-more";
pub const SEGMENT_TARGET_PREFIX: &str = "window-toolbar-level:";
pub const SUGGESTION_TARGET_PREFIX: &str = "window-toolbar-suggestion:";
pub const CHOICE_TARGET_PREFIX: &str = "window-toolbar-choice:";
pub const LEADING_TARGET_PREFIX: &str = "window-toolbar-leading:";
pub const VIEW_TARGET_PREFIX: &str = "window-toolbar-view:";
pub const VIEWS_MENU_TARGET: &str = "window-toolbar-views";
pub const NOTICE_TARGET_PREFIX: &str = "window-toolbar-notice:";

const VIEWS_SIZE: tilo_ui_controls::widget::ControlSize =
    tilo_ui_controls::widget::ControlSize::Small;

const SECTION_GAP: f64 = tilo_ui_base::tokens::Spacing::BASE.s2 as f64;
/// The least a location that names nothing takes: below it the bar keeps its buttons.
pub(crate) const MIN_LOCATION_PX: f64 =
    tilo_ui_base::tokens::Metrics::BASE.location_min_width as f64;
/// The width a location's edited field measures its text in, so its padding stays its own.
const FIELD_LOCATION_PX: f64 =
    tilo_ui_base::tokens::Metrics::BASE.location_comfortable_width as f64;

#[derive(Clone, Debug, PartialEq, Eq)]
enum MenuEntry {
    Sidebar,
    Forward,
    Action(usize),
    Leading(usize),
    View(usize),
    Item(String, usize),
    Choice(usize),
}

fn menu_item(action: &tilo_ui::window_toolbar::ToolbarAction) -> MenuItem {
    let mut item = if action.destructive {
        MenuItem::destructive_selection(action.name.clone())
    } else {
        MenuItem::selection(action.name.clone())
    }
    .with_enabled(action.enabled);
    if let Some(icon) = Icon::from_name(&action.icon) {
        item = item.with_icon(icon);
    }
    if action.toggles || action.on {
        item = item.with_checked(action.on);
    }
    if !action.detail.is_empty() {
        item = item.with_detail(action.detail.clone());
    }
    item
}

fn listed_entries(
    action: &tilo_ui::window_toolbar::ToolbarAction,
    entry: MenuEntry,
) -> Vec<MenuEntry> {
    if action.items.is_empty() {
        return vec![entry];
    }
    (0..action.items.len())
        .map(|j| MenuEntry::Item(action.id.clone(), j))
        .collect()
}

fn menu_rows(
    (items, entries): (&mut Vec<MenuItem>, &mut Vec<Option<MenuEntry>>),
    action: &tilo_ui::window_toolbar::ToolbarAction,
    entry: MenuEntry,
) {
    if action.items.is_empty() {
        items.push(menu_item(action));
        entries.push(Some(entry));
        return;
    }
    if !items.is_empty() {
        items.push(MenuItem::separator());
        entries.push(None);
    }
    items.push(MenuItem::caption(action.name.clone()));
    entries.push(None);
    if !action.detail.is_empty() {
        items.push(MenuItem::caption(action.detail.clone()));
        entries.push(None);
    }
    items.extend(action.items.iter().map(menu_item));
    entries.extend(listed_entries(action, entry).into_iter().map(Some));
}

pub struct ToolbarRow {
    shown: Option<(u64, WindowToolbar)>,
    fade: CrossFade<Option<u64>>,
    outgoing: Option<(WindowToolbar, Parts)>,
    changed_from: Option<(WindowToolbar, Parts)>,
    part_changes: part_change::PartChanges,
    row: Rect,
    parts: Parts,
    measured: bool,
    hover: Option<Part>,
    pressed: Option<Part>,
    pressed_action: Option<String>,
    field: Option<TextInput>,
    heard: String,
    crumbs: Option<(Vec<String>, Breadcrumb)>,
    menu: ContextMenu,
    menu_entries: Vec<Option<MenuEntry>>,
    choice_trigger: Rect,
    menu_part: Option<Part>,
    menu_action: Option<String>,
    views_size: Option<Measured>,
    suggestions: SuggestionList,
    suggestion_values: Vec<String>,
    suggestions_dismissed: bool,
    pointer: Point,
    touched: Option<(u64, usize)>,
    popup_area: Rect,
    events: Vec<(u64, ToolbarEvent)>,
    drafts: Vec<(u64, ToolbarEvent)>,
    compact: bool,
    strip: strip::NoticeStrip,
    reactions: reactions::RowReactions,
    /// The location was pressed while the bar lifts the window: it acts when
    /// it ends, so a press that becomes a carry never starts an edit or goes
    /// somewhere ([`Self::cancel_press`]).
    location_press: Option<Point>,
    labels: Vec<tilo_ui::window_toolbar::BarLabel>,
}

impl Default for ToolbarRow {
    fn default() -> Self {
        Self::new()
    }
}

impl ToolbarRow {
    pub(crate) fn new() -> Self {
        Self {
            shown: None,
            fade: CrossFade::new(None),
            outgoing: None,
            changed_from: None,
            part_changes: part_change::PartChanges::default(),
            row: Rect::ZERO,
            parts: Parts::default(),
            measured: false,
            hover: None,
            pressed: None,
            pressed_action: None,
            field: None,
            heard: String::new(),
            crumbs: None,
            menu: ContextMenu::new(),
            menu_entries: Vec::new(),
            choice_trigger: Rect::ZERO,
            menu_part: None,
            menu_action: None,
            views_size: None,
            suggestions: SuggestionList::new(),
            suggestion_values: Vec::new(),
            suggestions_dismissed: false,
            pointer: Point::ZERO,
            touched: None,
            popup_area: Rect::ZERO,
            events: Vec::new(),
            drafts: Vec::new(),
            compact: false,
            strip: strip::NoticeStrip::default(),
            reactions: reactions::RowReactions::default(),
            location_press: None,
            labels: Vec::new(),
        }
    }

    pub(crate) fn painted_labels(&self) -> &[tilo_ui::window_toolbar::BarLabel] {
        &self.labels
    }

    pub(crate) fn cancel_press(&mut self) {
        self.pressed = None;
        self.pressed_action = None;
        self.location_press = None;
    }

    pub(crate) fn control_hit(&self, p: Point) -> bool {
        self.active_toolbar_shown() && self.hit_part(p).is_some_and(|part| part != Part::Location)
    }

    fn active_toolbar_shown(&self) -> bool {
        self.toolbar().is_some()
    }

    pub(crate) fn close_popups(&mut self) -> bool {
        let mut closed = false;
        if self.menu.is_open() {
            self.close_menu();
            closed = true;
        }
        if self.picking() {
            self.close_picker();
            closed = true;
        }
        if self.suggestions_open() {
            self.dismiss_suggestions();
            closed = true;
        }
        closed
    }

    pub(crate) fn show(
        &mut self,
        tab: u64,
        toolbar: Option<&WindowToolbar>,
        theme_motion: tilo_ui_base::tokens::EffectiveMotion,
        now: Instant,
    ) {
        // A notice stands in the location's place, unless the location is
        // being edited: the field keeps what the person is typing. In a
        // compact window it has a strip of its own under the row, and the
        // row stands as it does without one.
        let editing =
            self.field.is_some() && self.shown.as_ref().map(|(shown, _)| *shown) == Some(tab);
        let compact = self.compact;
        self.strip.offer(
            toolbar
                .and_then(|toolbar| toolbar.notice.as_ref())
                .filter(|_| compact),
            theme_motion,
        );
        let next = toolbar.map(|toolbar| {
            if editing || compact {
                (
                    tab,
                    WindowToolbar {
                        notice: None,
                        ..toolbar.clone()
                    },
                )
            } else {
                (tab, toolbar.presented())
            }
        });
        let next_tab = next.as_ref().map(|(tab, _)| *tab);
        let previous_tab = self.shown.as_ref().map(|(tab, _)| *tab);
        if next_tab != previous_tab {
            self.abandon_edit();
            self.close_menu();
            self.hover = None;
            self.pressed = None;
            self.pressed_action = None;
            self.outgoing = self
                .shown
                .take()
                .map(|(_, toolbar)| (toolbar, self.parts.clone()));
            if previous_tab.is_some() {
                self.fade
                    .show(next_tab, theme_motion, MotionSource::Pointer, now);
            } else {
                self.fade = CrossFade::new(next_tab);
            }
            self.changed_from = None;
            self.part_changes.clear();
        } else if self.changed_from.is_none()
            && self.row.area() > 0.0
            && let (Some((_, was)), Some((_, toolbar))) = (self.shown.as_ref(), next.as_ref())
            && was != toolbar
        {
            self.changed_from = Some((was.clone(), self.parts.clone()));
        }
        self.shown = next;
        self.sync_crumbs();
        self.sync_suggestions();
    }

    fn sync_crumbs(&mut self) {
        let labels: Vec<String> = self
            .toolbar()
            .and_then(|toolbar| toolbar.location.as_ref())
            .map(|location| {
                location
                    .segments
                    .iter()
                    .map(|segment| segment.label.clone())
                    .collect()
            })
            .unwrap_or_default();
        if labels.is_empty() {
            self.crumbs = None;
        } else if self
            .crumbs
            .as_ref()
            .is_none_or(|(built, _)| *built != labels)
        {
            self.crumbs = Some((
                labels.clone(),
                Breadcrumb::new(labels).with_role(TextRole::Body),
            ));
        }
    }

    fn sync_suggestions(&mut self) {
        let suggestions = self
            .toolbar()
            .and_then(|toolbar| toolbar.location.as_ref())
            .map(|location| location.suggestions.clone())
            .unwrap_or_default();
        let values: Vec<String> = suggestions.iter().map(|s| s.value.clone()).collect();
        if self.field.is_none() || suggestions.is_empty() {
            self.suggestions.clear();
            self.suggestion_values.clear();
            self.suggestions_dismissed = false;
            return;
        }
        if values == self.suggestion_values {
            return;
        }
        self.suggestions_dismissed = false;
        let rows = suggestions
            .iter()
            .map(|suggestion| {
                let mut row =
                    Suggestion::labelled(suggestion.value.clone(), suggestion.label.clone());
                if let Some(icon) = suggestion.icon.as_deref().and_then(Icon::from_name) {
                    row = row.with_icon(icon);
                }
                if !suggestion.detail.is_empty() {
                    row = row.with_subtitle(suggestion.detail.clone());
                }
                row
            })
            .collect();
        self.suggestions.set_rows(rows);
        self.suggestions.set_highlight(None);
        self.suggestion_values = values;
        self.place_suggestions();
    }

    fn place_suggestions(&mut self) {
        self.suggestions.set_anchor(self.parts.location);
        if self.popup_area.area() > 0.0 {
            self.suggestions.set_viewport(self.popup_area);
        }
    }

    fn suggestions_open(&self) -> bool {
        self.field.is_some() && !self.suggestions_dismissed && self.suggestions.has_content()
    }

    fn dismiss_suggestions(&mut self) {
        self.suggestions_dismissed = true;
        self.suggestions.set_highlight(None);
        self.touched = None;
    }

    pub(crate) fn set_popup_area(&mut self, area: Rect) {
        self.popup_area = area;
        self.place_suggestions();
    }

    pub(crate) fn measure_views(&mut self, theme: &Theme) -> bool {
        if self.measure_reactions(theme) {
            self.lay_out(self.row);
            self.measure_views(theme);
            return true;
        }
        let labels: Vec<String> = self
            .toolbar()
            .and_then(|toolbar| toolbar.views.as_ref())
            .map(|views| views.choices.iter().map(|v| v.label.clone()).collect())
            .unwrap_or_default();
        let location = self.toolbar().and_then(|toolbar| toolbar.location.as_ref());
        let forms: Vec<String> = location
            .filter(|location| !location.label.is_empty() && location.segments.is_empty())
            .map(|location| {
                std::iter::once(location.label.clone())
                    .chain(location.shorter.iter().cloned())
                    .collect()
            })
            .unwrap_or_default();
        let name = location
            .and_then(|location| location.segments.last())
            .map(|segment| segment.label.clone());
        let words = |actions: &[tilo_ui::window_toolbar::ToolbarAction]| -> Vec<(String, bool)> {
            actions
                .iter()
                .map(|action| {
                    (
                        if action.labelled {
                            action.name.clone()
                        } else {
                            String::new()
                        },
                        action.primary,
                    )
                })
                .collect()
        };
        let leading = self
            .toolbar()
            .map_or_else(Vec::new, |toolbar| words(&toolbar.leading));
        let actions = self
            .toolbar()
            .map_or_else(Vec::new, |toolbar| words(&toolbar.actions));
        let key = MeasureKey {
            labels,
            leading,
            actions,
            forms,
            name,
            editable: location.is_some_and(|location| location.editable),
            picker: location
                .is_some_and(|location| !location.editable && !location.choices.is_empty()),
            lead: location.map_or(LocationLead::None, LocationLead::of),
            notice: self
                .toolbar()
                .and_then(|toolbar| toolbar.notice.as_ref())
                .map(|notice| {
                    notice
                        .actions
                        .iter()
                        .map(|action| action.name.clone())
                        .collect()
                })
                .unwrap_or_default(),
            trailing: location.and_then(trailing_word),
            text_scale: theme.text_scale.to_bits(),
        };
        if key.labels.is_empty()
            && key.forms.is_empty()
            && key.name.is_none()
            && key.leading.iter().all(|(name, _)| name.is_empty())
            && key.actions.iter().all(|(name, _)| name.is_empty())
        {
            let had = self.views_size.take().is_some();
            if had {
                self.lay_out(self.row);
            }
            return had;
        }
        if self
            .views_size
            .as_ref()
            .is_some_and(|measured| measured.key == key)
        {
            return false;
        }
        let measured = tilo_ui_base::text_render::with_layout_renderer(theme, |text| {
            let labels: Vec<&str> = key.labels.iter().map(String::as_str).collect();
            let tabs = SegmentedFace::tab_widths(&labels, VIEWS_SIZE, text, theme);
            let actions = key
                .notice
                .iter()
                .map(|name| labelled_face(Rect::ZERO, name, false).intrinsic_width(text, theme))
                .collect();
            let style = theme.text(TextRole::Body);
            let mut width = |label: &str| f64::from(text.measure_style(label, None, &style).0);
            let forms = LocationForms {
                text: key.forms.iter().map(|form| width(form)).collect(),
                name: key.name.as_deref().map(|name| width(name)),
                chrome: location_chrome((key.editable, key.picker, key.lead), theme),
                actions,
                trailing: key
                    .trailing
                    .as_deref()
                    .map(|word| (width(word), f64::from(theme.tokens.spacing.s2))),
            };
            let widest = labels.iter().map(|label| width(label)).fold(0.0, f64::max);
            let views = (!labels.is_empty()).then_some(ViewsMeasure {
                strip: (
                    tabs.iter().sum::<f64>().ceil(),
                    SegmentedFace::height(VIEWS_SIZE, theme).min(CONTROL_PX),
                ),
                menu: picker_width(widest, theme),
                location: Some(picker_width(0.0, theme)),
            });
            let mut widths = |names: &[(String, bool)]| -> Vec<f64> {
                names
                    .iter()
                    .map(|(name, primary)| {
                        if name.is_empty() {
                            0.0
                        } else {
                            labelled_face(Rect::ZERO, name, *primary).intrinsic_width(text, theme)
                        }
                    })
                    .collect()
            };
            let leading = widths(&key.leading);
            let actions = widths(&key.actions);
            (views, forms, tabs, leading, actions)
        });
        let (views, forms, tabs, leading, actions) = measured;
        self.views_size = Some(Measured {
            key,
            views,
            forms,
            tabs,
            leading,
            actions,
        });
        self.lay_out(self.row);
        true
    }

    pub fn toolbar(&self) -> Option<&WindowToolbar> {
        self.shown.as_ref().map(|(_, toolbar)| toolbar)
    }

    /// Whether the location stands cut short of its name or a leading action gave up its place
    /// in the row: what a strip's "+" beside the parts costs them. A bar that can give the row
    /// more width asks before it keeps it.
    pub fn parts_yield(&self) -> bool {
        let whole = self
            .views_size
            .as_ref()
            .map_or(MIN_LOCATION_PX, |measured| measured.forms.whole());
        let cut = self
            .toolbar()
            .is_some_and(|toolbar| toolbar.location.is_some())
            && whole > self.parts.location.width();
        cut || self.parts.leading.iter().any(|rect| rect.area() <= 0.0)
    }

    /// Whether the row, laid out across the room it was given, folds what its toolbar declares:
    /// an action, a leading action or a view in the overflow menu, or the location cut short of
    /// the form it names itself in. A row that folds nothing stands what the toolbar asked for
    /// where it was asked for.
    pub(crate) fn folds(&self) -> bool {
        let Some(toolbar) = self.toolbar() else {
            return false;
        };
        !self.parts.folds_nothing(toolbar)
            || (toolbar.location.is_some()
                && (self.parts.location.area() <= 0.0 || self.parts_yield()))
    }

    /// Whether the row stands in its compact presentation, the one a window too narrow for its
    /// bar takes ([`crate::part_row::PartRow::refresh`]): a notice in a strip under the row, one
    /// reaction pill.
    #[cfg(any(test, feature = "test-support"))]
    pub fn is_compact(&self) -> bool {
        self.compact
    }

    pub(crate) fn take_measured(&mut self) -> bool {
        std::mem::take(&mut self.measured)
    }

    pub(crate) fn lay_out(&mut self, row: Rect) {
        self.row = row;
        let unmeasured = LocationForms::default();
        let (views, forms, labels, action_labels) =
            self.views_size
                .as_ref()
                .map_or((None, &unmeasured, &[][..], &[][..]), |measured| {
                    (
                        measured.views,
                        &measured.forms,
                        measured.leading.as_slice(),
                        measured.actions.as_slice(),
                    )
                });
        let (app_row, reactions, reaction_add) = self.place_reactions(row);
        self.parts = self
            .toolbar()
            .map(|toolbar| Parts::lay_out(toolbar, app_row, views, (forms, labels, action_labels)))
            .unwrap_or_default();
        self.parts.reactions = reactions;
        self.parts.reaction_add = reaction_add;
        if let Some(Measured { tabs, .. }) = self.views_size.as_ref()
            && let Some(strip_x0) = self.parts.views.first().map(|tab| tab.x0)
            && tabs.len() == self.parts.views.len()
        {
            let mut x = strip_x0;
            for (tab, width) in self.parts.views.iter_mut().zip(tabs) {
                *tab = Rect::new(x, tab.y0, x + width, tab.y1);
                x = tab.x1;
            }
        }
        let location = self.parts.location;
        if let Some(field) = self.field.as_mut() {
            if location.area() > 0.0 {
                field.apply_layout_external(location);
                self.place_suggestions();
            } else {
                self.abandon_edit();
            }
        }
        let anchor = match self.menu_part {
            Some(Part::Action(_) | Part::Leading(_)) => self.menu_button_rect(),
            Some(Part::Location) => self.choice_anchor(),
            Some(Part::ViewsMenu) => self.parts.views_menu,
            _ => self.parts.overflow,
        };
        if anchor.area() <= 0.0 {
            self.close_menu();
        } else if self.menu.is_open() {
            self.menu.reanchor(anchor, self.popup_area);
        }
    }

    fn has_choices(&self) -> bool {
        self.toolbar()
            .and_then(|toolbar| toolbar.location.as_ref())
            .is_some_and(|location| !location.editable && !location.choices.is_empty())
    }

    pub(crate) fn choices_open(&self) -> bool {
        self.menu.is_open() && self.menu_part == Some(Part::Location)
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn menu_labels(&self) -> Vec<String> {
        if !self.menu.is_open() {
            return Vec::new();
        }
        self.menu
            .items()
            .iter()
            .filter_map(MenuItem::label)
            .map(str::to_owned)
            .collect()
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn menu_row(&self, label: &str) -> Option<Rect> {
        if !self.menu.is_open() {
            return None;
        }
        let index = self
            .menu
            .items()
            .iter()
            .position(|item| item.label() == Some(label))?;
        self.menu.item_rect(index)
    }

    fn choice_anchor(&self) -> Rect {
        let part = self.parts.location;
        if part.area() <= 0.0 {
            return Rect::ZERO;
        }
        let trigger = self.choice_trigger.intersect(part);
        if trigger.width() > 0.0 && trigger.height() > 0.0 {
            trigger
        } else {
            part
        }
    }

    fn open_choices(&mut self) -> bool {
        let Some(location) = self
            .toolbar()
            .and_then(|toolbar| toolbar.location.as_ref())
            .filter(|location| !location.editable && !location.choices.is_empty())
        else {
            return false;
        };
        let mut items = Vec::with_capacity(location.choices.len() + 2);
        let mut rows = Vec::with_capacity(location.choices.len() + 2);
        for (index, choice) in location.choices.iter().enumerate() {
            if choice.separated && index > 0 {
                items.push(MenuItem::separator());
                rows.push(None);
            }
            items.push(MenuItem::selection(choice.label.clone()).with_checked(choice.current));
            rows.push(Some(MenuEntry::Choice(index)));
        }
        let anchor = self.choice_anchor();
        if anchor.area() <= 0.0 {
            return false;
        }
        self.menu.set_items(items);
        self.menu
            .set_align(tilo_ui_controls::widget::PanelAlign::Leading);
        self.menu.open_anchored(anchor, self.popup_area);
        self.menu_entries = rows;
        self.menu_part = Some(Part::Location);
        true
    }

    fn commit_choice(&mut self, index: usize) -> bool {
        let Some(value) = self
            .toolbar()
            .and_then(|toolbar| toolbar.location.as_ref())
            .filter(|location| !location.editable)
            .and_then(|location| location.choices.get(index))
            .map(|choice| choice.value.clone())
        else {
            return false;
        };
        self.menu.close();
        self.push(ToolbarEvent::Commit { text: value });
        true
    }

    fn end_edit(&mut self) {
        self.field = None;
        self.heard.clear();
        self.suggestions.clear();
        self.suggestion_values.clear();
        self.suggestions_dismissed = false;
        self.touched = None;
    }

    pub fn parts(&self) -> &Parts {
        &self.parts
    }

    pub(crate) fn set_compact(&mut self, compact: bool) {
        self.compact = compact;
    }

    pub fn strip_height(&self) -> f64 {
        self.strip.height()
    }

    pub(crate) fn measure_strip(&mut self, theme: &Theme, width: f64) -> bool {
        self.strip.measure(theme, width)
    }

    pub(crate) fn place_strip(&mut self, rect: Rect) {
        self.strip.place(rect);
    }

    pub fn strip_rect(&self) -> Rect {
        self.strip.rect()
    }

    pub fn strip_notice(
        &self,
    ) -> Option<(
        &tilo_ui::window_toolbar::ToolbarNotice,
        Rect,
        bool,
        Vec<Rect>,
    )> {
        let notice = self.strip.notice()?;
        Some((
            notice,
            self.strip.text_rect(),
            self.strip.whole(),
            self.strip.buttons(),
        ))
    }

    fn hit_part(&self, p: Point) -> Option<Part> {
        if let Some(i) = self.strip.buttons().iter().position(|r| r.contains(p)) {
            return Some(Part::Notice(i));
        }
        self.part_at(p)
    }

    /// Whether the notice up stands whole in the location, as measured
    /// (none: no notice is up, or it is not measured yet).
    pub fn notice_whole(&self) -> Option<bool> {
        self.toolbar()?.notice.as_ref()?;
        let forms = &self.views_size.as_ref()?.forms;
        let whole = forms.text.first()? + forms.chrome;
        Some(self.parts.location.width() + 0.5 >= whole)
    }

    pub(crate) fn row(&self) -> Rect {
        self.row
    }

    pub(crate) fn location_content_end(&self) -> Option<f64> {
        let location = self.parts.location;
        if location.area() <= 0.0 {
            return None;
        }
        let forms = &self.views_size.as_ref()?.forms;
        let mut label = location.x0 + forms.text.get(self.parts.form)? + forms.chrome;
        if let Some((word, gap)) = forms.trailing
            && location.width() - forms.chrome - word - gap >= word
        {
            label += gap + word;
        }
        let notice = self.parts.notice.iter().map(|rect| rect.x1);
        Some(notice.fold(label, f64::max).min(location.x1))
    }

    pub(crate) fn is_editing(&self) -> bool {
        self.field.is_some()
    }

    #[cfg(test)]
    pub(crate) fn crumb_at_for_tests(&self, p: Point) -> Option<String> {
        self.crumb_at(p)
    }

    #[cfg(test)]
    pub(crate) fn field_text(&self) -> Option<&str> {
        self.field.as_ref().map(TextInput::value)
    }

    pub(crate) fn begin_edit(&mut self) -> bool {
        if self.field.is_some() {
            return true;
        }
        let Some(location) = self
            .toolbar()
            .and_then(|toolbar| toolbar.location.as_ref())
            .filter(|location| location.editable)
        else {
            return false;
        };
        if self.parts.location.area() <= 0.0 {
            return false;
        }
        let go_name = if location.go_name.is_empty() {
            tilo_ui_base::i18n::I18nManager::lookup_plain("window-toolbar-go")
        } else {
            location.go_name.clone()
        };
        let mut field = TextInput::local()
            .with_spellcheck(false)
            .with_autocorrect(false)
            .with_initial_value(location.edit_value())
            .with_placeholder(location.placeholder.clone())
            .with_accessible_name(location.name.clone())
            .with_enter_submits(true)
            .with_trailing_accessory(Icon::ArrowRight, &go_name, AccessoryAction::Submit);
        field.apply_layout_external(self.parts.location);
        field.set_focus(true);
        field.select_all();
        field.value().clone_into(&mut self.heard);
        self.field = Some(field);
        self.menu.close();
        // Suggestions the app made for an earlier edit are not for this
        // one: the list opens when the app answers what this edit starts
        // from, or what is typed next.
        self.suggestion_values = self
            .toolbar()
            .and_then(|toolbar| toolbar.location.as_ref())
            .map(|location| {
                location
                    .suggestions
                    .iter()
                    .map(|s| s.value.clone())
                    .collect()
            })
            .unwrap_or_default();
        let text = self.heard.clone();
        self.draft(text);
        true
    }

    pub(crate) fn cancel_edit(&mut self) -> bool {
        let editing = self.field.is_some();
        self.abandon_edit();
        editing
    }

    fn abandon_edit(&mut self) {
        if self.field.is_none() {
            return;
        }
        let location = self
            .toolbar()
            .and_then(|toolbar| toolbar.location.as_ref())
            .map(|location| location.value.clone());
        self.end_edit();
        if let Some(text) = location {
            self.draft(text);
        }
    }

    fn shown_tab(&self) -> Option<u64> {
        self.shown.as_ref().map(|(tab, _)| *tab)
    }

    fn push(&mut self, event: ToolbarEvent) {
        if let Some(tab) = self.shown_tab() {
            self.events.push((tab, event));
        }
    }

    fn commit(&mut self) {
        if let Some(field) = self.field.as_ref() {
            let text = field.value().trim().to_owned();
            self.end_edit();
            if !text.is_empty() {
                self.push(ToolbarEvent::Commit { text });
            }
        }
    }

    fn commit_suggestion(&mut self, index: usize) -> bool {
        let Some(value) = self.suggestion_values.get(index).cloned() else {
            return false;
        };
        self.end_edit();
        self.push(ToolbarEvent::Commit { text: value });
        true
    }

    fn tell_edit(&mut self) {
        let Some(text) = self.field.as_ref().map(|field| field.value().to_owned()) else {
            return;
        };
        if text != self.heard {
            self.heard.clone_from(&text);
            self.draft(text);
        }
    }

    fn draft(&mut self, text: String) {
        if let Some(tab) = self.shown_tab() {
            self.drafts.retain(|(queued, _)| *queued != tab);
            self.drafts.push((tab, ToolbarEvent::Edit { text }));
        }
    }

    pub(crate) fn take_drafts(&mut self) -> Vec<(u64, ToolbarEvent)> {
        std::mem::take(&mut self.drafts)
    }

    pub(crate) fn take_events(&mut self) -> Vec<(u64, ToolbarEvent)> {
        std::mem::take(&mut self.events)
    }

    fn enabled(&self, part: &Part) -> bool {
        let Some(toolbar) = self.toolbar() else {
            return false;
        };
        match part {
            Part::Sidebar => toolbar.sidebar.is_some() && !toolbar.sidebar_unavailable,
            Part::Back => toolbar.navigation.is_some_and(|nav| nav.back),
            Part::Forward => toolbar.navigation.is_some_and(|nav| nav.forward),
            Part::Leading(i) => toolbar.leading.get(*i).is_some_and(|a| a.enabled),
            Part::Location => toolbar.location.is_some(),
            Part::View(i) => toolbar
                .views
                .as_ref()
                .is_some_and(|views| *i < views.choices.len()),
            Part::ViewsMenu => self.parts.views_menu.area() > 0.0,
            Part::Action(i) => toolbar.actions.get(*i).is_some_and(|a| a.enabled),
            Part::Notice(i) => self.notice_action(*i).is_some_and(|a| a.enabled),
            Part::Overflow => self.parts.overflow.area() > 0.0,
            Part::Reaction(_) | Part::ReactionAdd => self.may_react(),
        }
    }

    fn open_overflow(&mut self) -> bool {
        let Some(toolbar) = self.toolbar() else {
            return false;
        };
        let mut items = Vec::new();
        let mut entries = Vec::new();
        for entry in self.folded_navigation() {
            if let Some(item) = self.navigation_item(entry.clone()) {
                items.push(item);
                entries.push(Some(entry));
            }
        }
        if !items.is_empty() && self.views_in_overflow() && toolbar.views.is_some() {
            items.push(MenuItem::separator());
            entries.push(None);
        }
        if self.views_in_overflow() {
            for (item, entry) in self.view_items() {
                items.push(item);
                entries.push(Some(entry));
            }
        }
        let folded: Vec<usize> = self.parts.folded_leading().collect();
        if !items.is_empty() && !folded.is_empty() {
            items.push(MenuItem::separator());
            entries.push(None);
        }
        for i in folded {
            if let Some(action) = toolbar.leading.get(i) {
                menu_rows((&mut items, &mut entries), action, MenuEntry::Leading(i));
            }
        }
        let shown = self.parts.actions.len();
        let hidden = shown..toolbar.actions.len();
        if !items.is_empty() && !hidden.is_empty() {
            items.push(MenuItem::separator());
            entries.push(None);
        }
        let mut host_section = true;
        for i in hidden {
            let Some(action) = toolbar.actions.get(i) else {
                continue;
            };
            if host_section
                && action
                    .id
                    .starts_with(tilo_ui::window_toolbar::HOST_ACTION_PREFIX)
            {
                host_section = false;
                if !items.is_empty() {
                    items.push(MenuItem::separator());
                    entries.push(None);
                }
            }
            menu_rows((&mut items, &mut entries), action, MenuEntry::Action(i));
        }
        if items.is_empty() {
            return false;
        }
        self.open_menu(
            items,
            entries,
            Part::Overflow,
            self.parts.overflow,
            tilo_ui_controls::widget::PanelAlign::Trailing,
        );
        true
    }

    fn folded_navigation(&self) -> Vec<MenuEntry> {
        let Some(toolbar) = self.toolbar() else {
            return Vec::new();
        };
        let mut entries = Vec::new();
        if self.parts.sidebar_folded(toolbar) {
            entries.push(MenuEntry::Sidebar);
        }
        if self.parts.forward_folded(toolbar) {
            entries.push(MenuEntry::Forward);
        }
        entries
    }

    fn navigation_item(&self, entry: MenuEntry) -> Option<MenuItem> {
        let toolbar = self.toolbar()?;
        let lookup = tilo_ui_base::i18n::I18nManager::lookup_plain;
        match entry {
            MenuEntry::Sidebar => Some(
                MenuItem::selection(lookup(sidebar_key(toolbar)))
                    .with_icon(Icon::PanelLeft)
                    .with_enabled(!toolbar.sidebar_unavailable)
                    .with_checked(toolbar.sidebar == Some(true)),
            ),
            MenuEntry::Forward => Some(
                MenuItem::selection(lookup("window-toolbar-forward"))
                    .with_icon(Icon::ArrowRight)
                    .with_enabled(toolbar.navigation.is_some_and(|nav| nav.forward)),
            ),
            _ => None,
        }
    }

    fn views_in_overflow(&self) -> bool {
        self.parts.views.is_empty() && self.parts.views_menu.area() <= 0.0
    }

    fn view_items(&self) -> Vec<(MenuItem, MenuEntry)> {
        let Some(views) = self.toolbar().and_then(|toolbar| toolbar.views.as_ref()) else {
            return Vec::new();
        };
        views
            .choices
            .iter()
            .enumerate()
            .map(|(i, view)| {
                let item =
                    MenuItem::selection(view.label.clone()).with_checked(view.id == views.chosen);
                (item, MenuEntry::View(i))
            })
            .collect()
    }

    fn open_views_menu(&mut self) -> bool {
        let (items, entries): (Vec<MenuItem>, Vec<Option<MenuEntry>>) = self
            .view_items()
            .into_iter()
            .map(|(item, entry)| (item, Some(entry)))
            .unzip();
        if items.is_empty() {
            return false;
        }
        let anchor = self.parts.views_menu;
        if anchor.area() <= 0.0 {
            return false;
        }
        self.open_menu(
            items,
            entries,
            Part::ViewsMenu,
            anchor,
            tilo_ui_controls::widget::PanelAlign::Trailing,
        );
        true
    }

    fn open_action_menu(&mut self, part: &Part) -> bool {
        let Some(action) = self.action_at(part) else {
            return false;
        };
        let items = action.items.iter().map(menu_item).collect();
        let id = action.id.clone();
        let entries = (0..action.items.len())
            .map(|j| Some(MenuEntry::Item(id.clone(), j)))
            .collect();
        let Some(anchor) = self.action_rect(part) else {
            return false;
        };
        let align = if matches!(part, Part::Leading(_)) {
            tilo_ui_controls::widget::PanelAlign::Leading
        } else {
            tilo_ui_controls::widget::PanelAlign::Trailing
        };
        self.open_menu(items, entries, part.clone(), anchor, align);
        self.menu_action = Some(id);
        true
    }

    fn open_menu(
        &mut self,
        items: Vec<MenuItem>,
        entries: Vec<Option<MenuEntry>>,
        part: Part,
        anchor: Rect,
        align: tilo_ui_controls::widget::PanelAlign,
    ) {
        self.menu.set_items(items);
        self.menu.set_align(align);
        self.menu.open_anchored(anchor, self.popup_area);
        self.menu_entries = entries;
        self.menu_part = Some(part);
        self.menu_action = None;
    }

    fn close_menu(&mut self) {
        self.menu.close();
        self.menu_action = None;
    }

    fn lists_items(&self, part: &Part) -> bool {
        self.action_at(part)
            .is_some_and(|action| !action.items.is_empty())
    }

    fn action_at(&self, part: &Part) -> Option<&tilo_ui::window_toolbar::ToolbarAction> {
        let toolbar = self.toolbar()?;
        match part {
            Part::Leading(i) => toolbar.leading.get(*i),
            Part::Action(i) => toolbar.actions.get(*i),
            _ => None,
        }
    }

    fn action_rect(&self, part: &Part) -> Option<Rect> {
        match part {
            Part::Leading(i) => self.parts.leading.get(*i).copied(),
            Part::Action(i) => self.parts.actions.get(*i).copied(),
            _ => None,
        }
        .filter(|rect| rect.area() > 0.0)
    }

    fn menu_by_id(&self, id: &str) -> Option<&tilo_ui::window_toolbar::ToolbarAction> {
        let toolbar = self.toolbar()?;
        toolbar
            .leading
            .iter()
            .chain(&toolbar.actions)
            .find(|action| action.id == id)
    }

    fn menu_button_rect(&self) -> Rect {
        let Some(id) = self.menu_action.as_deref() else {
            return Rect::ZERO;
        };
        let Some(toolbar) = self.toolbar() else {
            return Rect::ZERO;
        };
        if let Some(index) = toolbar.leading.iter().position(|action| action.id == id) {
            return self.parts.leading.get(index).copied().unwrap_or(Rect::ZERO);
        }
        toolbar
            .actions
            .iter()
            .position(|action| action.id == id)
            .and_then(|index| self.parts.actions.get(index).copied())
            .unwrap_or(Rect::ZERO)
    }

    fn run_item(&mut self, id: &str, item: usize) -> bool {
        let Some(chosen) = self
            .menu_by_id(id)
            .and_then(|action| action.items.get(item))
            .filter(|chosen| chosen.enabled)
        else {
            return false;
        };
        let id = chosen.id.clone();
        self.push(ToolbarEvent::Action { id });
        true
    }

    fn run_action(&mut self, index: usize) -> bool {
        let Some(action) = self
            .toolbar()
            .and_then(|toolbar| toolbar.actions.get(index))
            .filter(|action| action.enabled)
        else {
            return false;
        };
        let id = action.id.clone();
        self.push(ToolbarEvent::Action { id });
        true
    }

    fn notice_up(&self) -> Option<&tilo_ui::window_toolbar::ToolbarNotice> {
        self.strip
            .notice()
            .or_else(|| self.toolbar()?.notice.as_ref())
    }

    fn notice_action(&self, index: usize) -> Option<&tilo_ui::window_toolbar::ToolbarAction> {
        self.notice_up()?.actions.get(index)
    }

    fn run_leading(&mut self, index: usize) -> bool {
        let Some(action) = self
            .toolbar()
            .and_then(|toolbar| toolbar.leading.get(index))
            .filter(|action| action.enabled)
        else {
            return false;
        };
        let id = action.id.clone();
        self.push(ToolbarEvent::Action { id });
        true
    }

    fn choose_view(&mut self, index: usize) -> bool {
        let Some(view) = self
            .toolbar()
            .and_then(|toolbar| toolbar.views.as_ref())
            .and_then(|views| views.choices.get(index))
        else {
            return false;
        };
        let id = view.id.clone();
        self.push(ToolbarEvent::Action { id });
        true
    }

    fn run_menu_entry(&mut self, row: usize) -> bool {
        match self.menu_entries.get(row).cloned().flatten() {
            Some(MenuEntry::Sidebar) => self.activate(&Part::Sidebar),
            Some(MenuEntry::Forward) => self.activate(&Part::Forward),
            Some(MenuEntry::Action(index)) => self.run_action(index),
            Some(MenuEntry::Leading(index)) => self.run_leading(index),
            Some(MenuEntry::View(index)) => self.choose_view(index),
            Some(MenuEntry::Item(id, item)) => self.run_item(&id, item),
            Some(MenuEntry::Choice(index)) => self.commit_choice(index),
            None => false,
        }
    }

    fn activate(&mut self, part: &Part) -> bool {
        if !self.enabled(part) {
            return false;
        }
        match part {
            Part::Sidebar => self.push(ToolbarEvent::ToggleSidebar),
            Part::Back => self.push(ToolbarEvent::Back),
            Part::Forward => self.push(ToolbarEvent::Forward),
            Part::Location if self.has_choices() => return self.open_choices(),
            Part::Leading(_) | Part::Action(_) if self.lists_items(part) => {
                return self.open_action_menu(part);
            }
            Part::Leading(i) => return self.run_leading(*i),
            Part::Location => return self.begin_edit(),
            Part::View(i) => return self.choose_view(*i),
            Part::Action(i) => return self.run_action(*i),
            Part::Notice(i) => {
                let Some(id) = self.notice_action(*i).map(|action| action.id.clone()) else {
                    return false;
                };
                self.push(ToolbarEvent::Action { id });
            }
            Part::Overflow => return self.open_overflow(),
            Part::ViewsMenu => return self.open_views_menu(),
            Part::Reaction(_) | Part::ReactionAdd => return self.activate_reaction(part),
        }
        true
    }

    pub(crate) fn pointer_moved(&mut self, p: Point) -> bool {
        let hover = self.hit_part(p);
        let changed = hover != self.hover;
        self.hover = hover;
        let on_location = self.field.is_none() && self.parts.location.contains(p);
        let crumbs = self
            .crumbs
            .as_mut()
            .is_some_and(|(_, crumbs)| crumbs.hover_at(on_location.then_some(p)));
        changed || crumbs
    }

    pub(crate) fn pointer_left(&mut self) -> bool {
        let changed = self.hover.is_some() || self.pressed.is_some();
        self.hover = None;
        self.pressed = None;
        self.pressed_action = None;
        if let Some((_, crumbs)) = self.crumbs.as_mut() {
            crumbs.hover_at(None);
        }
        changed
    }

    pub(crate) fn tooltip_at(&self, p: Point) -> Option<(Rect, String)> {
        let toolbar = self.toolbar()?;
        let lookup = tilo_ui_base::i18n::I18nManager::lookup_plain;
        match self.hit_part(p)? {
            Part::Sidebar => Some((self.parts.sidebar, lookup(sidebar_key(toolbar)))),
            Part::Back => Some((self.parts.back, lookup("window-toolbar-back"))),
            Part::Forward => Some((self.parts.forward, lookup("window-toolbar-forward"))),
            Part::Leading(i) => {
                let action = toolbar.leading.get(i)?;
                let rect = self.parts.leading.get(i).filter(|rect| rect.area() > 0.0)?;
                Some((*rect, action.name.clone()))
            }
            Part::Action(i) => {
                let action = toolbar.actions.get(i)?;
                Some((*self.parts.actions.get(i)?, action.name.clone()))
            }
            Part::Notice(i) => {
                let rect = self
                    .parts
                    .notice
                    .get(i)
                    .copied()
                    .or_else(|| self.strip.buttons().get(i).copied())?;
                Some((rect, self.notice_action(i)?.name.clone()))
            }
            Part::Overflow => Some((self.parts.overflow, lookup("window-toolbar-more"))),
            Part::Reaction(_) | Part::ReactionAdd => self.reaction_tooltip(p),
            Part::View(_) | Part::ViewsMenu | Part::Location => None,
        }
    }

    /// Whether `p` is on the location or the suggestions under it: a press
    /// there keeps the edit.
    pub(crate) fn location_hit(&self, p: Point) -> bool {
        self.parts.location.contains(p)
            || self
                .suggestions_rect()
                .is_some_and(|panel| panel.contains(p))
    }

    pub(crate) fn suggestion_rects(&self) -> Vec<Rect> {
        if !self.suggestions_open() {
            return Vec::new();
        }
        (0..self.suggestion_values.len())
            .map_while(|index| self.suggestions.row_rect(index))
            .collect()
    }

    pub(crate) fn suggestions_rect(&self) -> Option<Rect> {
        self.suggestions_open()
            .then(|| self.suggestions.rect())
            .flatten()
    }

    pub fn popup_open(&self) -> bool {
        self.menu.is_open() || self.suggestions_open() || self.picking()
    }

    pub(crate) fn popup_event(
        &mut self,
        event: &WindowEvent,
        ctx: &mut tilo_ui_base::widget::EventCtx<'_>,
    ) -> bool {
        if self.picking() {
            return self.picker_event(event, ctx);
        }
        let pointer = matches!(
            event,
            WindowEvent::MouseInput { .. }
                | WindowEvent::CursorMoved { .. }
                | WindowEvent::MouseWheel { .. }
                | WindowEvent::Touch(_)
        );
        if self.menu.is_open() {
            let mut handled = false;
            self.menu.handle_event(
                event,
                &mut tilo_ui_base::widget::EventCtx {
                    handled: &mut handled,
                    ..ctx.reborrow(ctx.path, ctx.node_id)
                },
            );
            if let Some(row) = self.menu.take_selection() {
                self.run_menu_entry(row);
                self.close_menu();
            }
            if handled || !pointer {
                *ctx.handled = true;
                return true;
            }
            return false;
        }
        if self.suggestions_open() && pointer {
            return self.suggestions_pointer(event, ctx);
        }
        false
    }

    fn suggestions_pointer(
        &mut self,
        event: &WindowEvent,
        ctx: &mut tilo_ui_base::widget::EventCtx<'_>,
    ) -> bool {
        use winit::event::{MouseButton, MouseScrollDelta, TouchPhase};
        let over = |row: &Self, p: Point| row.suggestions_rect().is_some_and(|r| r.contains(p));
        let took = match event {
            WindowEvent::CursorMoved { position, .. } => {
                self.pointer = ctx.logical(position);
                self.suggestions.hover_at(self.pointer);
                over(self, self.pointer)
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Left,
                ..
            } => {
                if let Some(index) = self.suggestions.row_at(self.pointer) {
                    self.commit_suggestion(index)
                } else if over(self, self.pointer) {
                    true
                } else {
                    self.dismiss_suggestions();
                    false
                }
            }
            WindowEvent::MouseInput { .. } => over(self, self.pointer),
            WindowEvent::MouseWheel { delta, .. } if over(self, self.pointer) => {
                let lines = match delta {
                    MouseScrollDelta::LineDelta(_, y) => f64::from(*y),
                    MouseScrollDelta::PixelDelta(p) => p.y / 40.0,
                };
                if lines.abs() >= 0.5 {
                    self.suggestions.scroll_by(if lines < 0.0 { 1 } else { -1 });
                }
                true
            }
            WindowEvent::Touch(touch) => {
                let p = ctx.logical(touch.location);
                match touch.phase {
                    TouchPhase::Started => {
                        if let Some(index) = self.suggestions.row_at(p) {
                            self.touched = Some((touch.id, index));
                            self.suggestions.set_highlight(Some(index));
                            true
                        } else if over(self, p) {
                            true
                        } else {
                            self.dismiss_suggestions();
                            false
                        }
                    }
                    TouchPhase::Moved => self.touched.is_some_and(|(id, _)| id == touch.id),
                    TouchPhase::Ended => match self.touched.take() {
                        Some((id, index)) if id == touch.id => {
                            if self.suggestions.row_at(p) == Some(index) {
                                self.commit_suggestion(index);
                            } else {
                                self.suggestions.set_highlight(None);
                            }
                            true
                        }
                        other => {
                            self.touched = other;
                            over(self, p)
                        }
                    },
                    TouchPhase::Cancelled => {
                        if self.touched.take().is_some() {
                            self.suggestions.set_highlight(None);
                        }
                        false
                    }
                }
            }
            _ => false,
        };
        if took {
            *ctx.handled = true;
        }
        took
    }

    pub(crate) fn owns_secondary_press(&self, p: Point) -> bool {
        match self.hit_part(p) {
            Some(Part::Location) => self.field.is_some(),
            part => part.is_some(),
        }
    }

    /// A press on the row: `lifts` whether the bar lifts the window, so a press on the location
    /// acts when it ends rather than starting an edit ([`TabBar::lifts_the_window`]).
    pub(crate) fn press(&mut self, p: Point, lifts: bool) -> bool {
        let part = self.hit_part(p);
        if self.field.is_some() && part != Some(Part::Location) {
            self.abandon_edit();
        }
        match part {
            Some(Part::Location) if self.field.is_none() && lifts => {
                self.pressed = Some(Part::Location);
                self.location_press = Some(p);
                true
            }
            Some(Part::Location) if self.field.is_none() => {
                if let Some(value) = self.crumb_at(p) {
                    self.push(ToolbarEvent::Commit { text: value });
                    return true;
                }
                if self.has_choices() {
                    self.pressed = Some(Part::Location);
                    return true;
                }
                self.begin_edit()
            }
            Some(part) if part != Part::Location => {
                self.pressed_action = self.action_id(part.clone());
                self.pressed = Some(part);
                true
            }
            _ => false,
        }
    }

    pub(crate) fn pressing_app_part(&self) -> bool {
        match &self.pressed {
            Some(Part::Sidebar | Part::View(_) | Part::Notice(_) | Part::Reaction(_)) => true,
            Some(part @ (Part::Leading(_) | Part::Action(_))) => !self.lists_items(part),
            _ => false,
        }
    }

    pub(crate) fn release(&mut self, p: Point) -> bool {
        let Some(pressed) = self.pressed.take() else {
            return false;
        };
        if let Some(at) = self.location_press.take()
            && pressed == Part::Location
        {
            if self.hit_part(p).as_ref() == Some(&Part::Location) {
                match self.crumb_at(at) {
                    Some(value) => self.push(ToolbarEvent::Commit { text: value }),
                    None => {
                        self.activate(&Part::Location);
                    }
                }
            }
            return true;
        }
        let over = self.hit_part(p);
        // The app may have declared its parts again while the button was down, which can move a
        // command to another place of the row without moving the button: the release ends the
        // command it began on, and a control the app put under the pointer since is not it.
        let same = over.as_ref() == Some(&pressed)
            || match (&self.pressed_action, over.as_ref()) {
                (Some(pressed), Some(part)) => {
                    self.action_id(part.clone()).as_ref() == Some(pressed)
                }
                _ => false,
            };
        self.pressed_action = None;
        if same {
            self.activate(over.as_ref().unwrap_or(&pressed));
        }
        true
    }

    /// The command `part` stands for, by its id: an action of the app's, or one of the leading
    /// actions before the location. None for the bar's own controls, which the app cannot move.
    fn action_id(&self, part: Part) -> Option<String> {
        let toolbar = self.toolbar()?;
        match part {
            Part::Action(i) => toolbar.actions.get(i).map(|action| action.id.clone()),
            Part::Leading(i) => toolbar.leading.get(i).map(|action| action.id.clone()),
            _ => None,
        }
    }

    pub(crate) fn field_event(
        &mut self,
        event: &WindowEvent,
        ctx: &mut tilo_ui_base::widget::EventCtx<'_>,
    ) -> bool {
        if self.field.is_none() {
            return false;
        }
        if let WindowEvent::KeyboardInput { event: key, .. } = event
            && key.state == ElementState::Pressed
        {
            match &key.logical_key {
                Key::Named(NamedKey::Escape) => {
                    self.abandon_edit();
                    *ctx.handled = true;
                    return true;
                }
                Key::Named(named @ (NamedKey::ArrowDown | NamedKey::ArrowUp))
                    if self.suggestions_open() =>
                {
                    self.suggestions
                        .move_highlight(*named == NamedKey::ArrowDown);
                    *ctx.handled = true;
                    return true;
                }
                Key::Named(NamedKey::Enter) if self.suggestions_open() => {
                    if let Some(row) = self.suggestions.highlight()
                        && self.commit_suggestion(row)
                    {
                        *ctx.handled = true;
                        return true;
                    }
                }
                _ => {}
            }
        }
        let Some(field) = self.field.as_mut() else {
            return false;
        };
        let mut handled = false;
        field.handle_event(
            event,
            &mut tilo_ui_base::widget::EventCtx {
                handled: &mut handled,
                ..ctx.reborrow(ctx.path, ctx.node_id)
            },
        );
        if field.take_submit() {
            self.commit();
            handled = true;
        } else {
            self.tell_edit();
        }
        // The field keeps the keyboard while it is edited: no key reaches
        // the tabs behind it.
        let key = matches!(
            event,
            WindowEvent::KeyboardInput { .. } | WindowEvent::Ime(_)
        );
        if handled || key {
            *ctx.handled = true;
        }
        handled || key
    }

    /// Whether a frame must follow: the cross-fade, parts arriving, leaving
    /// or moving, the field's caret, or a menu arriving or leaving. Read at
    /// the frame's instant: asked while a frame is laid out, the live clock
    /// would read the motions at an instant the frame's passes never saw.
    pub(crate) fn needs_animation_frame(&self) -> bool {
        let now = tilo_ui_base::motion::frame_now();
        self.fade.is_moving(now)
            || self.strip.needs_frame()
            || self.part_changes.is_moving(now)
            || self
                .field
                .as_ref()
                .is_some_and(Widget::needs_animation_frame)
            || self.menu.needs_animation_frame()
            || self.reactions_moving()
    }

    fn crumb_at(&self, p: Point) -> Option<String> {
        let (_, crumbs) = self.crumbs.as_ref()?;
        let index = crumbs.ancestor_at(p)?;
        self.toolbar()?
            .location
            .as_ref()?
            .segments
            .get(index)
            .map(|segment| segment.value.clone())
    }

    fn ran_from_menu(&mut self, ran: bool) -> bool {
        if ran && self.menu.is_open() && !self.menu_open_for(&Part::Location) {
            self.close_menu();
        }
        ran
    }

    fn part_at(&self, p: Point) -> Option<Part> {
        let now = tilo_ui_base::motion::frame_now();
        let Some(toolbar) = self.toolbar().filter(|_| self.part_changes.glides(now)) else {
            return self.parts.hit(p);
        };
        let offset = |part: &Part| {
            self.part_changes
                .offset(&part_change::PartKey::of(toolbar, part), now)
        };
        self.parts
            .hit_where(p, |part| Some(offset(part)).filter(|o| o.hypot() > 0.5))
            .or_else(|| self.parts.hit_where(p, |part| Some(offset(part))))
    }

    fn menu_open_for(&self, part: &Part) -> bool {
        self.menu.is_open() && self.menu_part.as_ref() == Some(part)
    }
}

fn sidebar_key(toolbar: &WindowToolbar) -> &'static str {
    if toolbar.sidebar == Some(true) {
        "window-toolbar-hide-sidebar"
    } else {
        "window-toolbar-show-sidebar"
    }
}

#[cfg(test)]
mod tests;
