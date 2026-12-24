//! The toolbar: a measured strip of commands with a shared `ContextMenu` for overflow, so every
//! command stays reachable however narrow the window. The extent cache is the sole source for
//! intrinsic sizing, fitting and placement.
use std::collections::HashMap;
use taffy::{Dimension, NodeId, Size, Style, TaffyTree};
use tilo_ui_base::{num::f32_of_f64, num::f64_of_usize};
use tilo_ui_base::{widget::AppModel, widget::ModelPath};
use vello::Scene;
use vello::kurbo::{Affine, Point, Rect};
use winit::event::{ElementState, MouseButton, WindowEvent};
use winit::keyboard::{Key, NamedKey};

use tilo_ui_base::widget::DrawChild;
use tilo_ui_controls::widget::activation::{Act, Targets};
use tilo_ui_controls::{widget::context_menu::ContextMenu, widget::context_menu::MenuItem};

#[path = "toolbar_component.rs"]
mod component;
#[path = "toolbar_damage.rs"]
mod damage;
#[cfg(test)]
#[path = "toolbar_touch_tests.rs"]
mod touch_tests;
pub use component::{
    ToolbarButtonProps, ToolbarItemProps, ToolbarPart, ToolbarProps, ToolbarSeparatorProps,
    ToolbarSpacerProps,
};
use tilo_ui_base::motion::{Mark, frame_now};
use tilo_ui_base::paint::PaintCtx;
use tilo_ui_base::theme::Theme;
use tilo_ui_base::tokens::{MotionSource, TextRole};
use tilo_ui_base::{a11y::AccessNode, a11y::AccessState, a11y::Action, a11y::Role};
use tilo_ui_base::{text_render::TextRenderer, text_render::TextStyle};
use tilo_ui_base::{widget::TaffyTreeExt, widget::Widget};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Orientation {
    Horizontal,
    Vertical,
}

pub type GlyphPainter = fn(&mut Scene, Affine, Rect, &Theme);

pub struct ToolbarCommand {
    pub label: String,
    /// Shown instead of the label when present.
    pub icon: Option<tilo_ui_base::icons::Icon>,
    /// A colour well shown instead of a label or icon (the colour the next
    /// mark takes); the label is its accessible name and tooltip.
    pub swatch: Option<vello::peniko::Color>,
    /// A mark the host paints in the command's glyph square instead of a
    /// label, icon or swatch (a product mark in its own colours); the label
    /// is its accessible name, tooltip and overflow row.
    pub glyph: Option<GlyphPainter>,
    pub active: Option<bool>,
    pub accessible_name: Option<String>,
    /// Why it cannot be pressed now, where that says more than the label (an action whose
    /// requirement does not hold): spoken as its description beside the name, shown on hover,
    /// and carried by its row in the More menu.
    pub description: Option<String>,
    pub enabled: bool,
    pub dot: bool,
    pub priority: i32,
    /// `Some` opens a menu anchored to the command instead of running it.
    pub menu: Option<Vec<MenuItem>>,
    /// Goes with the command before it: the two (zoom out, zoom in) give way
    /// to the More menu together, never one without the other.
    pub joined: bool,
    /// The key that presses it, shown beside its label as the keyboard in use spells it, and
    /// beside its row in the More menu.
    pub shortcut: Option<tilo_ui_base::platform::Shortcut>,
    /// A command with a glyph shows its label beside the glyph too, as a button does, rather
    /// than the glyph alone.
    pub labelled: bool,
    pub on_click: Box<dyn FnMut()>,
    action: Option<tilo_ui_base::widget::ActionEmitter<()>>,
}

impl ToolbarCommand {
    fn new(label: &str, on_click: Box<dyn FnMut()>) -> Self {
        Self {
            label: label.to_string(),
            icon: None,
            swatch: None,
            glyph: None,
            active: None,
            accessible_name: None,
            description: None,
            enabled: true,
            dot: false,
            priority: 0,
            menu: None,
            joined: false,
            shortcut: None,
            labelled: false,
            on_click,
            action: None,
        }
    }

    /// Whether it stands as a whole button face (its label, a key beside it) rather than a
    /// glyph square or a bare label.
    fn shows_face(&self) -> bool {
        self.shortcut.is_some() || (self.labelled && self.icon.is_some())
    }

    /// The text its face shows: the label, unless a glyph stands alone in its place.
    fn shown_label(&self) -> &str {
        if self.icon.is_some() && !self.labelled {
            ""
        } else {
            &self.label
        }
    }

    fn published_address(&self) -> Option<tilo_actions::ActionAddress> {
        self.action
            .as_ref()
            .map(|action| action.binding().address().clone())
    }

    fn is_enabled(&self) -> bool {
        self.enabled
            && self
                .action
                .as_ref()
                .is_none_or(tilo_ui_base::widget::ActionEmitter::is_available)
    }

    fn name(&self) -> &str {
        self.accessible_name.as_deref().unwrap_or(&self.label)
    }
}

pub enum ToolbarItem {
    Button(ToolbarCommand),
    Separator,
    Spacer,
    /// A control hosted in the row: it lays itself out, paints and takes
    /// focus like anywhere else. It never goes to the More menu.
    Element(Box<dyn Widget>),
}

/// Names a press on the bar across a rebuild.
const TOOLBAR_KEY: &str = "toolbar";

/// What activating one of the bar's targets does.
#[derive(Clone, Copy)]
enum Activation {
    /// Open or shut the menu of the command at this index.
    ItemMenu(usize),
    /// Run the command at this index.
    Invoke(usize),
    /// Open the overflow menu.
    Overflow,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Target {
    Item(usize),
    Overflow,
}

struct CommandHover {
    target: Target,
    mark: Mark,
    level: f32,
}

#[allow(
    clippy::struct_excessive_bools,
    reason = "independent focus, capture and invalidation flags"
)]
pub struct Toolbar {
    items: Vec<ToolbarItem>,
    orientation: Orientation,
    rect: Rect,
    item_rects: Vec<Rect>,
    visible_count: usize,
    hidden: Vec<bool>,
    extents: Vec<Size<f32>>,
    chip_extent: Size<f32>,
    intrinsic: Size<f32>,
    font: TextStyle,
    padding: f32,
    minimum: f32,
    gap: f32,
    overflow_rect: Rect,
    pointer: Targets<Target>,
    hovers: Vec<CommandHover>,
    hover_pending: bool,
    focused: bool,
    focus: Option<Target>,
    menu: ContextMenu,
    menu_indices: Vec<Option<usize>>,
    item_menu: Option<(usize, ContextMenu)>,
    viewport: Option<Rect>,
    swallow_release: bool,
    activated: Option<usize>,
    layout_dirty: bool,
    measured_scale: Option<f32>,
    detached: Vec<Option<tilo_ui_controls::widget::floating_surface::DetachedContent>>,
    theme: Theme,
    platform: tilo_ui_base::platform::PlatformConventions,
    interaction: tilo_ui_base::interaction::InteractionEnvironment,
    shown: tilo_ui_base::scroll_copy::ShownFrames<damage::BarShown>,
}

impl Toolbar {
    pub fn new(orientation: Orientation) -> Self {
        Self {
            items: Vec::new(),
            orientation,
            rect: Rect::ZERO,
            item_rects: Vec::new(),
            visible_count: 0,
            hidden: Vec::new(),
            extents: Vec::new(),
            chip_extent: Size::ZERO,
            intrinsic: Size::ZERO,
            font: tilo_ui_base::tokens::typography::stock().style(TextRole::Label),
            padding: 8.0,
            minimum: tilo_ui_base::tokens::Metrics::BASE.min_pointer_target,
            gap: tilo_ui_base::tokens::Spacing::default().s3,
            overflow_rect: Rect::ZERO,
            pointer: Targets::default(),
            hovers: Vec::new(),
            hover_pending: false,
            focused: false,
            focus: None,
            menu: ContextMenu::new(),
            menu_indices: Vec::new(),
            item_menu: None,
            viewport: None,
            swallow_release: false,
            activated: None,
            layout_dirty: true,
            measured_scale: None,
            detached: Vec::new(),
            theme: Theme::dark(),
            platform: tilo_ui_base::platform::PlatformConventions::default(),
            interaction: tilo_ui_base::interaction::InteractionEnvironment::default(),
            shown: tilo_ui_base::scroll_copy::ShownFrames::default(),
        }
    }

    fn push_command(mut self, command: ToolbarCommand) -> Self {
        self.items.push(ToolbarItem::Button(command));
        self.layout_dirty = true;
        self
    }

    #[must_use]
    pub fn push_button(self, label: &str, on_click: impl FnMut() + 'static) -> Self {
        self.push_command(ToolbarCommand::new(label, Box::new(on_click)))
    }
    #[must_use]
    pub fn push_icon(
        self,
        icon: tilo_ui_base::icons::Icon,
        label: &str,
        on_click: impl FnMut() + 'static,
    ) -> Self {
        let mut command = ToolbarCommand::new(label, Box::new(on_click));
        command.icon = Some(icon);
        self.push_command(command)
    }
    #[must_use]
    pub fn push_toggle(self, label: &str, active: bool, on_click: impl FnMut() + 'static) -> Self {
        let mut command = ToolbarCommand::new(label, Box::new(on_click));
        command.active = Some(active);
        self.push_command(command)
    }
    #[must_use]
    pub fn push_icon_toggle(
        self,
        icon: tilo_ui_base::icons::Icon,
        name: &str,
        active: bool,
        on_click: impl FnMut() + 'static,
    ) -> Self {
        let mut command = ToolbarCommand::new(name, Box::new(on_click));
        command.icon = Some(icon);
        command.active = Some(active);
        self.push_command(command)
    }
    #[must_use]
    pub fn push_swatch(
        self,
        color: vello::peniko::Color,
        name: &str,
        on_click: impl FnMut() + 'static,
    ) -> Self {
        let mut command = ToolbarCommand::new(name, Box::new(on_click));
        command.swatch = Some(color);
        self.push_command(command)
    }
    #[must_use]
    pub fn push_menu(self, label: &str, items: Vec<MenuItem>) -> Self {
        let mut command = ToolbarCommand::new(label, Box::new(|| {}));
        command.menu = Some(items);
        self.push_command(command)
    }
    /// A control hosted in the row (a segmented strip, a number field, a
    /// colour well). It keeps its own size and never goes to the More menu.
    #[must_use]
    pub fn push_element(mut self, element: Box<dyn Widget>) -> Self {
        self.items.push(ToolbarItem::Element(element));
        self.layout_dirty = true;
        self
    }

    /// The key that presses the last pushed command, shown beside its label.
    #[must_use]
    pub fn with_shortcut(mut self, shortcut: tilo_ui_base::platform::Shortcut) -> Self {
        if let Some(command) = self.last_command() {
            command.shortcut = Some(shortcut);
        }
        self.layout_dirty = true;
        self
    }

    /// The last pushed command shows its label beside its glyph.
    #[must_use]
    pub fn labelled(mut self) -> Self {
        if let Some(command) = self.last_command() {
            command.labelled = true;
        }
        self.layout_dirty = true;
        self
    }

    /// The key that presses the command at `index`, which its face shows.
    pub fn set_shortcut(
        &mut self,
        index: usize,
        shortcut: Option<tilo_ui_base::platform::Shortcut>,
    ) {
        if let Some(command) = self.command_mut(index)
            && command.shortcut != shortcut
        {
            command.shortcut = shortcut;
            self.layout_dirty = true;
            self.measured_scale = None;
            self.menu_indices.clear();
            self.reconcile_menu();
        }
    }

    /// Put `element` in the place of the control hosted at `index`, as its view now draws it.
    pub fn set_element(&mut self, index: usize, element: Box<dyn Widget>) {
        if let Some(slot @ ToolbarItem::Element(_)) = self.items.get_mut(index) {
            *slot = ToolbarItem::Element(element);
            if let Some(detached) = self.detached.get_mut(index) {
                *detached = None;
            }
            self.layout_dirty = true;
            self.measured_scale = None;
        }
    }

    /// Bind the last pushed command to the same admitted action in the row
    /// and overflow menu. The callback is not run for a bound command.
    #[must_use]
    pub fn with_action(mut self, binding: impl tilo_ui_controls::Bind<()>) -> Self {
        if let Some(command) = self.last_command() {
            command.action = Some(tilo_ui_base::widget::ActionEmitter::new(
                tilo_ui_controls::Bind::bound(binding),
            ));
        }
        self
    }

    fn last_command(&mut self) -> Option<&mut ToolbarCommand> {
        match self.items.last_mut() {
            Some(ToolbarItem::Button(command)) => Some(command),
            _ => None,
        }
    }

    fn command(&self, index: usize) -> Option<&ToolbarCommand> {
        match self.items.get(index) {
            Some(ToolbarItem::Button(command)) => Some(command),
            _ => None,
        }
    }

    fn command_mut(&mut self, index: usize) -> Option<&mut ToolbarCommand> {
        match self.items.get_mut(index) {
            Some(ToolbarItem::Button(command)) => Some(command),
            _ => None,
        }
    }

    #[must_use]
    pub fn with_accessible_name(mut self, name: &str) -> Self {
        if let Some(command) = self.last_command() {
            command.accessible_name = Some(name.to_string());
        }
        self
    }

    /// The last pushed command says why it cannot be pressed now, where its label does not.
    #[must_use]
    pub fn with_description(mut self, why: impl Into<String>) -> Self {
        if let Some(command) = self.last_command() {
            command.description = Some(why.into());
        }
        self
    }

    pub fn set_description(&mut self, index: usize, why: Option<String>) {
        if let Some(command) = self.command_mut(index)
            && command.description != why
        {
            command.description = why;
            self.menu_indices.clear();
            self.reconcile_menu();
        }
    }

    #[must_use]
    pub fn with_priority(mut self, priority: i32) -> Self {
        if let Some(command) = self.last_command() {
            command.priority = priority;
        }
        self
    }

    /// The last pushed command goes with the command before it: they give
    /// way to the More menu together (zoom out and zoom in), so overflow
    /// never leaves one of the pair alone.
    #[must_use]
    pub fn joined(mut self) -> Self {
        if let Some(command) = self.last_command() {
            command.joined = true;
        }
        self
    }

    #[must_use]
    pub fn with_enabled(mut self, enabled: bool) -> Self {
        if let Some(command) = self.last_command() {
            command.enabled = enabled;
        }
        self
    }

    pub fn set_active(&mut self, index: usize, on: bool) {
        if let Some(command) = self.command_mut(index)
            && command.active.is_some()
        {
            command.active = Some(on);
            self.menu_indices.clear();
            self.reconcile_menu();
        }
    }

    pub fn set_enabled(&mut self, index: usize, enabled: bool) {
        if let Some(command) = self.command_mut(index)
            && command.enabled != enabled
        {
            command.enabled = enabled;
            self.menu_indices.clear();
            self.reconcile_menu();
        }
    }

    pub fn set_label(&mut self, index: usize, label: &str) {
        if let Some(command) = self.command_mut(index)
            && command.label != label
        {
            label.clone_into(&mut command.label);
            self.layout_dirty = true;
            self.measured_scale = None;
            self.menu_indices.clear();
            self.reconcile_menu();
        }
    }

    pub fn set_swatch(&mut self, index: usize, color: vello::peniko::Color, name: &str) {
        if let Some(command) = self.command_mut(index)
            && command.swatch.is_some()
        {
            command.swatch = Some(color);
            if command.label != name {
                name.clone_into(&mut command.label);
                self.menu_indices.clear();
                self.reconcile_menu();
            }
        }
    }

    pub fn set_accessible_name(&mut self, index: usize, name: &str) {
        if let Some(command) = self.command_mut(index) {
            command.accessible_name = Some(name.to_string());
            self.menu_indices.clear();
            self.reconcile_menu();
        }
    }

    pub fn set_dot(&mut self, index: usize, dot: bool) {
        if let Some(command) = self.command_mut(index) {
            command.dot = dot;
        }
    }

    pub fn set_menu(&mut self, index: usize, items: Vec<MenuItem>) {
        let Some(command) = self.command_mut(index) else {
            return;
        };
        let added = command.menu.is_none();
        command.menu = Some(items.clone());
        if let Some((open, menu)) = self.item_menu.as_mut()
            && *open == index
        {
            menu.set_items(items.clone());
        }
        // More holds its own copy. Callbacks can change with the document
        // even when the same buttons remain folded.
        if let Some(row) = self
            .menu_indices
            .iter()
            .position(|entry| *entry == Some(index))
        {
            if added {
                self.menu_indices.clear();
                self.reconcile_menu();
            } else {
                self.menu.set_submenu_items(row, items);
            }
        }
    }

    /// The command run last (by pointer, keyboard, the More menu or an
    /// assistive action), once. Poll it after routing an event when the
    /// host keeps its state in `&mut self` rather than in the callbacks.
    pub fn take_activated(&mut self) -> Option<usize> {
        self.activated.take()
    }

    pub fn open_overflow(&mut self) {
        self.open_menu(false);
    }

    pub fn item_rect(&self, index: usize) -> Option<Rect> {
        self.item_rects
            .get(index)
            .copied()
            .filter(|rect| !rect.is_zero_area())
    }

    pub fn intrinsic_size(&mut self, text: &mut TextRenderer, theme: &Theme) -> vello::kurbo::Size {
        self.resolve_theme(theme);
        self.update_measurements(text);
        vello::kurbo::Size::new(
            f64::from(self.intrinsic.width),
            f64::from(self.intrinsic.height),
        )
    }

    pub fn lay_out_in(&mut self, rect: Rect, text: &mut TextRenderer, theme: &Theme) {
        self.resolve_theme(theme);
        self.measure_detached_elements(text, theme);
        self.update_measurements(text);
        self.measured_scale = Some(theme.text_scale);
        self.rect = rect;
        self.place();
        self.place_detached_elements();
    }

    pub fn lay_out_at(&mut self, rect: Rect, theme: &Theme) {
        if self.measured_scale != Some(theme.text_scale) || self.extents.len() != self.items.len() {
            tilo_ui_base::text_render::with_layout_renderer(theme, |text| {
                self.lay_out_in(rect, text, theme);
            });
            return;
        }
        self.resolve_theme(theme);
        self.rect = rect;
        self.place();
        self.place_detached_elements();
    }

    /// Whether the separator at `index` is shown: only between two shown
    /// commands, never first, last, or beside another separator.
    fn separator_shown(&self, index: usize) -> bool {
        self.separator_shown_in(index, self.visible_count, &self.hidden)
    }

    fn separator_shown_in(&self, index: usize, visible: usize, hidden: &[bool]) -> bool {
        let shown = |i: usize| i < visible && !hidden.get(i).copied().unwrap_or(false);
        let is_control = |i: usize, item: &ToolbarItem| {
            shown(i) && matches!(item, ToolbarItem::Button(_) | ToolbarItem::Element(_))
        };
        let before = self
            .items
            .iter()
            .enumerate()
            .take(index)
            .rev()
            .find(|(i, item)| {
                !matches!(item, ToolbarItem::Spacer)
                    && (shown(*i) || !matches!(item, ToolbarItem::Button(_)))
            })
            .is_some_and(|(i, item)| is_control(i, item));
        let after = self
            .items
            .iter()
            .enumerate()
            .skip(index.saturating_add(1))
            .any(|(i, item)| is_control(i, item));
        index < visible && before && after
    }
    #[must_use]
    pub fn push_separator(mut self) -> Self {
        self.items.push(ToolbarItem::Separator);
        self.layout_dirty = true;
        self
    }
    #[must_use]
    pub fn push_spacer(mut self) -> Self {
        self.items.push(ToolbarItem::Spacer);
        self.layout_dirty = true;
        self
    }

    fn is_shown(&self, index: usize) -> bool {
        index < self.visible_count && !self.hidden.get(index).copied().unwrap_or(false)
    }

    // In a compact window the toolbar and the window menu can stand side by side.
    // Use the same continuation glyph for painting and the inspection tree.
    fn overflow_icon(&self) -> tilo_ui_base::icons::Icon {
        use tilo_ui_base::icons::Icon;
        match self.orientation {
            Orientation::Horizontal => Icon::ChevronsRight,
            Orientation::Vertical => Icon::ChevronDown,
        }
    }

    pub fn has_overflow(&self) -> bool {
        self.items
            .iter()
            .enumerate()
            .any(|(index, item)| matches!(item, ToolbarItem::Button(_)) && !self.is_shown(index))
    }
    pub fn visible_count(&self) -> usize {
        self.visible_count
    }
    pub fn separator_count(&self) -> usize {
        self.items
            .iter()
            .filter(|item| matches!(item, ToolbarItem::Separator))
            .count()
    }
    pub fn is_overflow_open(&self) -> bool {
        self.menu.is_open()
    }

    fn separator_size(&self) -> Size<f32> {
        match self.orientation {
            Orientation::Horizontal => Size {
                width: SEPARATOR_HAIRLINE,
                height: self.minimum,
            },
            Orientation::Vertical => Size {
                width: self.minimum,
                height: SEPARATOR_HAIRLINE,
            },
        }
    }

    fn axis(&self, size: Size<f32>) -> f64 {
        f64::from(match self.orientation {
            Orientation::Horizontal => size.width,
            Orientation::Vertical => size.height,
        })
    }

    fn update_measurements(&mut self, text: &mut TextRenderer) -> bool {
        let style = self.font.clone();
        let theme = self.theme.clone();
        let button = |label: &str, text: &mut TextRenderer| {
            let (width, height) = text.measure_style(label, None, &style);
            Size {
                width: (width + self.padding * 2.0).ceil().max(self.minimum),
                height: (height + self.padding * 2.0).max(self.minimum),
            }
        };
        let square = Size {
            width: self.minimum,
            height: self.minimum,
        };
        let chip = square;
        // A command that stands as a whole face (its glyph and label, the key that presses it)
        // is as wide as the shared button's face of those, and as tall as the row's commands.
        let face = |command: &ToolbarCommand, text: &mut TextRenderer| {
            let width = command_face(Rect::ZERO, command).intrinsic_width(text, &theme);
            Size {
                width: f32_of_f64(width).ceil().max(self.minimum),
                height: button(&command.label, text).height,
            }
        };
        let previous = std::mem::take(&mut self.extents);
        let extents: Vec<_> = self
            .items
            .iter()
            .enumerate()
            .map(|(index, item)| match item {
                ToolbarItem::Button(command) if command.shows_face() => face(command, text),
                ToolbarItem::Button(command)
                    if command.icon.is_some()
                        || command.swatch.is_some()
                        || command.glyph.is_some() =>
                {
                    square
                }
                ToolbarItem::Button(command) => button(&command.label, text),
                ToolbarItem::Spacer => Size::ZERO,
                ToolbarItem::Element(_) => previous.get(index).copied().unwrap_or(square),
                ToolbarItem::Separator => self.separator_size(),
            })
            .collect();
        let changed = extents != previous || chip != self.chip_extent;
        self.extents = extents;
        self.chip_extent = chip;
        self.recompute_intrinsic();
        changed
    }

    /// Set the row's own length from its elements' extents: its basis along the axis its parent
    /// lays it along, and across that axis the room its contents take (a bar under a page spans
    /// it). Whether its style moved.
    fn settle_style(&self, tree: &mut TaffyTree<()>, node: NodeId) -> bool {
        let Ok(mut style) = tree.style(node).cloned() else {
            return false;
        };
        let (main, cross) = match self.orientation {
            Orientation::Horizontal => (self.intrinsic.width, self.intrinsic.height),
            Orientation::Vertical => (self.intrinsic.height, self.intrinsic.width),
        };
        // Its length along its own axis is its basis where the parent lays it along that axis
        // (a toolbar in a row); a parent that stacks it across that axis (a toolbar under a page)
        // stretches it to its own width, and a basis there would set the toolbar's height.
        let along = tree
            .parent(node)
            .and_then(|parent| tree.style(parent).ok())
            .is_none_or(|parent| {
                let parent_row = parent.display == taffy::Display::Flex
                    && matches!(
                        parent.flex_direction,
                        taffy::FlexDirection::Row | taffy::FlexDirection::RowReverse
                    );
                parent_row == (self.orientation == Orientation::Horizontal)
            });
        let basis = if along {
            Dimension::length(main.ceil())
        } else {
            Dimension::auto()
        };
        // Across such a parent it spans the parent's width, as a bar under a page does, and its
        // commands give way into the More menu where that is too narrow.
        let spans = !along && style.position != taffy::Position::Absolute;
        let span = match self.orientation {
            Orientation::Horizontal => &mut style.size.width,
            Orientation::Vertical => &mut style.size.height,
        };
        let mut spanned = false;
        if spans && *span != Dimension::percent(1.0) {
            *span = Dimension::percent(1.0);
            spanned = true;
        }
        let cross = Dimension::length(cross.ceil());
        let (want_basis, want_min) = (basis, cross);
        let current_min = match self.orientation {
            Orientation::Horizontal => style.min_size.height,
            Orientation::Vertical => style.min_size.width,
        };
        // A manually placed row keeps the placement's minimum (see above).
        let placed = style.position == taffy::Position::Absolute;
        if !spanned && style.flex_basis == want_basis && (placed || current_min == want_min) {
            return false;
        }
        style.flex_basis = want_basis;
        if !placed {
            match self.orientation {
                Orientation::Horizontal => style.min_size.height = want_min,
                Orientation::Vertical => style.min_size.width = want_min,
            }
        }
        tree.set_style(node, style).is_ok()
    }
    fn recompute_intrinsic(&mut self) {
        self.intrinsic =
            self.extents
                .iter()
                .fold(Size::ZERO, |size, item| match self.orientation {
                    Orientation::Horizontal => Size {
                        width: size.width + item.width,
                        height: size.height.max(item.height),
                    },
                    Orientation::Vertical => Size {
                        width: size.width.max(item.width),
                        height: size.height + item.height,
                    },
                });
        let gaps = self.gap * f32_of_f64(f64_of_usize(self.items.len().saturating_sub(1)));
        match self.orientation {
            Orientation::Horizontal => self.intrinsic.width += gaps,
            Orientation::Vertical => self.intrinsic.height += gaps,
        }
    }

    // Spend the air between controls before folding a command. Measurement,
    // the host's minimum reservation and the overflow menu use the same floor.
    fn minimum_gap(&self) -> f64 {
        f64::from(self.theme.tokens.spacing.s1.min(self.gap))
    }

    fn used(&self, hidden: &[bool]) -> f64 {
        let gap = self.minimum_gap();
        let visible = self.items.len();
        let shown_control = |index: usize, item: &ToolbarItem| match item {
            ToolbarItem::Button(_) => !hidden.get(index).copied().unwrap_or(false),
            ToolbarItem::Element(_) => true,
            ToolbarItem::Separator | ToolbarItem::Spacer => false,
        };
        let end = self
            .items
            .iter()
            .enumerate()
            .rev()
            .find(|(index, item)| shown_control(*index, item))
            .map_or(0, |(index, _)| index + 1);
        let mut count = 0usize;
        let mut used = 0.0;
        for (index, item) in self.items.iter().enumerate().take(end) {
            let present = match item {
                ToolbarItem::Button(_) | ToolbarItem::Element(_) => shown_control(index, item),
                ToolbarItem::Separator => self.separator_shown_in(index, visible, hidden),
                ToolbarItem::Spacer => true,
            };
            if present {
                used += self.extents.get(index).map_or(0.0, |size| self.axis(*size));
                count += 1;
            }
        }
        used + gap * f64_of_usize(count.saturating_sub(1))
    }

    fn fit(&self, axis_total: f64) -> Vec<bool> {
        super::give_way(
            self.items.len(),
            axis_total,
            self.chip_room(),
            |hidden| self.used(hidden),
            |index| self.command(index).map(|command| command.priority),
            |index| self.joined_group(index),
        )
    }

    /// The least length along its axis the strip stands in and still draws a command: every
    /// command but its most important (with those joined to it) waits in its menu, whose chip
    /// stands beside them. `None` where no command gives way (all of them stand in less, or the
    /// strip holds none): the strip is as long as it measures. A row that hosts the strip weighs
    /// it by this, and gives it whatever room its other buttons leave, where [`Self::fit`] folds
    /// the rest by the same rule and the same sum, so a strip given exactly this draws that
    /// command.
    #[must_use]
    pub fn least_length(&self) -> Option<f64> {
        self.command_lengths().map(|(one, _)| one)
    }

    /// Widths for keeping one or two priority groups beside overflow. A
    /// host can trade a label for a second tool only when it will fit.
    #[must_use]
    pub fn command_lengths(&self) -> Option<(f64, f64)> {
        let mut previous = Vec::new();
        let mut hidden = vec![false; self.items.len()];
        let priority = |index: usize| self.command(index).map(|command| command.priority);
        while let Some(index) = super::overflow_button::next_to_give_way(&hidden, priority) {
            let group = self.joined_group(index);
            let last = (0..hidden.len()).all(|other| {
                hidden.get(other).copied().unwrap_or(true)
                    || priority(other).is_none()
                    || group.contains(&other)
            });
            if last {
                break;
            }
            previous = group;
            for &member in &previous {
                if let Some(slot) = hidden.get_mut(member) {
                    *slot = true;
                }
            }
        }
        if previous.is_empty() {
            return None;
        }
        let full = self.used(&vec![false; self.items.len()]);
        let least = super::overflow_button::with_button(self.used(&hidden), self.chip_room());
        if super::overflow_button::fits_in(full, least) {
            return None;
        }
        // Undo the last fold, preserving joined buttons and separators.
        for member in previous {
            if let Some(slot) = hidden.get_mut(member) {
                *slot = false;
            }
        }
        let pair = super::overflow_button::with_button(self.used(&hidden), self.chip_room());
        Some((least, pair.min(full)))
    }

    /// The length along its axis the strip measures, every item standing.
    #[must_use]
    pub fn length(&self) -> f64 {
        self.axis(self.intrinsic)
    }

    /// The room the overflow chip takes beside the commands before it.
    fn chip_room(&self) -> f64 {
        self.axis(self.chip_extent) + self.minimum_gap()
    }

    fn joined_group(&self, index: usize) -> Vec<usize> {
        let commands: Vec<usize> = self
            .items
            .iter()
            .enumerate()
            .filter(|(_, item)| matches!(item, ToolbarItem::Button(_)))
            .map(|(i, _)| i)
            .collect();
        let Some(at) = commands.iter().position(|&i| i == index) else {
            return vec![index];
        };
        let joined = |i: usize| self.command(i).is_some_and(|c| c.joined);
        let mut start = at;
        while start > 0 && commands.get(start).is_some_and(|&i| joined(i)) {
            start -= 1;
        }
        let mut end = at;
        while commands.get(end + 1).is_some_and(|&i| joined(i)) {
            end += 1;
        }
        commands
            .get(start..=end)
            .map(<[usize]>::to_vec)
            .unwrap_or_default()
    }

    fn place(&mut self) {
        // Keep the running position exact. Rounding the gap itself
        // would accumulate error and move the final button off the bar.
        let aligned = |rect: Rect| {
            let snap = tilo_ui_base::widget::layout::snap_to_device_pixels;
            Rect::new(snap(rect.x0), snap(rect.y0), snap(rect.x1), snap(rect.y1))
        };
        let axis_total = match self.orientation {
            Orientation::Horizontal => self.rect.width(),
            Orientation::Vertical => self.rect.height(),
        }
        .max(0.0);
        self.hidden = self.fit(axis_total);
        self.visible_count = self
            .items
            .iter()
            .enumerate()
            .rev()
            .find(|(index, item)| match item {
                ToolbarItem::Button(_) => !self.hidden.get(*index).copied().unwrap_or(false),
                ToolbarItem::Element(_) => true,
                ToolbarItem::Separator | ToolbarItem::Spacer => false,
            })
            .map_or(0, |(index, _)| index + 1);
        let overflow = self.has_overflow();

        let chip = if overflow {
            self.axis(self.chip_extent).min(axis_total)
        } else {
            0.0
        };
        let present: Vec<bool> = (0..self.items.len())
            .map(|index| match self.items.get(index) {
                Some(ToolbarItem::Button(_)) => self.is_shown(index),
                Some(ToolbarItem::Separator) => self.separator_shown(index),
                Some(ToolbarItem::Spacer | ToolbarItem::Element(_)) => index < self.visible_count,
                None => false,
            })
            .collect();
        let count = present.iter().filter(|p| **p).count();
        let controls: f64 = self
            .extents
            .iter()
            .zip(&present)
            .filter(|(_, p)| **p)
            .map(|(size, _)| self.axis(*size))
            .sum();
        // Restore the preferred rhythm as the strip widens. Button hit
        // boxes keep their measured sizes, including on touch.
        let gaps = (count + usize::from(overflow)).saturating_sub(1);
        let gap = ((axis_total - controls - chip) / f64_of_usize(gaps.max(1)))
            .clamp(0.0, f64::from(self.gap));
        let used = controls + gap * f64_of_usize(gaps);
        let spacers = self
            .items
            .iter()
            .zip(&present)
            .filter(|(item, p)| **p && matches!(item, ToolbarItem::Spacer))
            .count();
        let spacer = if spacers == 0 {
            0.0
        } else {
            (axis_total - used - chip).max(0.0) / f64_of_usize(spacers)
        };
        self.item_rects = vec![Rect::ZERO; self.items.len()];
        let mut cursor = match self.orientation {
            Orientation::Horizontal => self.rect.x0,
            Orientation::Vertical => self.rect.y0,
        };
        for (index, item) in self.items.iter().enumerate() {
            if !present.get(index).copied().unwrap_or(false) {
                continue;
            }
            let extent = if matches!(item, ToolbarItem::Spacer) {
                spacer
            } else {
                self.extents.get(index).map_or(0.0, |size| self.axis(*size))
            };
            let rect = match self.orientation {
                Orientation::Horizontal => {
                    Rect::new(cursor, self.rect.y0, cursor + extent, self.rect.y1)
                }
                Orientation::Vertical => {
                    Rect::new(self.rect.x0, cursor, self.rect.x1, cursor + extent)
                }
            };
            // A hosted control keeps its own cross size, centred in the row.
            let rect = match (item, self.extents.get(index)) {
                (ToolbarItem::Element(_), Some(size)) => match self.orientation {
                    Orientation::Horizontal => {
                        let h = f64::from(size.height).min(rect.height());
                        let y = rect.center().y - h / 2.0;
                        Rect::new(rect.x0, y, rect.x1, y + h)
                    }
                    Orientation::Vertical => {
                        let w = f64::from(size.width).min(rect.width());
                        let x = rect.center().x - w / 2.0;
                        Rect::new(x, rect.y0, x + w, rect.y1)
                    }
                },
                _ => rect,
            };
            if let Some(slot) = self.item_rects.get_mut(index) {
                *slot = aligned(rect);
            }
            cursor += extent + gap;
        }
        self.overflow_rect = if overflow {
            aligned(match self.orientation {
                Orientation::Horizontal => Rect::new(
                    self.rect.x1 - chip,
                    self.rect.y0,
                    self.rect.x1,
                    self.rect.y1,
                ),
                Orientation::Vertical => Rect::new(
                    self.rect.x0,
                    self.rect.y1 - chip,
                    self.rect.x1,
                    self.rect.y1,
                ),
            })
        } else {
            Rect::ZERO
        };
        self.reconcile_menu();
        let targets = self.targets();
        if self.focus.is_some_and(|target| !targets.contains(&target)) {
            self.focus = targets.last().copied();
        }
        self.refresh_hover();
        if self
            .pointer
            .pressed()
            .is_some_and(|target| !targets.contains(&target))
        {
            self.pointer.cancel();
        }
        self.layout_dirty = false;
    }

    fn measure_detached_elements(&mut self, text: &mut TextRenderer, theme: &Theme) {
        let available = Size {
            width: taffy::AvailableSpace::MaxContent,
            height: taffy::AvailableSpace::MaxContent,
        };
        self.detached.resize_with(self.items.len(), || None);
        for (index, item) in self.items.iter_mut().enumerate() {
            let ToolbarItem::Element(element) = item else {
                continue;
            };
            let content = tilo_ui_controls::widget::floating_surface::DetachedContent::lay_out(
                element.as_mut(),
                theme,
                available,
                text,
            );
            let (w, h) = content.size();
            if let Some(slot) = self.extents.get_mut(index) {
                *slot = Size {
                    width: f32_of_f64(w),
                    height: f32_of_f64(h),
                };
            } else {
                self.extents.resize(
                    index,
                    Size {
                        width: self.minimum,
                        height: self.minimum,
                    },
                );
                self.extents.push(Size {
                    width: f32_of_f64(w),
                    height: f32_of_f64(h),
                });
            }
            if let Some(slot) = self.detached.get_mut(index) {
                *slot = Some(content);
            }
        }
    }

    fn place_detached_elements(&mut self) {
        for (index, item) in self.items.iter_mut().enumerate() {
            let (ToolbarItem::Element(element), Some(Some(content)), Some(rect)) =
                (item, self.detached.get(index), self.item_rects.get(index))
            else {
                continue;
            };
            element.apply_layout(&content.taffy, content.node, rect.origin());
        }
    }

    fn reconcile_menu(&mut self) {
        let mut indices = Vec::new();
        let mut separator = false;
        for (index, item) in self.items.iter().enumerate() {
            match item {
                ToolbarItem::Button(_) if !self.is_shown(index) => {
                    if separator && !indices.is_empty() {
                        indices.push(None);
                    }
                    indices.push(Some(index));
                    separator = false;
                }
                ToolbarItem::Separator => separator = true,
                ToolbarItem::Button(_) | ToolbarItem::Spacer | ToolbarItem::Element(_) => {}
            }
        }
        if indices != self.menu_indices {
            let open = self.menu.is_open();
            let focused_index = self
                .menu
                .hovered()
                .and_then(|row| self.menu_indices.get(row).copied().flatten());
            // Build the list once. Pushing one row at a time refilters
            // every prefix of a long toolbar on each resize.
            let rows = indices
                .iter()
                .map(|index| match index.and_then(|index| self.command(index)) {
                    Some(command) => {
                        let mut row = match &command.menu {
                            Some(items) => MenuItem::submenu(command.name(), items.clone()),
                            None => MenuItem::action(command.name(), || {}),
                        };
                        if let Some(icon) = command.icon {
                            row = row.with_icon(icon);
                        } else if command.swatch.is_some() {
                            row = row.with_icon(tilo_ui_base::icons::Icon::Palette);
                        }
                        if let Some(active) = command.active {
                            row = row.with_checked(active);
                        }
                        if let Some(shortcut) = &command.shortcut {
                            row = row.with_shortcut(shortcut.clone());
                        }
                        if let Some(address) = command.published_address() {
                            row = row.for_action(address);
                        }
                        if let Some(why) = &command.description {
                            row = row.with_description(why.clone());
                        }
                        if command.enabled && command.action.is_some() {
                            row.refused_unless(command.is_enabled())
                        } else {
                            row.with_enabled(command.is_enabled())
                        }
                    }
                    None => MenuItem::separator(),
                })
                .collect();
            self.menu = self.popup(rows);
            self.menu_indices = indices;
            if open && !self.has_overflow() {
                self.focus = focused_index.map(Target::Item).or(self.focus);
            } else if open {
                self.open_menu(true);
                if let Some(row) = self
                    .menu_indices
                    .iter()
                    .position(|index| *index == focused_index)
                {
                    self.menu.focus_item(row);
                }
            }
        }
        if !self.has_overflow() {
            self.menu.close();
        }
        self.place_menus();
    }

    /// Keep the same live popup and selection when its button folds.
    /// Folded buttons have an empty rect, so More becomes their anchor.
    fn place_menus(&mut self) {
        let viewport = self.viewport.unwrap_or(self.rect);
        if self.menu.is_open() {
            self.menu.reanchor(self.overflow_rect, viewport);
        }
        if let Some((index, menu)) = self.item_menu.as_mut() {
            let anchor = self.item_rects.get(*index).copied().unwrap_or(Rect::ZERO);
            let (target, anchor) = if anchor.is_zero_area() {
                (Target::Overflow, self.overflow_rect)
            } else {
                (Target::Item(*index), anchor)
            };
            self.focus = Some(target);
            menu.reanchor(anchor, viewport);
        }
    }

    fn overflow_expanded(&self) -> bool {
        self.menu.is_open()
            || self
                .item_menu
                .as_ref()
                .is_some_and(|(i, _)| !self.is_shown(*i))
    }

    fn open_menu(&mut self, keyboard: bool) {
        if !self.has_overflow() {
            return;
        }
        self.item_menu = None;
        self.menu
            .open_anchored(self.overflow_rect, self.viewport.unwrap_or(self.rect));
        self.focus = Some(Target::Overflow);
        self.pointer.cancel();
        self.refresh_hover();
        if keyboard {
            self.menu.focus_first_action();
        }
    }

    fn popup(&self, items: Vec<MenuItem>) -> ContextMenu {
        let mut menu = ContextMenu::with_items(items);
        menu.set_platform_conventions(self.platform);
        menu.set_interaction_environment(self.interaction);
        menu
    }

    fn open_item_menu(&mut self, index: usize, keyboard: bool) {
        let Some(items) = self.command(index).and_then(|c| c.menu.clone()) else {
            return;
        };
        let anchor = self.item_rect(index).unwrap_or(self.overflow_rect);
        let mut menu = self.popup(items);
        menu.open_anchored(anchor, self.viewport.unwrap_or(self.rect));
        if keyboard {
            menu.focus_first_action();
        }
        self.menu.close();
        self.item_menu = Some((index, menu));
        self.focus = Some(Target::Item(index));
        self.pointer.cancel();
        self.refresh_hover();
    }

    fn invoke(&mut self, index: usize) {
        let opens_menu = match self.items.get_mut(index) {
            Some(ToolbarItem::Button(command)) if command.enabled => {
                if command.menu.is_some() {
                    command.is_enabled()
                } else {
                    // Only a pointer press reaches a command the person may not run: it is sent,
                    // to be refused with why.
                    if let Some(action) = &mut command.action {
                        if let Err(error) = action.press(()) {
                            tracing::warn!(%error, "toolbar command refused its arguments");
                        }
                    } else {
                        (command.on_click)();
                    }
                    self.activated = Some(index);
                    false
                }
            }
            _ => false,
        };
        if opens_menu {
            if self
                .item_menu
                .as_ref()
                .is_some_and(|(open, _)| *open == index)
            {
                self.item_menu = None;
            } else {
                self.open_item_menu(index, false);
            }
        }
    }
    fn drain_menu(&mut self) {
        if let Some(index) = self
            .menu
            .take_selection()
            .and_then(|row| self.menu_indices.get(row).copied().flatten())
        {
            self.invoke(index);
        }
        if self.menu.take_submenu_selection().is_some() {
            self.menu.close();
        }
        if !self.menu.is_open() {
            self.focus = Some(Target::Overflow);
            self.pointer.cancel();
            self.refresh_hover();
        }
    }

    /// Popup routing still follows the pointer, so closing or relayout cannot
    /// arm a command using a hover target from before the popup opened.
    fn refresh_hover(&mut self) {
        let targets = self.hit_targets();
        self.pointer.rehover(&targets);
    }

    // Only touched faces need motion. Sample once per paint so damage
    // tracking sees exactly the levels that reached the screen.
    fn update_hovers(&mut self, theme: &Theme) {
        let aim = self
            .pointer
            .hovered()
            .filter(|target| self.interaction.supports_hover() && self.target_enabled(*target));
        let motion = theme.motion();
        let snap = motion.reduced()
            || theme.colors_are_forced()
            || theme.tokens.colors.palette.high_contrast;
        let now = frame_now();
        if let Some(target) = aim
            && !self.hovers.iter().any(|hover| hover.target == target)
        {
            self.hovers.push(CommandHover {
                target,
                mark: Mark::default(),
                level: 0.0,
            });
        }
        self.hover_pending = false;
        self.hovers.retain_mut(|hover| {
            let on = Some(hover.target) == aim;
            if snap || Some(hover.target) == self.pointer.pressed() {
                hover.mark.snap(on);
            } else if hover.mark.is_on() != on {
                hover.mark.set(on, motion, MotionSource::Pointer, now);
            }
            hover.level = hover.mark.level(now);
            let moving = hover.mark.is_moving(now);
            self.hover_pending |= moving;
            on || moving
        });
    }

    fn hover_level(&self, target: Target) -> f32 {
        self.hovers
            .iter()
            .find(|hover| hover.target == target)
            .map_or(0.0, |hover| hover.level)
    }

    /// The targets the pointer can hover and press, and where: none while a menu is open.
    fn hit_targets(&self) -> Vec<(Target, Rect)> {
        if self.menu.is_open() || self.item_menu.is_some() {
            return Vec::new();
        }
        self.targets()
            .into_iter()
            .filter_map(|target| Some((target, self.target_rect(target)?)))
            .collect()
    }

    fn targets(&self) -> Vec<Target> {
        let mut targets: Vec<_> = self
            .items
            .iter()
            .enumerate()
            .filter_map(|(index, item)| {
                (matches!(item, ToolbarItem::Button(_)) && self.is_shown(index))
                    .then_some(Target::Item(index))
            })
            .collect();
        if self.has_overflow() {
            targets.push(Target::Overflow);
        }
        targets
    }
    fn target_rect(&self, target: Target) -> Option<Rect> {
        match target {
            Target::Item(index) => self.item_rects.get(index).copied(),
            Target::Overflow => Some(self.overflow_rect),
        }
    }
    fn target_enabled(&self, target: Target) -> bool {
        match target {
            Target::Item(index) => self.command(index).is_some_and(|c| c.is_enabled()),
            Target::Overflow => true,
        }
    }
    /// Whether a pointer press on `target` is taken: a command the person may not run still takes
    /// it, and the press is sent to be refused with why, never dropped unseen.
    fn takes_press(&self, target: Target) -> bool {
        match target {
            Target::Item(index) => self.command(index).is_some_and(|c| c.enabled),
            Target::Overflow => true,
        }
    }
    /// What activating `target` does: the one answer the activation acts on and the person's
    /// press of the bar is credited by ([`Self::focused_action_addresses`]).
    fn activation(&self, target: Target) -> Activation {
        match target {
            Target::Item(index) if self.command(index).is_some_and(|c| c.menu.is_some()) => {
                Activation::ItemMenu(index)
            }
            Target::Item(index) => Activation::Invoke(index),
            Target::Overflow => Activation::Overflow,
        }
    }
    fn activate(&mut self, target: Target, keyboard: bool) {
        match self.activation(target) {
            Activation::ItemMenu(index) => {
                if self
                    .item_menu
                    .as_ref()
                    .is_some_and(|(open, _)| *open == index)
                {
                    self.item_menu = None;
                } else if self.target_enabled(target) {
                    self.open_item_menu(index, keyboard);
                }
            }
            Activation::Invoke(index) => self.invoke(index),
            Activation::Overflow => self.open_menu(keyboard),
        }
    }
    fn handle_key(&mut self, key: &Key, handled: &mut bool) {
        match key {
            Key::Named(NamedKey::Enter | NamedKey::Space) => {
                if let Some(target) = self.focus {
                    self.activate(target, true);
                }
                *handled = true;
            }
            Key::Named(NamedKey::Home | NamedKey::End) => {
                let targets = self.targets();
                self.focus = if *key == Key::Named(NamedKey::Home) {
                    targets.first()
                } else {
                    targets.last()
                }
                .copied();
                *handled = true;
            }
            Key::Named(NamedKey::ArrowRight) if self.orientation == Orientation::Horizontal => {
                self.move_focus(true);
                *handled = true;
            }
            Key::Named(NamedKey::ArrowLeft) if self.orientation == Orientation::Horizontal => {
                self.move_focus(false);
                *handled = true;
            }
            Key::Named(NamedKey::ArrowDown) if self.orientation == Orientation::Vertical => {
                self.move_focus(true);
                *handled = true;
            }
            Key::Named(NamedKey::ArrowUp) if self.orientation == Orientation::Vertical => {
                self.move_focus(false);
                *handled = true;
            }
            _ => {}
        }
    }

    fn move_focus(&mut self, forward: bool) {
        let targets = self.targets();
        if targets.is_empty() {
            return;
        }
        let index = self
            .focus
            .and_then(|focus| targets.iter().position(|target| *target == focus));
        let next = match index {
            None => 0,
            Some(index) if forward => index
                .saturating_add(1)
                .checked_rem(targets.len())
                .unwrap_or_default(),
            Some(index) => index
                .checked_sub(1)
                .unwrap_or_else(|| targets.len().saturating_sub(1)),
        };
        self.focus = targets.get(next).copied();
    }
    fn semantic_target(&self, path: &[usize]) -> Option<Target> {
        let targets = self.targets();
        match path {
            [child] => targets.get(*child).copied(),
            [menu, child] if self.menu.is_open() && *menu == targets.len() => self
                .menu_indices
                .iter()
                .flatten()
                .nth(*child)
                .map(|index| Target::Item(*index)),
            _ => None,
        }
    }
    fn focus_target(&mut self, target: Target) {
        self.focused = true;
        match target {
            Target::Item(index) if !self.is_shown(index) => {
                self.open_menu(true);
                if let Some(row) = self
                    .menu_indices
                    .iter()
                    .position(|value| *value == Some(index))
                {
                    self.menu.focus_item(row);
                }
            }
            _ => self.focus = Some(target),
        }
    }

    fn element_nodes(&self, taffy: &TaffyTree<()>, node: NodeId) -> Vec<(usize, NodeId)> {
        if !self.has_elements() {
            return Vec::new();
        }
        let children = taffy.children(node).unwrap_or_default();
        self.items
            .iter()
            .enumerate()
            .filter(|(_, item)| matches!(item, ToolbarItem::Element(_)))
            .map(|(index, _)| index)
            .zip(children)
            .collect()
    }

    fn has_elements(&self) -> bool {
        self.items
            .iter()
            .any(|item| matches!(item, ToolbarItem::Element(_)))
    }
}

/// Main-axis extent a separator occupies: its painted hairline alone, not
/// a spacing step. The sibling gap on either side is its breathing margin, so
/// a group boundary reads as `gap + rule + gap` and never doubles up with
/// margins of its own.
const SEPARATOR_HAIRLINE: f32 = 1.0;

impl tilo_ui_base::widget::controls::ActionControls for Toolbar {
    fn attach_controls(
        &mut self,
        domain: &tilo_ui_base::ControlDomain,
        attachment: tilo_ui_base::control_domain::DomainAttachment,
    ) {
        for item in &mut self.items {
            match item {
                ToolbarItem::Button(command) => {
                    if let Some(action) = &mut command.action {
                        let _ = action.attach(domain, attachment);
                    }
                }
                ToolbarItem::Element(element) => tilo_ui_base::widget::controls::attach_controls(
                    element.as_mut(),
                    domain,
                    attachment,
                ),
                _ => {}
            }
        }
    }
    fn take_control_invocation(&mut self) -> Option<tilo_actions::ControlInvocation> {
        self.items.iter_mut().find_map(|item| match item {
            ToolbarItem::Button(command) => command
                .action
                .as_mut()
                .and_then(tilo_ui_base::widget::ActionEmitter::take),
            ToolbarItem::Element(element) => {
                tilo_ui_base::widget::controls::take_control_invocation(element.as_mut())
            }
            _ => None,
        })
    }
    /// A press on an open menu (the overflow's, or a command's own) reaches the row under it,
    /// which stands outside the bar; one on the bar, the command drawn there and no other. The
    /// More button runs nothing of its own; on the bar's blank space no control of it stands,
    /// and an element the bar holds answers for itself.
    fn action_addresses_at(&self, point: Point) -> Option<Vec<tilo_actions::ActionAddress>> {
        let open = if self.menu.is_open() {
            Some(&self.menu)
        } else {
            self.item_menu
                .as_ref()
                .map(|(_, menu)| menu)
                .filter(|menu| menu.is_open())
        };
        if let Some(row) = open.and_then(|menu| {
            tilo_ui_base::widget::controls::ActionControls::action_addresses_at(menu, point)
        }) {
            return Some(row);
        }
        if !self.rect.contains(point) {
            return None;
        }
        let command = self
            .item_rects
            .iter()
            .enumerate()
            .find_map(|(index, rect)| {
                (self.is_shown(index) && rect.contains(point))
                    .then(|| self.command(index))
                    .flatten()
            });
        if command.is_none() && !(self.has_overflow() && self.overflow_rect.contains(point)) {
            return None;
        }
        Some(
            command
                .filter(|command| command.is_enabled())
                .and_then(ToolbarCommand::published_address)
                .into_iter()
                .collect(),
        )
    }

    /// Enter on the bar runs the command the keyboard is on, or the row of an open menu it is
    /// on: never the other commands.
    fn focused_action_addresses(
        &self,
        key: tilo_ui_base::widget::controls::ActivationKey,
    ) -> Option<Vec<tilo_actions::ActionAddress>> {
        let open = if self.menu.is_open() {
            Some(&self.menu)
        } else {
            self.item_menu
                .as_ref()
                .map(|(_, menu)| menu)
                .filter(|menu| menu.is_open())
        };
        if let Some(menu) = open {
            return Some(tilo_ui_base::widget::controls::focused_action_addresses(
                menu, key,
            ));
        }
        if !key.activates() {
            return Some(Vec::new());
        }
        // A command with a menu only opens it: what runs is chosen there.
        Some(match self.focus.map(|target| self.activation(target)) {
            Some(Activation::Invoke(index)) => self
                .command(index)
                .filter(|command| command.is_enabled())
                .and_then(ToolbarCommand::published_address)
                .into_iter()
                .collect(),
            Some(Activation::ItemMenu(_) | Activation::Overflow) | None => Vec::new(),
        })
    }

    /// The bar answers for each command where it draws it ([`Self::action_addresses_at`]): a
    /// press elsewhere on it reaches none of them.
    fn held_action_bindings(&self) -> Vec<tilo_ui_base::widget::ControlBindingMetadata> {
        tilo_ui_base::widget::controls::ActionControls::action_control_bindings(self)
    }

    fn control_action_bindings(&self) -> Vec<tilo_ui_base::widget::ControlBindingMetadata> {
        let mut bindings = Vec::new();
        for (index, item) in self.items.iter().enumerate() {
            match item {
                ToolbarItem::Button(command) => {
                    if (self.is_shown(index)
                        || (self.menu.is_open() && self.menu_indices.contains(&Some(index))))
                        && let Some(action) = &command.action
                    {
                        bindings.push(action.metadata(format!("toolbar.item.{index}")));
                    }
                }
                ToolbarItem::Element(element) => bindings.extend(
                    tilo_ui_base::widget::controls::control_action_bindings(element.as_ref()),
                ),
                _ => {}
            }
        }
        bindings
    }
    fn refresh_control_action_availability(
        &mut self,
        allowed: &std::collections::HashSet<tilo_actions::ActionAddress>,
    ) {
        let mut availability_changed = false;
        for item in &mut self.items {
            match item {
                ToolbarItem::Button(command) => {
                    if let Some(action) = &mut command.action {
                        let before = action.is_available();
                        action.refresh_availability(allowed);
                        if before != action.is_available() {
                            self.layout_dirty = true;
                            availability_changed = true;
                        }
                    }
                }
                ToolbarItem::Element(element) => {
                    tilo_ui_base::widget::controls::refresh_control_action_availability(
                        element.as_mut(),
                        allowed,
                    )
                }
                _ => {}
            }
        }
        if availability_changed {
            self.menu_indices.clear();
        }
    }
}

impl Widget for Toolbar {
    tilo_ui_base::described!();

    tilo_ui_base::provides!(dyn tilo_ui_base::widget::controls::ActionControls,);

    fn set_platform_conventions(
        &mut self,
        conventions: tilo_ui_base::platform::PlatformConventions,
    ) {
        self.platform = conventions;
        self.menu.set_platform_conventions(conventions);
        if let Some((_, menu)) = self.item_menu.as_mut() {
            menu.set_platform_conventions(conventions);
        }
        for item in &mut self.items {
            if let ToolbarItem::Element(element) = item {
                element.set_platform_conventions(conventions);
            }
        }
    }

    fn sync(&mut self, state: &AppModel, path: &ModelPath) {
        for item in &mut self.items {
            if let ToolbarItem::Element(element) = item {
                element.sync(state, path);
            }
        }
    }

    fn build_layout(
        &mut self,
        tree: &mut TaffyTree<()>,
        theme: &Theme,
        nodes: &mut HashMap<NodeId, *mut dyn Widget>,
    ) -> NodeId {
        self.resolve_theme(theme);
        self.layout_dirty = true;
        self.detached.clear();
        self.extents = self
            .items
            .iter()
            .map(|item| match item {
                ToolbarItem::Button(_) | ToolbarItem::Element(_) => Size {
                    width: self.minimum,
                    height: self.minimum,
                },
                ToolbarItem::Separator => self.separator_size(),
                ToolbarItem::Spacer => Size::ZERO,
            })
            .collect();
        self.chip_extent = Size {
            width: self.minimum,
            height: self.minimum,
        };
        let style = Style {
            flex_shrink: 1.0,
            min_size: Size::from_lengths(0.0, 0.0),
            ..Default::default()
        };
        let node = if self.has_elements() {
            let children: Vec<NodeId> = self
                .items
                .iter_mut()
                .filter_map(|item| match item {
                    ToolbarItem::Element(element) => Some(element.build_layout(tree, theme, nodes)),
                    _ => None,
                })
                .collect();
            for &child in &children {
                if let Ok(mut child_style) = tree.style(child).cloned() {
                    child_style.position = taffy::Position::Absolute;
                    // A control stands in the row at its own length: one that fills what holds
                    // it (a column, a clock) would take the whole toolbar along the row.
                    let along = match self.orientation {
                        Orientation::Horizontal => &mut child_style.size.width,
                        Orientation::Vertical => &mut child_style.size.height,
                    };
                    if along.into_option().is_none() {
                        *along = Dimension::auto();
                    }
                    let _ = tree.set_style(child, child_style);
                }
            }
            tree.parent_node(style, &children)
        } else {
            tree.leaf_node(style)
        };
        nodes.insert(node, std::ptr::from_mut::<dyn Widget>(self));
        node
    }
    fn measure(
        &mut self,
        known: Size<Option<f32>>,
        _available: Size<taffy::AvailableSpace>,
        text: &mut TextRenderer,
    ) -> Size<f32> {
        self.update_measurements(text);
        Size {
            width: known.width.unwrap_or(self.intrinsic.width),
            height: known.height.unwrap_or(self.intrinsic.height),
        }
    }
    /// Its buttons' sizes follow from their labels: a toolbar of buttons alone is sized before the
    /// solve.
    fn size_before_solve(
        &mut self,
        tree: &mut TaffyTree<()>,
        node: NodeId,
        text: &mut TextRenderer,
    ) {
        self.measured_scale = Some(self.theme.text_scale);
        let changed = self.update_measurements(text);
        if self.has_elements() {
            // A toolbar that holds elements is as long as they are: what each takes is known by
            // its own layout, so the row's style is settled with it before the solve and stands
            // as placed rather than styled again after it.
            let theme = self.theme.clone();
            self.measure_detached_elements(text, &theme);
            self.recompute_intrinsic();
            if self.settle_style(tree, node) {
                let _ = tree.mark_dirty(node);
            }
            return;
        }
        if changed {
            let _ = tree.mark_dirty(node);
        }
        // The row gives way along its own axis (into the More menu), never
        // across it: in a column a toolbar keeps its full height. Along it,
        // it gives way down to the More button and no further, so the last
        // command a person reaches keeps a whole target.
        let Ok(mut style) = tree.style(node).cloned() else {
            return;
        };
        if style.position == taffy::Position::Absolute {
            return;
        }
        let (along, across) = match self.orientation {
            Orientation::Horizontal => (
                self.intrinsic.width.min(self.chip_extent.width),
                self.intrinsic.height,
            ),
            Orientation::Vertical => (
                self.intrinsic.height.min(self.chip_extent.height),
                self.intrinsic.width,
            ),
        };
        let want = taffy::Size {
            width: Dimension::length(along.ceil()),
            height: Dimension::length(across.ceil()),
        };
        let want = match self.orientation {
            Orientation::Horizontal => want,
            Orientation::Vertical => taffy::Size {
                width: want.height,
                height: want.width,
            },
        };
        if style.min_size != want {
            style.min_size = want;
            let _ = tree.set_style(node, style);
        }
    }

    /// A toolbar that holds elements is as long as they were laid out.
    fn adjust_layout_style(
        &mut self,
        tree: &mut TaffyTree<()>,
        node: NodeId,
        _text: &mut TextRenderer,
    ) -> bool {
        if !self.has_elements() {
            return false;
        }
        let mut changed = false;
        for (index, child) in self.element_nodes(tree, node) {
            let size = tree.layout(child).map(|l| l.size).unwrap_or(Size::ZERO);
            if let Some(slot) = self.extents.get_mut(index)
                && *slot != size
            {
                *slot = size;
                changed = true;
            }
        }
        self.recompute_intrinsic();
        let styled = self.settle_style(tree, node);
        changed || styled
    }

    fn apply_layout(&mut self, tree: &TaffyTree<()>, node: NodeId, origin: Point) {
        self.rect = tilo_ui_base::widget::layout_rect(tree, node, origin);
        self.place();
        // Elements measured before the solve were laid out, and built, in trees of their own
        // ([`Self::measure_detached_elements`]): what each keeps of its nodes names that tree's,
        // so each is placed from it, as its events and its painting are. The window's tree only
        // sized the row with them.
        if !self.detached.is_empty() {
            self.place_detached_elements();
            return;
        }
        let elements = self.element_nodes(tree, node);
        for (index, child) in elements {
            let rect = self.item_rects.get(index).copied().unwrap_or(Rect::ZERO);
            let l = tree.layout(child).copied().unwrap_or_default();
            if let Some(ToolbarItem::Element(element)) = self.items.get_mut(index) {
                element.apply_layout(
                    tree,
                    child,
                    Point::new(
                        rect.x0 - f64::from(l.location.x),
                        rect.y0 - f64::from(l.location.y),
                    ),
                );
            }
        }
    }
    fn draw(&mut self, ctx: &mut tilo_ui_base::draw::DrawCtx<'_>) {
        #[allow(
            unused_variables,
            unused_mut,
            reason = "a draw binds only the parts it uses"
        )]
        let (scene, transform, text, theme, mut env) = ctx.parts();
        if env.viewport.is_some() && self.viewport != env.viewport {
            self.viewport = env.viewport;
            self.place_menus();
        }
        self.menu.layout_within(text, theme);
        self.update_hovers(theme);
        scene.push_layer(
            vello::peniko::Fill::NonZero,
            vello::peniko::BlendMode::default(),
            1.0,
            transform,
            &self.rect,
        );
        for index in 0..self.items.len() {
            let Some(rect) = self
                .item_rects
                .get(index)
                .copied()
                .filter(|rect| !rect.is_zero_area())
            else {
                continue;
            };
            match self.items.get(index) {
                Some(ToolbarItem::Button(command)) if command.shows_face() => {
                    let open = self.item_menu.as_ref().is_some_and(|(i, _)| *i == index);
                    let target = Target::Item(index);
                    let face = command_face(rect, command)
                        .toggled(command.active.unwrap_or(false) || open)
                        .disabled(!command.is_enabled())
                        .plain_hover(self.hover_level(target))
                        .pressed(command.is_enabled() && self.pointer.pressed() == Some(target))
                        .focused(
                            self.focused && self.focus == Some(target) && !self.menu.is_open(),
                        );
                    let face = match command.accessible_name.as_deref() {
                        Some(name) => face.accessible_name(name),
                        None => face,
                    };
                    tilo_ui_controls::widget::Button::paint(scene, transform, text, theme, &face);
                    if command.dot {
                        paint_dot(scene, transform, rect, theme);
                    }
                }
                Some(ToolbarItem::Button(command)) => {
                    let (label, icon, swatch, glyph, active, enabled, dot, name) = (
                        command.label.clone(),
                        command.icon,
                        command.swatch,
                        command.glyph,
                        command.active.unwrap_or(false),
                        command.is_enabled(),
                        command.dot,
                        command.accessible_name.clone(),
                    );
                    let open = self.item_menu.as_ref().is_some_and(|(i, _)| *i == index);
                    let (shown, name) = if swatch.is_some() || glyph.is_some() {
                        ("", name.as_deref().or(Some(label.as_str())))
                    } else {
                        (label.as_str(), name.as_deref())
                    };
                    self.draw_button(
                        &mut PaintCtx::new(scene, transform, text, theme),
                        Target::Item(index),
                        shown,
                        name,
                        icon,
                        active || open,
                        enabled,
                    );
                    if let Some(color) = swatch {
                        let side = f64::from(theme.tokens.metrics.icon_md);
                        let well = Rect::from_center_size(rect.center(), (side, side));
                        crate::widget::ColorSwatchFace::new(well, color, &label)
                            .target_rect(rect)
                            .paint(scene, transform, text, theme);
                    }
                    if let Some(paint) = glyph {
                        let side = f64::from(theme.tokens.metrics.icon_md);
                        paint(
                            scene,
                            transform,
                            Rect::from_center_size(rect.center(), (side, side)),
                            theme,
                        );
                    }
                    if dot {
                        paint_dot(scene, transform, rect, theme);
                    }
                }
                Some(ToolbarItem::Separator) if !self.separator_shown(index) => {}
                Some(ToolbarItem::Separator) => {
                    let margin = f64::from(theme.tokens.spacing.s2);
                    let line = match self.orientation {
                        Orientation::Horizontal => Rect::new(
                            rect.center().x - 0.5,
                            rect.y0 + margin,
                            rect.center().x + 0.5,
                            (rect.y1 - margin).max(rect.y0 + margin),
                        ),
                        Orientation::Vertical => Rect::new(
                            rect.x0 + margin,
                            rect.center().y - 0.5,
                            (rect.x1 - margin).max(rect.x0 + margin),
                            rect.center().y + 0.5,
                        ),
                    };
                    scene.fill(
                        vello::peniko::Fill::NonZero,
                        transform,
                        tilo_ui_base::chrome::chrome_hairline(theme),
                        None,
                        &line,
                    );
                }
                Some(ToolbarItem::Element(_)) => {
                    if let Some(ToolbarItem::Element(element)) = self.items.get_mut(index) {
                        element.draw_child(scene, transform, text, theme, &env);
                    }
                }
                Some(ToolbarItem::Spacer) | None => {}
            }
        }
        if self.has_overflow() {
            self.draw_button(
                &mut PaintCtx::new(scene, transform, text, theme),
                Target::Overflow,
                "More commands",
                None,
                Some(self.overflow_icon()),
                self.overflow_expanded(),
                true,
            );
        }
        scene.pop_layer();
        self.note_shown(transform, theme);
    }
    fn collect_damage(&self, regions: &mut Vec<Rect>) {
        self.collect_shown_damage(regions);
    }
    fn mark_drawn(&mut self) {
        self.shown.present();
        self.menu.mark_drawn();
        if let Some((_, menu)) = self.item_menu.as_mut() {
            menu.mark_drawn();
        }
        tilo_ui_base::widget::defaults::mark_drawn(self.children_mut());
    }
    fn draw_overlay(&mut self, ctx: &mut tilo_ui_base::draw::DrawCtx<'_>) {
        #[allow(
            unused_variables,
            unused_mut,
            reason = "a draw binds only the parts it uses"
        )]
        let (scene, transform, text, theme, mut env) = ctx.parts();
        for item in &mut self.items {
            if let ToolbarItem::Element(element) = item {
                element.draw_overlay(&mut tilo_ui_base::draw::DrawCtx::new(
                    scene,
                    transform,
                    text,
                    theme,
                    env.clone(),
                ));
            }
        }
        if let Some((_, menu)) = self.item_menu.as_mut() {
            menu.draw_overlay(&mut tilo_ui_base::draw::DrawCtx::new(
                scene,
                transform,
                text,
                theme,
                env.clone(),
            ));
        }
        self.menu
            .draw_overlay(&mut tilo_ui_base::draw::DrawCtx::new(
                scene,
                transform,
                text,
                theme,
                env.clone(),
            ));
    }
    fn handle_event(&mut self, event: &WindowEvent, ctx: &mut tilo_ui_base::widget::EventCtx<'_>) {
        if (self.focused || self.traps_focus())
            && matches!(event, WindowEvent::KeyboardInput { event, .. }
                if event.repeat && event.state == ElementState::Pressed
                    && matches!(event.logical_key, Key::Named(NamedKey::Enter | NamedKey::Space)))
        {
            *ctx.handled = true;
            return;
        }
        // The hover follows the pointer over the bar's own targets wherever the event goes on to.
        if matches!(
            event,
            WindowEvent::CursorMoved { .. }
                | WindowEvent::CursorLeft { .. }
                | WindowEvent::Focused(false)
        ) {
            let targets = self.hit_targets();
            self.pointer.handle(event, ctx, TOOLBAR_KEY, &targets);
        }
        if self.menu.is_open() {
            self.menu
                .handle_event(event, &mut ctx.reborrow(ctx.path, ctx.node_id));
            if matches!(
                event,
                WindowEvent::MouseInput {
                    state: ElementState::Pressed,
                    button: MouseButton::Left,
                    ..
                }
            ) {
                self.swallow_release = true;
            }
            self.drain_menu();
            return;
        }
        if let Some((_, menu)) = self.item_menu.as_mut() {
            menu.handle_event(event, &mut ctx.reborrow(ctx.path, ctx.node_id));
            if matches!(
                event,
                WindowEvent::MouseInput {
                    state: ElementState::Pressed,
                    button: MouseButton::Left,
                    ..
                }
            ) {
                self.swallow_release = true;
            }
            if !menu.is_open() {
                self.item_menu = None;
                self.refresh_hover();
            }
            return;
        }
        // Hosted controls first: each answers for its own rect and focus. A
        // painted host lays the toolbar out itself (`lay_out_in`), so its
        // controls live in their own trees and the host's node is not ours.
        let painted = !self.detached.is_empty();
        if painted {
            for (item, content) in self.items.iter_mut().zip(&self.detached) {
                let (ToolbarItem::Element(element), Some(content)) = (item, content) else {
                    continue;
                };
                element.handle_event(
                    event,
                    &mut tilo_ui_base::widget::EventCtx {
                        taffy: &content.taffy,
                        ..ctx.reborrow(ctx.path, content.node)
                    },
                );
                if *ctx.handled {
                    return;
                }
            }
        }
        let elements = if painted || !self.has_elements() {
            Vec::new()
        } else {
            self.element_nodes(ctx.taffy, ctx.node_id)
        };
        for (index, child) in elements {
            if let Some(ToolbarItem::Element(element)) = self.items.get_mut(index) {
                element.handle_event(event, &mut ctx.reborrow(ctx.path, child));
                if *ctx.handled {
                    return;
                }
            }
        }
        match event {
            WindowEvent::MouseInput {
                state: ElementState::Released,
                button: MouseButton::Left,
                ..
            } if std::mem::take(&mut self.swallow_release) => {
                self.pointer.cancel();
                *ctx.handled = true;
            }
            WindowEvent::MouseInput {
                button: MouseButton::Left,
                ..
            } => {
                let targets = self.hit_targets();
                match self.pointer.handle(event, ctx, TOOLBAR_KEY, &targets) {
                    // A command that takes no press is still the bar's: the press stops here.
                    Some(Act::Held(target)) if !self.takes_press(target) => self.pointer.cancel(),
                    Some(Act::Held(target)) if self.target_enabled(target) => {
                        self.focus_target(target);
                        *ctx.focus_target = Some(ctx.node_id);
                    }
                    Some(Act::Click(target)) => self.activate(target, false),
                    _ => {}
                }
            }
            WindowEvent::KeyboardInput { event, .. }
                if self.focused && event.state == ElementState::Pressed =>
            {
                self.handle_key(&event.logical_key, ctx.handled);
            }
            _ => {}
        }
    }
    fn children(&self) -> Vec<&dyn Widget> {
        self.items
            .iter()
            .filter_map(|item| match item {
                ToolbarItem::Element(element) => Some(element.as_ref()),
                _ => None,
            })
            .collect()
    }
    fn for_each_child(&self, visitor: &mut dyn FnMut(&dyn Widget)) {
        for item in &self.items {
            if let ToolbarItem::Element(element) = item {
                visitor(element.as_ref());
            }
        }
    }
    fn set_interaction_environment(
        &mut self,
        environment: tilo_ui_base::interaction::InteractionEnvironment,
    ) {
        if self.interaction != environment {
            self.interaction = environment;
            self.menu.set_interaction_environment(environment);
            if let Some((_, menu)) = self.item_menu.as_mut() {
                menu.set_interaction_environment(environment);
            }
            self.layout_dirty = true;
            self.measured_scale = None;
        }
        tilo_ui_base::widget::defaults::set_interaction_environment(
            self.children_mut(),
            environment,
        );
    }
    fn children_mut(&mut self) -> Vec<&mut (dyn Widget + '_)> {
        self.items
            .iter_mut()
            .filter_map(|item| match item {
                ToolbarItem::Element(element) => Some(element.as_mut() as &mut (dyn Widget + '_)),
                _ => None,
            })
            .collect()
    }
    fn is_layout_dirty(&self) -> bool {
        self.layout_dirty
            || self.items.iter().any(|item| match item {
                ToolbarItem::Element(element) => element.is_layout_dirty(),
                _ => false,
            })
    }
    fn layout_needs_measure(&self) -> bool {
        self.is_layout_dirty()
    }
    /// The menus it opens stand outside its children: their frames are asked for here.
    fn needs_redraw(&self) -> bool {
        self.shows_anew()
            || self.menu.needs_redraw()
            || self
                .item_menu
                .as_ref()
                .is_some_and(|(_, menu)| menu.needs_redraw())
            || tilo_ui_base::widget::defaults::needs_redraw(&|visit| self.for_each_child(visit))
    }
    fn needs_animation_frame(&self) -> bool {
        self.hover_pending
            || self.menu.needs_animation_frame()
            || (self.item_menu.as_ref()).is_some_and(|(_, menu)| menu.needs_animation_frame())
            || tilo_ui_base::widget::defaults::needs_animation_frame(&|visit| {
                self.for_each_child(visit)
            })
    }
    fn is_focusable(&self) -> bool {
        self.items
            .iter()
            .any(|item| matches!(item, ToolbarItem::Button(_)))
    }
    fn set_focus(&mut self, focused: bool) {
        self.focused = focused;
        if focused && self.focus.is_none() {
            self.focus = self.targets().first().copied();
        }
        if !focused {
            self.menu.close();
            self.item_menu = None;
            self.pointer.cancel();
            self.refresh_hover();
        }
    }
    fn is_focused(&self) -> bool {
        self.focused
    }
    fn traps_focus(&self) -> bool {
        self.menu.is_open() || self.item_menu.is_some()
    }
    fn wants_pointer_capture(&self) -> bool {
        self.menu.is_open()
            || self.item_menu.is_some()
            || self.pointer.pressed().is_some()
            || self.swallow_release
            || self.items.iter().any(|item| match item {
                ToolbarItem::Element(element) => element.wants_pointer_capture(),
                _ => false,
            })
    }
    fn modal_capture(&self) -> Option<Rect> {
        self.menu
            .modal_capture()
            .or_else(|| self.item_menu.as_ref().and_then(|(_, m)| m.modal_capture()))
    }
    /// The command under the pointer says why it cannot be pressed now, as a button does.
    fn tooltip_target_at(&self, point: Point) -> Option<(Rect, String)> {
        self.targets().into_iter().find_map(|target| {
            let Target::Item(index) = target else {
                return None;
            };
            let rect = self.target_rect(target)?;
            if !rect.contains(point) {
                return None;
            }
            let why = self
                .command(index)?
                .description
                .as_deref()
                .filter(|why| !why.trim().is_empty())?;
            Some((rect, why.to_owned()))
        })
    }
    fn name(&self) -> &'static str {
        "Toolbar"
    }
    fn get_rect(&self) -> Rect {
        self.rect
    }
    fn accessibility(&self) -> Option<AccessNode> {
        let mut children: Vec<_> = self
            .targets()
            .iter()
            .map(|target| {
                let (name, icon, route, expanded, checked, enabled, why) = match target {
                    Target::Item(index) => {
                        let command = self.command(*index);
                        let open = self.item_menu.as_ref().is_some_and(|(i, _)| i == index);
                        (
                            command.map(|c| c.name().to_owned()).unwrap_or_default(),
                            command.and_then(|c| c.icon),
                            format!("toolbar.item.{index}"),
                            command.and_then(|c| c.menu.as_ref()).map(|_| open),
                            command.and_then(|c| c.active),
                            command.is_none_or(|c| c.is_enabled()),
                            command.and_then(|c| c.description.clone()),
                        )
                    }
                    Target::Overflow => (
                        "More commands".to_owned(),
                        Some(self.overflow_icon()),
                        "toolbar.overflow".to_owned(),
                        Some(self.overflow_expanded()),
                        None,
                        true,
                        None,
                    ),
                };
                let role = if checked.is_some() {
                    Role::ToggleButton
                } else {
                    Role::Button
                };
                let node = AccessNode::new(role)
                    .with_name(name)
                    .with_icon(icon)
                    .with_action_target(route)
                    .with_bounds(self.target_rect(*target).unwrap_or(Rect::ZERO))
                    .with_state(AccessState {
                        focusable: true,
                        focused: self.focused
                            && !self.menu.is_open()
                            && self.focus == Some(*target),
                        expanded,
                        checked,
                        disabled: !enabled,
                        ..Default::default()
                    });
                // Why it cannot be pressed now, if it says: read beside its name, never
                // instead of it.
                match why {
                    Some(why) => node.with_description(why),
                    None => node,
                }
            })
            .collect();
        if self.menu.is_open() {
            let rows = self
                .menu_indices
                .iter()
                .enumerate()
                .filter_map(|(row, index)| {
                    let index = (*index)?;
                    let command = self.command(index)?;
                    let node = AccessNode::new(Role::MenuItem)
                        .with_name(command.name().to_owned())
                        .with_action_target(format!("toolbar.item.{index}"))
                        .with_bounds(self.menu.row_bounds(row).unwrap_or(Rect::ZERO))
                        .with_state(AccessState {
                            focusable: true,
                            focused: self.focused && self.menu.hovered() == Some(row),
                            checked: command.active,
                            disabled: !command.is_enabled(),
                            ..Default::default()
                        });
                    Some(match &command.description {
                        Some(why) => node.with_description(why.clone()),
                        None => node,
                    })
                })
                .collect();
            children.push(
                AccessNode::new(Role::Menu)
                    .with_bounds(self.menu.get_rect())
                    .with_children(rows),
            );
        }
        if let Some((_, menu)) = &self.item_menu
            && let Some(node) = Widget::accessibility(menu)
        {
            children.push(node);
        }
        Some(
            AccessNode::new(Role::Toolbar)
                .with_state(
                    AccessState::new()
                        .focusable(self.is_focusable())
                        .focused(self.focused),
                )
                .with_children(children),
        )
    }
    fn synthetic_accessibility_rect(&self, path: &[usize]) -> Option<Rect> {
        match self.semantic_target(path)? {
            Target::Item(index) if !self.is_shown(index) => self
                .menu_indices
                .iter()
                .position(|value| *value == Some(index))
                .and_then(|row| self.menu.item_rect(row)),
            target => self.target_rect(target),
        }
    }
    fn focus_synthetic_accessibility(&mut self, path: &[usize]) -> bool {
        let Some(target) = self.semantic_target(path) else {
            return false;
        };
        self.focus_target(target);
        true
    }
    fn perform_semantic_action(
        &mut self,
        target: &str,
        action: &Action,
        state: &mut tilo_ui_base::widget::Edits<'_>,
        path: &ModelPath,
    ) -> bool {
        if let Some((_, menu)) = self.item_menu.as_mut()
            && menu.perform_semantic_action(target, action, state, path)
        {
            if !menu.is_open() {
                self.item_menu = None;
            }
            return true;
        }
        let target = if target == "toolbar.overflow" && self.has_overflow() {
            Target::Overflow
        } else if let Some(index) = target
            .strip_prefix("toolbar.item.")
            .and_then(|index| index.parse::<usize>().ok())
        {
            if self.command(index).is_none() || (!self.is_shown(index) && !self.menu.is_open()) {
                return false;
            }
            Target::Item(index)
        } else {
            return false;
        };
        match action {
            Action::Focus => self.focus_target(target),
            Action::Activate => {
                if !self.target_enabled(target) {
                    return false;
                }
                if let Target::Item(index) = target
                    && !self.is_shown(index)
                {
                    if let Some(row) = self
                        .menu_indices
                        .iter()
                        .position(|value| *value == Some(index))
                    {
                        self.menu.click_item(row);
                        self.drain_menu();
                    }
                } else {
                    self.activate(target, true);
                }
            }
            _ => return false,
        }
        true
    }
}

/// The news dot at a tool's corner, cut out of the glyph under it by a ring of the toolbar's
/// ground, so it reads as a mark on the tool rather than a blot merged into its icon.
fn paint_dot(scene: &mut Scene, transform: Affine, rect: Rect, theme: &Theme) {
    let d = f64::from(theme.tokens.spacing.s2);
    let inset = f64::from(theme.tokens.spacing.s1);
    let centre = Point::new(rect.x1 - inset - d / 2.0, rect.y0 + inset + d / 2.0);
    scene.fill(
        vello::peniko::Fill::NonZero,
        transform,
        theme.tokens.colors.surfaces.content,
        None,
        &vello::kurbo::Circle::new(centre, d / 2.0 + DOT_CUT_OUT),
    );
    scene.fill(
        vello::peniko::Fill::NonZero,
        transform,
        theme.tokens.colors.intent.accent_ink,
        None,
        &vello::kurbo::Circle::new(centre, d / 2.0),
    );
}

/// How wide the ring of ground around a tool's news dot is.
const DOT_CUT_OUT: f64 = 1.5;

impl Toolbar {
    fn resolve_theme(&mut self, theme: &Theme) {
        if (self.theme.text_scale - theme.text_scale).abs() > f32::EPSILON {
            self.layout_dirty = true;
        }
        self.theme = theme.clone();
        self.font = theme.text(TextRole::Label);
        self.padding = theme.tokens.spacing.s3;
        // A hit target is a metric, not a spacing step: a custom theme's
        // dense `spacing_px` rescales `s8` but must not shrink the pointer
        // target beneath the 32 px floor (HIG §7b).
        self.minimum = theme
            .tokens
            .metrics
            .min_pointer_target
            .max(self.interaction.minimum_target());
        self.gap = theme.tokens.spacing.s3;
    }

    fn draw_button(
        &self,
        ctx: &mut PaintCtx<'_>,
        target: Target,
        label: &str,
        name: Option<&str>,
        icon: Option<tilo_ui_base::icons::Icon>,
        active: bool,
        enabled: bool,
    ) {
        let Some(rect) = self.target_rect(target).filter(|rect| !rect.is_zero_area()) else {
            return;
        };
        let theme = ctx.theme;
        let face = match icon {
            Some(icon) => tilo_ui_controls::widget::ButtonFace::icon_only(rect, icon, label),
            None => tilo_ui_controls::widget::ButtonFace::new(rect, label),
        };
        let face = match name {
            Some(name) => face.accessible_name(name),
            None => face,
        }
        .role(tilo_ui_controls::widget::ButtonRole::Plain)
        .toggled(active)
        .disabled(!enabled)
        .plain_hover(self.hover_level(target))
        .pressed(enabled && self.pointer.pressed() == Some(target))
        .focused(self.focused && self.focus == Some(target) && !self.menu.is_open());
        tilo_ui_controls::widget::Button::paint(ctx.scene, ctx.transform, ctx.text, theme, &face);
    }
}

/// The shared button face a command that shows a whole face stands as in `rect`: its glyph, its
/// label unless the glyph stands alone, and the key that presses it.
fn command_face(rect: Rect, command: &ToolbarCommand) -> tilo_ui_controls::widget::ButtonFace<'_> {
    let face = tilo_ui_controls::widget::ButtonFace::new(rect, command.shown_label())
        .role(tilo_ui_controls::widget::ButtonRole::Plain);
    let face = match command.icon {
        Some(icon) if command.labelled => face.icon(icon),
        Some(icon) => face.icon(icon).accessible_name(&command.label),
        None => face,
    };
    match &command.shortcut {
        Some(shortcut) => face.shortcut_hint(shortcut.clone()),
        None => face,
    }
}

pub fn paint_band(scene: &mut Scene, transform: Affine, theme: &Theme, rect: Rect) {
    let rule = f64::from(theme.tokens.metrics.chrome_rule_px);
    if rule > 0.0 {
        scene.fill(
            vello::peniko::Fill::NonZero,
            transform,
            tilo_ui_base::chrome::chrome_hairline(theme),
            None,
            &Rect::new(rect.x0, rect.y1 - rule, rect.x1, rect.y1),
        );
    }
}

pub fn band_padding(theme: &Theme) -> taffy::Rect<taffy::LengthPercentage> {
    let spacing = &theme.tokens.spacing;
    let across = taffy::LengthPercentage::length(spacing.s3);
    let along = taffy::LengthPercentage::length(spacing.s1);
    taffy::Rect {
        left: across,
        right: across,
        top: along,
        bottom: along,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    tilo_test_env::scenario! {
        fn a_toolbar_lays_out_names_and_runs_its_commands;

        phase bound_commands_queue_the_same_action_in_the_row_and_overflow_and_obey_availability;
        {
            use tilo_ui_base::{widget::controls::control_action_bindings, widget::controls::refresh_control_action_availability, widget::controls::take_control_invocation};
            let _settled = tilo_ui_base::motion::testing::settled();
            let resource = tilo_actions::ResourceSpec::new("doc:toolbar", "doc", "Document")
                .with_action(
                    tilo_actions::ActionSpec::operation(
                        "save",
                        "Save",
                        tilo_actions::OperationKind::Effect,
                        "test.save",
                        &(),
                    )
                    .unwrap(),
                );
            let binding = tilo_actions::ActionBinding::unit_for(&resource, "save").unwrap();
            for width in [800.0, 45.0] {
                let calls = std::rc::Rc::new(std::cell::Cell::new(0));
                let callback = calls.clone();
                let mut toolbar = Toolbar::new(Orientation::Horizontal)
                    .push_button("Save document", move || callback.set(callback.get() + 1))
                    .with_action(binding.clone())
                    .push_button("Another command", || {});
                let mut text = TextRenderer::new();
                let theme = Theme::dark();
                let rect = Rect::new(0.0, 0.0, width, 40.0);
                toolbar.lay_out_in(rect, &mut text, &theme);
                if width < 100.0 {
                    assert!(toolbar.has_overflow());
                    assert!(!toolbar.is_shown(0));
                    toolbar.open_overflow();
                }
                let mut doc = automerge::AutoCommit::new();
                assert!(toolbar.perform_semantic_action(
                    "toolbar.item.0",
                    &Action::Activate,
                    &mut tilo_ui_base::widget::Edits::lend(&mut doc),
                    &automerge::ROOT
                ));
                let invocation =
                    take_control_invocation(&mut toolbar).expect("the canonical action is queued");
                assert_eq!(
                    invocation.address,
                    tilo_actions::ActionAddress::new("doc:toolbar", "save")
                );
                assert_eq!(
                    calls.get(),
                    0,
                    "bound commands never run the imperative callback"
                );
                assert!(take_control_invocation(&mut toolbar).is_none());
                // The More opens its menu directly, so once the menu closes behind the choice only
                // a Save still shown in the row is bound.
                assert_eq!(
                    control_action_bindings(&toolbar).len(),
                    usize::from(toolbar.is_shown(0)),
                    "after selecting, only a visible Save is mounted"
                );
                refresh_control_action_availability(&mut toolbar, &std::collections::HashSet::new());
                toolbar.lay_out_in(rect, &mut text, &theme);
                if toolbar.has_overflow() {
                    toolbar.open_overflow();
                }
                assert!(!toolbar.perform_semantic_action(
                    "toolbar.item.0",
                    &Action::Activate,
                    &mut tilo_ui_base::widget::Edits::lend(&mut doc),
                    &automerge::ROOT
                ));
                assert!(
                    take_control_invocation(&mut toolbar).is_none(),
                    "withdrawn actions cannot be queued from overflow"
                );
                assert_eq!(calls.get(), 0);
            }
        }

        phase separators_only_stand_between_shown_commands;
        // A separator never stands first, last or beside another separator of
        // what is shown: a row that starts after a group boundary, or ends at
        // one, shows no stray rule.
        {
            let _settled = tilo_ui_base::motion::testing::settled();
            let tb = Toolbar::new(Orientation::Horizontal)
                .push_separator()
                .push_button("Cut", || {})
                .push_separator()
                .push_separator()
                .push_button("Paste", || {})
                .push_spacer()
                .push_separator();
            let mut tb = tb;
            tb.visible_count = tb.items.len();
            let shown: Vec<bool> = (0..tb.items.len())
                .filter(|index| matches!(tb.items.get(*index), Some(ToolbarItem::Separator)))
                .map(|index| tb.separator_shown(index))
                .collect();
            assert_eq!(shown, [false, true, false, false]);
        }

        phase a_colour_well_is_a_square_command_named_for_its_colour;
        {
            let _settled = tilo_ui_base::motion::testing::settled();
            let theme = Theme::dark();
            let mut text = TextRenderer::new();
            let yellow = vello::peniko::Color::from_rgb8(250, 204, 21);
            let green = vello::peniko::Color::from_rgb8(74, 222, 128);
            let mut tb = Toolbar::new(Orientation::Horizontal)
                .push_swatch(yellow, "Marker colour: Yellow", || {})
                .push_button("Insert table", || {});
            tb.lay_out_in(Rect::new(0.0, 0.0, 600.0, 40.0), &mut text, &theme);
            assert_eq!(
                tb.item_rects[0].width(),
                f64::from(theme.tokens.metrics.min_pointer_target)
            );
            tb.set_swatch(0, green, "Marker colour: Green");
            assert_eq!(tb.command(0).and_then(|c| c.swatch), Some(green));
            let node = Widget::accessibility(&tb).expect("toolbar semantics");
            assert_eq!(
                node.children[0].name.as_deref(),
                Some("Marker colour: Green")
            );

            tb.lay_out_in(Rect::new(0.0, 0.0, 60.0, 40.0), &mut text, &theme);
            assert!(tb.has_overflow());
            assert!(tb.menu_indices.contains(&Some(0)) || tb.is_shown(0));
        }



    }
}

#[cfg(test)]
mod lifecycle_tests {
    use super::*;
    use automerge::AutoCommit;
    use std::cell::RefCell;
    use std::rc::Rc;
    use tilo_ui_base::presence::PresenceCtx;
    use winit::event::DeviceId;

    fn settle(tb: &mut Toolbar, width: f32, height: f32, scale: f32) {
        let theme = Theme::dark().with_text_scale(scale);
        let mut text = TextRenderer::new();
        text.set_text_scale(scale);
        let mut tree = TaffyTree::new();
        let mut nodes = HashMap::new();
        let node = tb.build_layout(&mut tree, &theme, &mut nodes);
        let mut style = tree.style(node).unwrap().clone();
        style.size = Size {
            width: Dimension::length(width),
            height: Dimension::length(height),
        };
        tree.set_style(node, style).unwrap();
        let mut bindings = tilo_ui_base::widget::bound_nodes::BoundNodeMap::default();
        unsafe {
            bindings.rebuild(tb, &tree, node, &nodes);
            tilo_ui_base::widget::layout::compute_widget_layout(
                &mut tree,
                node,
                Size {
                    width: taffy::AvailableSpace::Definite(width),
                    height: taffy::AvailableSpace::Definite(height),
                },
                &nodes,
                &bindings,
                &mut text,
            )
            .unwrap();
        }
        tb.apply_layout(&tree, node, Point::new(10.0, 10.0));
        let presence = PresenceCtx::default();
        presence
            .viewport
            .set(Some(Rect::new(0.0, 0.0, 360.0, 220.0)));
        let mut scene = Scene::new();
        tb.draw(&mut tilo_ui_base::draw::DrawCtx::new(
            &mut scene,
            Affine::IDENTITY,
            &mut text,
            &theme,
            presence.draw_env(),
        ));
        tb.draw_overlay(&mut tilo_ui_base::draw::DrawCtx::new(
            &mut scene,
            Affine::IDENTITY,
            &mut text,
            &theme,
            presence.draw_env(),
        ));
    }

    fn dispatch(tb: &mut Toolbar, event: WindowEvent) -> bool {
        tilo_ui_controls::testing::dispatch(tb, &event)
    }
    fn cursor(tb: &mut Toolbar, p: Point) {
        dispatch(
            tb,
            WindowEvent::CursorMoved {
                device_id: DeviceId::dummy(),
                position: winit::dpi::PhysicalPosition::new(p.x, p.y),
            },
        );
    }
    fn mouse(tb: &mut Toolbar, state: ElementState) -> bool {
        dispatch(
            tb,
            WindowEvent::MouseInput {
                device_id: DeviceId::dummy(),
                state,
                button: MouseButton::Left,
            },
        )
    }
    fn key_event(key: NamedKey) -> WindowEvent {
        let event =
            tilo_ui_base::synthetic_input::key_event(Key::Named(key), None, ElementState::Pressed);
        WindowEvent::KeyboardInput {
            device_id: winit::event::DeviceId::dummy(),
            event,
            is_synthetic: true,
        }
    }
    fn key(tb: &mut Toolbar, key: NamedKey) -> bool {
        dispatch(tb, key_event(key))
    }
    fn counted(n: usize) -> (Toolbar, Rc<RefCell<Vec<usize>>>) {
        let counts = Rc::new(RefCell::new(vec![0; n]));
        let mut tb = Toolbar::new(Orientation::Horizontal);
        for index in 0..n {
            let counts = counts.clone();
            tb = tb.push_button(&format!("Command {index}"), move || {
                counts.borrow_mut()[index] += 1
            });
        }
        (tb, counts)
    }
    tilo_test_env::scenario! {
        fn a_toolbar_keeps_its_commands_reachable_through_its_lifecycle;

        phase commands_are_reachable_once_by_every_route_with_matching_semantic_bounds;
        {
            let _settled = tilo_ui_base::motion::testing::settled();
            {
                let (mut tb, counts) = counted(2);
                settle(&mut tb, 350.0, 45.0, 1.0);
                let p = tb.item_rects[0].center();
                cursor(&mut tb, p);
                mouse(&mut tb, ElementState::Pressed);
                settle(&mut tb, 350.0, 45.0, 1.0);
                mouse(&mut tb, ElementState::Released);
                assert_eq!(*counts.borrow(), vec![1, 0]);
            }

            {
                let mut tb = Toolbar::new(Orientation::Horizontal)
                    .push_button("First", || {})
                    .push_separator()
                    .push_spacer()
                    .push_button("Last", || {});
                settle(&mut tb, 350.0, 45.0, 1.0);
                tb.set_focus(true);
                assert_eq!(tb.focus, Some(Target::Item(0)));
                key(&mut tb, NamedKey::ArrowRight);
                assert_eq!(tb.focus, Some(Target::Item(3)));
            }

            {
                for route in 0..3 {
                    let (mut tb, counts) = counted(8);
                    settle(&mut tb, 180.0, 45.0, 1.0);
                    tb.set_focus(true);
                    for index in 0..8 {
                        if index < tb.visible_count {
                            match route {
                                0 => {
                                    let p = tb.item_rects[index].center();
                                    cursor(&mut tb, p);
                                    mouse(&mut tb, ElementState::Pressed);
                                    mouse(&mut tb, ElementState::Released);
                                }
                                1 => {
                                    tb.focus = Some(Target::Item(index));
                                    key(&mut tb, NamedKey::Enter);
                                }
                                _ => {
                                    assert!(tb.perform_semantic_action(
                                        &format!("toolbar.item.{index}"),
                                        &Action::Activate,
                                        &mut tilo_ui_base::widget::Edits::lend(&mut AutoCommit::new()),
                                        &automerge::ROOT
                                    ));
                                }
                            }
                        } else {
                            tb.focus = Some(Target::Overflow);
                            key(&mut tb, NamedKey::Space);
                            settle(&mut tb, 180.0, 45.0, 1.0);
                            let row = tb
                                .menu_indices
                                .iter()
                                .position(|entry| *entry == Some(index))
                                .unwrap();
                            while tb.menu.hovered() != Some(row) {
                                key(&mut tb, NamedKey::ArrowDown);
                            }
                            match route {
                                0 => {
                                    let p = tb.menu.item_rect(row).unwrap().center();
                                    cursor(&mut tb, p);
                                    mouse(&mut tb, ElementState::Pressed);
                                    mouse(&mut tb, ElementState::Released);
                                }
                                1 => {
                                    key(&mut tb, NamedKey::Enter);
                                }
                                _ => {
                                    assert!(tb.perform_semantic_action(
                                        &format!("toolbar.item.{index}"),
                                        &Action::Activate,
                                        &mut tilo_ui_base::widget::Edits::lend(&mut AutoCommit::new()),
                                        &automerge::ROOT
                                    ));
                                }
                            }
                            assert!(!tb.menu.is_open());
                            assert_eq!(tb.focus, Some(Target::Overflow));
                        }
                    }
                    assert_eq!(*counts.borrow(), vec![1; 8], "route {route}");
                }
            }

            {
                let (mut tb, _) = counted(12);
                settle(&mut tb, 120.0, 45.0, 1.0);
                tb.set_focus(true);
                tb.open_menu(true);
                let menu_child = tb.targets().len();
                let node = tb.accessibility().unwrap();
                assert_eq!(node.children[menu_child].role, Role::Menu);
                assert!(
                    node.children[menu_child]
                        .children
                        .iter()
                        .all(|child| child.action_target.is_some())
                );
                let last = node.children[menu_child].children.len() - 1;
                assert!(tb.focus_synthetic_accessibility(&[menu_child, last]));
                let rect = tb
                    .synthetic_accessibility_rect(&[menu_child, last])
                    .unwrap();
                assert!(rect.y0 >= tb.menu.get_rect().y0 && rect.y1 <= tb.menu.get_rect().y1);
                assert!(
                    tb.accessibility().unwrap().children[menu_child].children[last]
                        .state
                        .focused
                );
            }

            {
                let (mut tb, _) = counted(12);
                settle(&mut tb, 180.0, 45.0, 1.0);
                let node = tb.accessibility().unwrap();
                for (child, target) in node.children.iter().zip(tb.targets()) {
                    assert_eq!(
                        child.bounds.map(|bounds| bounds.to_rect()),
                        tb.target_rect(target)
                    );
                }
                tb.open_menu(true);
                let menu_child = tb.targets().len();
                let first = tb.menu.item_rect(0).unwrap();
                tb.menu.focus_item(tb.menu_indices.len() - 1);
                let node = tb.accessibility().unwrap();
                let menu = &node.children[menu_child];
                assert_eq!(menu.bounds.unwrap().to_rect(), tb.menu.get_rect());
                // Every command keeps the box it holds in the rows, on screen or scrolled past the
                // panel's edge: a reader that focuses it says where it is, not that it is nowhere.
                for (row, child) in menu.children.iter().enumerate() {
                    let bounds = child.bounds.unwrap().to_rect();
                    assert_eq!(
                        bounds.height(),
                        first.height(),
                        "command {row} of {} keeps its box: {bounds:?}",
                        menu.children.len()
                    );
                    assert_eq!(bounds.width(), first.width());
                }
                assert!(
                    !menu.children[0].state.hidden,
                    "offscreen commands retain semantic focus access"
                );
                assert!(tb.focus_synthetic_accessibility(&[menu_child, 0]));
                let shown = tb.accessibility().unwrap().children[menu_child].children[0]
                    .bounds
                    .unwrap()
                    .to_rect();
                assert!(
                    shown.y0 >= tb.menu.get_rect().y0 && shown.y1 <= tb.menu.get_rect().y1,
                    "focusing a command scrolls it into the panel, where it is whole: {shown:?}"
                );
            }
        }

        phase overflow_popup_dismissal_restores_focus_without_click_through;
        {
            let _settled = tilo_ui_base::motion::testing::settled();
            {
                let (mut tb, counts) = counted(5);
                settle(&mut tb, 180.0, 45.0, 1.0);
                tb.set_focus(true);
                tb.focus = Some(Target::Overflow);
                key(&mut tb, NamedKey::Enter);
                assert!(tb.traps_focus() && tb.wants_pointer_capture());
                key(&mut tb, NamedKey::Escape);
                assert!(!tb.traps_focus());
                assert!(tb.is_focused());
                assert_eq!(tb.focus, Some(Target::Overflow));
                key(&mut tb, NamedKey::Enter);
                let p = tb.item_rects[0].center();
                cursor(&mut tb, p);
                mouse(&mut tb, ElementState::Pressed);
                mouse(&mut tb, ElementState::Released);
                assert_eq!(*counts.borrow(), vec![0; 5]);
            }

            {
                for pointer_open in [false, true] {
                    for relayout in [false, true] {
                        let (mut tb, counts) = counted(8);
                        settle(&mut tb, 180.0, 45.0, 1.0);
                        let point = if pointer_open {
                            tb.overflow_rect.center()
                        } else {
                            tb.item_rects[0].center()
                        };
                        cursor(&mut tb, point);
                        if pointer_open {
                            mouse(&mut tb, ElementState::Pressed);
                            mouse(&mut tb, ElementState::Released);
                        } else {
                            tb.set_focus(true);
                            while tb.focus != Some(Target::Overflow) {
                                key(&mut tb, NamedKey::ArrowRight);
                            }
                            key(&mut tb, NamedKey::Space);
                        }
                        let hidden = tb.menu_indices[0].unwrap();
                        let point = tb.menu.item_rect(0).unwrap().center();
                        assert!(!tb.rect.contains(point));
                        cursor(&mut tb, point);
                        mouse(&mut tb, ElementState::Pressed);
                        mouse(&mut tb, ElementState::Released);
                        if relayout {
                            settle(&mut tb, 180.0, 45.0, 1.0);
                        }
                        mouse(&mut tb, ElementState::Pressed);
                        mouse(&mut tb, ElementState::Released);
                        let mut expected = vec![0; 8];
                        expected[hidden] = 1;
                        assert_eq!(
                            *counts.borrow(),
                            expected,
                            "pointer_open={pointer_open}, relayout={relayout}"
                        );
                        assert!(
                            !tb.menu.is_open(),
                            "stale overflow hover must not reopen the menu"
                        );
                    }
                }
            }

            {
                for button in [MouseButton::Right, MouseButton::Middle] {
                    let (toolbar, _) = counted(8);
                    let (sibling, count) = counted(1);
                    let mut host = tilo_ui_controls::widget::Row::new()
                        .no_wrap()
                        .push(Box::new(toolbar))
                        .push(Box::new(sibling));
                    let mut tree = TaffyTree::new();
                    let mut nodes = HashMap::new();
                    let theme = Theme::dark();
                    let node = host.build_layout(&mut tree, &theme, &mut nodes);
                    let children = tree.children(node).unwrap();
                    for (child, width) in children.iter().zip([180.0, 150.0]) {
                        let mut style = tree.style(*child).unwrap().clone();
                        style.size = Size {
                            width: Dimension::length(width),
                            height: Dimension::length(45.0),
                        };
                        tree.set_style(*child, style).unwrap();
                    }
                    let mut text = TextRenderer::new();
                    let mut bindings = tilo_ui_base::widget::bound_nodes::BoundNodeMap::default();
                    unsafe {
                        bindings.rebuild(&host, &tree, node, &nodes);
                        tilo_ui_base::widget::compute_widget_layout(
                            &mut tree,
                            node,
                            Size {
                                width: taffy::AvailableSpace::Definite(360.0),
                                height: taffy::AvailableSpace::Definite(220.0),
                            },
                            &nodes,
                            &bindings,
                            &mut text,
                        )
                        .unwrap();
                    }
                    host.apply_layout(&tree, node, Point::ZERO);
                    let presence = PresenceCtx::default();
                    presence
                        .viewport
                        .set(Some(Rect::new(0.0, 0.0, 360.0, 220.0)));
                    host.draw(&mut tilo_ui_base::draw::DrawCtx::new(&mut Scene::new(), Affine::IDENTITY, &mut text, &theme, presence.draw_env()));
                    assert!(host.children_mut()[0].perform_semantic_action(
                        "toolbar.overflow",
                        &Action::Activate,
                        &mut tilo_ui_base::widget::Edits::lend(&mut AutoCommit::new()),
                        &automerge::ROOT
                    ));
                    let send = |host: &mut tilo_ui_controls::widget::Row, event: WindowEvent| {
                        tilo_ui_controls::testing::Dispatch::new()
                            .layout(&tree, node)
                            .send(host, &event);
                    };
                    let mouse_event =
                        |button, state| tilo_ui_base::synthetic_input::mouse_input(state, button);
                    send(&mut host, mouse_event(button, ElementState::Pressed));
                    send(&mut host, mouse_event(button, ElementState::Released));
                    send(&mut host, key_event(NamedKey::Escape));
                    assert!(
                        !host.wants_pointer_capture(),
                        "{button:?} must not leave capture stuck"
                    );
                    let point = host.children()[1]
                        .synthetic_accessibility_rect(&[0])
                        .unwrap()
                        .center();
                    send(
                        &mut host,
                        tilo_ui_base::synthetic_input::cursor_moved(point.x, point.y),
                    );
                    send(
                        &mut host,
                        mouse_event(MouseButton::Left, ElementState::Pressed),
                    );
                    send(
                        &mut host,
                        mouse_event(MouseButton::Left, ElementState::Released),
                    );
                    assert_eq!(
                        *count.borrow(),
                        vec![1],
                        "next sibling click must arrive through Row"
                    );
                }
            }
        }
    }
}

#[cfg(test)]
mod command_state_tests {
    use super::*;
    use std::cell::Cell;
    use std::rc::Rc;
    use tilo_ui_base::icons::Icon;
    use tilo_ui_base::presence::PresenceCtx;
    use tilo_ui_controls::testing::dispatch;
    use winit::event::DeviceId;

    fn lay(tb: &mut Toolbar, width: f64) {
        let mut text = TextRenderer::new();
        tb.lay_out_in(Rect::new(0.0, 0.0, width, 40.0), &mut text, &Theme::dark());
    }

    fn click(tb: &mut Toolbar, p: Point) {
        let device = DeviceId::dummy();
        dispatch(
            tb,
            &WindowEvent::CursorMoved {
                device_id: device,
                position: winit::dpi::PhysicalPosition::new(p.x, p.y),
            },
        );
        for state in [ElementState::Pressed, ElementState::Released] {
            dispatch(
                tb,
                &WindowEvent::MouseInput {
                    device_id: device,
                    state,
                    button: MouseButton::Left,
                },
            );
        }
    }

    tilo_test_env::scenario! {
        fn commands_show_their_state_and_give_way_by_priority;

        phase icon_toggles_disabled_commands_and_labels_follow_the_model;
        {
            let _settled = tilo_ui_base::motion::testing::settled();
            let ran = Rc::new(Cell::new(0));
            let r = Rc::clone(&ran);
            let mut tb = Toolbar::new(Orientation::Horizontal)
                .push_icon_toggle(Icon::List, "Show outline", true, move || r.set(r.get() + 1))
                .push_button("Reset", || {})
                .push_toggle("Aa", false, || {})
                .with_accessible_name("Match case");
            lay(&mut tb, 600.0);
            let node = Widget::accessibility(&tb).unwrap();
            assert_eq!(node.children[0].role, Role::ToggleButton);
            assert_eq!(node.children[0].state.checked, Some(true));
            assert_eq!(node.children[2].name.as_deref(), Some("Match case"));
            tb.set_enabled(1, false);
            let node = Widget::accessibility(&tb).unwrap();
            assert!(node.children[1].state.disabled);
            let reset = tb.item_rect(1).unwrap();
            click(&mut tb, reset.center());
            assert_eq!(tb.take_activated(), None);
            let toggle = tb.item_rect(0).unwrap();
            click(&mut tb, toggle.center());
            assert_eq!(ran.get(), 1);
            assert_eq!(tb.take_activated(), Some(0));
            assert_eq!(tb.take_activated(), None, "once");
            let before = tb.item_rect(1).unwrap().width();
            tb.set_label(1, "Reset all adjustments");
            lay(&mut tb, 600.0);
            assert!(tb.item_rect(1).unwrap().width() > before);
            tb.set_dot(0, true);
            let mut scene = Scene::new();
            tb.draw(&mut tilo_ui_base::draw::DrawCtx::new(&mut scene, Affine::IDENTITY, &mut TextRenderer::new(), &Theme::dark(), PresenceCtx::default().draw_env()));
        }

        phase priority_keeps_a_pair_together_and_the_more_menu_shows_state;
        {
            let _settled = tilo_ui_base::motion::testing::settled();
            let mut tb = Toolbar::new(Orientation::Horizontal)
                .push_button("Insert table", || {})
                .with_priority(-1)
                .push_button("Insert image", || {})
                .with_priority(-1)
                .push_icon(Icon::Minus, "Zoom out", || {})
                .with_priority(1)
                .push_icon(Icon::Plus, "Zoom in", || {})
                .with_priority(1)
                .push_icon_toggle(Icon::Eye, "Preview", true, || {});
            let theme = Theme::dark();
            let mut text = TextRenderer::new();
            let full = tb.intrinsic_size(&mut text, &theme).width;
            // Narrow enough that something must give.
            lay(&mut tb, full - 40.0);
            assert!(tb.has_overflow());
            assert!(
                tb.item_rect(2).is_some() && tb.item_rect(3).is_some(),
                "the zoom pair stays"
            );
            assert!(
                tb.item_rect(0).is_none() || tb.item_rect(1).is_none(),
                "the low priority gives way"
            );
            let shown = (0..5).filter(|i| tb.item_rect(*i).is_some()).count();
            assert_eq!(shown + tb.menu_indices.iter().flatten().count(), 5);
            lay(&mut tb, 120.0);
            tb.open_overflow();
            assert!(tb.is_overflow_open());
            let preview = tb
                .menu_indices
                .iter()
                .position(|i| *i == Some(4))
                .and_then(|row| tb.menu.items().get(row))
                .and_then(MenuItem::checked);
            assert_eq!(preview, Some(true));
        }

        phase joined_commands_give_way_together;
        {
            let _settled = tilo_ui_base::motion::testing::settled();
            let mut tb = Toolbar::new(Orientation::Horizontal)
                .push_button("Compile", || {})
                .push_icon(Icon::Minus, "Zoom out", || {})
                .push_icon(Icon::Plus, "Zoom in", || {})
                .joined();
            let theme = Theme::dark();
            let mut text = TextRenderer::new();
            let full = tb.intrinsic_size(&mut text, &theme).width;
            for width in (60..(full as i32 + 10)).step_by(4) {
                lay(&mut tb, f64::from(width));
                assert_eq!(
                    tb.item_rect(1).is_some(),
                    tb.item_rect(2).is_some(),
                    "at {width} px the pair stands or folds together"
                );
            }
        }

        phase a_menu_command_opens_its_menu_under_itself;
        {
            let _settled = tilo_ui_base::motion::testing::settled();
            let sorted = Rc::new(Cell::new(false));
            let mut tb = Toolbar::new(Orientation::Horizontal).push_menu(
                "Sort",
                vec![
                    MenuItem::action("By name", || {}),
                    MenuItem::action("By date", || {}),
                ],
            );
            lay(&mut tb, 400.0);
            tb.viewport = Some(Rect::new(0.0, 0.0, 400.0, 400.0));
            let sort = tb.item_rect(0).unwrap();
            click(&mut tb, sort.center());
            let (index, menu) = tb.item_menu.as_ref().expect("the command's menu opens");
            assert_eq!(*index, 0);
            assert!(menu.get_rect().y0 >= sort.y1 - 0.5, "under the command");
            let node = Widget::accessibility(&tb).unwrap();
            assert_eq!(node.children[0].state.expanded, Some(true));
            let _ = sorted;
        }

    }

    #[test]
    fn open_choices_follow_the_command_into_more_and_back() {
        use tilo_ui_base::interaction::InteractionEnvironment;
        let _settled = tilo_ui_base::motion::testing::settled();
        let picked = Rc::new(Cell::new(false));
        let mark = Rc::clone(&picked);
        let mut tb = Toolbar::new(Orientation::Horizontal)
            .push_icon(Icon::Plus, "New", || {})
            .with_priority(2)
            .push_menu(
                "Sort",
                vec![
                    MenuItem::action("Name", || {}),
                    MenuItem::action("Date", move || mark.set(true)),
                ],
            )
            .push_icon(Icon::Eye, "Preview", || {});
        tb.viewport = Some(Rect::new(0.0, 0.0, 800.0, 600.0));
        let mut text = TextRenderer::new();
        let theme = Theme::dark();
        let wide = Rect::new(120.0, 80.0, 560.0, 136.0);
        let narrow = Rect::new(120.0, 80.0, 230.0, 136.0);
        tb.lay_out_in(wide, &mut text, &theme);
        let sort = tb.item_rect(1).expect("Sort is on the bar");
        click(&mut tb, sort.center());
        assert!(tb.item_menu.as_mut().unwrap().1.focus_item(1));
        tb.set_interaction_environment(InteractionEnvironment::TOUCH);
        for (rect, folded) in [(narrow, true), (wide, false)] {
            tb.lay_out_in(rect, &mut text, &theme);
            let anchor = if folded {
                tb.overflow_rect
            } else {
                tb.item_rect(1).unwrap()
            };
            assert_eq!(tb.item_rect(1).is_none(), folded);
            let (_, menu) = tb.item_menu.as_ref().expect("choices stay open");
            assert_eq!(menu.hovered(), Some(1));
            let panel = menu.get_rect();
            assert!(panel.y0 >= anchor.y1 - 0.5 && panel.x0 <= anchor.x1 && panel.x1 >= anchor.x0);
            let node = Widget::accessibility(&tb).unwrap();
            assert!(
                node.children
                    .iter()
                    .any(|child| child.bounds == Some(anchor.into())
                        && child.state.expanded == Some(true))
            );
        }
        let date = tb.item_menu.as_ref().unwrap().1.item_rect(1).unwrap();
        assert!(date.height() >= f64::from(InteractionEnvironment::TOUCH.minimum_target()) - 0.5);
        click(&mut tb, date.center());
        assert!(picked.get());
        assert_eq!(tb.focus, Some(Target::Item(1)));
    }

    #[test]
    fn a_folded_menu_tracks_the_current_document() {
        use tilo_ui_base::interaction::InteractionEnvironment;
        let _settled = tilo_ui_base::motion::testing::settled();
        let mut tb = Toolbar::new(Orientation::Horizontal)
            .push_menu("Note actions", vec![MenuItem::action("Pin", || {})])
            .push_icon(Icon::Eye, "Preview", || {});
        tb.viewport = Some(Rect::new(0.0, 0.0, 800.0, 600.0));
        tb.set_interaction_environment(InteractionEnvironment::TOUCH);
        lay(&mut tb, 48.0);
        tb.open_overflow();
        tb.menu.open_submenu(0, true);
        let called = Rc::new(Cell::new(false));
        let mark = Rc::clone(&called);
        tb.set_menu(0, vec![MenuItem::action("Unpin", move || mark.set(true))]);
        let nested = tb
            .menu
            .nested_menu_for_tests()
            .expect("submenu remains open");
        assert_eq!(
            nested.items().first().and_then(MenuItem::label),
            Some("Unpin")
        );
        let row = nested.item_rect(0).unwrap();
        let finger = f64::from(InteractionEnvironment::TOUCH.minimum_target());
        assert!(row.height() >= finger - 0.5);
        assert!(tb.menu.item_rect(0).unwrap().height() >= finger - 0.5);
        click(&mut tb, row.center());
        assert!(called.get());
    }

    #[test]
    fn toolbar_readouts_stay_on_pixels_as_the_gaps_close() {
        let theme = Theme::light();
        let mut text = TextRenderer::new();
        for scale in [1.0, 1.25, 1.5, 2.0] {
            let _grid = tilo_ui_base::widget::layout::enter_device_scale(scale);
            let mut bar = Toolbar::new(Orientation::Horizontal)
                .push_icon(Icon::Plus, "Zoom in", || {})
                .push_spacer()
                .push_element(Box::new(tilo_ui_controls::widget::Text::new("1 km")))
                .push_spacer()
                .push_icon(Icon::Eye, "Preview", || {});
            for width in [241.0, 173.0, 156.0] {
                bar.lay_out_in(Rect::new(0.0, 0.0, width, 43.0), &mut text, &theme);
                let readout = bar.item_rect(2).unwrap();
                for edge in [readout.x0, readout.x1, readout.y0, readout.y1] {
                    let pixel = edge * scale;
                    assert!(
                        (pixel - pixel.round()).abs() < 1e-6,
                        "{readout:?} at {scale}"
                    );
                }
                assert!(bar.item_rect(0).unwrap().x1 <= readout.x0);
                let last = bar.item_rect(4).unwrap();
                assert!(readout.x1 <= last.x0);
                assert!((last.x1 - width).abs() * scale <= 0.51);
            }
        }
    }

    /// A toolbar's row of elements is measured before the solve, so the pass that solved it
    /// leaves the row's style as it placed it: no frame solves the page again for what the row
    /// took.
    #[test]
    fn a_toolbar_of_elements_settles_its_style_with_the_solve() {
        let mut text = TextRenderer::new();
        let theme = Theme::dark();
        let mut toolbar = Toolbar::new(Orientation::Horizontal)
            .push_element(Box::new(tilo_ui_controls::widget::Text::new("1 km")))
            .push_element(Box::new(tilo_ui_controls::widget::Text::new("2 km")));
        let mut taffy = TaffyTree::new();
        let mut nodes = std::collections::HashMap::new();
        // The row stands under a page's column, which gives it the page's width.
        let page = taffy
            .new_leaf(taffy::Style {
                size: Size::from_lengths(800.0, 200.0),
                ..taffy::Style::default()
            })
            .expect("a page");
        let node = toolbar.build_layout(&mut taffy, &theme, &mut nodes);
        taffy
            .add_child(page, node)
            .expect("the row stands in the page");
        // Every widget states what it takes before the solve, as the frame does.
        let staged: Vec<(NodeId, *mut dyn Widget)> = nodes
            .iter()
            .map(|(node, widget)| (*node, *widget))
            .collect();
        for (staged, widget) in staged {
            if staged != node {
                // SAFETY: the widgets are the live tree this test built and solves here.
                unsafe { (*widget).size_before_solve(&mut taffy, staged, &mut text) };
            }
        }
        toolbar.size_before_solve(&mut taffy, node, &mut text);
        let leaves = std::cell::RefCell::new(TextRenderer::new());
        let mut measure = |known, available, node: NodeId| match nodes.get(&node) {
            // SAFETY: the widgets are the live tree this test built and solves here.
            Some(widget) => unsafe {
                (**widget).measure(known, available, &mut leaves.borrow_mut())
            },
            None => Size::ZERO,
        };
        let _ = tilo_ui_base::widget::layout::solve_layout(
            &mut taffy,
            page,
            Size {
                width: taffy::AvailableSpace::Definite(800.0),
                height: taffy::AvailableSpace::Definite(200.0),
            },
            &mut measure,
        );
        let solved = taffy
            .layout(node)
            .map(|layout| layout.size)
            .unwrap_or_default();
        assert!(
            solved.height > 0.0 && solved.width > 0.0,
            "the row took its elements' room: {solved:?}"
        );
        assert!(
            !Widget::adjust_layout_style(&mut toolbar, &mut taffy, node, &mut text),
            "the row's style is settled with its elements' sizes before the solve"
        );
    }

    /// A strip with no command to fold (separators and a spacer alone) has no least length: a
    /// row that hosts it weighs it at what it measures, never at nothing, which would read as a
    /// strip not measured yet.
    #[test]
    fn a_strip_with_no_command_has_no_least_length() {
        let mut text = TextRenderer::new();
        let theme = Theme::dark();
        let mut toolbar = Toolbar::new(Orientation::Horizontal)
            .push_separator()
            .push_spacer()
            .push_separator();
        toolbar.lay_out_in(Rect::new(0.0, 0.0, 400.0, 40.0), &mut text, &theme);
        assert_eq!(toolbar.least_length(), None);
        let mut toolbar = Toolbar::new(Orientation::Horizontal).push_button("Bold", || {});
        toolbar.lay_out_in(Rect::new(0.0, 0.0, 400.0, 40.0), &mut text, &theme);
        assert_eq!(
            toolbar.least_length(),
            None,
            "a strip whose one command stands has nothing to fold"
        );
    }

    #[test]
    fn a_second_group_fits_whole_across_a_separator() {
        let mut text = TextRenderer::new();
        let theme = Theme::dark();
        let mut toolbar = Toolbar::new(Orientation::Horizontal)
            .push_icon(Icon::Type, "Style", || {})
            .with_priority(3)
            .push_separator()
            .push_icon(Icon::Bold, "Bold", || {})
            .with_priority(2)
            .push_icon(Icon::Italic, "Italic", || {})
            .with_priority(2)
            .joined()
            .push_icon(Icon::Eye, "Preview", || {})
            .push_icon(Icon::Send, "Send", || {});
        toolbar.lay_out_in(Rect::new(0.0, 0.0, 800.0, 48.0), &mut text, &theme);
        let (one, two) = toolbar.command_lengths().expect("tools can fold");
        for (room, pair) in [(one, false), (two, true), (two - 2.0, false)] {
            toolbar.lay_out_in(Rect::new(0.0, 0.0, room, 48.0), &mut text, &theme);
            assert!(toolbar.is_shown(0) && toolbar.has_overflow());
            assert_eq!(toolbar.separator_shown(1), pair);
            assert_eq!(toolbar.is_shown(2), pair);
            assert_eq!(toolbar.is_shown(3), pair);
            assert!(!toolbar.is_shown(4) && !toolbar.is_shown(5));
        }
    }

    /// A strip given exactly its least length, carried back in the single precision a laid-out
    /// rect holds, draws its most important command beside its menu: the length a row reserves
    /// and the length the strip folds to agree to the last bit, at any size of target.
    #[test]
    fn a_strip_given_its_least_length_draws_its_first_command() {
        let mut text = TextRenderer::new();
        let mut between = 0;
        for target in [32.1_f32, 32.3, 33.7, 35.3, 37.9, 40.1, 44.7, 47.3] {
            let mut theme = Theme::dark();
            theme.tokens.metrics.min_pointer_target = target;
            // A command that says its words is a whole number of points wide, its menu's chip as
            // wide as the target: their sum falls between two single-precision lengths.
            let mut toolbar = Toolbar::new(Orientation::Horizontal)
                .push_button("A heading of the first level", || {})
                .with_priority(3)
                .push_icon(Icon::Send, "Italic", || {})
                .with_priority(2)
                .push_icon(Icon::Eye, "Underline", || {})
                .with_priority(1);
            toolbar.lay_out_in(Rect::new(0.0, 0.0, 800.0, 48.0), &mut text, &theme);
            let least = toolbar
                .least_length()
                .expect("a strip of three commands folds");
            let carried = f64::from(f32_of_f64(least));
            if carried < least {
                between += 1;
            }
            toolbar.lay_out_in(Rect::new(0.0, 0.0, carried, 48.0), &mut text, &theme);
            assert!(
                toolbar.is_shown(0) && toolbar.has_overflow(),
                "at {target} a strip given its least length {least} ({carried}) draws its first command"
            );
        }
        assert!(
            between > 0,
            "some target's least length is one a rect carries a hair shorter"
        );
    }
}

#[cfg(test)]
mod reach_tests {
    use super::*;

    fn bound(action: &'static str) -> tilo_actions::ActionBinding<()> {
        use tilo_actions::{ActionSpec, EncodedAction, OperationKind, ResourceSpec};
        let spec = ActionSpec::typed_operation(
            action,
            action,
            "mail",
            OperationKind::Effect,
            action,
            vec![],
            move |_| EncodedAction::encode_operation(action, &()).unwrap(),
        );
        let resource = ResourceSpec::new("test:mail", "test", "Test").with_action(spec.clone());
        tilo_actions::ActionBinding::new(&resource, &spec, |()| serde_json::Map::new())
            .expect("the spec is exported")
    }

    fn reached(tb: &Toolbar, point: Point) -> Option<Vec<String>> {
        tilo_ui_base::widget::controls::bound_actions_at(tb, point)
            .map(|actions| actions.into_iter().map(|a| a.action).collect())
    }

    fn mail_bar() -> Toolbar {
        Toolbar::new(Orientation::Horizontal)
            .push_button("Archive", || {})
            .with_action(bound("archive"))
            .push_button("Label", || {})
            .with_action(bound("label"))
            .push_separator()
            .push_button("Delete", || {})
            .with_action(bound("delete"))
    }

    /// A press on a command the bar draws reaches that command and none beside it; one on the
    /// bar's blank space reaches nothing.
    #[test]
    fn a_press_on_the_bar_reaches_only_the_command_under_it() {
        let _settled = tilo_ui_base::motion::testing::settled();
        let mut text = TextRenderer::new();
        let mut tb = mail_bar();
        tb.lay_out_in(Rect::new(0.0, 0.0, 800.0, 40.0), &mut text, &Theme::dark());
        assert!(!tb.has_overflow());
        for (index, action) in [(0, "archive"), (1, "label"), (3, "delete")] {
            let rect = tb.item_rect(index).expect("the command is drawn");
            assert_eq!(reached(&tb, rect.center()), Some(vec![action.to_owned()]));
        }
        let blank = Point::new(790.0, 20.0);
        assert_eq!(reached(&tb, blank), None);
        assert_eq!(
            tilo_ui_base::widget::controls::bound_actions_at(&tb, blank),
            None
        );
    }

    /// Enter on the bar runs the command the keyboard is on, never the ones beside it.
    #[test]
    fn enter_on_the_bar_reaches_only_the_command_the_keyboard_is_on() {
        let _settled = tilo_ui_base::motion::testing::settled();
        let mut text = TextRenderer::new();
        let mut tb = mail_bar();
        tb.lay_out_in(Rect::new(0.0, 0.0, 800.0, 40.0), &mut text, &Theme::dark());
        tb.set_focus(true);
        let focused = |tb: &Toolbar| -> Vec<String> {
            tilo_ui_base::widget::controls::focused_action_addresses(
                tb,
                tilo_ui_base::widget::controls::ActivationKey::Enter,
            )
            .into_iter()
            .map(|address| address.action)
            .collect()
        };
        assert_eq!(focused(&tb), ["archive"]);
        tilo_ui_controls::testing::dispatch(
            &mut tb,
            &tilo_ui_base::synthetic_input::key_input(
                &winit::keyboard::Key::Named(winit::keyboard::NamedKey::ArrowRight),
                winit::event::ElementState::Pressed,
            ),
        );
        assert_eq!(focused(&tb), ["label"]);
    }

    /// A press in the More menu reaches the command of the row it lands on, and nothing on a
    /// separator (which stands over what is under the menu), beside the menu or on the More
    /// button.
    #[test]
    fn an_overflow_press_reaches_only_the_row_it_lands_on() {
        let _settled = tilo_ui_base::motion::testing::settled();
        let theme = Theme::dark();
        let mut text = TextRenderer::new();
        let mut tb = mail_bar();
        tb.viewport = Some(Rect::new(0.0, 0.0, 800.0, 600.0));
        tb.lay_out_in(Rect::new(0.0, 0.0, 48.0, 40.0), &mut text, &theme);
        assert!(tb.has_overflow());
        let more = tb.overflow_rect;
        assert_eq!(reached(&tb, more.center()), Some(vec![]));

        tb.open_overflow();
        tb.menu.layout_within(&mut text, &theme);
        let action_of = |index: usize| match index {
            0 => "archive",
            1 => "label",
            3 => "delete",
            _ => unreachable!("only commands stand in the menu"),
        };
        let mut rows = Vec::new();
        let mut separators = 0;
        for (row, index) in tb.menu_indices.clone().into_iter().enumerate() {
            if let Some(index) = index {
                let rect = tb.menu.item_rect(row).expect("the row is drawn");
                assert_eq!(
                    reached(&tb, rect.center()),
                    Some(vec![action_of(index).to_owned()])
                );
                rows.push(rect);
            } else {
                separators += 1;
                let rule = tb.menu.row_bounds(row).expect("the separator is drawn");
                assert_eq!(reached(&tb, rule.center()), Some(vec![]));
            }
        }
        assert!(rows.len() >= 2, "the commands fold into the menu");
        assert_eq!(separators, 1);
        let beside = Point::new(rows[0].x1 + 300.0, rows[0].center().y);
        assert_eq!(reached(&tb, beside), None);
        assert_eq!(reached(&tb, more.center()), Some(vec![]));

        tb.menu.close();
        for rect in rows {
            assert_eq!(reached(&tb, rect.center()), None);
        }
    }
}
