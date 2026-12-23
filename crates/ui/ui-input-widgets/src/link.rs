//! A hyperlink: your colour with an underline, theme-driven, that opens a URL when clicked,
//! activated by keyboard (Enter / Space), or triggered by an assistive-technology
//! `Activate`.

use std::sync::Arc;
use taffy::{AvailableSpace, Dimension, NodeId, Size, Style, TaffyTree};
use tilo_ui_base::icons::Icon;
use tilo_ui_base::motion::{Mark, frame_now, input_source};
use tilo_ui_base::widget::ModelPath;
use tilo_ui_base::{num::f32_of_f64, richtext::RichTextLayout, text_render::TextWrapMode};
use tilo_ui_controls::widget::activation::{Act, Targets};
use tilo_ui_controls::widget::chip::{
    ChipFace, ChipLead, ChipStyle, PillMetrics, PillPaint, paint_pill,
};
use vello::kurbo::{Affine, Line, Point, Rect, Stroke};
use winit::event::WindowEvent;

use tilo_ui_base::theme::Theme;
use tilo_ui_base::tokens::TextRole;
use tilo_ui_base::widget::TaffyTreeExt;
use tilo_ui_base::widget::Widget;
use tilo_ui_base::{
    component::Builders, component::Component, component::Described, component::Event,
    component::ResourceId, text_render::TextRenderer, text_render::TextStyle,
};

/// The key of the link's "Copy link" action in its accessibility tree: the one child a link
/// adds beside itself, so a menu, a screen reader and an agent find the address to copy.
const COPY_CHILD: u64 = 0;

// Keep line geometry only for links that need it. Hover and keyboard focus
// change the ink but leave the shaped label alone.
struct WrappedLabel {
    width: u32,
    epoch: Arc<()>,
    layout: RichTextLayout,
    lines: Vec<(f32, f32, f32, f32)>,
}

// Ordinary inline links pay nothing for shaping or animating a pill.
struct ActionFace {
    metrics: PillMetrics,
    height: f32,
    highlight: Mark,
}

pub struct Link {
    face: Option<Box<ActionFace>>,
    wrapped: Option<Box<WrappedLabel>>,
    props: LinkProps,
    style: TextStyle,
    rect: Rect,
    pointer: Targets,
    is_focused: bool,
    enabled: bool,
    last_activated: Option<String>,
    action: Option<tilo_ui_base::widget::ActionEmitter<()>>,
    dirty: bool,
    last_state: (bool, bool, bool),
    click: Option<Box<dyn FnMut()>>,
    id: Option<String>,
    interaction: tilo_ui_base::interaction::InteractionEnvironment,
}

impl Link {
    /// A link whose visible text is the URL itself.
    pub fn new(url: &str) -> Self {
        Self {
            wrapped: None,
            face: None,
            props: LinkProps {
                url: url.to_string(),
                label: Some(url.to_string()),
                ..LinkProps::default()
            },
            style: tilo_ui_base::tokens::typography::stock().style(TextRole::Body),
            rect: Rect::ZERO,
            pointer: Targets::default(),
            is_focused: false,
            enabled: true,
            last_activated: None,
            action: None,
            dirty: true,
            last_state: (false, false, false),
            click: None,
            id: None,
            interaction: tilo_ui_base::interaction::InteractionEnvironment::default(),
        }
    }

    /// A link that runs an exported action instead of opening a URL ("Search everywhere",
    /// "Open in Files"): link-shaped navigation inside Tilo.
    pub fn action(label: &str, binding: tilo_actions::ActionBinding<()>) -> Self {
        let mut link = Self::new("");
        link.props.label = Some(label.to_owned());
        link.action = Some(tilo_ui_base::widget::ActionEmitter::new(
            tilo_ui_controls::Bind::bound(binding),
        ));
        link
    }

    /// Run `binding` when activated, instead of opening the URL.
    #[must_use]
    pub fn on_action(mut self, binding: tilo_actions::ActionBinding<()>) -> Self {
        self.action = Some(tilo_ui_base::widget::ActionEmitter::new(
            tilo_ui_controls::Bind::bound(binding),
        ));
        self
    }

    fn effectively_enabled(&self) -> bool {
        self.enabled
            && self
                .action
                .as_ref()
                .is_none_or(tilo_ui_base::widget::ActionEmitter::is_available)
    }

    /// The URL is still what opens and what the accessible value reports.
    #[must_use]
    pub fn with_label(mut self, label: &str) -> Self {
        self.wrapped = None;
        self.props.label = Some(label.to_owned());
        self
    }

    /// Set the link in `role` (default [`TextRole::Body`]), usually the role of the text
    /// around it.
    #[must_use]
    pub fn with_text_role(mut self, role: TextRole) -> Self {
        self.wrapped = None;
        self.props.role = role;
        self.style = tilo_ui_base::tokens::typography::stock().style(role);
        self
    }

    /// Run `f` when the link is pressed, instead of opening its address.
    #[must_use]
    pub fn on_click(mut self, f: impl FnMut() + 'static) -> Self {
        self.click = Some(Box::new(f));
        self
    }

    /// Give it a stable identity, for tests, captures and agents.
    #[must_use]
    pub fn with_id(mut self, id: &str) -> Self {
        self.id = Some(id.to_owned());
        self
    }

    /// Show another address in place.
    pub fn set_url(&mut self, url: &str) {
        let was_its_own_label = self.label_text() == self.props.url.as_str();
        self.wrapped = None;
        url.clone_into(&mut self.props.url);
        if was_its_own_label {
            self.props.label = Some(url.to_owned());
        }
        self.dirty = true;
    }

    /// Say something else in place.
    pub fn set_label(&mut self, label: &str) {
        self.wrapped = None;
        self.props.label = Some(label.to_owned());
        self.dirty = true;
    }

    fn touch_side(&self) -> f32 {
        if self.interaction.supports_hover() {
            0.0
        } else {
            self.interaction.minimum_target()
        }
    }

    /// What a press lands on: its face, grown to the host's minimum target about its
    /// centre, so a finger meets it however thin its line is.
    #[must_use]
    pub fn target(&self) -> Rect {
        self.interaction.minimum_target_rect(self.rect)
    }

    /// Whether what a press does is a view's event.
    #[must_use]
    pub fn has_action(&self) -> bool {
        self.click.is_some() || self.action.is_some()
    }

    pub fn url(&self) -> &str {
        &self.props.url
    }

    pub fn label(&self) -> &str {
        self.label_text()
    }

    /// What it shows: its label, or the address when it has none.
    fn label_text(&self) -> &str {
        self.props.label.as_deref().unwrap_or(&self.props.url)
    }

    pub fn last_activated(&self) -> Option<&str> {
        self.last_activated.as_deref()
    }

    /// Put the address it goes to on the person's clipboard, as its "Copy link" action does:
    /// the address every other thing about the link reports, not the words it shows.
    pub fn copy_address(&self) {
        if !self.props.url.is_empty() {
            tilo_ui_base::text_selection::clipboard_copy(&self.props.url);
        }
    }

    /// The link's own "Copy link", for a link that goes somewhere: the row a context menu over it
    /// shows beside its owner's, and the child its accessibility tree publishes.
    fn copy_action(&self) -> Option<tilo_ui_base::widget::OwnAction> {
        (!self.props.url.is_empty()).then(|| {
            tilo_ui_base::widget::OwnAction::new(
                tilo_ui_base::i18n::widget_format("widget-copy-link", &[]),
                vec![COPY_CHILD],
            )
        })
    }

    /// Bypasses taffy — mirrors
    /// [`TextInput::apply_layout_external`](tilo_ui_controls::widget::TextInput) for parents that lay
    /// children out by hand.
    pub fn apply_layout_external(&mut self, rect: Rect) {
        if rect != self.rect {
            self.rect = rect;
            self.dirty = true;
        }
    }

    /// Hovered, pressed and focused, as last drawn.
    fn look(&self) -> (bool, bool, bool) {
        (
            self.pointer.hovered().is_some(),
            self.pointer.pressed().is_some(),
            self.is_focused,
        )
    }

    /// Single entry point shared by mouse, keyboard and AT so all three paths behave identically.
    pub fn activate(&mut self) {
        if !self.effectively_enabled() {
            return;
        }
        if let Some(click) = &mut self.click {
            click();
            return;
        }
        if let Some(action) = &mut self.action {
            if let Err(error) = action.emit(()) {
                tracing::warn!(%error, "action-bound link refused its arguments");
            }
            return;
        }
        self.last_activated = Some(self.props.url.clone());
        tilo_ui_base::platform::os_open(&self.props.url);
    }
}

impl tilo_ui_base::widget::controls::ActionControls for Link {
    tilo_ui_base::optional_emitter_controls!(ownership);
    fn control_action_bindings(&self) -> Vec<tilo_ui_base::widget::ControlBindingMetadata> {
        self.action
            .as_ref()
            .map(|action| vec![action.metadata(self.label_text().to_owned())])
            .unwrap_or_default()
    }
    fn has_action_control_bindings(&self) -> bool {
        self.action.is_some()
    }
    fn refresh_control_action_availability(
        &mut self,
        allowed: &std::collections::HashSet<tilo_actions::ActionAddress>,
    ) {
        if let Some(action) = &mut self.action {
            action.refresh_availability(allowed);
            self.dirty = true;
        }
    }
}

impl Widget for Link {
    tilo_ui_base::described!();

    tilo_ui_base::provides!(dyn tilo_ui_base::widget::controls::ActionControls);

    fn build_layout(
        &mut self,
        taffy: &mut TaffyTree<()>,
        theme: &Theme,
        node_map: &mut std::collections::HashMap<NodeId, *mut dyn Widget>,
    ) -> NodeId {
        let mut style = theme
            .text(self.props.role)
            .with_wrap_mode(TextWrapMode::WordOrGlyph);
        if self.label_text() == self.props.url {
            style = style.with_kind(tilo_ui_base::text_render::TextKind::Url);
        }
        if style != self.style {
            self.wrapped = None;
            self.style = style;
            self.dirty = true;
        }
        if self.props.icon.is_some() {
            let metrics = PillMetrics::of(theme, self.props.role);
            let height =
                f32_of_f64(ChipFace::height(theme)).max(theme.tokens.metrics.min_pointer_target);
            let face = self.face.get_or_insert_with(|| {
                Box::new(ActionFace {
                    metrics: metrics.clone(),
                    height,
                    highlight: Mark::at(false),
                })
            });
            face.metrics = metrics;
            face.height = height;
        } else {
            self.face = None;
        }
        let style = Style {
            size: Size::auto(),
            min_size: Size {
                width: Dimension::length(self.touch_side()),
                height: Dimension::auto(),
            },
            flex_grow: 0.0,
            ..Default::default()
        };
        taffy.widget_leaf(style, node_map, self)
    }

    fn measure(
        &mut self,
        known: taffy::Size<Option<f32>>,
        available: taffy::Size<taffy::AvailableSpace>,
        text_renderer: &mut TextRenderer,
    ) -> taffy::Size<f32> {
        let width = known
            .width
            .or(match available.width {
                AvailableSpace::Definite(w) => Some(w),
                AvailableSpace::MinContent | AvailableSpace::MaxContent => None,
            })
            .filter(|w| *w > 0.);
        if let (Some(face), Some(icon)) = (&self.face, self.props.icon) {
            let natural = face.metrics.intrinsic_width(
                self.label_text(),
                ChipLead::Glyph(icon),
                false,
                0.0,
                text_renderer,
            );
            return Size {
                width: f32_of_f64(natural)
                    .min(width.unwrap_or(f32::INFINITY))
                    .max(self.touch_side()),
                height: face.height.max(self.touch_side()),
            };
        }
        let (w, h) = text_renderer.measure_style(self.label_text(), width, &self.style);
        // Adjacent links such as Call and Text must reserve their touch
        // targets before the row wraps. Expanding after layout alone can
        // put a tap inside both links.
        let side = self.touch_side();
        taffy::Size {
            // A fractional intrinsic width can round down at paint time and
            // strand the last glyph of a short action on a second line.
            width: w.ceil().min(width.unwrap_or(f32::INFINITY)).max(side),
            height: h.max(side),
        }
    }

    #[allow(
        clippy::float_cmp,
        reason = "dirty-checking wants exact equality against the previous layout, not a fuzzy tolerance"
    )]
    fn apply_layout(&mut self, taffy: &TaffyTree<()>, node: NodeId, origin: Point) {
        let new_rect = tilo_ui_base::widget::layout_rect(taffy, node, origin);
        if new_rect.width() != self.rect.width() || new_rect.height() != self.rect.height() {
            self.dirty = true;
        }
        self.rect = new_rect;
    }

    #[allow(
        clippy::arithmetic_side_effects,
        reason = "the `transform * Affine::translate(..)` call below composes 2D transforms via kurbo's float `Mul` impl, which cannot overflow, wrap, or panic like integer arithmetic"
    )]
    fn draw(&mut self, ctx: &mut tilo_ui_base::draw::DrawCtx<'_>) {
        #[allow(
            unused_variables,
            unused_mut,
            reason = "a draw binds only the parts it uses"
        )]
        let (scene, transform, text_renderer, theme, mut env) = ctx.parts();
        self.last_state = self.look();
        if let (Some(face), Some(icon)) = (&mut self.face, self.props.icon) {
            let now = frame_now();
            let (hover, pressed, focused) = self.last_state;
            let lit = hover || pressed || (focused && tilo_ui_base::focus_visible::shown());
            if face.highlight.is_on() != lit {
                face.highlight.set(lit, theme.motion(), input_source(), now);
            }
            let selecting = face
                .highlight
                .is_moving(now)
                .then(|| face.highlight.level(now));
            let mut pill = PillPaint::new(self.rect, self.label_text(), ChipStyle::Neutral);
            pill.lead = ChipLead::Glyph(icon);
            pill.role = self.props.role;
            pill.selected = lit;
            pill.selecting = selecting;
            pill.hovered = pressed;
            paint_pill(&pill, scene, transform, text_renderer, theme);
            if focused && tilo_ui_base::focus_visible::shown() {
                tilo_ui_controls::widget::paint_focus_ring(
                    scene,
                    transform,
                    self.rect,
                    self.rect.height() / 2.0,
                    theme,
                );
            }
            return;
        }
        // A link reads in your colour, apart from the words around it; held down it dims, so a
        // press answers before the page it opens does.
        let colors = &theme.tokens.colors;
        let ink = colors.ink_on_any(
            &[colors.surfaces.content],
            colors.intent.accent_ink,
            tilo_ui_base::tokens::colors::ON_FILL_MIN_CONTRAST,
        );
        let color = if self.pointer.pressed().is_some() {
            tilo_ui_base::tokens::colors::mix8(ink, colors.surfaces.content, 0.35)
        } else {
            ink
        };
        let width = f32_of_f64(self.rect.width());
        if width <= 0. {
            return;
        }
        let label = self.label_text();
        let (tw, th) = text_renderer.measure_style(label, Some(width), &self.style);
        let (tw, th) = (f64::from(tw), f64::from(th));
        let side = f64::from(self.touch_side());
        let x0 = self.rect.x0 + (side.min(self.rect.width()) - tw).max(0.0) * 0.5;
        let y0 = self.rect.y0 + (side.min(self.rect.height()) - th).max(0.0) * 0.5;
        let origin = transform * Affine::translate((x0, y0));
        let stroke = Stroke::new(if self.pointer.hovered().is_some() {
            1.6
        } else {
            1.0
        });
        let underline = |scene: &mut vello::Scene, left, right, bottom: f64| {
            let y = bottom - 1.5;
            scene.stroke(
                &stroke,
                origin,
                color,
                None,
                &Line::new((left, y), (right, y)),
            );
        };
        if th > f64::from(self.style.line_height_px()) + 0.5 {
            if self.wrapped.as_ref().is_none_or(|cached| {
                cached.width != width.to_bits()
                    || !Arc::ptr_eq(&cached.epoch, text_renderer.layout_epoch())
            }) {
                let emoji = text_renderer.browser_color_emoji_installed();
                let layout = RichTextLayout::shape_plain_browser(
                    &mut text_renderer.font_system,
                    label,
                    &self.style,
                    Some(width),
                    emoji,
                );
                text_renderer.note_browser_rich_layout(&layout);
                self.wrapped = Some(Box::new(WrappedLabel {
                    width: width.to_bits(),
                    epoch: Arc::clone(text_renderer.layout_epoch()),
                    lines: layout.selection_rects(0, label.len()),
                    layout,
                }));
            }
            if let Some(wrapped) = &self.wrapped {
                text_renderer.draw_rich(scene, &wrapped.layout, origin, color);
                for &(left, _, right, bottom) in &wrapped.lines {
                    underline(scene, f64::from(left), f64::from(right), f64::from(bottom));
                }
            }
        } else {
            text_renderer.draw_style(scene, label, color, origin, Some(width), &self.style);
            underline(scene, 0., tw, th);
        }

        if self.is_focused && tilo_ui_base::focus_visible::shown() {
            // The ring every control wears, round the words.
            let pad = 2.0;
            tilo_ui_controls::widget::paint_focus_ring(
                scene,
                transform,
                Rect::new(x0 - pad, y0 - pad, x0 + tw + pad, y0 + th + pad),
                f64::from(theme.tokens.radii.item),
                theme,
            );
        }
    }

    fn needs_animation_frame(&self) -> bool {
        self.face
            .as_ref()
            .is_some_and(|face| face.highlight.is_moving(frame_now()))
    }

    fn needs_redraw(&self) -> bool {
        self.dirty || self.look() != self.last_state || self.needs_animation_frame()
    }

    /// A link the frame left out (scrolled out of its view) shows nothing that could be stale:
    /// it rests as it stands, and is drawn whole once it comes back into view.
    fn mark_drawn(&mut self) {
        self.dirty = false;
        self.last_state = self.look();
    }

    fn is_layout_dirty(&self) -> bool {
        self.rect == Rect::ZERO
    }

    fn handle_event(&mut self, event: &WindowEvent, ctx: &mut tilo_ui_base::widget::EventCtx<'_>) {
        if !self.enabled {
            return;
        }
        let target = [((), self.target())];
        let key = self.id.as_deref().unwrap_or(&self.props.url);
        match self.pointer.handle(event, ctx, key, &target) {
            Some(Act::Held(())) if self.effectively_enabled() => {
                *ctx.focus_target = Some(ctx.node_id);
            }
            Some(Act::Click(())) if self.effectively_enabled() => self.activate(),
            Some(Act::Click(())) => {
                // The person may not run it here: the press is sent, to be refused with why.
                if let Some(action) = &mut self.action
                    && let Err(error) = action.press(())
                {
                    tracing::warn!(%error, "action-bound link refused its arguments");
                }
            }
            _ => {}
        }
    }

    fn set_interaction_environment(
        &mut self,
        environment: tilo_ui_base::interaction::InteractionEnvironment,
    ) {
        self.interaction = environment;
        if !environment.supports_hover() {
            self.pointer.rehover(&[]);
        }
    }

    fn name(&self) -> &'static str {
        "Link"
    }

    fn test_id(&self) -> Option<&str> {
        Some(self.label_text())
    }

    fn get_rect(&self) -> Rect {
        self.rect
    }

    fn cursor_shape(&self, point: Point) -> Option<winit::window::CursorIcon> {
        if self.enabled && self.target().contains(point) {
            Some(winit::window::CursorIcon::Pointer)
        } else {
            None
        }
    }

    fn is_focusable(&self) -> bool {
        self.effectively_enabled()
    }
    fn set_focus(&mut self, focused: bool) {
        self.is_focused = focused;
    }
    fn is_focused(&self) -> bool {
        self.is_focused
    }
    fn is_enabled(&self) -> bool {
        self.effectively_enabled()
    }

    fn perform_action(
        &mut self,
        action: &tilo_ui_base::a11y::Action,
        key_path: &[u64],
        _state: &mut tilo_ui_base::widget::Edits<'_>,
        _root: &ModelPath,
    ) -> bool {
        use tilo_ui_base::a11y::Action;
        if !self.enabled {
            return false;
        }
        // The link's own "Copy link", the child its tree names: an agent or an assistive
        // technology copies what it goes to without opening it.
        if key_path == [COPY_CHILD]
            && matches!(action, Action::Activate)
            && !self.props.url.is_empty()
        {
            self.copy_address();
            return true;
        }
        match action {
            Action::Activate => {
                self.activate();
                true
            }
            _ => false,
        }
    }

    fn own_actions(&self) -> Vec<tilo_ui_base::widget::OwnAction> {
        self.copy_action().into_iter().collect()
    }

    fn accessibility(&self) -> Option<tilo_ui_base::a11y::AccessNode> {
        use tilo_ui_base::{a11y::AccessNode, a11y::AccessState, a11y::Role};
        let mut node = AccessNode::new(Role::Link)
            .with_name(self.label_text().to_owned())
            .with_bounds(self.target())
            .with_optional_value((!self.props.url.is_empty()).then(|| self.props.url.clone()))
            .with_state(
                AccessState::new()
                    .focusable(self.is_focusable())
                    .focused(self.is_focused())
                    .disabled(!self.is_enabled()),
            );
        // "Copy link" is an action of the link itself, so a context menu, a screen reader and
        // an agent copy its address the same way, and none of them opens it.
        if let Some(copy) = self.copy_action() {
            node = node.with_children(vec![
                AccessNode::new(Role::Button)
                    .with_key(COPY_CHILD)
                    .with_name(copy.name)
                    .with_state(AccessState::new().focusable(true)),
            ]);
        }
        let node = node.with_keyed_action_routes(self.id.as_deref().unwrap_or("link"));
        // A link its app names keeps that name across frames, so what it offers of its own (its
        // "Copy link") is published where an agent reaches it.
        Some(match &self.id {
            Some(id) => node.with_semantic_key(id),
            None => node,
        })
    }
}

/// A hyperlink: primary ink with an underline, opening what it names when pressed.
#[derive(Component, Builders)]
#[component(name = "Link", role = "Link", label = "label", presents = "item")]
#[builders(widget = Link, touch = "self.dirty = true")]
pub struct LinkProps {
    /// The address it opens (usually also what it says).
    #[component(required, positional)]
    #[component(data)]
    #[builders(keep)]
    pub url: String,
    /// What it shows, when that is not the address: "The docs".
    #[builders(keep)]
    pub label: Option<String>,
    /// A glyph makes a short standalone destination a pill, keeping the link's address and actions.
    pub icon: Option<Icon>,
    /// The resource it goes to: activating it opens the resource.
    pub item: Option<ResourceId>,
    /// What it is set in: `body` unless said.
    pub role: TextRole,
    /// It was pressed: what pressing it does, instead of opening its address.
    #[component(event)]
    #[builders(keep)]
    pub activate: Event,
}

impl Default for LinkProps {
    fn default() -> Self {
        Self {
            url: String::new(),
            label: None,
            item: None,
            icon: None,
            role: TextRole::Body,
            activate: Event::None,
        }
    }
}

impl Described for Link {
    type Props = LinkProps;

    fn from_props(key: &str, props: LinkProps) -> Self {
        let LinkProps {
            url,
            label,
            role,
            icon,
            activate,
            ..
        } = props;
        let mut link = Self::new(&url).with_id(key).with_text_role(role);
        link.props.icon = icon;
        if let Some(label) = label {
            link = link.with_label(&label);
        }
        if let Some(mut pressed) = activate.handler() {
            link = link.on_click(move || pressed());
        }
        link
    }

    fn set_props(&mut self, props: LinkProps) -> bool {
        self.click = props.activate.clone().handler();
        self.style = tilo_ui_base::tokens::typography::stock().style(props.role);
        self.wrapped = None;
        self.props = props;
        self.dirty = true;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use automerge::AutoCommit;

    tilo_test_env::scenario! {
        fn a_link_opens_runs_and_describes_itself;

        phase link_opens_its_url_by_pointer_and_keyboard;
        {
            fn native_opener_rejects_nul_without_truncating_the_url() {
                let error = tilo_ui_base::platform::try_os_open("https://example.invalid/\0unexpected").unwrap_err();
                assert_eq!(error.kind(), std::io::ErrorKind::InvalidInput);
            }

            native_opener_rejects_nul_without_truncating_the_url();
        }

        phase link_semantics_cursor_and_default_label;
        {
            fn renders_as_a_link_in_the_accessibility_tree() {
                use tilo_ui_base::a11y::Role;
                let link = Link::new("https://turing.org.uk").with_label("Turing");
                let node = Widget::accessibility(&link).expect("a link is not presentational");
                assert_eq!(node.role, Role::Link);
                assert_eq!(
                    node.name.as_deref(),
                    Some("Turing"),
                    "the visible label is the accessible name"
                );
                assert_eq!(
                    node.value.as_deref(),
                    Some("https://turing.org.uk"),
                    "the URL is the accessible value"
                );
                assert!(node.state.focusable, "a link is keyboard-focusable");
            }

            fn hovered_link_requests_the_pointer_cursor() {
                let mut link = Link::new("https://example.com");
                let _ = laid_out(&mut link);
                assert_eq!(
                    Widget::cursor_shape(&link, Point::new(10.0, 10.0)),
                    Some(winit::window::CursorIcon::Pointer),
                    "pointer over the link asks for the pointing-hand cursor",
                );
                assert_eq!(
                    Widget::cursor_shape(&link, Point::new(500.0, 500.0)),
                    None,
                    "off the link, no cursor claim",
                );
            }

            renders_as_a_link_in_the_accessibility_tree();
            hovered_link_requests_the_pointer_cursor();
        }

        phase an_icon_preserves_the_link_and_its_keyboard_destination;
        {
            let mut link = Link::new("tel:123").with_label("Call");
            link.props.icon = Some(Icon::Phone);
            let _ = laid_out(&mut link);
            let node = link.accessibility().unwrap();
            assert_eq!(node.role, tilo_ui_base::a11y::Role::Link);
            assert_eq!(node.name.as_deref(), Some("Call"));
            assert_eq!(node.value.as_deref(), Some("tel:123"));
            assert!(node.state.focusable);
            let services = tilo_process_services::process::ProcessServices::null();
            tilo_process_services::process::scoped(&services, || link.activate());
            assert_eq!(link.last_activated(), Some("tel:123"));
        }

        phase a_long_mailbox_wraps_inside_its_column_and_keeps_one_destination;
        {
            let label = "alexandra.fernandez.montgomery@engineering.example.org";
            let url = format!("mailto:{label}");
            let mut link = Link::new(&url).with_label(label);
            let mut text = TextRenderer::new();
            let theme = Theme::dark();
            let presence = tilo_ui_base::presence::PresenceCtx::default();
            link.build_layout(&mut TaffyTree::new(), &theme, &mut std::collections::HashMap::new());
            for width in [240., 130., 700.] {
                let size = link.measure(
                    Size { width: Some(width), height: None },
                    Size { width: AvailableSpace::Definite(width), height: AvailableSpace::MaxContent },
                    &mut text,
                );
                assert!(size.width <= width);
                link.apply_layout_external(Rect::new(0., 0., f64::from(width), f64::from(size.height)));
                link.draw(&mut tilo_ui_base::draw::DrawCtx::new(
                    &mut vello::Scene::new(), Affine::IDENTITY, &mut text, &theme, presence.draw_env(),
                ));
                let (_, single) = text.measure_style(label, None, &theme.text(TextRole::Body));
                assert_eq!(size.height > single + 0.5, width < 700.);
                if width < 700. {
                    let layout = &link.wrapped.as_ref().expect("wrapped address").layout;
                    assert!(layout.width() <= width && layout.height() <= size.height + 0.5);
                    let last = Point::new(1., f64::from(size.height) - 1.);
                    assert_eq!(link.cursor_shape(last), Some(winit::window::CursorIcon::Pointer));
                }
            }
            let services = tilo_process_services::process::ProcessServices::null();
            tilo_process_services::process::scoped(&services, || link.activate());
            assert_eq!(link.last_activated(), Some(url.as_str()));
        }

        phase short_actions_stay_on_one_line_at_their_rounded_width;
        {
            let mut text = TextRenderer::new();
            for label in ["Call", "Text", "Write", "Anrufen"] {
                let mut link = Link::new("tel:123").with_label(label);
                link.build_layout(&mut TaffyTree::new(), &Theme::light(), &mut std::collections::HashMap::new());
                let available = Size { width: AvailableSpace::MaxContent, height: AvailableSpace::MaxContent };
                let size = link.measure(Size {width: None, height: None}, available, &mut text);
                let rounded = link.measure(Size {width: Some(size.width.floor()), height: None}, available, &mut text);
                assert!(rounded.height <= size.height, "{label} gained an extra line");
            }
        }

        phase an_action_link_runs_its_action_instead_of_opening;
        {
            let resource = tilo_actions::ResourceSpec::new("app:1", "app", "App").with_action(
                tilo_actions::ActionSpec::operation(
                    "search",
                    "Search everywhere",
                    tilo_actions::OperationKind::View,
                    "test.search",
                    &(),
                )
                .unwrap(),
            );
            let binding = tilo_actions::ActionBinding::unit_for(&resource, "search").unwrap();
            let mut link = Link::action("Search everywhere", binding);
            link.activate();
            assert!(link.last_activated().is_none(), "no URL opened");
            assert!(tilo_ui_base::widget::controls::take_control_invocation(&mut link).is_some());
            let node = Widget::accessibility(&link).expect("semantics");
            assert_eq!(node.value, None);
        }

        phase a_link_copies_its_address_as_its_own_action;
        {
            fn an_action_link_offers_no_copy_of_an_address_it_has_not_got() {
                let link = Link::new("");
                let node = Widget::accessibility(&link).expect("semantics");
                assert!(node.children.is_empty());
            }

            fn the_copy_puts_the_address_on_the_clipboard_and_opens_nothing() {
                use tilo_process_services::clipboard::{ClipboardBackend, ClipboardTarget, InProcessClipboard};
                let clipboard = std::sync::Arc::new(InProcessClipboard::default());
                let services =
                    tilo_process_services::process::ProcessServices::null().with_clipboard(clipboard.clone());
                tilo_process_services::process::scoped(&services, || {
                    let mut doc = AutoCommit::new();
                    let mut link = Link::new("https://example.org/page").with_label("The page");
                    assert!(link.perform_action(
                        &tilo_ui_base::a11y::Action::Activate,
                        &[0],
                        &mut tilo_ui_base::widget::Edits::lend(&mut doc),
                        &automerge::ROOT
                    ));
                    assert!(link.last_activated().is_none(), "copying opens no page");
                    assert_eq!(
                        clipboard.text(ClipboardTarget::Clipboard).as_deref(),
                        Some("https://example.org/page")
                    );
                });
            }

            an_action_link_offers_no_copy_of_an_address_it_has_not_got();
            the_copy_puts_the_address_on_the_clipboard_and_opens_nothing();
        }
    }

    fn laid_out(link: &mut Link) -> (TaffyTree<()>, NodeId) {
        let mut tree = TaffyTree::<()>::new();
        let mut node_map = std::collections::HashMap::new();
        let theme = Theme::dark();
        let node = link.build_layout(&mut tree, &theme, &mut node_map);
        tilo_ui_base::widget::solve_test_layout(
            &mut tree,
            node,
            Some((
                taffy::AvailableSpace::Definite(400.0),
                taffy::AvailableSpace::Definite(40.0),
            )),
        )
        .unwrap();
        link.apply_layout(&tree, node, Point::ZERO);
        link.apply_layout_external(Rect::new(0.0, 0.0, 200.0, 20.0));
        (tree, node)
    }
}
