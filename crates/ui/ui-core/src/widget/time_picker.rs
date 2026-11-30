//! `TimePicker` — three side-by-side vertical spinners for `HH : MM : SS`.
use taffy::{NodeId, Size, Style, TaffyTree};
use tilo_ui_base::i18n::widget_text;
use tilo_ui_base::{widget::AppModel, widget::ModelPath};
use vello::Scene;
use vello::kurbo::{Affine, Point, Rect, RoundedRect, Stroke};
use winit::event::{ElementState, KeyEvent, Modifiers, MouseButton, MouseScrollDelta, WindowEvent};
use winit::keyboard::{Key, NamedKey};

use tilo_ui_base::theme::Theme;
use tilo_ui_base::tokens::TextRole;
use tilo_ui_base::widget::TaffyTreeExt;
#[path = "time_picker_component.rs"]
mod component;
pub use component::TimePickerProps;
use tilo_ui_base::widget::Widget;

const HOUR_MAX: u8 = 23;
const MINSEC_MAX: u8 = 59;

/// Fixed width of one spinner cell. Picked so the two-digit value reads
/// comfortably at the `lg` type-scale (16 px) without crowding the arrows.
const SPINNER_WIDTH: f32 = 44.0;
/// Fixed height of the picker. Three vertical regions of equal height
/// (arrow, value, arrow) of 24 px each — the value cell ends up matching the
/// `lg` text height with some breathing margin.
const PICKER_HEIGHT: f32 = 132.0;
const COLON_WIDTH: f32 = 8.0;
/// Room for the AM/PM token in a 12-hour locale.
const AMPM_WIDTH: f32 = 34.0;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TimeCell {
    Hours,
    Minutes,
    Seconds,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TimeValue {
    pub hours: u8,
    pub minutes: u8,
    pub seconds: Option<u8>,
}

impl TimeValue {
    #[must_use]
    pub const fn new(hours: u8, minutes: u8) -> Self {
        Self {
            hours,
            minutes,
            seconds: None,
        }
    }

    #[must_use]
    pub const fn with_seconds(mut self, seconds: u8) -> Self {
        self.seconds = Some(seconds);
        self
    }

    fn normalized(self) -> Self {
        Self {
            hours: self.hours.min(HOUR_MAX),
            minutes: self.minutes.min(MINSEC_MAX),
            seconds: self.seconds.map(|seconds| seconds.min(MINSEC_MAX)),
        }
    }
}

type TimeChange = Box<dyn FnMut(u8, u8, Option<u8>)>;

/// The time of day a bound moment falls on in the person's zone, as the time field beside it
/// reads it: its seconds only when it holds some, since an instant always carries a seconds
/// part and a meeting at half past nine is not at 09:30:00.
fn time_of(at: &str) -> Option<TimeValue> {
    let time = crate::widget::date_field::time_in(Some(at))?;
    Some(TimeValue {
        hours: u8::try_from(time.hour()).ok()?,
        minutes: u8::try_from(time.minute()).ok()?,
        seconds: u8::try_from(time.second())
            .ok()
            .filter(|&seconds| seconds != 0),
    })
}

pub struct TimePicker {
    props: TimePickerProps,
    id: String,
    hours: u8,           // 0..=23
    minutes: u8,         // 0..=59
    seconds: Option<u8>, // Some(0..=59) only when explicitly enabled
    on_change: Option<TimeChange>,
    local_state: Option<tilo_ui_base::widget::binding::BoxedBinding<TimeValue>>,
    rect: Rect,
    hour_rect: Rect, // populated in apply_layout
    minute_rect: Rect,
    second_rect: Rect, // ZERO when seconds == None
    ampm_rect: Rect,   // ZERO in a 24-hour locale
    last_cursor: Point,
    pointer_inside: bool,
    is_focused: bool,
    focused_cell: Option<TimeCell>,
    digit_buffer: String,

    dirty: bool,
}

impl TimePicker {
    /// Construct a new picker with the given hour/minute values. Both
    /// arguments are clamped to their valid ranges (hours 0..=23, minutes
    /// 0..=59) so callers can't smuggle out-of-band values past the
    /// constructor.
    pub fn new(hours: u8, minutes: u8) -> Self {
        Self {
            props: TimePickerProps::default(),
            dirty: true,
            id: "time_picker".into(),
            hours: hours.min(HOUR_MAX),
            minutes: minutes.min(MINSEC_MAX),
            seconds: None,
            on_change: None,
            local_state: None,
            rect: Rect::ZERO,
            hour_rect: Rect::ZERO,
            minute_rect: Rect::ZERO,
            second_rect: Rect::ZERO,
            ampm_rect: Rect::ZERO,
            last_cursor: Point::ZERO,
            pointer_inside: false,
            is_focused: false,
            focused_cell: None,
            digit_buffer: String::new(),
        }
    }

    pub fn from_state(state: &tilo_ui_base::LocalState<TimeValue>) -> Self {
        let (value, binding) = tilo_ui_base::widget::binding::local(state);
        let value = value.normalized();
        let mut picker = Self::new(value.hours, value.minutes);
        picker.seconds = value.seconds;
        picker.local_state = Some(binding);
        picker.publish_local_state();
        picker
    }

    pub fn from_text_state(state: &tilo_ui_base::LocalState<String>) -> Self {
        let (time, binding) = tilo_ui_base::widget::binding::derived(state, |text| {
            time_of(text).unwrap_or_else(|| TimeValue::new(9, 0))
        });
        let time = time.normalized();
        let mut picker = Self::new(time.hours, time.minutes);
        picker.seconds = time.seconds;
        picker.local_state = Some(binding);
        picker
    }

    pub fn focused_cell(&self) -> Option<TimeCell> {
        self.focused_cell
    }

    #[must_use]
    pub fn with_accessible_name(mut self, name: impl Into<String>) -> Self {
        self.props.label = Some(name.into());
        self
    }

    /// The minutes a wheel notch or chevron moves the minute cell by.
    fn step_minutes(&self) -> i16 {
        i16::try_from(self.props.step.clamp(1, i64::from(MINSEC_MAX))).unwrap_or(15)
    }

    /// The minutes the wheel and the chevrons move the minute cell by.
    #[must_use]
    pub fn with_step(mut self, step: u8) -> Self {
        self.props.step = i64::from(step.clamp(1, MINSEC_MAX));
        self
    }

    pub fn set_step(&mut self, step: u8) {
        self.props.step = i64::from(step.clamp(1, MINSEC_MAX));
    }

    #[must_use]
    pub fn with_id(mut self, id: impl Into<String>) -> Self {
        self.id = id.into();
        self
    }

    pub fn digit_buffer(&self) -> &str {
        &self.digit_buffer
    }

    fn accept_digit(&mut self, d: u8) {
        let Some(cell) = self.focused_cell else {
            return;
        };
        let max = match cell {
            TimeCell::Hours => HOUR_MAX,
            TimeCell::Minutes | TimeCell::Seconds => MINSEC_MAX,
        };
        if self.digit_buffer.is_empty() || self.digit_buffer.len() >= 2 {
            self.digit_buffer.clear();
        }
        let mut candidate = self.digit_buffer.clone();
        candidate.push(char::from_digit(u32::from(d), 10).unwrap_or('0'));
        let parsed: u8 = candidate.parse().unwrap_or(0);
        if parsed > max {
            self.digit_buffer = char::from_digit(u32::from(d), 10)
                .unwrap_or('0')
                .to_string();
        } else {
            self.digit_buffer = candidate;
        }
        let v: u8 = self.digit_buffer.parse().unwrap_or(0);
        match cell {
            TimeCell::Hours => self.hours = v,
            TimeCell::Minutes => self.minutes = v,
            TimeCell::Seconds => self.seconds = Some(v),
        }
        self.fire_on_change();
        if self.digit_buffer.len() == 2 {
            self.advance_focus();
        }
    }

    fn advance_focus(&mut self) {
        self.focused_cell = match self.focused_cell {
            Some(TimeCell::Hours) => Some(TimeCell::Minutes),
            Some(TimeCell::Minutes) => {
                if self.seconds.is_some() {
                    Some(TimeCell::Seconds)
                } else {
                    None
                }
            }
            Some(TimeCell::Seconds) | None => None,
        };
        self.digit_buffer.clear();
    }

    fn retreat_focus(&mut self) {
        self.focused_cell = match self.focused_cell {
            Some(TimeCell::Seconds) => Some(TimeCell::Minutes),
            Some(TimeCell::Minutes) => Some(TimeCell::Hours),
            _ => None,
        };
        self.digit_buffer.clear();
    }

    fn cell_for_point(&self, p: Point) -> Option<TimeCell> {
        if self.hour_rect.contains(p) {
            return Some(TimeCell::Hours);
        }
        if self.minute_rect.contains(p) {
            return Some(TimeCell::Minutes);
        }
        if self.seconds.is_some() && self.second_rect.contains(p) {
            return Some(TimeCell::Seconds);
        }
        None
    }

    fn cell_value_rect(&self, cell: TimeCell) -> Rect {
        let outer = match cell {
            TimeCell::Hours => self.hour_rect,
            TimeCell::Minutes => self.minute_rect,
            TimeCell::Seconds => self.second_rect,
        };
        let (_, value, _) = Self::spinner_subrects(outer);
        value
    }

    #[must_use]
    pub fn with_seconds(mut self, seconds: u8) -> Self {
        self.seconds = Some(seconds.min(MINSEC_MAX));
        self.publish_local_state();
        self
    }

    pub fn hours(&self) -> u8 {
        self.hours
    }
    pub fn minutes(&self) -> u8 {
        self.minutes
    }
    pub fn seconds(&self) -> Option<u8> {
        self.seconds
    }

    pub fn value(&self) -> TimeValue {
        TimeValue {
            hours: self.hours,
            minutes: self.minutes,
            seconds: self.seconds,
        }
    }

    #[must_use]
    pub fn on_change<F: FnMut(u8, u8, Option<u8>) + 'static>(mut self, f: F) -> Self {
        self.on_change = Some(Box::new(f));
        self
    }

    pub fn set_hours(&mut self, h: u8) {
        self.dirty = true;
        self.hours = h.min(HOUR_MAX);
        self.publish_local_state();
    }

    pub fn set_minutes(&mut self, m: u8) {
        self.dirty = true;
        self.minutes = m.min(MINSEC_MAX);
        self.publish_local_state();
    }

    pub fn set_value(&mut self, value: TimeValue) {
        self.dirty = true;
        self.apply_value(value.normalized());
        self.publish_local_state();
    }

    pub fn apply_layout_external(&mut self, rect: Rect) {
        self.rect = rect;
        let cell_w = f64::from(SPINNER_WIDTH);
        let colon_w = f64::from(COLON_WIDTH);
        let y0 = self.rect.y0;
        let y1 = self.rect.y1;
        let mut x = self.rect.x0;
        self.hour_rect = Rect::new(x, y0, x + cell_w, y1);
        x += cell_w + colon_w;
        self.minute_rect = Rect::new(x, y0, x + cell_w, y1);
        if self.seconds.is_some() {
            x += cell_w + colon_w;
            self.second_rect = Rect::new(x, y0, x + cell_w, y1);
            x += cell_w;
        } else {
            self.second_rect = Rect::ZERO;
            x += cell_w;
        }
        if Self::twelve_hour() {
            x += colon_w;
            self.ampm_rect = Rect::new(x, y0, x + f64::from(AMPM_WIDTH), y1);
        } else {
            self.ampm_rect = Rect::ZERO;
        }
    }

    /// Whether the person's clock reads 12-hour with an AM/PM token.
    fn twelve_hour() -> bool {
        matches!(
            tilo_ui_base::clock::configured(),
            tilo_ui_base::clock::TimeStyle::H12
        )
    }

    pub fn intrinsic_size(&self) -> (f64, f64) {
        let n = if self.seconds.is_some() { 3.0 } else { 2.0 };
        let mut w = n * f64::from(SPINNER_WIDTH) + (n - 1.0) * f64::from(COLON_WIDTH);
        if Self::twelve_hour() {
            w += f64::from(COLON_WIDTH) + f64::from(AMPM_WIDTH);
        }
        (w, f64::from(PICKER_HEIGHT))
    }

    fn spinner_subrects(cell: Rect) -> (Rect, Rect, Rect) {
        let third = cell.height() / 3.0;
        let up = Rect::new(cell.x0, cell.y0, cell.x1, cell.y0 + third);
        let value = Rect::new(cell.x0, cell.y0 + third, cell.x1, cell.y1 - third);
        let down = Rect::new(cell.x0, cell.y1 - third, cell.x1, cell.y1);
        (up, value, down)
    }

    /// `v` moved `by`, round the dial of `0..=max`.
    fn wrapped(v: u8, by: i16, max: u8) -> u8 {
        let turned = (i16::from(v) + by).rem_euclid(i16::from(max) + 1);
        u8::try_from(turned).unwrap_or(0)
    }

    fn fire_on_change(&mut self) {
        self.publish_local_state();
        if let Some(cb) = self.on_change.as_mut() {
            cb(self.hours, self.minutes, self.seconds);
        }
    }

    fn apply_value(&mut self, value: TimeValue) {
        self.hours = value.hours;
        self.minutes = value.minutes;
        self.seconds = value.seconds;
    }

    fn publish_local_state(&mut self) {
        let value = self.value();
        if let Some(binding) = &mut self.local_state {
            binding.publish(&value);
        }
    }

    /// Move `cell` by `by` steps round its dial, and say so once.
    fn step(&mut self, cell: TimeCell, by: i16) {
        match cell {
            TimeCell::Hours => self.hours = Self::wrapped(self.hours, by, HOUR_MAX),
            TimeCell::Minutes => self.minutes = Self::wrapped(self.minutes, by, MINSEC_MAX),
            TimeCell::Seconds => {
                let Some(cur) = self.seconds else { return };
                self.seconds = Some(Self::wrapped(cur, by, MINSEC_MAX));
            }
        }
        self.fire_on_change();
    }

    /// Move the whole time by `by` hours: Page Up and Down step an hour, whichever cell has focus.
    fn step_hours(&mut self, by: i16) {
        self.hours = Self::wrapped(self.hours, by, HOUR_MAX);
        self.fire_on_change();
    }

    /// Put `cell` at `value`: Home and End take a dial to its ends.
    fn set_cell(&mut self, cell: TimeCell, value: u8) {
        match cell {
            TimeCell::Hours => self.hours = value.min(HOUR_MAX),
            TimeCell::Minutes => self.minutes = value.min(MINSEC_MAX),
            TimeCell::Seconds if self.seconds.is_some() => {
                self.seconds = Some(value.min(MINSEC_MAX));
            }
            TimeCell::Seconds => return,
        }
        self.fire_on_change();
    }

    fn draw_step_arrow(
        scene: &mut Scene,
        transform: Affine,
        theme: &Theme,
        cell: Rect,
        hovered: bool,
        up: bool,
    ) {
        let colors = &theme.tokens.colors;
        if hovered {
            scene.fill(
                vello::peniko::Fill::NonZero,
                transform,
                colors.intent.selection_hover,
                None,
                &RoundedRect::from_rect(cell, f64::from(theme.tokens.radii.control)),
            );
        }
        let edge = f64::from(theme.tokens.metrics.icon_sm);
        tilo_ui_base::icons::draw_icon(
            scene,
            transform,
            Rect::from_center_size(cell.center(), (edge, edge)),
            if up {
                tilo_ui_base::icons::Icon::ChevronUp
            } else {
                tilo_ui_base::icons::Icon::ChevronDown
            },
            if hovered {
                colors.text_primary
            } else {
                theme.text_dim
            },
            tilo_ui_base::icons::LUCIDE_DEFAULT_STROKE_PX,
        );
    }
}

impl Widget for TimePicker {
    tilo_ui_base::described!();

    tilo_ui_base::provides!(dyn tilo_ui_base::widget::controls::ActionControls);

    fn sync(&mut self, state: &AppModel, path: &ModelPath) {
        if let Some(binding) = &mut self.local_state
            && let tilo_ui_base::widget::binding::Pulled::Value(value) = binding.pull(state, path)
        {
            let value = value.normalized();
            if self.value() != value {
                self.dirty = true;
                self.apply_value(value);
            }
        }
    }

    fn build_layout(
        &mut self,
        taffy: &mut TaffyTree<()>,
        _theme: &Theme,
        node_map: &mut std::collections::HashMap<NodeId, *mut dyn Widget>,
    ) -> NodeId {
        let n_spinners: f32 = if self.seconds.is_some() { 3.0 } else { 2.0 };
        let mut total_w = n_spinners * SPINNER_WIDTH + (n_spinners - 1.0) * COLON_WIDTH;
        if Self::twelve_hour() {
            total_w += COLON_WIDTH + AMPM_WIDTH;
        }
        let style = Style {
            size: Size::from_lengths(total_w, PICKER_HEIGHT),
            // Fixed target: never the item that gives in an overflowing row.
            flex_shrink: 0.0,
            ..Default::default()
        };
        taffy.widget_leaf(style, node_map, self)
    }

    fn apply_layout(&mut self, taffy: &TaffyTree<()>, node: NodeId, origin: Point) {
        self.apply_layout_external(tilo_ui_base::widget::layout_rect(taffy, node, origin));
    }

    fn is_layout_dirty(&self) -> bool {
        false
    }

    fn draw(&mut self, ctx: &mut tilo_ui_base::draw::DrawCtx<'_>) {
        #[allow(
            unused_variables,
            unused_mut,
            reason = "a draw binds only the parts it uses"
        )]
        let (scene, transform, text_renderer, theme, mut env) = ctx.parts();
        let colors = &theme.tokens.colors;
        let radius = f64::from(theme.tokens.radii.control);
        let text_style = theme.text(TextRole::Heading).numeric();

        let mut cells: Vec<(Rect, u8)> = vec![
            (self.hour_rect, self.hours),
            (self.minute_rect, self.minutes),
        ];
        if let Some(s) = self.seconds {
            cells.push((self.second_rect, s));
        }

        for (cell_idx, (cell, value)) in cells.iter().enumerate() {
            let (up_rect, value_rect, down_rect) = Self::spinner_subrects(*cell);

            let bg = RoundedRect::from_rect(value_rect, radius);
            scene.fill(
                vello::peniko::Fill::NonZero,
                transform,
                colors.surfaces.raised,
                None,
                &bg,
            );
            let cell_kind = match cell_idx {
                0 => TimeCell::Hours,
                1 => TimeCell::Minutes,
                _ => TimeCell::Seconds,
            };
            let outline = tilo_ui_base::surface::edge_outline(value_rect, radius);
            let (width, color) = if self.is_focused && self.focused_cell == Some(cell_kind) {
                (2.0, colors.border_focus)
            } else {
                (1.0, tilo_ui_base::surface::edge_on(colors.surfaces.raised))
            };
            scene.stroke(&Stroke::new(width), transform, color, None, &outline);

            let shown = if cell_idx == 0 && Self::twelve_hour() {
                if self.hours.is_multiple_of(12) {
                    12
                } else {
                    self.hours % 12
                }
            } else {
                *value
            };
            let label = format!("{shown:02}");
            let (w, h) = text_renderer.measure_style(&label, None, &text_style);
            let tx = value_rect.x0 + (value_rect.width() - f64::from(w)) / 2.0;
            let ty = value_rect.y0 + (value_rect.height() - f64::from(h)) / 2.0;
            text_renderer.draw_style(
                scene,
                &label,
                colors.text_primary,
                transform.pre_translate((tx, ty).into()),
                None,
                &text_style,
            );

            let hovered = |rect: Rect| self.pointer_inside && rect.contains(self.last_cursor);
            Self::draw_step_arrow(scene, transform, theme, up_rect, hovered(up_rect), true);
            Self::draw_step_arrow(
                scene,
                transform,
                theme,
                down_rect,
                hovered(down_rect),
                false,
            );
        }

        let between_h_m_x = f64::midpoint(self.hour_rect.x1, self.minute_rect.x0);
        let centre_y = self.rect.center().y;
        let colon = ":";
        let (cw, ch) = text_renderer.measure_style(colon, None, &text_style);
        text_renderer.draw_style(
            scene,
            colon,
            colors.text_dim,
            transform.pre_translate(
                (
                    between_h_m_x - f64::from(cw) / 2.0,
                    centre_y - f64::from(ch) / 2.0,
                )
                    .into(),
            ),
            None,
            &text_style,
        );
        if self.seconds.is_some() {
            let between_m_s_x = f64::midpoint(self.minute_rect.x1, self.second_rect.x0);
            text_renderer.draw_style(
                scene,
                colon,
                colors.text_dim,
                transform.pre_translate(
                    (
                        between_m_s_x - f64::from(cw) / 2.0,
                        centre_y - f64::from(ch) / 2.0,
                    )
                        .into(),
                ),
                None,
                &text_style,
            );
        }
        if self.ampm_rect.width() > 0.0 {
            let token = if self.hours < 12 { "AM" } else { "PM" };
            let style = theme.text(TextRole::Label);
            let (tw, th) = text_renderer.measure_style(token, None, &style);
            let tx = self.ampm_rect.x0 + (self.ampm_rect.width() - f64::from(tw)) / 2.0;
            let ty = self.ampm_rect.y0 + (self.ampm_rect.height() - f64::from(th)) / 2.0;
            text_renderer.draw_style(
                scene,
                token,
                colors.text_dim,
                transform.pre_translate((tx, ty).into()),
                None,
                &style,
            );
        }
    }

    fn handle_event(&mut self, event: &WindowEvent, ctx: &mut tilo_ui_base::widget::EventCtx<'_>) {
        self.dirty = true;
        match event {
            WindowEvent::CursorMoved { position, .. } => {
                self.last_cursor = ctx.logical(position);
                self.pointer_inside = self.rect.contains(self.last_cursor);
            }
            WindowEvent::CursorLeft { .. } => self.pointer_inside = false,
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Left,
                ..
            } => {
                self.handle_mouse_press(ctx.handled, ctx.focus_target, ctx.node_id);
            }
            WindowEvent::KeyboardInput { .. } => {
                self.handle_keyboard_input(event, *ctx.modifiers, ctx.handled);
            }
            WindowEvent::MouseWheel { delta, .. } => {
                self.handle_mouse_wheel(*delta, ctx.handled);
            }
            _ => {}
        }
    }

    fn needs_redraw(&self) -> bool {
        tilo_ui_base::widget::redraw_or_children(self.dirty, self)
    }
    fn mark_drawn(&mut self) {
        self.dirty = false;
        tilo_ui_base::widget::Widget::mark_children_drawn(self);
    }

    fn name(&self) -> &'static str {
        "TimePicker"
    }

    fn test_id(&self) -> Option<&str> {
        Some(&self.id)
    }

    fn get_rect(&self) -> Rect {
        self.rect
    }

    fn is_focusable(&self) -> bool {
        true
    }
    fn set_focus(&mut self, focused: bool) {
        self.dirty = true;
        self.is_focused = focused;
        if !focused {
            self.focused_cell = None;
            self.digit_buffer.clear();
        } else if self.focused_cell.is_none() {
            self.focused_cell = Some(TimeCell::Hours);
        }
    }
    fn is_focused(&self) -> bool {
        self.is_focused
    }

    fn accessibility(&self) -> Option<tilo_ui_base::a11y::AccessNode> {
        use tilo_ui_base::{a11y::AccessNode, a11y::AccessState, a11y::Role};
        let value = match self.seconds {
            Some(s) => tilo_ui_base::format::machine!(
                "the value an assistive tool sets this picker to",
                format!("{:02}:{:02}:{:02}", self.hours, self.minutes, s)
            ),
            None => tilo_ui_base::format::machine!(
                "the value an assistive tool sets this picker to",
                format!("{:02}:{:02}", self.hours, self.minutes)
            ),
        };
        Some(
            AccessNode::new(Role::ComboBox)
                .with_semantic_key(&self.id)
                .with_action_target(&self.id)
                .with_optional_name(self.props.label.as_ref().map(|name| widget_text(name)))
                .with_value(value)
                .with_state(
                    AccessState::new()
                        .focusable(self.is_focusable())
                        .focused(self.is_focused()),
                ),
        )
    }

    fn perform_action(
        &mut self,
        action: &tilo_ui_base::a11y::Action,
        _key_path: &[u64],
        _state: &mut tilo_ui_base::widget::Edits<'_>,
        _root: &ModelPath,
    ) -> bool {
        let tilo_ui_base::a11y::Action::SetValue(value) = action else {
            return false;
        };
        let mut fields = value.trim().split(':');
        let (Some(hours), Some(minutes)) = (fields.next(), fields.next()) else {
            return false;
        };
        let Ok(hours) = hours.parse::<u8>() else {
            return false;
        };
        let Ok(minutes) = minutes.parse::<u8>() else {
            return false;
        };
        let seconds = match fields.next() {
            Some(seconds) => match seconds.parse::<u8>() {
                Ok(seconds) => Some(seconds),
                Err(_) => return false,
            },
            None => None,
        };
        if fields.next().is_some()
            || hours > HOUR_MAX
            || minutes > MINSEC_MAX
            || seconds.is_some_and(|seconds| seconds > MINSEC_MAX)
        {
            return false;
        }
        self.apply_value(TimeValue {
            hours,
            minutes,
            seconds,
        });
        self.fire_on_change();
        true
    }
}

impl tilo_ui_base::widget::controls::ActionControls for TimePicker {
    fn control_action_bindings(&self) -> Vec<tilo_ui_base::widget::ControlBindingMetadata> {
        vec![tilo_ui_base::widget::ControlBindingMetadata::semantic(
            self.id.clone(),
        )]
    }
}

impl TimePicker {
    /// A click on a value cell latches keyboard focus there so digit keys
    /// flow through `accept_digit`; otherwise a click on an up/down
    /// chevron steps that spinner.
    fn handle_mouse_press(
        &mut self,
        handled: &mut bool,
        focus_target: &mut Option<NodeId>,
        node_id: NodeId,
    ) {
        let p = self.last_cursor;
        if let Some(cell) = self.cell_for_point(p) {
            let value_rect = self.cell_value_rect(cell);
            if value_rect.contains(p) {
                if !self.is_focused {
                    *focus_target = Some(node_id);
                }
                if self.focused_cell != Some(cell) {
                    self.focused_cell = Some(cell);
                    self.digit_buffer.clear();
                }
                *handled = true;
                return;
            }
        }
        // Otherwise: up/down chevron handling.
        let mut cells: Vec<(Rect, u8)> = vec![(self.hour_rect, 0), (self.minute_rect, 1)];
        if self.seconds.is_some() {
            cells.push((self.second_rect, 2));
        }
        for (cell, which) in &cells {
            if !cell.contains(p) {
                continue;
            }
            let (up_rect, _value_rect, down_rect) = Self::spinner_subrects(*cell);
            let delta: i8 = if up_rect.contains(p) {
                1
            } else if down_rect.contains(p) {
                -1
            } else {
                0
            };
            if delta != 0 {
                match which {
                    0 => self.step(TimeCell::Hours, i16::from(delta)),
                    1 => self.step(TimeCell::Minutes, i16::from(delta) * self.step_minutes()),
                    2 => self.step(TimeCell::Seconds, i16::from(delta)),
                    _ => {}
                }
                *handled = true;
            }
            break;
        }
    }

    fn handle_keyboard_input(
        &mut self,
        event: &WindowEvent,
        modifiers: Modifiers,
        handled: &mut bool,
    ) {
        let WindowEvent::KeyboardInput {
            event:
                KeyEvent {
                    logical_key,
                    state: element_state,
                    text,
                    ..
                },
            ..
        } = event
        else {
            return;
        };
        if !self.is_focused || *element_state != ElementState::Pressed {
            return;
        }
        let shift = modifiers.state().shift_key();
        match logical_key {
            Key::Named(NamedKey::Tab) => {
                if shift {
                    self.retreat_focus();
                } else {
                    self.advance_focus();
                }
                *handled = true;
            }
            Key::Named(NamedKey::Escape) => {
                self.focused_cell = None;
                self.digit_buffer.clear();
                *handled = true;
            }
            Key::Named(NamedKey::Backspace) => {
                if let Some(cell) = self.focused_cell {
                    tilo_ui_base::text_edit::delete_last_grapheme(&mut self.digit_buffer);
                    let v: u8 = self.digit_buffer.parse().unwrap_or(0);
                    match cell {
                        TimeCell::Hours => self.hours = v,
                        TimeCell::Minutes => self.minutes = v,
                        TimeCell::Seconds => self.seconds = Some(v),
                    }
                    self.fire_on_change();
                    *handled = true;
                }
            }
            // Up and Down step the dial one, Page Up and Down a stretch of it (an hour's
            // quarter of minutes, a quarter of the day's hours), Home and End to its ends.
            Key::Named(
                key @ (NamedKey::ArrowUp
                | NamedKey::ArrowDown
                | NamedKey::PageUp
                | NamedKey::PageDown
                | NamedKey::Home
                | NamedKey::End),
            ) => {
                if let Some(cell) = self.focused_cell {
                    self.digit_buffer.clear();
                    match key {
                        NamedKey::ArrowUp => self.step(cell, 1),
                        NamedKey::ArrowDown => self.step(cell, -1),
                        NamedKey::PageUp => self.step_hours(1),
                        NamedKey::PageDown => self.step_hours(-1),
                        NamedKey::Home => self.set_cell(cell, 0),
                        _ => self.set_cell(cell, u8::MAX),
                    }
                    *handled = true;
                }
            }
            Key::Named(NamedKey::ArrowLeft) => {
                self.retreat_focus();
                *handled = true;
            }
            Key::Named(NamedKey::ArrowRight) => {
                self.advance_focus();
                *handled = true;
            }
            Key::Named(NamedKey::Enter) => {
                self.digit_buffer.clear();
                self.advance_focus();
                *handled = true;
            }
            _ => {
                // Deliberately the logical-key character path, not
                // named keys, so numpad digits also work.
                if let Some(t) = text {
                    for c in t.chars() {
                        if let Some(d) = c.to_digit(10) {
                            self.accept_digit(u8::try_from(d).unwrap_or(0));
                            *handled = true;
                        }
                    }
                }
            }
        }
    }

    fn handle_mouse_wheel(&mut self, delta: MouseScrollDelta, handled: &mut bool) {
        let p = self.last_cursor;
        let dy = match delta {
            MouseScrollDelta::LineDelta(_, y) => f64::from(y),
            MouseScrollDelta::PixelDelta(pp) => pp.y,
        };
        let step: i8 = if dy > 0.0 {
            1
        } else if dy < 0.0 {
            -1
        } else {
            0
        };
        if step == 0 {
            return;
        }

        let mut cells: Vec<(Rect, u8)> = vec![(self.hour_rect, 0), (self.minute_rect, 1)];
        if self.seconds.is_some() {
            cells.push((self.second_rect, 2));
        }
        for (cell, which) in &cells {
            let (_up_rect, value_rect, _down_rect) = Self::spinner_subrects(*cell);
            if value_rect.contains(p) {
                match which {
                    0 => self.step(TimeCell::Hours, i16::from(step)),
                    1 => self.step(TimeCell::Minutes, i16::from(step) * self.step_minutes()),
                    2 => self.step(TimeCell::Seconds, i16::from(step)),
                    _ => {}
                }
                *handled = true;
                break;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_moment_on_the_minute_shows_no_seconds_spinner() {
        let at = time_of("09:30").expect("a time of day");
        assert_eq!((at.hours, at.minutes, at.seconds), (9, 30, None));
        let picker =
            TimePicker::from_text_state(&tilo_ui_base::LocalState::new("09:30".to_owned()));
        assert_eq!(
            picker.value().seconds,
            None,
            "no seconds spinner for half past nine"
        );
    }
    use automerge::AutoCommit;
    use tilo_ui_controls::testing::dispatch;

    use tilo_ui_base::synthetic_input::cursor_moved;

    fn wheel(dy: f32) -> WindowEvent {
        tilo_ui_base::synthetic_input::mouse_wheel(0.0, dy)
    }

    fn picker_with_layout(tp: &mut TimePicker) {
        let mut taffy = TaffyTree::<()>::new();
        let mut node_map: std::collections::HashMap<NodeId, *mut dyn Widget> =
            std::collections::HashMap::new();
        let node = tp.build_layout(
            &mut taffy,
            &tilo_ui_base::theme::Theme::dark(),
            &mut node_map,
        );
        let root = taffy.parent_node(Style::default(), &[node]);
        tilo_ui_base::widget::solve_test_layout(&mut taffy, root, None).unwrap();
        tp.apply_layout(&taffy, node, Point::ZERO);
    }

    tilo_test_env::scenario! {
        fn a_time_picker_clamps_takes_input_and_follows_its_binding;

        phase time_values_clamp_and_are_announced;
        {
            {
                use tilo_ui_base::a11y::Role;
                let tp = TimePicker::new(9, 5);
                let node = Widget::accessibility(&tp).expect("time picker is a selector");
                assert_eq!(node.role, Role::ComboBox);
                assert_eq!(node.value.as_deref(), Some("09:05"));
                assert!(node.state.focusable);
                assert!(!node.state.focused);
                assert_eq!(node.state.expanded, None, "spinners render inline");
            }

            {
                let mut tp = TimePicker::new(9, 5).with_seconds(7);
                Widget::set_focus(&mut tp, true);
                let node = Widget::accessibility(&tp).unwrap();
                assert_eq!(node.value.as_deref(), Some("09:05:07"));
                assert!(node.state.focused);
            }

            {
                let tp = TimePicker::new(25, 30);
                assert_eq!(tp.hours(), 23);
                let mut tp = tp;
                tp.set_hours(99);
                assert_eq!(tp.hours(), 23);
            }

            {
                let tp = TimePicker::new(12, 99);
                assert_eq!(tp.minutes(), 59);
            }
        }

        phase time_cells_take_focus_digits_and_scroll;
        {
            {
                let mut tp = TimePicker::new(10, 30);
                picker_with_layout(&mut tp);
                assert!(
                    tp.minute_rect.width() > 0.0,
                    "minute_rect must be populated by apply_layout"
                );

                let centre = tp.minute_rect.center();
                dispatch(&mut tp, &cursor_moved(centre.x, centre.y));
                dispatch(&mut tp, &wheel(1.0));

                assert_eq!(
                    tp.minutes(),
                    45,
                    "wheel up over the minute cell steps a quarter hour"
                );
            }

            {
                let mut tp = TimePicker::new(10, 30).with_step(1);
                picker_with_layout(&mut tp);
                let centre = tp.minute_rect.center();
                dispatch(&mut tp, &cursor_moved(centre.x, centre.y));
                dispatch(&mut tp, &wheel(1.0));
                assert_eq!(tp.minutes(), 31, "a step of one moves one minute");
            }

            // Typing a time: 9, Tab to minutes, 30.
            {
                let mut tp = TimePicker::new(0, 0);
                Widget::set_focus(&mut tp, true);
                tp.focused_cell = Some(TimeCell::Hours);
                tp.accept_digit(9);
                tp.advance_focus();
                assert_eq!(tp.focused_cell(), Some(TimeCell::Minutes));
                tp.accept_digit(3);
                tp.accept_digit(0);
                assert_eq!((tp.hours(), tp.minutes()), (9, 30));
            }

            // Case `time_picker_click_on_hour_value_cell_focuses_hours`.
            // Clicking on the hour value cell must latch keyboard focus on
            // hours so subsequent digit keys edit the hour value (winit's
            // `KeyEvent` can't be constructed in tests, so we exercise the
            // click path here and the digit-acceptance path below directly).
            {
                let mut tp = TimePicker::new(10, 30);
                picker_with_layout(&mut tp);
                Widget::set_focus(&mut tp, true);

                let centre = tp.hour_rect.center();
                dispatch(&mut tp, &cursor_moved(centre.x, centre.y));
                dispatch(&mut tp, &tilo_ui_base::synthetic_input::mouse_press());
                assert_eq!(tp.focused_cell(), Some(TimeCell::Hours));
            }

            {
                let mut tp = TimePicker::new(0, 0);
                Widget::set_focus(&mut tp, true);
                tp.focused_cell = Some(TimeCell::Hours);

                tp.accept_digit(1);
                assert_eq!(tp.hours(), 1);
                assert_eq!(tp.digit_buffer(), "1");
                assert_eq!(tp.focused_cell(), Some(TimeCell::Hours));

                tp.accept_digit(4);
                assert_eq!(tp.hours(), 14);
                assert_eq!(tp.focused_cell(), Some(TimeCell::Minutes));
            }

            {
                let mut tp = TimePicker::new(0, 0);
                Widget::set_focus(&mut tp, true);
                tp.focused_cell = Some(TimeCell::Hours);

                tp.accept_digit(2);
                assert_eq!(tp.hours(), 2);
                tp.accept_digit(5);
                assert_eq!(tp.hours(), 5);
                assert_eq!(tp.digit_buffer(), "5");
            }

            {
                let mut tp = TimePicker::new(12, 30).with_seconds(45);
                Widget::set_focus(&mut tp, true);
                assert_eq!(tp.focused_cell(), Some(TimeCell::Hours));

                tp.advance_focus();
                assert_eq!(tp.focused_cell(), Some(TimeCell::Minutes));
                tp.advance_focus();
                assert_eq!(tp.focused_cell(), Some(TimeCell::Seconds));
                tp.advance_focus();
                assert_eq!(tp.focused_cell(), None);
            }

            {
                let mut tp = TimePicker::new(12, 30).with_seconds(45);
                Widget::set_focus(&mut tp, true);
                tp.focused_cell = Some(TimeCell::Seconds);

                tp.retreat_focus();
                assert_eq!(tp.focused_cell(), Some(TimeCell::Minutes));
                tp.retreat_focus();
                assert_eq!(tp.focused_cell(), Some(TimeCell::Hours));
            }

            // Page Up and Down move the whole time an hour wherever focus is; Home and End take a
            // cell to its ends.
            {
                use winit::keyboard::NamedKey;
                let mut tp = TimePicker::new(9, 50);
                Widget::set_focus(&mut tp, true);
                tp.focused_cell = Some(TimeCell::Minutes);
                dispatch(&mut tp, &tilo_ui_base::synthetic_input::named_key(NamedKey::PageUp));
                assert_eq!((tp.hours(), tp.minutes()), (10, 50), "an hour later");
                dispatch(&mut tp, &tilo_ui_base::synthetic_input::named_key(NamedKey::PageDown));
                assert_eq!((tp.hours(), tp.minutes()), (9, 50), "an hour earlier");
                dispatch(&mut tp, &tilo_ui_base::synthetic_input::named_key(NamedKey::End));
                assert_eq!(tp.minutes(), 59);
                dispatch(&mut tp, &tilo_ui_base::synthetic_input::named_key(NamedKey::Home));
                assert_eq!(tp.minutes(), 0);
                dispatch(&mut tp, &tilo_ui_base::synthetic_input::named_key(NamedKey::PageDown));
                assert_eq!(tp.hours(), 8);
            }
        }

        phase time_changes_sync_bound_state_and_callbacks;
        {
            {
                let state = tilo_ui_base::LocalState::new(TimeValue::new(8, 30));
                let mut left = TimePicker::from_state(&state);
                let mut right = TimePicker::from_state(&state);
                let expected = TimeValue::new(16, 45).with_seconds(12);
                let doc = AutoCommit::new();

                left.set_value(expected);
                assert_eq!(state.with(|value| *value), expected);
                Widget::sync(&mut right, &doc, &automerge::ROOT);
                assert_eq!(right.value(), expected);
            }

            {
                use std::cell::RefCell;
                use std::rc::Rc;

                let state = tilo_ui_base::LocalState::new(TimeValue::new(8, 30));
                let captured = Rc::new(RefCell::new(None));
                let callback = Rc::clone(&captured);
                let mut picker = TimePicker::from_state(&state).on_change(move |h, m, s| {
                    *callback.borrow_mut() = Some(TimeValue {
                        hours: h,
                        minutes: m,
                        seconds: s,
                    });
                });
                let mut doc = AutoCommit::new();
                let expected = TimeValue::new(21, 7).with_seconds(9);

                assert!(Widget::perform_action(
                    &mut picker,
                    &tilo_ui_base::a11y::Action::SetValue("21:07:09".into()),
                    &[],
                    &mut tilo_ui_base::widget::Edits::lend(&mut doc),
                    &automerge::ROOT,
                ));
                assert_eq!(state.with(|value| *value), expected);
                assert_eq!(*captured.borrow(), Some(expected));

                assert!(!Widget::perform_action(
                    &mut picker,
                    &tilo_ui_base::a11y::Action::SetValue("24:00".into()),
                    &[],
                    &mut tilo_ui_base::widget::Edits::lend(&mut doc),
                    &automerge::ROOT,
                ));
                assert_eq!(state.with(|value| *value), expected);
            }
        }

        phase a_bound_text_time_is_shown_and_followed;
        {
            let state = tilo_ui_base::LocalState::new("2026-06-30T09:30:00Z".to_owned());
            let mut picker = TimePicker::from_text_state(&state);
            assert_eq!(
                (picker.value().hours, picker.value().minutes),
                (9, 30),
                "the time is shown"
            );
            state.set("2026-06-30T17:45:00Z".to_owned());
            picker.sync(&(), &());
            assert_eq!(
                (picker.value().hours, picker.value().minutes),
                (17, 45),
                "a time set elsewhere shows in place"
            );
        }
    }
}
