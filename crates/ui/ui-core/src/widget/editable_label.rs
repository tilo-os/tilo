//! An inline-editable label: reads as static text until the caller puts it into edit mode,
//! then becomes a real [`TextInput`].

use std::collections::HashMap;
use tilo_ui_base::{widget::AppModel, widget::ModelPath};

use taffy::{Dimension, NodeId, Size, Style, TaffyTree};
use vello::kurbo::{Affine, Point, Rect};
use winit::event::{ElementState, KeyEvent, MouseButton, WindowEvent};
use winit::keyboard::{Key, NamedKey};

use tilo_ui_base::theme::Theme;
use tilo_ui_base::widget::DrawChild;
use tilo_ui_base::widget::TaffyTreeExt;
use tilo_ui_base::{text_render::FontChoice, text_render::TextRenderer, text_render::TextStyle};
#[path = "editable_label_component.rs"]
mod component;
pub use component::EditableLabelProps;
use tilo_ui_base::widget::Widget;
use tilo_ui_controls::{widget::TextInput, widget::TextInputKind};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EditOutcome {
    None,
    Committed(String),
    Cancelled,
}

pub struct EditableLabel {
    id: String,
    accessible_name: Option<String>,
    semantic_target: Option<String>,
    value: String,
    /// Live only while editing; owns the caret/selection and every
    /// editing affordance.
    input: TextInput,
    editing: bool,
    /// An explicit family; otherwise the role's.
    family: Option<FontChoice>,
    role: tilo_ui_base::tokens::TextRole,
    style: TextStyle,
    /// The smallest target a pointer is given here: a finger's on a touchscreen.
    target: f32,
    /// What the host's pointers can do now: a coarse pointer, a finger's, is given a target it
    /// reaches as surely as a mouse's, whatever the theme's own metric says.
    interaction: tilo_ui_base::interaction::InteractionEnvironment,
    idle_color: Option<vello::peniko::Color>,
    rect: Rect,
    last_pointer: Point,
    outcome: EditOutcome,
    action: Option<tilo_ui_base::widget::ActionEmitter<String>>,
    renames: bool,
    last_press: Option<crate::time::Instant>,
    grow: bool,
    edits_on_click: bool,
    placeholder: Option<String>,
    edit_request: Option<tilo_ui_base::LocalState<bool>>,
    /// The text and style the last `measure` sized; the label needs measuring
    /// again only when either changed.
    measured: Option<(String, TextStyle)>,
    blank_clears: bool,
    edits: Option<tilo_ui_base::component::Bound<String>>,
    seen: u64,
    /// A new item's name, typed where the item will stand ([`Self::naming`]): the proposed name
    /// is given as it stands, and a blank one lets the item be.
    naming: bool,
    /// What letting an edit go (Escape, or a new item's blank name) tells the caller.
    on_cancel: Option<std::rc::Rc<dyn Fn()>>,

    dirty: bool,
}

impl EditableLabel {
    pub fn new(value: &str) -> Self {
        Self {
            dirty: true,
            id: String::new(),
            accessible_name: None,
            semantic_target: None,
            value: value.to_string(),
            input: TextInput::local().with_kind(TextInputKind::Name),
            editing: false,
            family: None,
            role: tilo_ui_base::tokens::TextRole::Body,
            style: tilo_ui_base::tokens::typography::stock()
                .style(tilo_ui_base::tokens::TextRole::Body),
            idle_color: None,
            rect: Rect::ZERO,
            last_pointer: Point::ZERO,
            outcome: EditOutcome::None,
            action: None,
            renames: false,
            last_press: None,
            grow: false,
            edits_on_click: false,
            placeholder: None,
            edit_request: None,
            measured: None,
            target: tilo_ui_base::tokens::Metrics::default().min_pointer_target,
            interaction: tilo_ui_base::interaction::InteractionEnvironment::default(),
            blank_clears: false,
            edits: None,
            seen: 0,
            naming: false,
            on_cancel: None,
        }
    }

    /// A new item named where it will stand (a new file in a folder's list): the field is open
    /// from the start on `draft`, the name proposed, which keeps what is typed however often the
    /// view is built again. Enter, or leaving the field, gives the name, the proposed one too,
    /// to [`Self::on_action`]; Escape or a blank name lets the item be ([`Self::on_cancel`]).
    #[must_use]
    pub fn naming(draft: &tilo_ui_base::LocalState<String>) -> Self {
        let mut label = Self::new("");
        label.input = TextInput::from_state(draft).with_kind(TextInputKind::Name);
        label.input.set_focus(true);
        label.input.request_focus();
        label.editing = true;
        label.naming = true;
        label
    }

    /// Choose the characters from `start` to `end` of the value being typed, so the first
    /// keystroke replaces them: a new file's name up to its extension.
    #[must_use]
    pub fn with_selection(mut self, start: usize, end: usize) -> Self {
        self.input.set_selection(start, end);
        self
    }

    /// Call `cancelled` when the edit is let go: Escape, or a new item's blank name.
    #[must_use]
    pub fn on_cancel(mut self, cancelled: impl Fn() + 'static) -> Self {
        self.on_cancel = Some(std::rc::Rc::new(cancelled));
        self
    }

    /// Report each committed name to the component binding `edits` as a described component
    /// does (the person's edits, never a name the view gave), and show a name it takes from
    /// elsewhere.
    #[must_use]
    pub fn on_edit(mut self, edits: tilo_ui_base::component::Bound<String>) -> Self {
        self.seen = edits.state.revision();
        self.edits = Some(edits);
        self
    }

    /// A name set elsewhere (renamed on another device) shows in place, unless the person is
    /// typing one now: their commit is the newer name.
    fn follow(&mut self) {
        let Some(edits) = &self.edits else {
            return;
        };
        let revision = edits.state.revision();
        if self.editing || revision == self.seen {
            return;
        }
        self.seen = revision;
        let given = edits.state.get();
        if given != self.value {
            self.value = given;
            self.measured = None;
            self.dirty = true;
        }
    }

    /// What it is set in.
    #[must_use]
    pub fn text_role(&self) -> tilo_ui_base::tokens::TextRole {
        self.role
    }

    /// Whether a single press begins an edit.
    #[must_use]
    pub fn edits_on_a_press(&self) -> bool {
        self.edits_on_click
    }

    /// Whether it takes the width the row leaves.
    #[must_use]
    pub fn is_filling(&self) -> bool {
        self.grow
    }

    /// The field takes no chrome of its own while it is edited: the surface the label stands in is
    /// the field's, so its value starts where the label's text did. A name renamed inside a pill
    /// it already stands in uses this, as an in-place rename in a list does.
    #[must_use]
    pub fn with_plain_field(mut self) -> Self {
        self.input.set_plain_chrome(true);
        self
    }

    /// The width the editing field keeps beside its value: its own insets and the carets at its
    /// ends. A surface as wide as the value plus this shows the whole value while it is typed,
    /// which is what a label sizing the surface it stands in has to give it.
    #[must_use]
    pub fn field_padding(&self, theme: &Theme) -> f64 {
        self.input.field_padding(theme)
    }

    /// Begin an edit when `request` is set, as a rename offered elsewhere (a context menu)
    /// asks; the label clears it once the edit is open.
    #[must_use]
    pub fn begins_editing_on(mut self, request: &tilo_ui_base::LocalState<bool>) -> Self {
        self.edit_request = Some(request.clone());
        self
    }

    /// Invoke `binding` with each committed value that differs from the one before: a
    /// rename is the app's own action.
    #[must_use]
    pub fn on_action(mut self, binding: tilo_actions::ActionBinding<String>) -> Self {
        self.action = Some(tilo_ui_base::widget::ActionEmitter::new(
            tilo_ui_controls::Bind::bound(binding),
        ));
        self
    }

    /// Begin an edit on a double click, the way a list renames its items in place.
    #[must_use]
    pub fn renames_on_double_click(mut self) -> Self {
        self.renames = true;
        self
    }

    /// Begin an edit on a single press, the way a document's title is renamed in place.
    #[must_use]
    pub fn edits_on_click(mut self) -> Self {
        self.edits_on_click = true;
        self
    }

    /// Commit a blank entry as an empty value rather than keeping the one before, for a
    /// name with a default behind it: clearing a tab's name gives it back its window's own
    /// title.
    #[must_use]
    pub fn clears_on_blank(mut self) -> Self {
        self.blank_clears = true;
        self
    }

    /// What the label reads, dimmed, while its value is empty: idle, and in its field while
    /// an edit is open with nothing typed yet.
    #[must_use]
    pub fn with_placeholder(mut self, placeholder: impl Into<String>) -> Self {
        let placeholder = placeholder.into();
        self.input.set_placeholder(&placeholder);
        self.placeholder = Some(placeholder);
        self
    }

    /// Take the width the row leaves, eliding a long value.
    #[must_use]
    pub fn filling(mut self) -> Self {
        self.grow = true;
        self
    }

    #[must_use]
    pub fn with_font_family(mut self, family: FontChoice) -> Self {
        self.input.set_font_family(Some(family.clone()));
        self.family = Some(family);
        self
    }

    /// Set the label in `role` (default [`tilo_ui_base::tokens::TextRole::Body`]), idle and while
    /// editing.
    #[must_use]
    pub fn with_text_role(mut self, role: tilo_ui_base::tokens::TextRole) -> Self {
        self.set_text_role(role);
        self
    }

    /// Change the label's role; see [`Self::with_text_role`].
    pub fn set_text_role(&mut self, role: tilo_ui_base::tokens::TextRole) {
        self.dirty = true;
        self.role = role;
        self.style = tilo_ui_base::tokens::typography::stock().style(role);
        self.input.set_text_role(role);
    }

    fn adopt_theme(&mut self, theme: &Theme) {
        let mut style = theme.text(self.role);
        if let Some(family) = &self.family {
            style = style.with_family(family.clone());
        }
        self.style = style;
        self.target = theme.tokens.metrics.min_pointer_target;
    }

    /// The label's band: the role's line, never under the smallest target a pointer is given,
    /// so a finger renames it as surely as a mouse: the theme's own metric and what the host's
    /// pointers need now, whichever is the larger.
    fn band(&self) -> f32 {
        self.style
            .line_height_px()
            .max(self.target)
            .max(self.interaction.minimum_target())
    }

    /// Hide the insertion caret beneath a modal without committing an edit.
    pub fn suppress_caret_paint(&mut self, suppressed: bool) {
        self.input.suppress_caret_paint(suppressed);
    }

    #[must_use]
    pub fn with_color(mut self, color: vello::peniko::Color) -> Self {
        self.idle_color = Some(color);
        self
    }

    #[must_use]
    pub fn with_id(mut self, id: &str) -> Self {
        self.id = id.to_string();
        self
    }

    #[must_use]
    pub fn with_accessible_name(mut self, name: impl Into<String>) -> Self {
        self.accessible_name = Some(name.into());
        self
    }

    /// Bind the editable surface to its current model identity. Changing the
    /// target retires semantic routes from the previously displayed model.
    pub fn set_semantic_target(&mut self, target: Option<String>) {
        self.dirty = true;
        self.semantic_target = target;
    }

    pub fn value(&self) -> &str {
        &self.value
    }

    /// The live field contents while editing, else the committed value.
    pub fn current_text(&self) -> &str {
        if self.editing {
            self.input.value()
        } else {
            &self.value
        }
    }

    fn shown_text(&self) -> &str {
        match &self.placeholder {
            Some(placeholder) if !self.editing && self.value.is_empty() => placeholder,
            _ => self.current_text(),
        }
    }

    /// Ignored while editing so it doesn't stomp the user's typing.
    pub fn set_value(&mut self, value: &str) {
        self.dirty = true;
        if !self.editing {
            self.value = value.to_string();
        }
    }

    pub fn is_editing(&self) -> bool {
        self.editing
    }

    /// What the last draw painted outside the label's rect: while it is being edited, what
    /// its field painted beyond it (a correction chip).
    #[must_use]
    pub fn overhang(&self) -> Option<Rect> {
        if self.editing {
            self.input.overhang()
        } else {
            None
        }
    }

    /// Selects the whole value so the first keystroke replaces it (native
    /// rename behaviour).
    pub fn begin_edit(&mut self) {
        self.input.set_text(&self.value);
        self.input.set_focus(true);
        self.input.select_all();
        self.editing = true;
        self.outcome = EditOutcome::None;
    }

    /// Begin an edit with an empty field, its placeholder showing, the way a name not given
    /// yet is entered: what is typed becomes the value, and a blank commit keeps the value
    /// it had.
    pub fn begin_blank_edit(&mut self) {
        self.input.set_text("");
        self.input.set_focus(true);
        self.editing = true;
        self.outcome = EditOutcome::None;
    }

    /// A blank entry keeps the previous value, unless the label
    /// [`Self::clears_on_blank`]. No-op when not editing.
    pub fn commit(&mut self) {
        if !self.editing {
            return;
        }
        let trimmed = self.input.value().trim().to_string();
        let takes = !trimmed.is_empty() || self.blank_clears;
        if self.naming && !takes {
            // A new item with no name is not made.
            self.cancel();
            return;
        }
        let changed = takes && trimmed != self.value;
        if takes {
            self.value = trimmed;
        }
        self.editing = false;
        self.input.set_focus(false);
        self.outcome = EditOutcome::Committed(self.value.clone());
        if changed && let Some(action) = self.action.as_mut() {
            let _ = action.emit(self.value.clone());
        }
        if changed && let Some(edits) = &self.edits {
            edits.edited(tilo_ui_base::component::Value::Text(self.value.clone()));
        }
    }

    /// No-op when not editing.
    pub fn cancel(&mut self) {
        if !self.editing {
            return;
        }
        self.editing = false;
        self.input.set_focus(false);
        self.outcome = EditOutcome::Cancelled;
        if let Some(cancelled) = &self.on_cancel {
            cancelled();
        }
    }

    pub fn take_outcome(&mut self) -> EditOutcome {
        std::mem::replace(&mut self.outcome, EditOutcome::None)
    }

    /// For callers embedding the label in their own immediate-mode chrome, without a taffy
    /// pass.
    pub fn apply_layout_external(&mut self, rect: Rect) {
        self.rect = rect;
        self.input.apply_layout_external(rect);
    }

    fn begin_on_press(
        &mut self,
        event: &WindowEvent,
        ctx: &mut tilo_ui_base::widget::EventCtx<'_>,
    ) {
        if !(self.renames || self.edits_on_click)
            || !matches!(
                event,
                WindowEvent::MouseInput {
                    state: ElementState::Pressed,
                    button: MouseButton::Left,
                    ..
                }
            )
            || !self.rect.contains(self.last_pointer)
        {
            return;
        }
        if self.edits_on_click {
            self.begin_edit();
            *ctx.focus_target = Some(ctx.node_id);
            *ctx.handled = true;
            return;
        }
        let now = crate::time::now();
        let second = self.last_press.is_some_and(|at| {
            now.saturating_duration_since(at) < tilo_ui_base::gesture::multi_click_interval()
        });
        self.last_press = if second { None } else { Some(now) };
        if second {
            self.begin_edit();
            *ctx.focus_target = Some(ctx.node_id);
            *ctx.handled = true;
        }
    }

    fn text_band(&self) -> (f64, f64) {
        let line_height = f64::from(self.style.line_height_px());
        let top = self.rect.y0 + (self.rect.height() - line_height) / 2.0;
        (top, line_height)
    }
}

impl Widget for EditableLabel {
    tilo_ui_base::described!();

    tilo_ui_base::provides!(dyn tilo_ui_base::widget::controls::ActionControls);

    fn own_page_title(&self) -> Option<String> {
        (self.role.heading_level() == Some(1))
            .then(|| self.value.trim().to_owned())
            .filter(|shown| !shown.is_empty())
    }

    fn sync(&mut self, _state: &AppModel, _path: &ModelPath) {
        self.follow();
    }

    fn set_interaction_environment(
        &mut self,
        environment: tilo_ui_base::interaction::InteractionEnvironment,
    ) {
        if self.interaction != environment {
            if !self.interaction.sizes_alike(environment) {
                self.measured = None;
                self.dirty = true;
            }
            self.interaction = environment;
        }
    }

    fn build_layout(
        &mut self,
        taffy: &mut TaffyTree<()>,
        theme: &Theme,
        node_map: &mut HashMap<NodeId, *mut dyn Widget>,
    ) -> NodeId {
        self.adopt_theme(theme);
        let style = Style {
            size: Size {
                width: Dimension::auto(),
                height: Dimension::length(self.band()),
            },
            flex_shrink: 1.0,
            flex_grow: if self.grow { 1.0 } else { 0.0 },
            min_size: Size {
                width: Dimension::length(0.0),
                height: Dimension::auto(),
            },
            ..Default::default()
        };
        taffy.widget_leaf(style, node_map, self)
    }

    fn measure(
        &mut self,
        _known: taffy::Size<Option<f32>>,
        _available: taffy::Size<taffy::AvailableSpace>,
        text_renderer: &mut TextRenderer,
    ) -> taffy::Size<f32> {
        let (w, _) = text_renderer.measure_style(self.shown_text(), None, &self.style);
        self.measured = Some((self.shown_text().to_owned(), self.style.clone()));
        taffy::Size {
            width: w + 4.0,
            height: self.band(),
        }
    }

    fn apply_layout(&mut self, taffy: &TaffyTree<()>, node: NodeId, origin: Point) {
        self.rect = tilo_ui_base::widget::layout_rect(taffy, node, origin);
        self.input.apply_layout_external(self.rect);
    }

    fn is_layout_dirty(&self) -> bool {
        self.rect == Rect::ZERO
            || self
                .measured
                .as_ref()
                .is_none_or(|(text, style)| text != self.shown_text() || *style != self.style)
    }

    fn draw(&mut self, ctx: &mut tilo_ui_base::draw::DrawCtx<'_>) {
        #[allow(
            unused_variables,
            unused_mut,
            reason = "a draw binds only the parts it uses"
        )]
        let (scene, transform, text_renderer, theme, mut env) = ctx.parts();
        self.adopt_theme(theme);
        if self.editing {
            self.input.apply_layout_external(self.rect);
            self.input
                .draw_child(scene, transform, text_renderer, theme, &env);
            return;
        }
        let (shown, color) = if self.value.is_empty() {
            match &self.placeholder {
                Some(placeholder) => (placeholder.as_str(), theme.text_tertiary),
                None => return,
            }
        } else {
            (
                self.value.as_str(),
                self.idle_color.unwrap_or(theme.text_primary),
            )
        };
        let (top, _lh) = self.text_band();
        #[allow(
            clippy::arithmetic_side_effects,
            reason = "kurbo Affine composition is floating-point matrix math; it cannot overflow or panic"
        )]
        let text_transform = transform * Affine::translate((self.rect.x0, top));
        #[allow(
            clippy::cast_possible_truncation,
            reason = "label width in logical pixels is far below f32::MAX for any realistic UI element"
        )]
        let width = self.rect.width() as f32 + 1.0;
        let shown = text_renderer.elide_to_width_style(shown, width, &self.style);
        text_renderer.draw_style(
            scene,
            &shown,
            color,
            text_transform,
            Some(width),
            &self.style,
        );
    }

    fn handle_event(&mut self, event: &WindowEvent, ctx: &mut tilo_ui_base::widget::EventCtx<'_>) {
        self.dirty = true;
        if let WindowEvent::CursorMoved { position, .. } = event {
            self.last_pointer = ctx.logical(position);
        }
        if !self.editing
            && let Some(request) = &self.edit_request
            && request.get()
        {
            request.set(false);
            self.begin_edit();
            *ctx.focus_target = Some(ctx.node_id);
        }
        if !self.editing {
            self.begin_on_press(event, ctx);
            return;
        }
        match event {
            WindowEvent::KeyboardInput {
                event:
                    KeyEvent {
                        logical_key: Key::Named(NamedKey::Enter),
                        state: ElementState::Pressed,
                        ..
                    },
                ..
            } => {
                self.commit();
                *ctx.handled = true;
            }
            WindowEvent::KeyboardInput {
                event:
                    KeyEvent {
                        logical_key: Key::Named(NamedKey::Escape),
                        state: ElementState::Pressed,
                        ..
                    },
                ..
            } => {
                self.cancel();
                *ctx.handled = true;
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Left,
                ..
            } if !self.rect.contains(self.last_pointer) => {
                self.commit();
            }
            WindowEvent::CursorMoved { .. } => {
                let was = *ctx.handled;
                self.input.handle_event(event, ctx);
                if !self.input.is_dragging() {
                    *ctx.handled = was;
                }
            }
            _ => {
                self.input.handle_event(event, ctx);
            }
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
        "EditableLabel"
    }

    fn test_id(&self) -> Option<&str> {
        if self.id.is_empty() {
            Some("editable_label")
        } else {
            Some(self.id.as_str())
        }
    }

    fn get_rect(&self) -> Rect {
        self.rect
    }

    fn cursor_shape(&self, point: Point) -> Option<winit::window::CursorIcon> {
        if (self.editing || self.edits_on_click) && self.rect.contains(point) {
            Some(winit::window::CursorIcon::Text)
        } else {
            None
        }
    }

    fn is_focusable(&self) -> bool {
        true
    }

    fn set_focus(&mut self, focused: bool) {
        self.dirty = true;
        if focused {
            if !self.editing {
                self.begin_edit();
            }
        } else if self.editing {
            self.commit();
        }
    }

    fn take_focus_request(&mut self) -> Option<String> {
        self.is_focused()
            .then(|| self.test_id().unwrap_or_default().to_owned())
    }

    fn is_focused(&self) -> bool {
        self.editing
    }

    fn ime_cursor_rect(&self) -> Option<Rect> {
        Widget::ime_cursor_rect(&self.input)
    }

    fn ime_edit_fingerprint(&self, key: &[u8; 32]) -> Option<[u8; 32]> {
        self.ime_cursor_rect()?;
        self.input.ime_edit_fingerprint(key)
    }

    fn ime_content(&self) -> Option<tilo_ui_base::ime::InputContent> {
        Widget::ime_content(&self.input)
    }

    fn wants_pointer_capture(&self) -> bool {
        self.editing && self.input.is_dragging()
    }

    fn accessibility(&self) -> Option<tilo_ui_base::a11y::AccessNode> {
        use tilo_ui_base::{a11y::AccessNode, a11y::AccessState, a11y::Role};
        let mut node = if self.editing {
            self.input.accessibility()?
        } else {
            if self.value.is_empty() && self.accessible_name.is_none() {
                return None;
            }
            AccessNode::new(Role::TextInput)
                .with_optional_value(Some(self.value.clone()))
                .with_state(AccessState::new().focusable(true))
        };
        node.name.clone_from(&self.accessible_name);
        if let Some(target) = &self.semantic_target {
            node = node
                .with_semantic_key(target.clone())
                .with_action_target(target.clone());
        }
        Some(node)
    }

    fn perform_semantic_action(
        &mut self,
        target: &str,
        action: &tilo_ui_base::a11y::Action,
        state: &mut tilo_ui_base::widget::Edits<'_>,
        path: &ModelPath,
    ) -> bool {
        self.semantic_target.as_deref() == Some(target)
            && self.perform_action(action, &[], state, path)
    }

    fn perform_action(
        &mut self,
        action: &tilo_ui_base::a11y::Action,
        _key_path: &[u64],
        state: &mut tilo_ui_base::widget::Edits<'_>,
        path: &ModelPath,
    ) -> bool {
        use tilo_ui_base::a11y::Action;
        let (state, path) = tilo_ui_base::doc::document(state, path);

        if matches!(action, Action::Focus | Action::Activate) {
            if !self.editing {
                self.begin_edit();
            }
            return true;
        }
        if !self.editing {
            match action {
                Action::SetValue(_) | Action::SetSelection { .. } => self.begin_edit(),
                _ => return false,
            }
        }
        Widget::perform_action(&mut self.input, action, &[], state, path)
    }
}

impl tilo_ui_base::widget::controls::ActionControls for EditableLabel {
    tilo_ui_base::optional_emitter_controls!();
    fn control_action_bindings(&self) -> Vec<tilo_ui_base::widget::ControlBindingMetadata> {
        let Some(action) = &self.action else {
            return Vec::new();
        };
        let control_id = self
            .semantic_target
            .as_deref()
            .or_else(|| self.test_id())
            .unwrap_or("editable_label");
        vec![action.metadata(control_id)]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use automerge::AutoCommit;
    use tilo_ui_base::presence::PresenceCtx;
    use tilo_ui_controls::testing::Dispatch;
    use vello::Scene;
    use winit::event::Modifiers;

    fn drive(el: &mut EditableLabel, doc: &mut AutoCommit, ev: &WindowEvent, m: Modifiers) -> bool {
        Dispatch::new().doc(doc).modifiers(m).send(el, ev).handled
    }

    use tilo_ui_base::synthetic_input::char_key;

    use tilo_ui_base::synthetic_input::named_key;

    use tilo_ui_base::synthetic_input::cursor_moved;

    use tilo_ui_base::synthetic_input::mouse_press;

    fn no_mods() -> Modifiers {
        Modifiers::default()
    }

    tilo_test_env::scenario! {
        /// An editable label.
        /// Each phase was a test of its own and builds its own fixture.
        fn an_editable_label_edits_commits_and_keeps_its_draft;

        // A frame re-solves the label's size only when what it shows changed,
        // not on every frame that moves it.
        phase keyboard_focus_opens_the_label_without_resetting_an_active_draft;
        {
            let mut label = EditableLabel::new("Old name");
            let mut doc = AutoCommit::new();
            label.set_focus(true);
            assert!(label.is_focused());
            drive(&mut label, &mut doc, &char_key("New name"), no_mods());
            label.set_focus(true);
            assert_eq!(label.current_text(), "New name");
            label.set_focus(false);
            assert_eq!(label.value(), "New name");
            assert_eq!(
                label.take_outcome(),
                EditOutcome::Committed("New name".into())
            );
        }

        phase editable_label_commits_on_enter_or_blur_and_cancels_on_escape;
        {
            fn blur_commit_saves_typed_value_on_click_outside() {
                let mut el = EditableLabel::new("Old Name");
                el.apply_layout_external(Rect::new(0.0, 0.0, 200.0, 30.0));
                let mut doc = AutoCommit::new();

                el.begin_edit();
                assert!(el.is_editing());

                drive(&mut el, &mut doc, &char_key("N"), no_mods());
                drive(&mut el, &mut doc, &char_key("e"), no_mods());
                drive(&mut el, &mut doc, &char_key("w"), no_mods());
                assert_eq!(
                    el.current_text(),
                    "New",
                    "typing replaced the selected value"
                );
                assert!(el.is_editing(), "still editing until a commit trigger");

                drive(&mut el, &mut doc, &cursor_moved(500.0, 500.0), no_mods());
                let consumed = drive(&mut el, &mut doc, &mouse_press(), no_mods());

                assert!(!el.is_editing(), "click outside ends the edit");
                assert_eq!(el.value(), "New", "blur committed the typed value");
                assert!(
                    !consumed,
                    "the outside click is not swallowed — it still reaches the host",
                );
                assert_eq!(el.take_outcome(), EditOutcome::Committed("New".into()));
                assert_eq!(
                    el.take_outcome(),
                    EditOutcome::None,
                    "outcome is rising-edge"
                );
            }

            fn enter_commits_and_consumes() {
                let mut el = EditableLabel::new("first");
                el.apply_layout_external(Rect::new(0.0, 0.0, 200.0, 30.0));
                let mut doc = AutoCommit::new();
                el.begin_edit();
                drive(&mut el, &mut doc, &char_key("z"), no_mods()); // replaces selection → "z"
                let consumed = drive(&mut el, &mut doc, &named_key(NamedKey::Enter), no_mods());
                assert!(consumed, "Enter is consumed");
                assert!(!el.is_editing());
                assert_eq!(el.value(), "z");
                assert_eq!(el.take_outcome(), EditOutcome::Committed("z".into()));
            }

            fn escape_cancels_and_keeps_previous_value() {
                let mut el = EditableLabel::new("keep me");
                el.apply_layout_external(Rect::new(0.0, 0.0, 200.0, 30.0));
                let mut doc = AutoCommit::new();
                el.begin_edit();
                drive(&mut el, &mut doc, &char_key("X"), no_mods()); // would-be new value
                let consumed = drive(&mut el, &mut doc, &named_key(NamedKey::Escape), no_mods());
                assert!(consumed, "Esc is consumed");
                assert!(!el.is_editing());
                assert_eq!(el.value(), "keep me", "cancel restores the previous value");
                assert_eq!(el.take_outcome(), EditOutcome::Cancelled);
            }

            fn blank_commit_keeps_previous_value() {
                let mut el = EditableLabel::new("Original");
                el.apply_layout_external(Rect::new(0.0, 0.0, 200.0, 30.0));
                let mut doc = AutoCommit::new();
                el.begin_edit(); // selects all
                drive(&mut el, &mut doc, &char_key(" "), no_mods()); // → " "
                drive(
                    &mut el,
                    &mut doc,
                    &named_key(NamedKey::Backspace),
                    no_mods(),
                ); // → ""
                assert_eq!(el.current_text(), "", "field is empty before commit");
                el.commit();
                assert_eq!(el.value(), "Original", "blank commit keeps the old value");
            }

            fn focus_loss_blur_commits() {
                let mut el = EditableLabel::new("before");
                el.apply_layout_external(Rect::new(0.0, 0.0, 200.0, 30.0));
                let mut doc = AutoCommit::new();
                el.begin_edit();
                drive(&mut el, &mut doc, &char_key("A"), no_mods()); // → "A"
                el.set_focus(false);
                assert!(!el.is_editing());
                assert_eq!(el.value(), "A");
                assert_eq!(el.take_outcome(), EditOutcome::Committed("A".into()));
            }

            blur_commit_saves_typed_value_on_click_outside();
            enter_commits_and_consumes();
            escape_cancels_and_keeps_previous_value();
            blank_commit_keeps_previous_value();
            focus_loss_blur_commits();
        }

        phase editable_label_draft_survives_modal_paint_and_selects_all;
        {
            fn modal_paint_suppression_retains_title_draft_and_selection() {
                let mut label = EditableLabel::new("Draft title");
                label.apply_layout_external(Rect::new(0.0, 0.0, 300.0, 50.0));
                label.begin_edit();
                let before = tilo_ui_base::widget::undo_points::get_state(&label.input);
                let mut renderer = tilo_ui_base::TextRenderer::new();
                let mut draw = |label: &mut EditableLabel| {
                    let mut scene = Scene::new();
                    label.draw(&mut tilo_ui_base::draw::DrawCtx::new(&mut scene, Affine::IDENTITY, &mut renderer, &Theme::dark(), PresenceCtx::empty().draw_env()));
                    scene.encoding().draw_tags.len()
                };
                let visible = draw(&mut label);
                label.suppress_caret_paint(true);
                assert_eq!(draw(&mut label).saturating_add(1), visible);
                assert!(label.is_editing());
                assert_eq!(tilo_ui_base::widget::undo_points::get_state(&label.input), before);
                assert_eq!(label.current_text(), "Draft title");
                label.suppress_caret_paint(false);
                assert_eq!(draw(&mut label), visible);
            }

            fn ctrl_a_selects_all_through_embedded_field() {
                let mut el = EditableLabel::new("hello world");
                el.apply_layout_external(Rect::new(0.0, 0.0, 300.0, 30.0));
                let mut doc = AutoCommit::new();
                el.begin_edit();
                drive(
                    &mut el,
                    &mut doc,
                    &named_key(NamedKey::ArrowRight),
                    no_mods(),
                );
                // Now Ctrl+A must reselect everything, then typing replaces it all.
                let mut ctrl = winit::keyboard::ModifiersState::empty();
                ctrl |= winit::keyboard::ModifiersState::CONTROL;
                drive(&mut el, &mut doc, &char_key("a"), Modifiers::from(ctrl));
                drive(&mut el, &mut doc, &char_key("Z"), no_mods());
                assert_eq!(
                    el.current_text(),
                    "Z",
                    "Ctrl+A selected the whole value so the next keystroke replaced it",
                );
            }

            modal_paint_suppression_retains_title_draft_and_selection();
            ctrl_a_selects_all_through_embedded_field();
        }

        phase the_idle_label_sets_in_its_roles_style;
        {
            let theme = Theme::dark().with_text_scale(2.0);
            let mut label =
                EditableLabel::new("Groceries").with_text_role(tilo_ui_base::tokens::TextRole::Title);
            let mut tree = TaffyTree::new();
            let node = label.build_layout(&mut tree, &theme, &mut HashMap::new());
            let style = theme.text(tilo_ui_base::tokens::TextRole::Title);
            assert_eq!(label.style, style, "weight, size and leading of the role");
            let height = tree.style(node).unwrap().size.height;
            assert_eq!(
                height,
                Dimension::length(
                    style
                        .line_height_px()
                        .max(theme.tokens.metrics.min_pointer_target)
                ),
                "the band is the role's scaled line"
            );
        }

        phase a_finger_gets_the_touchscreens_target;
        {
            let mut theme = Theme::light();
            theme.tokens.metrics.min_pointer_target = 48.0;
            let mut label = EditableLabel::new("Groceries");
            let mut tree = TaffyTree::new();
            let node = label.build_layout(&mut tree, &theme, &mut HashMap::new());
            assert_eq!(
                tree.style(node).unwrap().size.height,
                Dimension::length(48.0),
                "a label a finger renames is a finger's target tall"
            );
            // The host's pointer decides too: a coarse pointer's label is a finger's target
            // tall whatever the theme's own metric says.
            let mut label = EditableLabel::new("Groceries");
            label.set_interaction_environment(
                tilo_ui_base::interaction::InteractionEnvironment::TOUCH,
            );
            let mut tree = TaffyTree::new();
            let node = label.build_layout(&mut tree, &Theme::light(), &mut HashMap::new());
            assert_eq!(
                tree.style(node).unwrap().size.height,
                Dimension::length(48.0),
                "a coarse pointer's label is a finger's target tall"
            );
        }

        phase a_blank_edit_shows_the_placeholder_and_a_blank_commit_keeps_the_value;
        {
            let mut doc = AutoCommit::new();
            let mut el = EditableLabel::new("Untitled").with_placeholder("Untitled");
            el.apply_layout_external(Rect::new(0.0, 0.0, 200.0, 30.0));
            el.begin_blank_edit();
            assert!(el.is_editing());
            assert_eq!(el.current_text(), "", "the field opens empty");
            assert!(el.input.shows_placeholder(), "with the placeholder in it");
            drive(&mut el, &mut doc, &named_key(NamedKey::Enter), no_mods());
            assert_eq!(el.take_outcome(), EditOutcome::Committed("Untitled".into()));

            el.begin_blank_edit();
            for key in ["G", "o"] {
                drive(&mut el, &mut doc, &char_key(key), no_mods());
            }
            assert!(!el.input.shows_placeholder());
            drive(&mut el, &mut doc, &named_key(NamedKey::Enter), no_mods());
            assert_eq!(el.take_outcome(), EditOutcome::Committed("Go".into()));
            assert_eq!(el.value(), "Go");
        }

        phase a_label_that_clears_on_blank_commits_an_empty_value;
        {
            let mut doc = AutoCommit::new();
            let mut el = EditableLabel::new("Build").clears_on_blank();
            el.apply_layout_external(Rect::new(0.0, 0.0, 200.0, 30.0));
            el.begin_edit();
            drive(&mut el, &mut doc, &char_key(" "), no_mods());
            drive(&mut el, &mut doc, &named_key(NamedKey::Enter), no_mods());
            assert_eq!(el.take_outcome(), EditOutcome::Committed(String::new()));
            assert_eq!(el.value(), "");
        }

        phase a_name_set_elsewhere_shows_unless_the_person_is_typing_one;
        {
            let bound = tilo_ui_base::component::Bound::<String>::default();
            let mut label = EditableLabel::new("Old").on_edit(bound.clone());
            bound.state.set("New".to_owned());
            label.sync(&(), &());
            assert_eq!(label.value(), "New", "a name set elsewhere shows in place");
        }

        phase a_change_of_props_does_not_end_the_edit;
        {
            let bound = tilo_ui_base::component::Bound::<String>::default();
            let mut label = EditableLabel::new("Old").on_edit(bound.clone());
            label.begin_edit();
            let props = || crate::widget::EditableLabelProps {
                value: bound.clone(),
                ..Default::default()
            };
            bound.state.set("New".to_owned());
            assert!(
                <EditableLabel as tilo_ui_base::component::Described>::set_props(&mut label, props()),
                "a name set elsewhere is taken where it stands"
            );
            assert!(
                label.is_editing(),
                "the edit goes on while the name changes"
            );
            assert_eq!(label.value(), "Old", "the typing is not stomped");
            assert_eq!(label.current_text(), "Old");
        }
    }
}
