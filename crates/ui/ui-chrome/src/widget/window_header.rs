//! The window's header row, as a capability: the one place window-level
//! controls stand.
//!
//! A widget that draws the header row across the top of the window
//! provides [`WindowHeader`]: [`NavShell`](crate::widget::NavShell) does,
//! and so does a painted app that lays its top band out with
//! [`crate::widget::window_header::header_row::HeaderRowFace`]. The host offers it the window's own
//! controls (today: History) before it builds the app. App windows never add
//! a second header when the app declines this capability; History remains
//! available through the platform action, palette and keyboard.
//!
//! A painted app keeps a [`HistoryOpener`]:
//!
//! ```ignore
//! impl WindowHeader for Editor {
//!     fn set_history_control(&mut self, control: Option<HistoryControl>) {
//!         self.history.set_control(control);
//!     }
//! }
//! // draw: let face = HeaderRowFace::new(area, theme).with_history_if(self.history.control().is_some());
//! //       self.history.paint(scene, transform, text, theme, face.history_rect());
//! // events: if self.history.handle_event(event, face.history_rect(), ctx.scale_factor) { .. }
//! // ActionControls::take_control_invocation: self.history.take()
//! ```

use vello::Scene;
use vello::kurbo::{Affine, Point, Rect};
use winit::event::{ElementState, MouseButton, WindowEvent};

use tilo_ui_base::text_render::TextRenderer;
use tilo_ui_base::theme::Theme;
use tilo_ui_base::widget::DrawChild;
use tilo_ui_base::widget::Widget;
use tilo_ui_base::widget::capability::capability_mut;

pub mod header_row;

use tilo_ui::history_api::HistoryControl;

#[derive(Clone, Debug, PartialEq)]
pub struct WindowStatus {
    pub text: String,
    pub action: Option<StatusAction>,
}

impl WindowStatus {
    #[must_use]
    pub fn says(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            action: None,
        }
    }

    #[must_use]
    pub fn with_action(mut self, action: StatusAction) -> Self {
        self.action = Some(action);
        self
    }
}

#[derive(Clone)]
pub struct StatusAction {
    pub label: String,
    pub binding: tilo_actions::ActionBinding<()>,
}

impl StatusAction {
    #[must_use]
    pub fn button(&self) -> tilo_ui_controls::widget::Button {
        tilo_ui_controls::widget::Button::new(STATUS_ACTION_ID, &self.label)
            .control_size(tilo_ui_controls::widget::ControlSize::Small)
            .on_action(self.binding.clone())
    }
}

pub const STATUS_ACTION_ID: &str = "window-status-action";

impl PartialEq for StatusAction {
    fn eq(&self, other: &Self) -> bool {
        self.label == other.label && self.binding.address() == other.binding.address()
    }
}

impl std::fmt::Debug for StatusAction {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StatusAction")
            .field("label", &self.label)
            .field("address", self.binding.address())
            .finish()
    }
}

/// A window's History, which the window bar's History control opens and closes: an embedded
/// app's, or the one an app's root widget offers of what its window shows (a tilolang window,
/// whose instance shows the system's history of the resource the window shows).
pub trait WindowHistory {
    fn set_window_presents_history(&mut self, tab_presents: bool);

    fn window_history_control(&self) -> Option<HistoryControl>;

    fn invoke_window_history_control(&mut self, control: HistoryControl) -> Result<(), String>;
}

pub trait WindowHeader {
    fn set_history_control(&mut self, control: Option<HistoryControl>);

    fn set_window_presents_search(&mut self, presents: bool) -> bool {
        let _ = presents;
        false
    }

    fn set_sync_status(&mut self, status: Option<&WindowStatus>) -> bool {
        let _ = status;
        false
    }

    /// Merge the window's bar into this header row, or stop (`None`). The row reserves
    /// `bar.controls_width` at its trailing end for the window's controls, which the host paints
    /// there, so the app's header and the window's controls read as one bar instead of two
    /// stacked ones. The row stands at every time: the window's controls come into the width it
    /// keeps for them, never over the app's title or actions. Returns whether the row took the
    /// bar; a row that does not leaves the host to float its controls over the window.
    fn set_window_bar(&mut self, bar: Option<WindowBar>) -> bool {
        let _ = bar;
        false
    }

    fn window_bar_part(&self) -> Option<WindowBarPart> {
        None
    }

    fn header_row_height(&self) -> f64 {
        0.0
    }

    fn column_frames(&self) -> Vec<ColumnFrame> {
        Vec::new()
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ColumnFrame {
    pub key: &'static str,
    pub column: Rect,
    pub header: Rect,
    pub rail: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WindowBar {
    pub controls_width: f64,
    /// The system already lists the window's actions where the person reaches
    /// them (the shell bar's window menu, for the window in front): the row's
    /// actions that do not fit give way with no API of their own, since every
    /// one stays reachable there. `false`: nothing lists them, so what does not
    /// fit goes behind the row's button ([`crate::widget::OverflowButton`]). Each
    /// host states it; no row guesses it from what shell it is on.
    pub lists_actions: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WindowBarPart {
    pub row: Rect,
    pub controls: Rect,
}

/// Offer the header row of `root` the window's bar (`None` takes it away): whether a row took
/// it. The row is the one [`content_bar`] reads, so a window that offers its bar and one that
/// asks which row holds it agree. A window inside `root` (a frame of its own) is that window's,
/// whose own frame offers its row its bar: a row in it never takes the bar of the window around
/// it, which would leave the outer window with no bar of its own and the row two bars to hold.
pub fn offer_window_bar(root: &mut dyn Widget, bar: Option<WindowBar>) -> bool {
    if let Some(header) = capability_mut::<dyn WindowHeader>(root) {
        return header.set_window_bar(bar);
    }
    if is_window_frame(root) {
        return false;
    }
    root.children_mut()
        .into_iter()
        .any(|child| offer_window_bar(child, bar))
}

/// Whether a header row of `content` holds the window's bar as the window's own bar: the row the
/// content draws at the window's top is the bar then — the window draws none of its own and its
/// controls stand at the row's trailing end — where a row that stands as the bar's parts, or a
/// content that draws no row at all, leaves the window its bar.
///
/// Every window asks this of its content, whatever draws it: a frame of the shell's preset
/// ([`crate::widget::WindowFrame`]) and the frame the layout check stages
/// (the headless `Driver`), so a window shows one bar, never two stacked, and no two
/// of them can disagree about which.
#[must_use]
pub fn content_bar(content: &dyn Widget) -> Option<WindowBarPart> {
    let row = root_header_row(content)?;
    (row.header_row_height() > 0.0)
        .then(|| row.window_bar_part())
        .flatten()
        .filter(|part| part.row.height() > 0.0)
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RowFurniture {
    pub row: Rect,
    pub trailing: Rect,
    pub controls: crate::widget::window_controls::WindowControls,
    pub search: Rect,
    pub new_tab: Rect,
}

/// Which of the window's own controls stand at the trailing end of the row holding its bar.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FurnitureControls {
    /// A window of the shell's: maximize and close, since the shell's bar minimizes.
    #[default]
    Shell,
    /// A window that draws its own frame on a desktop that leaves it to the app: minimize,
    /// maximize and close.
    OwnWindow,
    /// A window whose desktop draws its frame and its controls: none of its own.
    Desktop,
}

impl RowFurniture {
    /// The furniture of the row holding the bar in `part`. Nothing a row cannot fit is
    /// placed, so a narrow window's furniture never runs into what the app draws.
    pub fn of(part: WindowBarPart) -> Self {
        Self::with_controls(part, FurnitureControls::Shell)
    }

    /// [`Self::of`], with `kind` of the window's own controls in it.
    pub fn with_controls(part: WindowBarPart, kind: FurnitureControls) -> Self {
        Self::laid_out(part, kind, true)
    }

    /// [`Self::with_controls`] for a row that is the app's own header row holding the window's
    /// bar: the window's controls and its search stand at the row's trailing end, but not the
    /// window's new-tab API. A new tab of the window is made from the window's own bar, which the
    /// host draws — its tab strip's "+" — so the app's row would offer a second one under the
    /// app's own actions, a bare glyph with no name of its own beside them.
    pub fn holding_controls(part: WindowBarPart, kind: FurnitureControls) -> Self {
        Self::laid_out(part, kind, false)
    }

    fn laid_out(part: WindowBarPart, kind: FurnitureControls, new_tab_api: bool) -> Self {
        use crate::widget::window_controls::{CONTROL_GAP, CONTROL_PX, LEAD_GAP, WindowControls};
        let trailing = part.controls;
        let controls = match kind {
            FurnitureControls::Shell => WindowControls::lay_out(trailing),
            FurnitureControls::OwnWindow => WindowControls::lay_out_own_window(trailing),
            FurnitureControls::Desktop => WindowControls::default(),
        };
        if (controls.pill.area() <= 0.0 && kind != FurnitureControls::Desktop)
            || trailing.area() <= 0.0
        {
            return Self {
                row: part.row,
                trailing,
                ..Self::default()
            };
        }
        let centred = |height: f64, x0: f64, x1: f64| {
            let y0 = trailing.center().y - height / 2.0;
            Rect::new(x0, y0, x1, y0 + height)
        };
        let controls_end = controls.content_limit(trailing);
        let search = if controls_end - CONTROL_PX >= trailing.x0 {
            centred(CONTROL_PX, controls_end - CONTROL_PX, controls_end)
        } else {
            Rect::ZERO
        };
        let chip = crate::widget::tabs::NEW_TAB_CHIP_PX;
        let chip_end = if search.area() > 0.0 {
            search.x0 - CONTROL_GAP
        } else {
            controls_end - LEAD_GAP
        };
        let new_tab = if new_tab_api && chip_end - chip >= trailing.x0 {
            centred(chip, chip_end - chip, chip_end)
        } else {
            Rect::ZERO
        };
        Self {
            row: part.row,
            trailing,
            controls,
            search,
            new_tab,
        }
    }

    pub fn paint(
        &self,
        ctx: &mut tilo_ui_base::draw::DrawCtx<'_>,
        search: &mut crate::widget::WindowSearch,
        state: RowFurnitureState,
    ) {
        #[allow(
            unused_variables,
            unused_mut,
            reason = "a draw binds only the parts it uses"
        )]
        let (scene, transform, text, theme, mut env) = ctx.parts();
        self.controls.paint(scene, transform, theme, state.controls);
        if self.new_tab.area() > 0.0 {
            crate::widget::tabs::paint_new_tab(
                scene,
                transform,
                text,
                theme,
                self.new_tab,
                state.new_tab_hovered,
            );
        }
        search.set_ground(theme.tokens.colors.surfaces.content);
        search.draw_child(scene, transform, text, theme, &env);
        if let Some(control) = state.keyboard {
            let rect = control.rect(self);
            if rect.area() > 0.0 {
                let radius = match control {
                    RowControl::NewTab => f64::from(theme.tokens.radii.control),
                    RowControl::Maximize | RowControl::Close => rect.height() / 2.0,
                };
                tilo_ui_controls::widget::activation::paint_focus_ring(
                    scene, transform, rect, radius, theme,
                );
            }
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RowFurnitureState {
    pub controls: crate::widget::window_controls::ControlsState,
    pub new_tab_hovered: bool,
    pub keyboard: Option<RowControl>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowControl {
    NewTab,
    Maximize,
    Close,
}

impl RowControl {
    pub(crate) fn rect(self, furniture: &RowFurniture) -> Rect {
        match self {
            RowControl::NewTab => furniture.new_tab,
            RowControl::Maximize => furniture.controls.maximize,
            RowControl::Close => furniture.controls.close,
        }
    }
}

/// The width a header row keeps at its trailing end for the window's furniture
/// ([`RowFurniture`]): the window's own controls, the window's search and its new-tab API, each
/// with the gap the bar keeps between its sections. Every window that lets its row hold the bar
/// reserves this, so its app's own controls end where the window's begin.
///
/// The furniture laid out in a row wider than any window says it: what a row keeps and what stands
/// in it are one layout, never two that can drift apart.
#[must_use]
pub fn merged_row_width() -> f64 {
    merged_row_width_in(WIDE_ENOUGH)
}

/// What a row `width` wide keeps at its trailing end for the window's furniture: everything
/// [`merged_row_width`] names while the bar is wider than a phone's, and the window's own controls
/// alone where it is not. A bar that narrow is the app's row, and the width its own controls need
/// there is worth more than the window's search and new-tab API, which such a row draws for
/// itself (its own search control, its own tabs `+`).
#[must_use]
pub fn merged_row_width_in(width: f64) -> f64 {
    merged_row_width_with(width, FurnitureControls::Shell)
}

/// [`merged_row_width_in`] for a row whose furniture holds `kind` of the window's own controls.
#[must_use]
pub fn merged_row_width_with(width: f64, kind: FurnitureControls) -> f64 {
    merged_row_width_of(width, kind, true)
}

/// What a row `width` wide keeps for a bar the app's own header row holds
/// ([`RowFurniture::holding_controls`]): the window's controls and its search, never the new-tab
/// API the app's row does not draw.
#[must_use]
pub fn merged_row_width_holding(width: f64, kind: FurnitureControls) -> f64 {
    merged_row_width_of(width, kind, false)
}

/// [`merged_row_width_with`], for a row whose furniture carries the new-tab API or not.
fn merged_row_width_of(width: f64, kind: FurnitureControls, new_tab_api: bool) -> f64 {
    let wide = Rect::new(0.0, 0.0, WIDE_ENOUGH, WIDE_ENOUGH);
    let part = WindowBarPart {
        row: wide,
        controls: wide,
    };
    let furniture = RowFurniture::laid_out(part, kind, new_tab_api);
    let holds_search = merged_row_holds_search(width) && furniture.search.area() > 0.0;
    let leading = if holds_search && new_tab_api {
        furniture.new_tab.x0
    } else if holds_search {
        furniture.search.x0
    } else if furniture.controls.pill.area() > 0.0 {
        furniture.controls.pill.x0
    } else {
        // No controls of its own: the row still holds the bar, keeping only its trailing inset.
        furniture.controls.content_limit(wide)
    };
    (wide.x1 - leading).max(0.0)
}

/// Whether a bar `width` wide keeps a place for the window's search beside the window's own controls:
/// not where the bar is no wider than a phone's, so a row there keeps its own search control instead
/// ([`WindowHeader::set_window_presents_search`]).
#[must_use]
pub fn merged_row_holds_search(width: f64) -> bool {
    width >= f64::from(tilo_ui_base::tokens::Metrics::BASE.compact_breakpoint)
}

const WIDE_ENOUGH: f64 = 10_000.0;

/// The shell's window frame a window is: its root, or what its root holds alone (a host that
/// sizes the frame to the window). `None` for a window that holds anything else.
pub fn window_frame_of(root: &dyn Widget) -> Option<&crate::widget::WindowFrame> {
    if let Some(frame) = root
        .as_any()
        .and_then(|any| any.downcast_ref::<crate::widget::WindowFrame>())
    {
        return Some(frame);
    }
    match root.children().as_slice() {
        [only] => window_frame_of(*only),
        _ => None,
    }
}

fn is_window_frame(widget: &dyn Widget) -> bool {
    widget
        .as_any()
        .is_some_and(|any| any.is::<crate::widget::WindowFrame>())
}

/// The header row the app's frame draws itself (a shell's), which is the window's top.
/// The header row a root stands, for a test outside the module.
#[cfg(feature = "test-support")]
pub fn test_root_header_row(root: &dyn Widget) -> Option<&dyn WindowHeader> {
    root_header_row(root)
}

pub fn root_header_row(root: &dyn Widget) -> Option<&dyn WindowHeader> {
    if let Some(row) = tilo_ui_base::widget::capability::capability::<dyn WindowHeader>(root) {
        return Some(row);
    }
    if is_window_frame(root) {
        return None;
    }
    root.children().into_iter().find_map(root_header_row)
}

pub(crate) fn window_bar_part(root: &dyn Widget) -> Option<WindowBarPart> {
    if let Some(header) = tilo_ui_base::widget::capability::capability::<dyn WindowHeader>(root) {
        return header.window_bar_part();
    }
    root.children().into_iter().find_map(window_bar_part)
}

#[cfg(feature = "model")]
pub fn offer_sync_status(root: &mut dyn Widget, status: Option<&WindowStatus>) -> bool {
    if let Some(header) = capability_mut::<dyn WindowHeader>(root) {
        return header.set_sync_status(status);
    }
    root.children_mut()
        .into_iter()
        .any(|child| offer_sync_status(child, status))
}

#[derive(Debug, Default)]
#[tilo_ui_base::component::not_a_component(
    shell,
    "window chrome and titles are the system's (AGENTS.md principle 3)"
)]
pub struct HeaderStatus {
    text: Option<String>,
    rect: Rect,
    dirty: bool,
}

impl HeaderStatus {
    pub fn set(&mut self, text: Option<&str>) -> bool {
        let text = text.map(str::trim).filter(|text| !text.is_empty());
        if self.text.as_deref() == text {
            return false;
        }
        self.text = text.map(str::to_owned);
        self.dirty = true;
        if self.text.is_none() {
            self.rect = Rect::ZERO;
        }
        true
    }

    #[must_use]
    pub fn text(&self) -> Option<&str> {
        self.text.as_deref()
    }

    pub fn paint(
        &mut self,
        scene: &mut Scene,
        transform: Affine,
        text: &mut TextRenderer,
        theme: &Theme,
        row: Rect,
        x0: f64,
        x1: f64,
    ) {
        self.rect = Rect::ZERO;
        let Some(status) = self.text.as_deref() else {
            return;
        };
        let style = theme.text(tilo_ui_base::tokens::TextRole::Caption);
        let spare = x1 - x0;
        let (_, line) = text.measure_style("Ag", None, &style);
        if spare < f64::from(line) * 4.0 {
            return;
        }
        let shown = text.elide_to_width_style(status, tilo_ui_base::num::f32_of_f64(spare), &style);
        let (w, h) = text.measure_style(&shown, None, &style);
        let (w, h) = (f64::from(w), f64::from(h));
        let origin = Point::new(x1 - w, row.center().y - h / 2.0);
        text.draw_style(
            scene,
            &shown,
            theme.tokens.colors.text_dim,
            transform.pre_translate(origin.to_vec2()),
            None,
            &style,
        );
        self.rect = Rect::new(origin.x, origin.y, origin.x + w, origin.y + h);
    }
}

impl Widget for HeaderStatus {
    fn needs_redraw(&self) -> bool {
        tilo_ui_base::widget::redraw_or_children(self.dirty, self)
    }

    fn mark_drawn(&mut self) {
        self.dirty = false;
        tilo_ui_base::widget::Widget::mark_children_drawn(self);
    }

    fn build_layout(
        &mut self,
        taffy: &mut taffy::TaffyTree<()>,
        _theme: &Theme,
        node_map: &mut std::collections::HashMap<taffy::NodeId, *mut dyn Widget>,
    ) -> taffy::NodeId {
        use tilo_ui_base::widget::TaffyTreeExt;
        taffy.widget_leaf(taffy::Style::default(), node_map, self)
    }

    fn get_rect(&self) -> Rect {
        self.rect
    }

    fn name(&self) -> &'static str {
        "HeaderStatus"
    }

    fn is_layout_dirty(&self) -> bool {
        false
    }

    fn accessibility(&self) -> Option<tilo_ui_base::a11y::AccessNode> {
        use tilo_ui_base::{a11y::AccessNode, a11y::Politeness, a11y::Role};
        let text = self.text.as_deref()?;
        Some(
            AccessNode::new(Role::StaticText)
                .with_name(text)
                .with_live(Politeness::Polite),
        )
    }
}

#[cfg(feature = "model")]
pub fn offer_history_control(root: &mut dyn Widget, control: Option<HistoryControl>) -> bool {
    if let Some(header) = capability_mut::<dyn WindowHeader>(root) {
        header.set_history_control(control);
        return true;
    }
    root.children_mut()
        .into_iter()
        .any(|child| offer_history_control(child, control))
}

pub fn offer_window_search(root: &mut dyn Widget, presents: bool) -> bool {
    if let Some(header) = capability_mut::<dyn WindowHeader>(root) {
        return header.set_window_presents_search(presents);
    }
    root.children_mut()
        .into_iter()
        .any(|child| offer_window_search(child, presents))
}

#[derive(Default)]
pub struct HistoryOpener {
    control: Option<HistoryControl>,
    pending: Option<HistoryControl>,
    hovered: bool,
    pressed: bool,
    pointer: Option<Point>,
    button: Option<tilo_ui_controls::widget::Button>,
    retired: Vec<tilo_ui_controls::widget::Button>,
    rebuilt: bool,
}

impl std::fmt::Debug for HistoryOpener {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HistoryOpener")
            .field("control", &self.control)
            .field("pending", &self.pending)
            .field("hovered", &self.hovered)
            .finish_non_exhaustive()
    }
}

pub const HISTORY_CONTROL_ID: &str = "window-history";

const HISTORY_TARGET: &str = HISTORY_CONTROL_ID;

impl HistoryOpener {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set_control(&mut self, control: Option<HistoryControl>) {
        if self.control != control {
            let next = control.map(|control| {
                tilo_ui::history_api::history_control_button(HISTORY_CONTROL_ID, control)
            });
            if let Some(old) = std::mem::replace(&mut self.button, next) {
                self.retired.push(old);
            }
            self.rebuilt = true;
        }
        self.control = control;
        if control.is_none() {
            self.hovered = false;
            self.pressed = false;
        }
    }

    /// The retained History button for a header row that hosts library
    /// controls: lay it out at the row's History rect, keep it among the
    /// host's children, draw it and route its events like the others. Its
    /// press goes through the History API by itself.
    pub fn button(&self) -> Option<&tilo_ui_controls::widget::Button> {
        self.button.as_ref()
    }

    pub fn button_mut(&mut self) -> Option<&mut tilo_ui_controls::widget::Button> {
        self.button.as_mut()
    }

    #[must_use]
    pub fn control(&self) -> Option<HistoryControl> {
        self.control
    }

    #[must_use]
    pub fn is_shown(&self) -> bool {
        self.control.is_some()
    }

    pub fn activate(&mut self) {
        if let Some(control) = self.control {
            self.pending = Some(control);
        }
    }

    pub fn take(&mut self) -> Option<tilo_actions::ControlInvocation> {
        let control = self.pending.take()?;
        tilo_ui::history_api::history_control_binding(control)
            .invoke(())
            .ok()
    }

    #[must_use]
    pub fn is_pending(&self) -> bool {
        self.pending.is_some()
    }

    #[must_use]
    pub fn is_hovered(&self) -> bool {
        self.hovered
    }

    pub fn handle_event(&mut self, event: &WindowEvent, rect: Rect, scale_factor: f64) -> bool {
        if self.control.is_none() || rect.width() <= 0.0 {
            self.hovered = false;
            self.pressed = false;
            return false;
        }
        match event {
            WindowEvent::CursorMoved { position, .. } => {
                let scale = if scale_factor > 0.0 {
                    scale_factor
                } else {
                    1.0
                };
                let p = Point::new(position.x / scale, position.y / scale);
                self.pointer = Some(p);
                self.hovered = rect.contains(p);
                false
            }
            WindowEvent::CursorLeft { .. } => {
                self.hovered = false;
                self.pointer = None;
                false
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Left,
                ..
            } => {
                let over = self.pointer.is_some_and(|p| rect.contains(p));
                self.pressed = over;
                over
            }
            WindowEvent::MouseInput {
                state: ElementState::Released,
                button: MouseButton::Left,
                ..
            } => {
                let was = std::mem::take(&mut self.pressed);
                let over = self.pointer.is_some_and(|p| rect.contains(p));
                if was && over {
                    self.activate();
                }
                was
            }
            _ => false,
        }
    }

    pub fn paint(
        &self,
        scene: &mut Scene,
        transform: Affine,
        text: &mut TextRenderer,
        theme: &Theme,
        rect: Rect,
    ) {
        if let Some(control) = self.control {
            crate::widget::window_header::header_row::paint_history_control(
                scene,
                transform,
                text,
                theme,
                rect,
                control,
                self.hovered,
            );
        }
    }

    #[must_use]
    pub fn accessibility(&self, rect: Rect) -> Option<tilo_ui_base::a11y::AccessNode> {
        use tilo_ui_base::{a11y::AccessNode, a11y::AccessState, a11y::Role};
        let control = self.control?;
        (rect.width() > 0.0).then(|| {
            AccessNode::new(Role::ToggleButton)
                .with_name(tilo_ui_base::i18n::I18nManager::lookup_plain(
                    "history-mode-title",
                ))
                .with_action_target(HISTORY_TARGET)
                .with_bounds(rect)
                .with_state(
                    AccessState::new()
                        .focusable(true)
                        .checked(control.is_open()),
                )
        })
    }

    #[must_use]
    pub fn is_target(key_path: &[u64]) -> bool {
        key_path
            .last()
            .is_some_and(|key| *key == tilo_ui_base::a11y::hash_key(&HISTORY_TARGET))
    }

    pub fn perform_semantic_action(
        &mut self,
        target: &str,
        action: &tilo_ui_base::a11y::Action,
    ) -> bool {
        if target == HISTORY_TARGET && matches!(action, tilo_ui_base::a11y::Action::Activate) {
            self.activate();
            return self.pending.is_some();
        }
        false
    }

    pub fn perform_action(
        &mut self,
        action: &tilo_ui_base::a11y::Action,
        key_path: &[u64],
    ) -> bool {
        if Self::is_target(key_path) && matches!(action, tilo_ui_base::a11y::Action::Activate) {
            self.activate();
            return self.pending.is_some();
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A row that is the app's own header row holding the window's bar carries the window's
    /// controls and its search, never the window's new-tab API: a new tab is made from the
    /// window's own bar, and a second bare "+" here stands among the app's actions, where it
    /// reads as one of them and announces nothing.
    #[test]
    fn a_row_holding_the_bar_keeps_no_new_tab_of_its_own() {
        let part = WindowBarPart {
            row: Rect::new(0.0, 0.0, 1280.0, 40.0),
            controls: Rect::new(900.0, 0.0, 1280.0, 40.0),
        };
        for kind in [
            FurnitureControls::Shell,
            FurnitureControls::OwnWindow,
            FurnitureControls::Desktop,
        ] {
            let host = RowFurniture::with_controls(part, kind);
            assert!(
                host.new_tab.area() > 0.0,
                "{kind:?}: the window's own bar keeps its new-tab API"
            );
            let held = RowFurniture::holding_controls(part, kind);
            assert_eq!(
                held.new_tab,
                Rect::ZERO,
                "{kind:?}: the app's row offers no new tab"
            );
            assert_eq!(
                (held.controls, held.search),
                (host.controls, host.search),
                "{kind:?}: the window's controls and search stand where the host's do"
            );
            assert!(
                merged_row_width_holding(1280.0, kind) < merged_row_width_with(1280.0, kind),
                "{kind:?}: a held row keeps no room for a chip it does not draw"
            );
        }
    }

    #[test]
    fn a_press_on_the_control_goes_through_the_history_api() {
        let rect = Rect::new(900.0, 12.0, 932.0, 44.0);
        let mut opener = HistoryOpener::new();
        let device = winit::event::DeviceId::dummy();
        let at = |x: f64, y: f64| WindowEvent::CursorMoved {
            device_id: device,
            position: winit::dpi::PhysicalPosition::new(x, y),
        };
        let button = |state| WindowEvent::MouseInput {
            device_id: device,
            state,
            button: MouseButton::Left,
        };
        assert!(!opener.handle_event(&at(910.0, 20.0), rect, 1.0));
        assert!(opener.accessibility(rect).is_none(), "no History, no node");

        opener.set_control(Some(HistoryControl::Closed));
        assert!(
            !opener.handle_event(&at(910.0, 20.0), rect, 1.0),
            "hover is not consumed"
        );
        assert!(opener.is_hovered());
        assert!(opener.handle_event(&button(ElementState::Pressed), rect, 1.0));
        assert!(opener.handle_event(&button(ElementState::Released), rect, 1.0));
        let invocation = opener.take().expect("the press is queued");
        assert_eq!(invocation.address.action, "open");
        assert!(opener.take().is_none(), "once");

        opener.set_control(Some(HistoryControl::Open));
        let node = opener.accessibility(rect).expect("a node");
        assert_eq!(node.state.checked, Some(true));
        assert!(opener.perform_action(
            &tilo_ui_base::a11y::Action::Activate,
            &[node.key.expect("keyed")]
        ));
        assert_eq!(opener.take().map(|i| i.address.action), Some("hide".into()));
    }
}
