//! [`ReactionStripWidget`] — the reaction strip as a retained widget.

use std::collections::HashMap;
use std::rc::Rc;

use taffy::{NodeId, Style, TaffyTree};
use tilo_actions::reaction::{ReactionGroup, Reactor};
use vello::kurbo::{Point, Rect};
use winit::event::{ElementState, MouseButton, WindowEvent};
use winit::keyboard::{Key, NamedKey};

use super::{ReactionStrip, StripHit, StripMetrics, layout};
use tilo_member_types::MemberId;
use tilo_ui_base::paint::PaintCtx;
use tilo_ui_base::text_render::TextRenderer;
use tilo_ui_base::theme::Theme;
use tilo_ui_base::{
    widget::ActionEmitter, widget::ControlBindingKind, widget::ControlBindingMetadata,
    widget::EventCtx, widget::ModelPath, widget::TaffyTreeExt, widget::Widget,
};

/// A person reacting with an emoji (`react`), or taking their reaction
/// back: what a pill or a pick in the picker asks for.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ReactionToggle {
    pub emoji: String,
    pub react: bool,
}

/// The reactions to one thing, as a widget: pills that toggle your own reaction, and an add
/// button that asks for another emoji.
pub struct ReactionStripWidget {
    groups: Vec<ReactionGroup>,
    /// Who reacted with each emoji somewhere else, under a name of their own: a bridged
    /// account's reaction, shown on the member's pill of the same emoji or a pill of its own.
    relayed: Vec<(String, Vec<String>)>,
    me: Option<MemberId>,
    can_react: bool,
    names: Rc<dyn Fn(&Reactor) -> String>,
    strip: ReactionStrip,
    metrics: Option<StripMetrics>,
    place_again: bool,
    rect: Rect,
    hover: Option<Point>,
    focused: bool,
    /// The control the keyboard is on, among the strip's targets.
    focus_index: usize,
    toggles: Vec<ReactionToggle>,
    add_request: Option<Rect>,
    on_toggle: Option<Box<dyn FnMut(ReactionToggle)>>,
    /// Someone's face was chosen: who they are.
    on_person: Option<Box<dyn FnMut(&MemberId)>>,
    /// The emoji picker the add button opens, unless the host opens its own.
    picker: Option<tilo_ui_controls::widget::Popover<tilo_ui::widget::EmojiPicker>>,
    action: Option<ActionEmitter<ReactionToggle>>,
    test_id: Option<String>,
    /// The input it is used with: how large a target must be.
    interaction: tilo_ui_base::interaction::InteractionEnvironment,
    dirty: bool,
    layout_dirty: bool,
}

impl ReactionStripWidget {
    /// The reactions `groups` (from [`tilo_resource::Reactions::groups`]),
    /// seen by `me`.
    #[must_use]
    pub fn new(groups: Vec<ReactionGroup>, me: Option<MemberId>) -> Self {
        Self {
            groups,
            relayed: Vec::new(),
            me,
            can_react: true,
            names: Rc::new(|reactor: &Reactor| reactor.by.id().to_owned()),
            strip: ReactionStrip::new(),
            metrics: None,
            place_again: true,
            rect: Rect::ZERO,
            hover: None,
            focused: false,
            focus_index: 0,
            toggles: Vec::new(),
            add_request: None,
            on_toggle: None,
            on_person: None,
            picker:
                Some(
                    tilo_ui_controls::widget::Popover::with_content(
                        tilo_ui::widget::EmojiPicker::new(),
                    )
                    .with_label(tilo_ui_base::i18n::widget_format(
                        "emoji-chooser-title",
                        &[],
                    )),
                ),
            action: None,
            test_id: None,
            interaction: tilo_ui_base::interaction::InteractionEnvironment::default(),
            dirty: true,
            layout_dirty: true,
        }
    }

    /// How a reactor is named in a pill's tooltip (a member's display
    /// name); by default their id.
    #[must_use]
    pub fn with_names(mut self, names: impl Fn(&Reactor) -> String + 'static) -> Self {
        self.names = Rc::new(names);
        self
    }

    pub(crate) fn set_names(&mut self, names: impl Fn(&Reactor) -> String + 'static) {
        self.names = Rc::new(names);
    }

    /// Who the members that reacted are: the faces each pill ends in show them, in their
    /// colour and with their picture. A member it does not name shows the face their id gives.
    #[must_use]
    pub fn with_people(
        mut self,
        people: HashMap<MemberId, tilo_ui_base::component::Person>,
    ) -> Self {
        self.strip.set_people(people);
        self
    }

    pub(crate) fn set_people(
        &mut self,
        people: HashMap<MemberId, tilo_ui_base::component::Person>,
    ) {
        self.strip.set_people(people);
        self.dirty = true;
    }

    /// What choosing a member's face does: it says who they are.
    #[must_use]
    pub fn on_person(mut self, chosen: impl FnMut(&MemberId) + 'static) -> Self {
        self.on_person = Some(Box::new(chosen));
        self
    }

    pub(crate) fn set_on_person(&mut self, chosen: impl FnMut(&MemberId) + 'static) {
        self.on_person = Some(Box::new(chosen));
    }

    pub(crate) fn set_on_toggle(&mut self, toggle: impl FnMut(ReactionToggle) + 'static) {
        self.on_toggle = Some(Box::new(toggle));
    }

    pub(crate) fn set_groups(&mut self, groups: Vec<ReactionGroup>) {
        if self.groups == groups {
            return;
        }
        self.groups = groups;
        self.metrics = None;
        self.dirty = true;
        self.layout_dirty = true;
    }

    /// The reactions given elsewhere, each emoji with who gave it there under a name of their
    /// own.
    #[must_use]
    pub fn with_relayed(mut self, relayed: Vec<(String, Vec<String>)>) -> Self {
        self.relayed = relayed;
        self
    }

    pub(crate) fn set_relayed(&mut self, relayed: Vec<(String, Vec<String>)>) {
        if self.relayed != relayed {
            self.relayed = relayed;
            self.metrics = None;
            self.dirty = true;
            self.layout_dirty = true;
        }
    }

    #[must_use]
    pub fn can_react(mut self, can: bool) -> Self {
        self.set_can_react(can);
        self
    }

    pub(crate) fn set_can_react(&mut self, can: bool) {
        if self.can_react != can {
            self.can_react = can;
            self.layout_dirty = true;
        }
    }

    #[must_use]
    pub fn on_toggle(mut self, toggle: impl FnMut(ReactionToggle) + 'static) -> Self {
        self.on_toggle = Some(Box::new(toggle));
        self
    }

    #[must_use]
    pub fn on_action(mut self, binding: tilo_actions::ActionBinding<ReactionToggle>) -> Self {
        self.action = Some(ActionEmitter::new(tilo_ui_controls::Bind::bound(binding)));
        self
    }

    #[must_use]
    pub fn is_picking(&self) -> bool {
        self.picker
            .as_ref()
            .is_some_and(tilo_ui_controls::widget::Popover::is_open)
    }

    #[must_use]
    pub fn with_id(mut self, id: impl Into<String>) -> Self {
        self.test_id = Some(id.into());
        self
    }

    #[must_use]
    pub fn strip(&self) -> &ReactionStrip {
        &self.strip
    }

    pub fn take_toggles(&mut self) -> Vec<ReactionToggle> {
        std::mem::take(&mut self.toggles)
    }

    pub fn take_add_request(&mut self) -> Option<Rect> {
        self.add_request.take()
    }

    /// React with `emoji`, or take your reaction back when you reacted with
    /// it: what a pill does, and what the host does with a pick from the
    /// picker.
    pub fn toggle(&mut self, emoji: &str) {
        if !self.can_react {
            return;
        }
        let react = !self.groups.iter().any(|group| {
            group.emoji == emoji && self.me.as_ref().is_some_and(|me| group.includes(me))
        });
        let toggle = ReactionToggle {
            emoji: emoji.to_owned(),
            react,
        };
        if react {
            tilo_ui_base::emoji_catalogue::record_used(emoji);
        }
        if let Some(action) = &mut self.action
            && let Err(error) = action.emit(toggle.clone())
        {
            tracing::warn!(%error, "the reaction's action refused it");
        }
        if let Some(on_toggle) = &mut self.on_toggle {
            on_toggle(toggle.clone());
        }
        self.toggles.push(toggle);
        self.dirty = true;
    }

    fn activate(&mut self, hit: StripHit) {
        match hit {
            StripHit::Toggle(emoji) => self.toggle(&emoji),
            StripHit::Person(who) => {
                if let Some(chosen) = &mut self.on_person {
                    chosen(&who);
                }
            }
            StripHit::Add { anchor } => {
                self.add_request = Some(anchor);
                if let Some(picker) = &mut self.picker {
                    picker.set_anchor(anchor);
                    picker.content_mut().reopen();
                    picker.set_open(true);
                }
            }
        }
        self.dirty = true;
    }

    fn relayout(&mut self, text: &mut TextRenderer, theme: &Theme) {
        let metrics = StripMetrics::of(theme).with_faces();
        let laid = layout(
            &self.groups,
            &self.relayed,
            self.me.as_ref(),
            self.can_react,
            (self.rect.origin(), self.rect.width()),
            text,
            &metrics,
        )
        // A pill reads small and stands close to the next: its target keeps a finger's 48
        // however thin the pill is drawn, so two reactions never share a press.
        .with_minimum_target(f64::from(self.interaction.minimum_target()).max(48.0));
        self.strip.set_layout(laid, theme.motion());
        self.metrics = Some(metrics);
    }

    fn focused_hit(&self) -> Option<StripHit> {
        if !self.focused {
            return None;
        }
        self.strip
            .laid_out()
            .targets()
            .into_iter()
            .nth(self.focus_index)
            .map(|(_, hit)| hit)
    }
}

impl Widget for ReactionStripWidget {
    tilo_ui_base::described!();

    tilo_ui_base::provides!(dyn tilo_ui_base::widget::controls::ActionControls);

    fn build_layout(
        &mut self,
        taffy: &mut TaffyTree<()>,
        theme: &Theme,
        node_map: &mut HashMap<NodeId, *mut dyn Widget>,
    ) -> NodeId {
        let metrics = StripMetrics::of(theme).with_faces();
        self.place_again |= self.layout_dirty || self.metrics.as_ref() != Some(&metrics);
        self.metrics = Some(metrics);
        taffy.widget_leaf(Style::default(), node_map, self)
    }

    fn measure(
        &mut self,
        known: taffy::Size<Option<f32>>,
        available: taffy::Size<taffy::AvailableSpace>,
        text: &mut TextRenderer,
    ) -> taffy::Size<f32> {
        let Some(metrics) = self.metrics.clone() else {
            return taffy::Size::ZERO;
        };
        let width = known.width.map_or_else(
            || match available.width {
                taffy::AvailableSpace::Definite(width) => f64::from(width),
                _ => f64::INFINITY,
            },
            f64::from,
        );
        let laid = layout(
            &self.groups,
            &self.relayed,
            self.me.as_ref(),
            self.can_react,
            (Point::ZERO, width),
            text,
            &metrics,
        );
        let bounds = laid.bounds();
        taffy::Size {
            width: tilo_ui_base::num::f32_of_f64(bounds.width()),
            height: tilo_ui_base::num::f32_of_f64(bounds.height()),
        }
    }

    fn is_layout_dirty(&self) -> bool {
        self.layout_dirty
    }

    fn set_interaction_environment(
        &mut self,
        environment: tilo_ui_base::interaction::InteractionEnvironment,
    ) {
        if self.interaction != environment {
            self.interaction = environment;
            self.layout_dirty = true;
            self.dirty = true;
        }
        if let Some(picker) = &mut self.picker {
            picker.set_interaction_environment(environment);
        }
    }

    fn apply_layout(&mut self, taffy: &TaffyTree<()>, node: NodeId, origin: Point) {
        let rect = tilo_ui_base::widget::layout_rect(taffy, node, origin);
        let moved = self.rect != rect;
        self.place_again |= moved;
        self.dirty |= moved;
        self.rect = rect;
    }

    fn layout_measured(&mut self) {
        self.layout_dirty = false;
    }

    fn get_rect(&self) -> Rect {
        self.rect
    }

    fn draw(&mut self, ctx: &mut tilo_ui_base::draw::DrawCtx<'_>) {
        #[allow(
            unused_variables,
            unused_mut,
            reason = "a draw binds only the parts it uses"
        )]
        let (scene, transform, text, theme, mut env) = ctx.parts();
        if self.me.is_none()
            && let Some(own) = env.self_member.clone()
        {
            self.me = Some(own);
            self.place_again = true;
        }
        // Hover, focus and count animation need paint only. Reusing the
        // layout also avoids cloning the whole reactor list on every frame.
        if self.place_again || self.layout_dirty {
            self.relayout(text, theme);
            self.place_again = false;
        }
        let focus = self.focused_hit();
        self.strip.paint(
            &mut PaintCtx::new(scene, transform, text, theme),
            self.hover,
            focus.as_ref(),
        );
    }

    fn needs_redraw(&self) -> bool {
        self.dirty
            || self.strip.is_moving()
            || self.picker.as_ref().is_some_and(Widget::needs_redraw)
    }

    fn draw_overlay(&mut self, ctx: &mut tilo_ui_base::draw::DrawCtx<'_>) {
        #[allow(
            unused_variables,
            unused_mut,
            reason = "a draw binds only the parts it uses"
        )]
        let (scene, transform, text, theme, mut env) = ctx.parts();
        if let Some(picker) = &mut self.picker {
            picker.draw_overlay(&mut tilo_ui_base::draw::DrawCtx::new(
                scene,
                transform,
                text,
                theme,
                env.clone(),
            ));
        }
    }

    fn modal_capture(&self) -> Option<Rect> {
        self.picker.as_ref().and_then(Widget::modal_capture)
    }

    fn mark_drawn(&mut self) {
        self.dirty = false;
        if let Some(picker) = &mut self.picker {
            picker.mark_drawn();
        }
    }

    fn needs_animation_frame(&self) -> bool {
        self.strip.is_moving()
            || self
                .picker
                .as_ref()
                .is_some_and(Widget::needs_animation_frame)
    }

    fn handle_event(&mut self, event: &WindowEvent, ctx: &mut EventCtx<'_>) {
        if let Some(picker) = self.picker.as_mut().filter(|picker| picker.is_open()) {
            picker.handle_event(event, ctx);
            let mut picked = None;
            for event in picker.content_mut().take_events() {
                if let tilo_ui::widget::PickerEvent::Picked(emoji) = event {
                    picked = Some(emoji);
                }
                picker.close();
            }
            if !picker.content().is_open() {
                picker.close();
            }
            if let Some(emoji) = picked {
                self.toggle(&emoji);
            }
            self.dirty = true;
            return;
        }
        match event {
            WindowEvent::CursorMoved { position, .. } => {
                let point =
                    Point::new(position.x / ctx.scale_factor, position.y / ctx.scale_factor);
                let reach = self.strip.laid_out().reach().union(self.rect);
                let hover = reach.contains(point).then_some(point);
                if hover != self.hover {
                    let was = self.hover.and_then(|p| self.strip.hit(p));
                    self.hover = hover;
                    if hover.and_then(|p| self.strip.hit(p)) != was {
                        self.dirty = true;
                    }
                }
            }
            WindowEvent::CursorLeft { .. } => {
                if self.hover.take().is_some() {
                    self.dirty = true;
                }
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Left,
                ..
            } => {
                if let Some(hit) = self.hover.and_then(|p| self.strip.hit(p)) {
                    if let Some(index) = self
                        .strip
                        .laid_out()
                        .targets()
                        .iter()
                        .position(|(_, target)| *target == hit)
                    {
                        self.focus_index = index;
                    }
                    self.activate(hit);
                    *ctx.focus_target = Some(ctx.node_id);
                    *ctx.handled = true;
                }
            }
            WindowEvent::KeyboardInput { event, .. }
                if self.focused && event.state == ElementState::Pressed =>
            {
                let count = self.strip.laid_out().targets().len();
                match &event.logical_key {
                    Key::Named(NamedKey::ArrowLeft) if self.focus_index > 0 => {
                        self.focus_index -= 1;
                    }
                    Key::Named(NamedKey::ArrowRight) if self.focus_index + 1 < count => {
                        self.focus_index += 1;
                    }
                    Key::Named(NamedKey::Home) => self.focus_index = 0,
                    Key::Named(NamedKey::End) => self.focus_index = count.saturating_sub(1),
                    Key::Named(NamedKey::Enter | NamedKey::Space) => {
                        if let Some(hit) = self.focused_hit() {
                            self.activate(hit);
                        }
                    }
                    _ => return,
                }
                self.dirty = true;
                *ctx.handled = true;
            }
            _ => {}
        }
    }

    fn cursor_shape(&self, point: Point) -> Option<winit::window::CursorIcon> {
        self.strip
            .hit(point)
            .map(|_| winit::window::CursorIcon::Pointer)
    }

    fn tooltip_target_at(&self, point: Point) -> Option<(Rect, String)> {
        let names = Rc::clone(&self.names);
        self.strip.tooltip_at(point, &move |reactor| names(reactor))
    }

    fn is_focusable(&self) -> bool {
        self.can_react
    }

    fn set_focus(&mut self, focused: bool) {
        if self.focused != focused {
            self.focused = focused;
            self.dirty = true;
        }
    }

    fn is_focused(&self) -> bool {
        self.focused
    }

    fn accessibility(&self) -> Option<tilo_ui_base::a11y::AccessNode> {
        let mut children = self.strip.accessibility();
        if let Some(picker) = self.picker.as_ref().filter(|picker| picker.is_open()) {
            children.extend(picker.content().accessibility());
        }
        Some(
            tilo_ui_base::a11y::AccessNode::new(tilo_ui_base::a11y::Role::Group)
                .with_bounds(self.rect)
                .with_children(children),
        )
    }

    fn perform_action(
        &mut self,
        action: &tilo_ui_base::a11y::Action,
        key_path: &[u64],
        _state: &mut tilo_ui_base::widget::Edits<'_>,
        _path: &ModelPath,
    ) -> bool {
        if !matches!(
            action,
            tilo_ui_base::a11y::Action::Activate | tilo_ui_base::a11y::Action::ToggleCheck
        ) {
            return false;
        }
        let Some(key) = key_path.first() else {
            return false;
        };
        let laid = self.strip.laid_out();
        let faces = laid
            .member_faces()
            .into_iter()
            .map(|(_, who)| StripHit::Person(who));
        let hit = laid
            .targets()
            .into_iter()
            .map(|(_, hit)| hit)
            .chain(faces)
            .find(|hit| match hit {
                StripHit::Toggle(emoji) => {
                    tilo_ui_base::a11y::hash_key(&("reaction", emoji)) == *key
                }
                StripHit::Add { .. } => tilo_ui_base::a11y::hash_key(&"reaction-add") == *key,
                StripHit::Person(who) => {
                    tilo_ui_base::a11y::hash_key(&("reaction-person", who.id())) == *key
                }
            });
        match hit {
            Some(hit) => {
                self.activate(hit);
                true
            }
            None => false,
        }
    }

    fn name(&self) -> &'static str {
        "ReactionStrip"
    }

    fn test_id(&self) -> Option<&str> {
        self.test_id.as_deref()
    }
}

impl tilo_ui_base::widget::controls::ActionControls for ReactionStripWidget {
    tilo_ui_base::optional_emitter_controls!();
    fn control_action_bindings(&self) -> Vec<ControlBindingMetadata> {
        let control_id = self.test_id().unwrap_or("reaction_strip");
        if let Some(action) = &self.action {
            vec![action.metadata(control_id)]
        } else {
            vec![ControlBindingMetadata {
                control_id: control_id.to_string(),
                kind: ControlBindingKind::SemanticAction(control_id.to_string()),
            }]
        }
    }
}
