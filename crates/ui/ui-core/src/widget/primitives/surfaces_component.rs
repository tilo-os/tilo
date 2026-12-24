//! [`ModalDialog`], [`FloatingPanel`] and [`Popover`] as described components.

use vello::kurbo::{Point, Rect};

use crate::widget::modal_dialog::DialogAction;
use crate::{widget::FloatingPanel, widget::ModalDialog};
use tilo_ui_base::tokens::TextRole;
use tilo_ui_base::widget::DrawChild;
use tilo_ui_base::{component::Component, component::Described, component::Event};
use tilo_ui_base::{widget::Element, widget::Widget};
use tilo_ui_controls::{
    widget::Button, widget::ButtonRole, widget::Container, widget::PanelAlign, widget::Popover,
    widget::PopoverSide, widget::Text,
};

fn column(views: Vec<Element>) -> Container {
    let mut stack = crate::widget::arrange::Stack::stack()
        .fill_width()
        // A panel that takes the height it is given hands it down to its body: the column fills
        // the room, and a page inside that asks for the height it is offered takes it, so its own
        // ways forward stand at the card's foot. Where the room is the body's own height, this is
        // the height of what it holds.
        .fill_height()
        .gap(tilo_ui_base::tokens::Rhythm::Related);
    for view in views {
        stack = stack.push(view);
    }
    Container::new()
        .with_no_padding()
        .with_child(Box::new(stack))
}

/// A question over the window: a dimmed page, a sheet with a title, the content and up to three
/// answers; Escape or the scrim closes it, and Enter fires the main answer, or the safe one
/// when it destroys something.
#[derive(Component)]
#[component(name = "ModalDialog", role = "Dialog", label = "title")]
pub struct ModalProps {
    /// What the question is, as its title (name the action: "Delete 3 notes?").
    #[component(required)]
    pub title: String,
    /// A glyph before the title naming what asks.
    pub icon: Option<tilo_ui_base::icons::Icon>,
    /// What assistive technology says after the title.
    pub description: Option<String>,
    /// Whether it is open; a closed dialog paints nothing and takes no input.
    pub open: bool,
    /// The heading above the body, standing where the sheet stands while the body scrolls under
    /// it: a step's title a person keeps in sight ("Choose what to back up").
    pub heading: Option<String>,
    /// The main answer's label ("Delete"): the inverted button, and what Enter fires.
    pub primary: Option<String>,
    /// The other answer's label, usually Cancel. Escape fires it.
    pub secondary: Option<String>,
    /// A third answer's label, set apart ("Don't save"); Enter never fires it.
    pub tertiary: Option<String>,
    /// The main answer destroys something: it is a destructive button, and Enter is the safe
    /// answer instead.
    pub destructive: bool,
    /// Whether the main answer can be taken now: a dialog says when it cannot yet (a field still
    /// empty), and its main answer is disabled until then.
    pub primary_enabled: bool,
    /// The widest the sheet is drawn, logical pixels: a question's width unless it says. A sheet
    /// that lays out a table (the keys of the desktop side by side) asks for more.
    pub width: Option<f64>,
    /// The view's content, inside the sheet.
    #[component(part(default))]
    pub body: Vec<Element>,
    /// The main answer was taken.
    #[component(event)]
    pub act_primary: Event,
    /// The other answer was taken.
    #[component(event)]
    pub act_secondary: Event,
    /// The third answer was taken.
    #[component(event)]
    pub act_tertiary: Event,
    /// It was closed (Escape, the scrim, or Cancel): a dialog with this closes as it is.
    #[component(event)]
    pub dismiss: Event,
}

impl Default for ModalProps {
    fn default() -> Self {
        Self {
            title: String::new(),
            icon: None,
            description: None,
            open: false,
            heading: None,
            primary: None,
            secondary: None,
            tertiary: None,
            destructive: false,
            primary_enabled: true,
            width: None,
            body: Vec::new(),
            act_primary: Event::None,
            act_secondary: Event::None,
            act_tertiary: Event::None,
            dismiss: Event::None,
        }
    }
}

pub struct DeclaredModal {
    dialog: ModalDialog<crate::widget::Scrollable>,
    /// The heading the sheet shows, as last given: the dialog's header is replaced only when it
    /// changes, so a heading keeps the place it has while the body changes under it.
    heading: Option<String>,
}

/// The heading a sheet shows above its body: the label a step's title is, drawn where the sheet
/// stands, so a person keeps it in sight while the body scrolls under it.
fn heading_widget(heading: &str) -> Text {
    Text::new(heading).with_role(TextRole::Label)
}

impl DeclaredModal {
    #[must_use]
    pub fn new(mut props: ModalProps) -> Self {
        // The sheet follows what the body holds, so the body is measured at its content height;
        // the room the sheet has when that is too tall is a limit the dialog gives it.
        let body = crate::widget::Scrollable::new_vertical()
            .fit_content_height()
            .with_child(Box::new(column(std::mem::take(&mut props.body))));
        // Use the same compact presentation as generated action forms. Short questions
        // stay within thumb reach, and long forms still get the whole page.
        let mut dialog = ModalDialog::new(props.title.clone(), body)
            .with_foot_sheet()
            .open(props.open);
        if let Some(icon) = props.icon {
            dialog = dialog.with_icon(icon);
        }
        if let Some(description) = &props.description {
            dialog = dialog.with_description(description.clone());
        }
        if let Some(label) = &props.primary {
            let event = props.act_primary.clone();
            dialog = dialog.primary_action(label.clone(), move || event.fire(None));
        }
        if let Some(label) = &props.secondary {
            let event = props.act_secondary.clone();
            dialog = dialog.secondary_action(label.clone(), move || event.fire(None));
        }
        if let Some(label) = &props.tertiary {
            let event = props.act_tertiary.clone();
            dialog = dialog.tertiary_action(label.clone(), move || event.fire(None));
        }
        if props.destructive {
            dialog = dialog.with_destructive(true);
        }
        if let Some(width) = props.width {
            dialog = dialog.with_max_width(width);
        }
        let heading = props.heading.filter(|heading| !heading.is_empty());
        if let Some(heading) = &heading {
            dialog = dialog.with_header(heading_widget(heading));
        }
        if !props.dismiss.is_none() {
            let close = props.dismiss.clone();
            dialog = dialog.on_dismiss(move || close.fire(None));
        }
        let enabled = props.primary_enabled;
        dialog = dialog.primary_enabled_if(move |_| enabled);
        Self { dialog, heading }
    }

    #[must_use]
    pub fn dialog(&mut self) -> &mut ModalDialog<crate::widget::Scrollable> {
        &mut self.dialog
    }
}

impl Widget for DeclaredModal {
    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }

    fn as_any_mut(&mut self) -> Option<&mut dyn std::any::Any> {
        Some(self)
    }

    fn sync(
        &mut self,
        state: &tilo_ui_base::widget::AppModel,
        path: &tilo_ui_base::widget::ModelPath,
    ) {
        self.dialog.sync(state, path);
    }

    fn update(
        &mut self,
        state: &tilo_ui_base::widget::AppModel,
        path: &tilo_ui_base::widget::ModelPath,
    ) -> bool {
        self.dialog.update(state, path)
    }

    fn build_layout(
        &mut self,
        taffy: &mut taffy::TaffyTree<()>,
        theme: &tilo_ui_base::theme::Theme,
        node_map: &mut std::collections::HashMap<taffy::NodeId, *mut dyn Widget>,
    ) -> taffy::NodeId {
        self.dialog.build_layout(taffy, theme, node_map)
    }

    fn adjust_layout_style(
        &mut self,
        taffy: &mut taffy::TaffyTree<()>,
        node: taffy::NodeId,
        text: &mut tilo_ui_base::text_render::TextRenderer,
    ) -> bool {
        self.dialog.adjust_layout_style(taffy, node, text)
    }

    fn apply_layout(&mut self, taffy: &taffy::TaffyTree<()>, node: taffy::NodeId, origin: Point) {
        self.dialog.apply_layout(taffy, node, origin);
    }

    fn draw_overlay(&mut self, ctx: &mut tilo_ui_base::draw::DrawCtx<'_>) {
        #[allow(
            unused_variables,
            unused_mut,
            reason = "a draw binds only the parts it uses"
        )]
        let (scene, transform, text, theme, mut env) = ctx.parts();
        self.dialog
            .draw_overlay(&mut tilo_ui_base::draw::DrawCtx::new(
                scene,
                transform,
                text,
                theme,
                env.clone(),
            ));
    }

    fn draw(&mut self, ctx: &mut tilo_ui_base::draw::DrawCtx<'_>) {
        #[allow(
            unused_variables,
            unused_mut,
            reason = "a draw binds only the parts it uses"
        )]
        let (scene, transform, text, theme, mut env) = ctx.parts();
        self.dialog.draw_child(scene, transform, text, theme, &env);
    }

    fn handle_event(
        &mut self,
        event: &winit::event::WindowEvent,
        ctx: &mut tilo_ui_base::widget::EventCtx<'_>,
    ) {
        self.dialog.handle_event(event, ctx);
    }

    fn children(&self) -> Vec<&dyn Widget> {
        self.dialog.children()
    }

    /// The input the window is reached with reaches the sheet, not only the content it holds:
    /// its answers grow to a finger's target as a dialog laid out by hand does.
    fn set_interaction_environment(
        &mut self,
        environment: tilo_ui_base::interaction::InteractionEnvironment,
    ) {
        self.dialog.set_interaction_environment(environment);
    }

    /// The dialog's content is laid out in the top layer even while the wrapper's children
    /// hide it: the walk follows the dialog's own.
    fn for_each_layout_child(&self, visitor: &mut dyn FnMut(&dyn Widget)) -> bool {
        tilo_ui_base::widget::Widget::for_each_layout_child(&self.dialog, visitor)
    }

    fn children_mut(&mut self) -> Vec<&mut (dyn Widget + '_)> {
        self.dialog.children_mut()
    }

    /// It is the dialog it hands on, shown or not: it asks layout exactly when the dialog does.
    fn is_layout_dirty(&self) -> bool {
        Widget::is_layout_dirty(&self.dialog)
    }

    fn layout_needs_measure(&self) -> bool {
        Widget::layout_needs_measure(&self.dialog)
    }

    fn claims_raw_touch(&self, point: Point) -> bool {
        self.dialog.claims_raw_touch(point)
    }

    fn cursor_shape(&self, point: Point) -> Option<winit::window::CursorIcon> {
        self.dialog.cursor_shape(point)
    }

    fn needs_animation_frame(&self) -> bool {
        self.dialog.needs_animation_frame()
    }

    fn needs_redraw(&self) -> bool {
        self.dialog.needs_redraw()
    }

    fn get_rect(&self) -> Rect {
        self.dialog.get_rect()
    }

    fn traps_focus(&self) -> bool {
        Widget::traps_focus(&self.dialog)
    }

    /// The open sheet is the modal this subtree holds: a host that stands its surface over
    /// others while one is up (the shell over the windows) finds it here, not only through the
    /// content the sheet shows.
    fn modal_capture(&self) -> Option<Rect> {
        Widget::modal_capture(&self.dialog)
    }

    fn presents_modal(&self) -> bool {
        Widget::presents_modal(&self.dialog)
    }

    fn dismiss_presented_modal(&mut self) -> bool {
        Widget::dismiss_presented_modal(&mut self.dialog)
    }

    /// The sheet's dialog says when a press off it goes and tells the view, through the dismissal
    /// the view declared.
    fn dismiss_by_press_off(&mut self) -> bool {
        Widget::dismiss_by_press_off(&mut self.dialog)
    }

    fn name(&self) -> &'static str {
        "ModalDialog"
    }

    fn accessibility(&self) -> Option<tilo_ui_base::a11y::AccessNode> {
        self.dialog.accessibility()
    }

    fn perform_semantic_action(
        &mut self,
        target: &str,
        action: &tilo_ui_base::a11y::Action,
        edits: &mut tilo_ui_base::widget::Edits<'_>,
        path: &tilo_ui_base::widget::ModelPath,
    ) -> bool {
        self.dialog
            .perform_semantic_action(target, action, edits, path)
    }

    fn synthetic_accessibility_rect(&self, path: &[usize]) -> Option<Rect> {
        self.dialog.synthetic_accessibility_rect(path)
    }
}

impl Described for DeclaredModal {
    type Props = ModalProps;

    fn from_props(key: &str, props: ModalProps) -> Self {
        let mut modal = Self::new(props);
        // A press waiting for layout can follow the same answer across a rebuild.
        // Another sheet's identically labelled answer must have its own identity.
        if !key.is_empty() {
            modal.dialog = modal.dialog.with_test_id(key);
        }
        modal
    }

    /// What it asks, how it is answered and whether it is open change where the dialog stands,
    /// so a field in its sheet keeps what was typed in it.
    fn set_props(&mut self, props: ModalProps) -> bool {
        let ModalProps {
            title,
            icon,
            description,
            open,
            heading,
            primary,
            secondary,
            tertiary,
            destructive,
            primary_enabled,
            width,
            body: _,
            act_primary,
            act_secondary,
            act_tertiary,
            dismiss,
        } = props;
        let dialog = &mut self.dialog;
        dialog.set_title(title);
        dialog.set_icon(icon);
        dialog.set_description(description);
        let heading = heading.filter(|heading| !heading.is_empty());
        let step_changed = heading != self.heading;
        if step_changed {
            dialog.set_header(
                heading
                    .as_deref()
                    .map(|heading| Box::new(heading_widget(heading)) as Box<dyn Widget>),
            );
            self.heading = heading;
        }
        // A newly opened sheet or a new step starts at the top. Preserve
        // the reading position when rows change within the same step.
        if open && (!dialog.is_open() || step_changed) {
            dialog.content_mut().set_offset_y(0.0);
        }
        dialog.set_open(open);
        let answer = |label: Option<String>, event: &Event| {
            label.map(|label| {
                let event = event.clone();
                DialogAction::new(label, move || event.fire(None))
            })
        };
        dialog.set_primary_action(answer(primary, &act_primary));
        dialog.set_secondary_action(answer(secondary, &act_secondary));
        dialog.set_tertiary_action(answer(tertiary, &act_tertiary));
        dialog.set_destructive(destructive);
        dialog.set_max_width(width.unwrap_or(crate::widget::modal_dialog::MODAL_MAX_WIDTH));
        dialog.set_primary_check(None);
        dialog.set_primary_enabled(primary_enabled);
        dialog.set_on_dismiss((!dismiss.is_none()).then(|| {
            let close = dismiss.clone();
            Box::new(move || close.fire(None)) as Box<dyn FnMut()>
        }));
        true
    }

    fn part_views(&mut self, part: &str) -> Option<&mut dyn tilo_ui_base::component::PartViews> {
        if part != "body" {
            return None;
        }
        // The body's views stand in the column the scroll holds: a change of the body changes
        // them by key where they stand, so a field keeps what was typed in it.
        let column = self
            .dialog
            .content_mut()
            .child_mut()?
            .as_any_mut()?
            .downcast_mut::<Container>()?
            .child_mut()?
            .as_any_mut()?
            .downcast_mut::<crate::widget::arrange::Arranged<crate::widget::arrange::FlexLayout>>(
            )?;
        Some(column)
    }
}

/// A floating panel with a header part, a body and a footer part, which a view rarely places
/// itself: a menu is a `Popover` and a question a `ModalDialog`.
#[derive(Component, Default)]
#[component(name = "FloatingPanel", role = "Group")]
pub struct FloatingPanelProps {
    /// The panel's body.
    #[component(part(default))]
    pub body: Vec<Element>,
    /// Its header, above the body; a field there renders embedded.
    #[component(part)]
    pub header: Option<Element>,
    /// Its footer, under the body.
    #[component(part)]
    pub footer: Option<Element>,
    /// A fixed width, in logical pixels (a utility panel).
    pub width: Option<f64>,
    /// Take the height it is offered rather than the height of its content: a panel a surface
    /// measured a room for, whose body scrolls inside it when it holds more.
    pub fill_height: bool,
    /// Take the width it is offered rather than the width of its content: a card that spans a
    /// narrow display.
    pub fill: bool,
    /// What assistive technology calls it; a panel that names none adds no node of its own.
    pub label: Option<String>,
    /// What assistive technology says after its name.
    pub description: Option<String>,
    /// It holds the screen while it shows: what it covers is dimmed, fading with the panel, and
    /// it reads as a modal dialog.
    pub modal: bool,
    /// It arrives from its trailing edge on the panel slide, as a banner rises in the corner.
    pub slide: bool,
    /// Where it stands, from the top-leading corner of what holds it, in logical pixels: its
    /// left edge. With `y`, the panel stands there rather than where its siblings put it.
    pub x: Option<f64>,
    /// Its top edge, from the top of what holds it, in logical pixels.
    pub y: Option<f64>,
    /// The person dragged it by its header and let it go: carries where it settled, its left
    /// and top edge from the top-leading corner of what holds it, onto an edge it was let go
    /// near and inside what holds it. A panel with this moves when its header is dragged.
    #[component(event(value = Vec<i64>))]
    pub moved: Event,
    /// The person drew its trailing edge out or in and let it go: carries the width it rests at,
    /// in logical pixels. A panel with this resizes when that edge is dragged, following it.
    #[component(event(value = f64))]
    pub resized: Event,
    /// The edge of what holds it it is kept at (`left`, `right`, `bottom`, `bottom_left` or
    /// `bottom_right`), rather than a place: it stands in that edge's slot, the toolkit's margin in
    /// from it, and `x` and `y` say nothing.
    pub edge: Option<tilo_ui_controls::edge_slots::DockEdge>,
    /// The person dragged a panel kept at an edge by its header and let it go: carries the edge
    /// nearest where they let it go, by its name. A panel with this moves when its header is
    /// dragged; a press that never moves past the slop, a pointer leaving and Escape move nothing.
    #[component(event(value = String))]
    pub docked: Event,
    /// Whether it is up; absent, it is. A panel that is not comes in when it is, and goes when it
    /// is no more, on the shared motion and where it stands; while it is not up it takes no input
    /// and names nothing.
    pub shown: Option<bool>,
    /// A press landed off the panel, on nothing of its own: a panel with this is dismissed by it.
    #[component(event)]
    pub dismiss: Event,
}

/// The place `x` and `y` say, when they both do.
fn place_of(x: Option<f64>, y: Option<f64>) -> Option<Point> {
    Some(Point::new(x?, y?))
}

pub struct DeclaredPanel {
    panel: FloatingPanel,
    /// The pointer as the panel last heard it: a press off the panel is read against it.
    cursor: Point,
    /// What a press off the panel does (`dismiss`).
    dismiss: Event,
    /// The room the panel covers, as the last frame drew it: what it dims, where a press off its
    /// card dismisses it. Nothing outside it is a press off the panel, however the input reaches
    /// this widget.
    covering: Option<vello::kurbo::Rect>,
    /// Whether the panel was built taking the height it is given: a panel that starts doing so
    /// holds its body in a scroll of the panel's, which only a build gives it.
    fill_height: bool,
    /// The one-view part being changed ([`Described::part_views`]): the header or the footer.
    editing: PanelPart,
}

#[derive(Clone, Copy)]
enum PanelPart {
    Header,
    Footer,
}

impl DeclaredPanel {
    #[must_use]
    pub fn new(mut props: FloatingPanelProps) -> Self {
        let fill_height = props.fill_height;
        let mut panel = FloatingPanel::new(Box::new(column(std::mem::take(&mut props.body))));
        let dismissing = !props.dismiss.is_none();
        if let Some(header) = props.header.take() {
            panel = panel.header(header);
        }
        if let Some(footer) = props.footer.take() {
            panel = panel.footer(footer);
        }
        if let Some(width) = props.width {
            panel = panel.width(tilo_ui_base::num::f32_of_f64(width));
        }
        if props.fill_height {
            panel = panel.fill_height();
        }
        panel = panel
            .named(props.label, props.description)
            .modal(props.modal)
            .slide(props.slide)
            .holding_keyboard(dismissing);
        if props.fill {
            panel = panel.fill_width();
        }
        panel = panel
            .at(place_of(props.x, props.y))
            .at_edge(props.edge)
            .shown(props.shown.unwrap_or(true));
        if !props.docked.is_none() {
            let docked = props.docked.clone();
            panel = panel.dockable(move |edge| {
                docked.fire(Some(tilo_ui_base::component::Value::Text(
                    tilo_ui_controls::edge_slots::edge_name(edge).to_owned(),
                )));
            });
        }
        if !props.moved.is_none() {
            let moved = props.moved.clone();
            panel = panel.movable(move |at| {
                #[expect(
                    clippy::cast_possible_truncation,
                    reason = "a rounded place on a display, far inside i64"
                )]
                let edge = |at: f64| tilo_ui_base::component::Value::Int(at.round() as i64);
                moved.fire(Some(tilo_ui_base::component::Value::List(vec![
                    edge(at.x),
                    edge(at.y),
                ])));
            });
        }
        if !props.resized.is_none() {
            let resized = props.resized.clone();
            panel = panel.resizable(move |width| {
                resized.fire(Some(tilo_ui_base::component::Value::Float(width)));
            });
        }
        Self {
            panel,
            cursor: Point::ZERO,
            dismiss: props.dismiss,
            covering: None,
            fill_height,
            editing: PanelPart::Header,
        }
    }

    /// The column the body's views stand in, through whatever the panel built around it: a scroll
    /// of its own when it fills its room, the wrapper that keeps short content at the viewport's
    /// height, the card's container. Each of those holds one child; the column is the layout of
    /// views the walk meets first.
    fn body_views(&mut self) -> Option<&mut dyn tilo_ui_base::component::PartViews> {
        fn column_of(
            widget: &mut dyn Widget,
        ) -> Option<&mut dyn tilo_ui_base::component::PartViews> {
            use crate::widget::arrange::{Arranged, FlexLayout};
            if widget
                .as_any_mut()
                .is_some_and(|any| any.is::<Arranged<FlexLayout>>())
            {
                return widget
                    .as_any_mut()?
                    .downcast_mut::<Arranged<FlexLayout>>()
                    .map(|column| column as &mut dyn tilo_ui_base::component::PartViews);
            }
            let children = widget.children_mut();
            if children.len() == 1 {
                return children.into_iter().next().and_then(column_of);
            }
            None
        }
        column_of(self.panel.body_mut().as_mut())
    }

    fn part(&mut self) -> &mut Option<Element> {
        match self.editing {
            PanelPart::Header => self.panel.header_mut(),
            PanelPart::Footer => self.panel.footer_mut(),
        }
    }

    fn put(&mut self, mut view: Element) {
        if matches!(self.editing, PanelPart::Header) {
            FloatingPanel::embed_header(view.as_mut());
        }
        *self.part() = Some(view);
    }

    #[must_use]
    pub fn panel(&mut self) -> &mut FloatingPanel {
        &mut self.panel
    }
}

impl Widget for DeclaredPanel {
    fn holds_parts(&self) -> bool {
        true
    }

    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }

    fn as_any_mut(&mut self) -> Option<&mut dyn std::any::Any> {
        Some(self)
    }

    fn sync(
        &mut self,
        state: &tilo_ui_base::widget::AppModel,
        path: &tilo_ui_base::widget::ModelPath,
    ) {
        self.panel.sync(state, path);
    }

    fn update(
        &mut self,
        state: &tilo_ui_base::widget::AppModel,
        path: &tilo_ui_base::widget::ModelPath,
    ) -> bool {
        self.panel.update(state, path)
    }

    fn build_layout(
        &mut self,
        taffy: &mut taffy::TaffyTree<()>,
        theme: &tilo_ui_base::theme::Theme,
        node_map: &mut std::collections::HashMap<taffy::NodeId, *mut dyn Widget>,
    ) -> taffy::NodeId {
        let id = self.panel.build_layout(taffy, theme, node_map);
        node_map.insert(id, self);
        id
    }

    // The layout map holds this wrapper. The panel measures how much
    // room is left for its scrolling body under the fixed header.
    fn adjust_layout_style(
        &mut self,
        taffy: &mut taffy::TaffyTree<()>,
        node: taffy::NodeId,
        text: &mut tilo_ui_base::text_render::TextRenderer,
    ) -> bool {
        self.panel.adjust_layout_style(taffy, node, text)
    }

    fn apply_layout(&mut self, taffy: &taffy::TaffyTree<()>, node: taffy::NodeId, origin: Point) {
        self.panel.apply_layout(taffy, node, origin);
    }

    fn draw(&mut self, ctx: &mut tilo_ui_base::draw::DrawCtx<'_>) {
        #[allow(
            unused_variables,
            unused_mut,
            reason = "a draw binds only the parts it uses"
        )]
        let (scene, transform, text, theme, mut env) = ctx.parts();
        // The room the panel covers while it shows: what it dims, and so the only room a press
        // off its card is off it in. Chrome standing outside that room — a bar above the band a
        // panel stands in — is pressed as itself, never as a press off the panel.
        self.covering = env.viewport;
        self.panel.draw_child(scene, transform, text, theme, &env);
    }

    /// A panel that is up and dismissed by a press off it holds the pointer while it shows:
    /// every press reaches it, and one off its card is its dismissal. A panel with no dismiss
    /// stays a card beside what it covers, and the press reaches what is under it.
    fn modal_capture(&self) -> Option<vello::kurbo::Rect> {
        (self.panel.is_shown() && !self.dismiss.is_none()).then(|| self.panel.get_rect())
    }

    // The layout maps the panel's node to this wrapper. A panel that holds
    // the keyboard must also give Tab its own controls to walk.
    fn traps_focus(&self) -> bool {
        self.panel.is_shown() && Widget::traps_focus(&self.panel)
    }

    /// The panel is the modal that is up: closing it is its own dismissal, so a host closing
    /// what a window presents takes it away as a press off it does.
    fn dismiss_presented_modal(&mut self) -> bool {
        if self.panel.is_shown() && !self.dismiss.is_none() {
            self.dismiss.fire(None);
            return true;
        }
        self.panel.dismiss_presented_modal()
    }

    /// A press off the panel's card that nothing took is its dismissal, which the view hears.
    fn dismiss_by_press_off(&mut self) -> bool {
        if !self.panel.is_shown() || self.dismiss.is_none() {
            return false;
        }
        self.dismiss.fire(None);
        true
    }

    fn handle_event(
        &mut self,
        event: &winit::event::WindowEvent,
        ctx: &mut tilo_ui_base::widget::EventCtx<'_>,
    ) {
        if let winit::event::WindowEvent::CursorMoved { position, .. } = event {
            self.cursor = ctx.logical(position);
        }
        self.panel.handle_event(event, ctx);
        // A press the panel and everything in it left alone is off it, on nothing of its own: a
        // panel with a dismiss reports it, and the press reaches nothing behind it.
        if !*ctx.handled
            && !self.dismiss.is_none()
            && matches!(
                event,
                winit::event::WindowEvent::MouseInput {
                    state: winit::event::ElementState::Pressed,
                    button: winit::event::MouseButton::Left,
                    ..
                }
            )
            && !self.panel.get_rect().contains(self.cursor)
            && self.covering.is_none_or(|room| room.contains(self.cursor))
        {
            self.dismiss.fire(None);
            *ctx.handled = true;
        }
    }

    fn children(&self) -> Vec<&dyn Widget> {
        self.panel.children()
    }

    fn for_each_layout_child(&self, visitor: &mut dyn FnMut(&dyn Widget)) -> bool {
        tilo_ui_base::widget::Widget::for_each_layout_child(&self.panel, visitor)
    }

    /// The panel's own width and the parts in it are the panel's demands: a drag of its
    /// trailing edge must solve the tree again.
    fn is_layout_dirty(&self) -> bool {
        self.panel.is_layout_dirty()
    }

    fn take_structure_dirty(&mut self) -> bool {
        self.panel.take_structure_dirty()
    }

    fn take_structure_change(&mut self) -> tilo_ui_base::widget::StructureChange {
        self.panel.take_structure_change()
    }

    fn layout_needs_measure(&self) -> bool {
        self.panel.layout_needs_measure()
    }

    fn children_mut(&mut self) -> Vec<&mut (dyn Widget + '_)> {
        self.panel.children_mut()
    }

    fn get_rect(&self) -> Rect {
        // Where the panel stands: at its edge's slot, or under the hand while it is held.
        self.panel.get_rect()
    }

    fn name(&self) -> &'static str {
        "FloatingPanel"
    }

    fn accessibility(&self) -> Option<tilo_ui_base::a11y::AccessNode> {
        self.panel.accessibility()
    }

    /// The panel's own: its trailing edge says it can be drawn out, and a drag of it keeps the
    /// pointer, as for a panel built in Rust.
    fn cursor_shape(&self, point: Point) -> Option<winit::window::CursorIcon> {
        self.panel.cursor_shape(point)
    }

    fn wants_pointer_capture(&self) -> bool {
        self.panel.wants_pointer_capture()
    }
}

impl Described for DeclaredPanel {
    type Props = FloatingPanelProps;

    fn from_props(_key: &str, props: FloatingPanelProps) -> Self {
        Self::new(props)
    }

    /// The panel's width changes where it stands; its body, header and footer change by key
    /// through [`Self::part_views`], so a field in the header keeps what was typed in it.
    fn set_props(&mut self, props: FloatingPanelProps) -> bool {
        let FloatingPanelProps {
            width,
            fill,
            fill_height,
            label,
            description,
            modal,
            slide,
            body: _,
            header: _,
            footer: _,
            x,
            y,
            moved,
            resized,
            edge,
            docked,
            shown,
            dismiss,
        } = props;
        // Whether it takes the height it is given is how it was built, as whether it moves or
        // resizes is: the body stands in a scroll of the panel's, which only a build gives it.
        if fill_height != self.fill_height {
            return false;
        }
        // Whether it moves or resizes is how it was built: a panel that starts or stops is built
        // again.
        if (moved.is_none() && docked.is_none()) == self.panel.is_movable()
            || resized.is_none() == self.panel.is_resizable()
        {
            return false;
        }
        let panel = &mut self.panel;
        panel.set_width(width.map(tilo_ui_base::num::f32_of_f64));
        panel.set_fill_width(fill);
        panel.set_named(label, description);
        panel.set_modal(modal);
        panel.set_slide(slide);
        panel.set_place(place_of(x, y));
        panel.set_edge(edge);
        panel.set_shown(shown.unwrap_or(true));
        panel.set_holding_keyboard(!dismiss.is_none());
        self.dismiss = dismiss;
        true
    }

    /// Each part's views change by key in place, so a change of what the body or footer
    /// shows keeps the header's field, and with it focus and what is being typed.
    fn part_views(&mut self, part: &str) -> Option<&mut dyn tilo_ui_base::component::PartViews> {
        match part {
            "body" => self.body_views(),
            "header" => {
                self.editing = PanelPart::Header;
                Some(self)
            }
            "footer" => {
                self.editing = PanelPart::Footer;
                Some(self)
            }
            _ => None,
        }
    }
}

impl tilo_ui_base::component::PartViews for DeclaredPanel {
    fn len(&self) -> usize {
        let part = match self.editing {
            PanelPart::Header => self.panel.has_header(),
            PanelPart::Footer => self.panel.has_footer(),
        };
        usize::from(part)
    }

    fn view_mut(&mut self, index: usize) -> Option<&mut Element> {
        if index != 0 {
            return None;
        }
        self.part().as_mut()
    }

    fn insert(&mut self, _index: usize, view: Element) {
        self.put(view);
    }

    fn remove(&mut self, _index: usize) {
        *self.part() = None;
    }

    fn move_view(&mut self, _from: usize, _to: usize) {}

    fn replace(&mut self, _index: usize, view: Element) {
        self.put(view);
    }
}

/// A menu or a small form anchored beside its control, with the view's content inside it.
#[derive(Component, Default)]
#[component(name = "Popover", role = "Group", label = "label")]
pub struct PopoverProps {
    /// Its accessible name (a menu says what it chooses: "Refresh interval").
    pub label: Option<String>,
    /// Whether it is open.
    pub open: bool,
    /// The side of its anchor it prefers: `below` unless said.
    pub side: Option<PopoverSide>,
    /// The point it stands at, `[x, y]` from the top-left of where it is declared: where a press
    /// raised it (a question an action asks first). Its primary button stands under that point,
    /// so pressing again at the same spot takes it.
    pub at: Option<Vec<f64>>,
    /// The control it stands beside, `[x, y, w, h]` from the top-left of where it is declared:
    /// the button, row or key a press answered. It opens below that control, or above it where
    /// the window has no room there, and never over it. Wins over [`Self::at`].
    pub anchor: Option<Vec<f64>>,
    /// It was closed (Escape, or a press outside it): a popover with this closes as it is.
    #[component(event)]
    pub dismiss: Event,
    /// Its content.
    #[component(part(default))]
    pub content: Vec<Element>,
}

pub struct DeclaredPopover {
    popover: Popover<Container>,
    rect: Rect,
    /// The point it stands at, from where it is declared ([`PopoverProps::at`]).
    at: Option<Point>,
    /// The control it stands beside, from where it is declared ([`PopoverProps::anchor`]).
    anchor: Option<Rect>,
    /// The control the press that opened it answered, in the window's own coordinates, when the
    /// window noted one ([`tilo_ui_base::press::control`]): a menu a view declares with no anchor
    /// stands beside the button that opened it.
    opened_by: Option<Rect>,
    /// The control's place in the window, as the panel was last placed beside it.
    placed: Option<Rect>,
}

/// The point `[x, y]` a popover is declared at; `None` for anything else.
fn point_of(at: Option<&[f64]>) -> Option<Point> {
    match at? {
        [x, y] => Some(Point::new(*x, *y)),
        _ => None,
    }
}

/// The rect `[x, y, w, h]` a popover stands beside; `None` for anything else.
fn rect_of(anchor: Option<&[f64]>) -> Option<Rect> {
    match anchor? {
        [x, y, w, h] => Some(Rect::new(*x, *y, x + w, y + h)),
        _ => None,
    }
}

impl DeclaredPopover {
    #[must_use]
    pub fn new(mut props: PopoverProps) -> Self {
        // A view's popover stands inside the window it opens in: where neither side of its
        // anchor has room for it, it takes the room there is rather than hanging past the edge.
        let mut popover = Popover::with_content(column(std::mem::take(&mut props.content)))
            .open(props.open)
            .confined_to_viewport();
        if let Some(label) = &props.label {
            popover = popover.with_label(label.clone());
        }
        if let Some(side) = props.side {
            popover = popover.side(side);
        }
        if !props.dismiss.is_none() {
            let close = props.dismiss.clone();
            popover = popover.on_dismiss(move || close.fire(None));
        }
        let at = point_of(props.at.as_deref());
        let anchor = rect_of(props.anchor.as_deref());
        // A popover that opens as it is declared, with no control of its own named, stands beside
        // the control the person pressed to open it.
        let opened_by = (props.open && anchor.is_none() && at.is_none())
            .then(tilo_ui_base::press::control)
            .flatten();
        Self {
            popover,
            rect: Rect::ZERO,
            at,
            anchor,
            opened_by,
            placed: None,
        }
    }

    #[must_use]
    pub fn popover(&mut self) -> &mut Popover<Container> {
        &mut self.popover
    }
}

impl Widget for DeclaredPopover {
    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }

    fn as_any_mut(&mut self) -> Option<&mut dyn std::any::Any> {
        Some(self)
    }

    fn sync(
        &mut self,
        state: &tilo_ui_base::widget::AppModel,
        path: &tilo_ui_base::widget::ModelPath,
    ) {
        self.popover.sync(state, path);
    }

    fn update(
        &mut self,
        state: &tilo_ui_base::widget::AppModel,
        path: &tilo_ui_base::widget::ModelPath,
    ) -> bool {
        self.popover.update(state, path)
    }

    fn build_layout(
        &mut self,
        taffy: &mut taffy::TaffyTree<()>,
        theme: &tilo_ui_base::theme::Theme,
        node_map: &mut std::collections::HashMap<taffy::NodeId, *mut dyn Widget>,
    ) -> taffy::NodeId {
        self.popover.build_layout(taffy, theme, node_map)
    }

    fn apply_layout(&mut self, taffy: &taffy::TaffyTree<()>, node: taffy::NodeId, origin: Point) {
        self.rect = tilo_ui_base::widget::layout_rect(taffy, node, origin);
        // What the panel hangs beside: the control the view named, else the control the press
        // that opened it answered, else — for a popover that names neither — the place the view
        // declared it, which is where the view puts it under the button it belongs to. A panel
        // that stands beside nothing would open at the window's corner.
        let beside = self
            .anchor
            .map(|anchor| anchor + self.rect.origin().to_vec2())
            .or(self.opened_by)
            .or_else(|| {
                let named_point = self.at.is_some();
                (self.popover.is_open() && !named_point).then_some(Rect::new(
                    self.rect.x0,
                    self.rect.y0,
                    self.rect.x0,
                    self.rect.y0,
                ))
            });
        if let Some(beside) = beside {
            self.popover.set_aim(None);
            // Only when the control moved: a panel placed at the same rect each layout would
            // repaint every frame.
            if self.placed != Some(beside) {
                self.popover.set_anchor(beside);
                self.placed = Some(beside);
            }
        } else {
            self.placed = None;
            // Declared at a point of where it stands: that point in the window.
            let aim = self.at.map(|at| self.rect.origin() + at.to_vec2());
            self.popover.set_aim(aim);
        }
        self.popover.apply_layout(taffy, node, origin);
    }

    fn is_layout_dirty(&self) -> bool {
        self.popover.is_layout_dirty()
    }

    /// The popover asks the host to solve the tree again once paint learns the window it floats
    /// in: its body's width bounds follow that window. Answered from the content alone, a host
    /// only repositions what it solved before, and the content keeps the bounds and the place it
    /// had under the window's first, smaller size while the panel paints elsewhere.
    fn layout_needs_measure(&self) -> bool {
        self.popover.layout_needs_measure()
    }

    fn draw_overlay(&mut self, ctx: &mut tilo_ui_base::draw::DrawCtx<'_>) {
        #[allow(
            unused_variables,
            unused_mut,
            reason = "a draw binds only the parts it uses"
        )]
        let (scene, transform, text, theme, mut env) = ctx.parts();
        self.popover
            .draw_overlay(&mut tilo_ui_base::draw::DrawCtx::new(
                scene,
                transform,
                text,
                theme,
                env.clone(),
            ));
    }

    fn draw(&mut self, ctx: &mut tilo_ui_base::draw::DrawCtx<'_>) {
        #[allow(
            unused_variables,
            unused_mut,
            reason = "a draw binds only the parts it uses"
        )]
        let (scene, transform, text, theme, mut env) = ctx.parts();
        self.popover.draw_child(scene, transform, text, theme, &env);
    }

    fn handle_event(
        &mut self,
        event: &winit::event::WindowEvent,
        ctx: &mut tilo_ui_base::widget::EventCtx<'_>,
    ) {
        self.popover.handle_event(event, ctx);
    }

    fn children(&self) -> Vec<&dyn Widget> {
        self.popover.children()
    }

    /// A popover's content is laid out open or closed (so reopening finds its nodes): the
    /// walk follows the popover's own.
    fn for_each_layout_child(&self, visitor: &mut dyn FnMut(&dyn Widget)) -> bool {
        tilo_ui_base::widget::Widget::for_each_layout_child(&self.popover, visitor)
    }

    fn children_mut(&mut self) -> Vec<&mut (dyn Widget + '_)> {
        self.popover.children_mut()
    }

    fn get_rect(&self) -> Rect {
        self.rect
    }

    fn name(&self) -> &'static str {
        "Popover"
    }

    fn accessibility(&self) -> Option<tilo_ui_base::a11y::AccessNode> {
        self.popover.accessibility()
    }
}

impl Described for DeclaredPopover {
    type Props = PopoverProps;

    fn from_props(_key: &str, props: PopoverProps) -> Self {
        Self::new(props)
    }

    /// Whether it is open, what it is called and where it opens change where it stands: a
    /// popover the person opened stays open, and a field in it keeps what was typed in it.
    fn set_props(&mut self, props: PopoverProps) -> bool {
        let PopoverProps {
            label,
            open,
            side,
            at,
            anchor,
            dismiss,
            content: _,
        } = props;
        self.at = point_of(at.as_deref());
        let anchor = rect_of(anchor.as_deref());
        if self.anchor != anchor {
            self.anchor = anchor;
            self.placed = None;
        }
        // Opening now, naming no control of its own: it stands beside the control the person
        // pressed to open it. A popover that closes forgets that control, so the next opening
        // stands where its own press or its view puts it.
        let was_open = self.popover.is_open();
        if open && !was_open && self.anchor.is_none() && self.at.is_none() {
            self.opened_by = tilo_ui_base::press::control();
            self.placed = None;
        } else if !open {
            self.opened_by = None;
            self.placed = None;
        }
        let popover = &mut self.popover;
        popover.set_label_option(label);
        popover.set_side(side.unwrap_or_default());
        popover.set_open(open);
        popover.set_on_dismiss((!dismiss.is_none()).then(|| {
            let close = dismiss.clone();
            Box::new(move || close.fire(None)) as Box<dyn FnMut()>
        }));
        true
    }

    fn part_views(&mut self, part: &str) -> Option<&mut dyn tilo_ui_base::component::PartViews> {
        if part != "content" {
            return None;
        }
        let column = self
            .popover
            .content_mut()
            .child_mut()?
            .as_any_mut()?
            .downcast_mut::<crate::widget::arrange::Arranged<crate::widget::arrange::FlexLayout>>(
        )?;
        Some(column)
    }
}

/// A button that opens a popover anchored to itself (a filter's options, a share sheet); a
/// second press, Escape or a press outside closes it.
#[derive(Component, Default)]
#[component(name = "PopoverButton", role = "Button", label = "label")]
pub struct PopoverButtonProps {
    /// What the button is called, as it is announced.
    #[component(required, positional)]
    pub label: String,
    /// A glyph before the label, or instead of it when `icon_only`.
    pub icon: Option<tilo_ui_base::icons::Icon>,
    /// The glyph alone, with the label as its tooltip and accessible name.
    pub icon_only: bool,
    /// The same role as a button, including a quiet trigger in a toolbar.
    pub role: Option<ButtonRole>,
    /// The side of the button it opens on: `below` unless said.
    pub side: Option<PopoverSide>,
    /// Whether it opens at the button's trailing edge, not its leading edge.
    pub trailing: bool,
    /// The popover's content.
    #[component(part(default))]
    pub content: Vec<Element>,
}

/// The button a popover opens from: its label after its glyph, or the glyph alone.
fn face(
    key: &str,
    label: &str,
    icon: Option<tilo_ui_base::icons::Icon>,
    icon_only: bool,
    role: Option<ButtonRole>,
) -> Button {
    let button = match icon {
        Some(icon) if icon_only => Button::icon_only(key, icon, label),
        Some(icon) => Button::new(key, label).with_icon(icon),
        None => Button::new(key, label),
    };
    match role {
        Some(role) => button.role(role),
        None => button,
    }
}

pub struct DeclaredPopoverButton {
    pair: tilo_ui_controls::widget::PopoverButton<Container>,
}

impl DeclaredPopoverButton {
    #[must_use]
    pub fn new(key: &str, mut props: PopoverButtonProps) -> Self {
        let content = column(std::mem::take(&mut props.content));
        let mut pair =
            face(key, &props.label, props.icon, props.icon_only, props.role).with_popover(content);
        if let Some(side) = props.side {
            pair = pair.side(side);
        }
        if props.trailing {
            pair = pair.aligned(tilo_ui_controls::widget::PanelAlign::Trailing);
        }
        Self { pair }
    }

    #[must_use]
    pub fn pair(&mut self) -> &mut tilo_ui_controls::widget::PopoverButton<Container> {
        &mut self.pair
    }
}

impl Widget for DeclaredPopoverButton {
    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }

    fn as_any_mut(&mut self) -> Option<&mut dyn std::any::Any> {
        Some(self)
    }

    fn sync(
        &mut self,
        state: &tilo_ui_base::widget::AppModel,
        path: &tilo_ui_base::widget::ModelPath,
    ) {
        self.pair.sync(state, path);
    }

    fn update(
        &mut self,
        state: &tilo_ui_base::widget::AppModel,
        path: &tilo_ui_base::widget::ModelPath,
    ) -> bool {
        self.pair.update(state, path)
    }

    fn build_layout(
        &mut self,
        taffy: &mut taffy::TaffyTree<()>,
        theme: &tilo_ui_base::theme::Theme,
        node_map: &mut std::collections::HashMap<taffy::NodeId, *mut dyn Widget>,
    ) -> taffy::NodeId {
        self.pair.build_layout(taffy, theme, node_map)
    }

    fn apply_layout(&mut self, taffy: &taffy::TaffyTree<()>, node: taffy::NodeId, origin: Point) {
        self.pair.apply_layout(taffy, node, origin);
    }

    fn draw(&mut self, ctx: &mut tilo_ui_base::draw::DrawCtx<'_>) {
        #[allow(
            unused_variables,
            unused_mut,
            reason = "a draw binds only the parts it uses"
        )]
        let (scene, transform, text, theme, mut env) = ctx.parts();
        self.pair.draw_child(scene, transform, text, theme, &env);
    }

    fn draw_overlay(&mut self, ctx: &mut tilo_ui_base::draw::DrawCtx<'_>) {
        #[allow(
            unused_variables,
            unused_mut,
            reason = "a draw binds only the parts it uses"
        )]
        let (scene, transform, text, theme, mut env) = ctx.parts();
        self.pair
            .draw_overlay(&mut tilo_ui_base::draw::DrawCtx::new(
                scene,
                transform,
                text,
                theme,
                env.clone(),
            ));
    }

    fn handle_event(
        &mut self,
        event: &winit::event::WindowEvent,
        ctx: &mut tilo_ui_base::widget::EventCtx<'_>,
    ) {
        self.pair.handle_event(event, ctx);
    }

    fn children(&self) -> Vec<&dyn Widget> {
        self.pair.children()
    }

    fn children_mut(&mut self) -> Vec<&mut (dyn Widget + '_)> {
        self.pair.children_mut()
    }

    /// The button and its popover, and the popover's content, are laid out by the pair: the
    /// walk follows the pair's own.
    fn for_each_layout_child(&self, visitor: &mut dyn FnMut(&dyn Widget)) -> bool {
        tilo_ui_base::widget::Widget::for_each_layout_child(&self.pair, visitor)
    }

    fn for_each_child(&self, visitor: &mut dyn FnMut(&dyn Widget)) {
        self.pair.for_each_child(visitor);
    }

    fn get_rect(&self) -> Rect {
        self.pair.get_rect()
    }

    fn name(&self) -> &'static str {
        "PopoverButton"
    }

    fn accessibility(&self) -> Option<tilo_ui_base::a11y::AccessNode> {
        self.pair.accessibility()
    }
}

impl Described for DeclaredPopoverButton {
    type Props = PopoverButtonProps;

    fn from_props(key: &str, props: PopoverButtonProps) -> Self {
        Self::new(key, props)
    }

    /// The button's words and glyph, the side it opens on and its alignment change where the
    /// pair stands, so a popover it opened stays open.
    fn set_props(&mut self, props: PopoverButtonProps) -> bool {
        let PopoverButtonProps {
            label,
            icon,
            icon_only,
            role,
            side,
            trailing,
            content: _,
        } = props;
        let words = face("", &label, icon, icon_only, role);
        if !self.pair.button_mut().take_words(&words) {
            return false;
        }
        let popover = self.pair.popover_mut();
        popover.set_side(side.unwrap_or_default());
        popover.set_align(if trailing {
            PanelAlign::Trailing
        } else {
            PanelAlign::Leading
        });
        true
    }

    fn part_views(&mut self, part: &str) -> Option<&mut dyn tilo_ui_base::component::PartViews> {
        if part != "content" {
            return None;
        }
        let column = self
            .pair
            .popover_mut()
            .content_mut()
            .child_mut()?
            .as_any_mut()?
            .downcast_mut::<crate::widget::arrange::Arranged<crate::widget::arrange::FlexLayout>>(
            )?;
        Some(column)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_popover_trigger_stays_inside_a_narrow_row_beside_an_elided_label() {
        let usage = DeclaredPopoverButton::new(
            "usage",
            PopoverButtonProps {
                label: "Usage".into(),
                icon: Some(tilo_ui_base::icons::Icon::Info),
                icon_only: true,
                ..PopoverButtonProps::default()
            },
        );
        let mut row = crate::widget::arrange::Row::row()
            .fill_width()
            .push(Box::new(
                Text::new("Answered by a model with a very long custom name").with_truncate(true),
            ))
            .push(Box::new(Text::new("12m 39s").with_lines(Some(1))))
            .push(Box::new(usage));
        tilo_ui_controls::testing::lay_out(&mut row, 240.0, 60.0).expect("the row lays out");
        let time = row.child_mut(1).unwrap().get_rect();
        let trigger = row.child_mut(2).unwrap().get_rect();
        assert!(trigger.width() > 0.0 && trigger.x1 <= 240.0, "{trigger:?}");
        assert!(time.x1 <= trigger.x0, "{time:?} beside {trigger:?}");
    }

    /// A popover the person opened stays open while its props are given to it again, and closes
    /// when the host says it is closed.
    #[test]
    fn a_popover_takes_its_props_where_it_stands_and_keeps_what_was_opened() {
        let mut popover = DeclaredPopover::new(PopoverProps {
            label: Some("Filters".into()),
            ..PopoverProps::default()
        });
        popover.popover().set_open(true);
        let props = PopoverProps {
            open: true,
            label: Some("Filters".into()),
            side: Some(PopoverSide::Below),
            ..PopoverProps::default()
        };
        assert!(
            popover.set_props(props),
            "the popover takes its props where it stands"
        );
        assert!(
            popover.popover().is_open(),
            "the popover the person opened stayed open"
        );
        let closed = PopoverProps {
            open: false,
            label: Some("Filters".into()),
            ..PopoverProps::default()
        };
        assert!(popover.set_props(closed));
        assert!(
            !popover.popover().is_open(),
            "a popover the host closed shut"
        );
    }
    #[test]
    fn a_declared_panel_holds_the_keyboard_while_dismissible_or_modal() {
        let intents = tilo_ui_base::Intents::default();
        let dismiss = Event::View(tilo_ui_base::component::Intent::new(
            &intents, "panel", "dismiss",
        ));
        let mut panel = DeclaredPanel::new(FloatingPanelProps {
            dismiss: dismiss.clone(),
            ..FloatingPanelProps::default()
        });
        assert!(panel.traps_focus());
        assert!(panel.set_props(FloatingPanelProps::default()));
        assert!(
            !panel.traps_focus(),
            "a plain banner leaves the keyboard alone"
        );
        assert!(panel.set_props(FloatingPanelProps {
            dismiss: dismiss.clone(),
            ..FloatingPanelProps::default()
        }));
        assert!(panel.traps_focus());
        assert!(panel.set_props(FloatingPanelProps {
            shown: Some(false),
            dismiss,
            ..FloatingPanelProps::default()
        }));
        assert!(!panel.traps_focus(), "a closed panel releases the keyboard");
        assert!(panel.set_props(FloatingPanelProps {
            modal: true,
            ..FloatingPanelProps::default()
        }));
        assert!(panel.traps_focus(), "a modal needs no dismiss handler");
    }

    /// A panel that comes to fill its room holds its body inside a scroll of the panel's, which
    /// only a build can do: it is built again rather than keeping a body that neither scrolls nor
    /// ends where the panel does, and the views of its body still stand in the scroll it lays
    /// them in.
    #[test]
    fn a_panel_that_comes_to_fill_its_room_scrolls_the_body_it_holds() {
        let body = || vec![Box::new(crate::widget::arrange::Stack::stack()) as Element];
        let mut hugging = DeclaredPanel::new(FloatingPanelProps {
            body: body(),
            ..FloatingPanelProps::default()
        });
        assert!(
            hugging.part_views("body").is_some(),
            "the body's views stand in the panel the view declared"
        );
        assert!(
            !hugging.set_props(FloatingPanelProps {
                fill_height: true,
                ..FloatingPanelProps::default()
            }),
            "a panel that comes to fill its room is built again"
        );
        let mut filling = DeclaredPanel::new(FloatingPanelProps {
            fill_height: true,
            body: body(),
            ..FloatingPanelProps::default()
        });
        assert!(
            filling.part_views("body").is_some(),
            "the body's views stand in the scroll a panel filling its room gives them"
        );
    }
    /// A popover a view declares with no anchor and no point of its own stands beside the control
    /// the press that opened it answered: below it, or above it where the window has no room
    /// there, inside the window — never at its corner.
    #[test]
    fn a_declared_popover_opens_under_the_control_that_opened_it() {
        use tilo_ui_base::press;

        /// The panel a popover opened by a press on `control` paints, in an 800 by 600 window.
        fn panel_under(control: Rect) -> Rect {
            const PRESS: u32 = 73;
            press::note(PRESS);
            press::note_control(control);
            let mut open = DeclaredPopover::new(PopoverProps {
                label: Some("Power".into()),
                open: true,
                ..PopoverProps::default()
            });
            open.popover()
                .set_viewport(Rect::new(0.0, 0.0, 800.0, 600.0));
            tilo_ui_controls::testing::lay_out(&mut open, 800.0, 600.0)
                .expect("the popover lays out");
            let panel = open.popover().rect();
            press::forget();
            panel
        }

        // A control under the window's bar: the panel opens below it, in its column.
        let panel = panel_under(Rect::new(600.0, 8.0, 660.0, 40.0));
        assert!(panel.y0 >= 40.0, "below the control it answered: {panel:?}");
        assert!(panel.y0 < 60.0, "just below it: {panel:?}");
        assert!(
            panel.x0 >= 600.0 && panel.x1 <= 800.0,
            "in the control's column, inside the window: {panel:?}"
        );

        // A control at the window's foot: no room below, so the panel opens above it.
        let panel = panel_under(Rect::new(600.0, 540.0, 660.0, 596.0));
        assert!(
            panel.y1 <= 540.0,
            "above the control, whose room below cannot hold it: {panel:?}"
        );
        assert!(panel.y0 >= 0.0, "and inside the window: {panel:?}");
    }

    /// Solve `modal` in `tree` in a window `size` wide and tall, as the host solves its window
    /// on a frame, and place it where that solve put it.
    fn solve_in(
        modal: &mut DeclaredModal,
        tree: &mut taffy::TaffyTree<()>,
        node: taffy::NodeId,
        nodes: &std::collections::HashMap<taffy::NodeId, *mut dyn Widget>,
        text: &mut tilo_ui_base::text_render::TextRenderer,
        (width, height): (f32, f32),
    ) {
        let mut bindings = tilo_ui_base::widget::bound_nodes::BoundNodeMap::new();
        // SAFETY: the tree was built from `modal`, which this test holds exclusively.
        unsafe {
            bindings.rebuild(modal, tree, node, nodes);
            tilo_ui_base::widget::compute_widget_layout(
                tree,
                node,
                taffy::Size {
                    width: taffy::AvailableSpace::Definite(width),
                    height: taffy::AvailableSpace::Definite(height),
                },
                nodes,
                &bindings,
                text,
            )
            .expect("the sheet lays out");
        }
        modal.apply_layout(tree, node, vello::kurbo::Point::ZERO);
    }

    /// A line's height in the rows the sheets below hold.
    const ROW: f32 = 52.0;

    /// A list of `rows` rows, as a sheet's body holds them.
    fn rows(rows: usize) -> Element {
        let mut stack = crate::widget::arrange::Stack::stack().fill_width();
        for _ in 0..rows {
            stack = stack.push(Box::new(tilo_ui_controls::testing::TestLeaf::sized(
                200.0, ROW,
            )));
        }
        Box::new(stack)
    }

    /// The bottom of the content and where the wheel reaches, both from the top.
    fn wheeled_to_the_end(
        first: Element,
        replacement: Option<Element>,
        window: (f32, f32),
    ) -> (f32, f32) {
        use tilo_ui_base::synthetic_input::{cursor_moved, mouse_wheel};
        let _settled = tilo_ui_base::motion::testing::settled();
        let mut modal = DeclaredModal::new(ModalProps {
            title: "Set up a backup".into(),
            open: true,
            primary: Some("Next".into()),
            secondary: Some("Cancel".into()),
            body: vec![first],
            ..ModalProps::default()
        });
        let theme = tilo_ui_base::theme::Theme::dark();
        let mut text = tilo_ui_base::font_catalog::fixture_renderer();
        let mut tree = taffy::TaffyTree::<()>::new();
        let mut nodes = std::collections::HashMap::new();
        let mut node = modal.build_layout(&mut tree, &theme, &mut nodes);
        for _ in 0..3 {
            solve_in(&mut modal, &mut tree, node, &nodes, &mut text, window);
        }
        if let Some(next) = replacement {
            <DeclaredModal as Described>::part_views(&mut modal, "body")
                .expect("the body's views")
                .replace(0, next);
            // A changed structure is built again in a new tree, as the host builds it.
            tree = taffy::TaffyTree::new();
            nodes.clear();
            node = modal.build_layout(&mut tree, &theme, &mut nodes);
            for _ in 0..3 {
                solve_in(&mut modal, &mut tree, node, &nodes, &mut text, window);
            }
        }
        let body = modal.dialog().content().content_viewport_rect();
        assert!(
            body.height() > 0.0 && body.height() < f64::from(window.1),
            "the body is capped inside the window: {body:?}"
        );
        let send = |modal: &mut DeclaredModal, tree: &taffy::TaffyTree<()>, event| {
            tilo_ui_controls::testing::Dispatch::new()
                .layout(tree, node)
                .send(modal, &event);
        };
        send(
            &mut modal,
            &tree,
            cursor_moved(body.center().x, body.center().y),
        );
        for _ in 0..400 {
            send(&mut modal, &tree, mouse_wheel(0.0, -3.0));
            solve_in(&mut modal, &mut tree, node, &nodes, &mut text, window);
        }
        let scroll = modal.dialog().content();
        #[expect(clippy::cast_possible_truncation, reason = "a test window's height")]
        let shown = body.height() as f32;
        (scroll.max_offset_y() + shown, scroll.offset_y() + shown)
    }

    #[test]
    fn a_new_sheet_step_starts_at_the_top_with_one_scroll_area() {
        let _settled = tilo_ui_base::motion::testing::settled();
        let props = |heading| ModalProps {
            title: "Set up a backup".into(),
            heading,
            open: true,
            primary: Some("Next".into()),
            secondary: Some("Cancel".into()),
            ..ModalProps::default()
        };
        let mut modal = DeclaredModal::new(ModalProps {
            body: vec![rows(30)],
            ..props(None)
        });
        let theme = tilo_ui_base::theme::Theme::light();
        let mut text = tilo_ui_base::font_catalog::fixture_renderer();
        let mut place = |modal: &mut DeclaredModal| {
            let mut tree = taffy::TaffyTree::<()>::new();
            let mut nodes = std::collections::HashMap::new();
            let node = modal.build_layout(&mut tree, &theme, &mut nodes);
            solve_in(modal, &mut tree, node, &nodes, &mut text, (320.0, 568.0));
        };
        place(&mut modal);
        modal.dialog().content_mut().set_offset_y(180.0);
        assert!(modal.set_props(props(None)));
        assert!(modal.dialog().content().offset_y() > 0.0);
        assert!(modal.set_props(props(Some("Choose what to back up".into()))));
        place(&mut modal);
        let dialog = modal.dialog();
        assert!(dialog.content().offset_y() < 0.5);
        let viewport = dialog.content().content_viewport_rect();
        assert!(viewport.y0 >= dialog.header_rect().unwrap().y1);
        assert!(viewport.y1 <= dialog.body_rect().y1 + 0.5);
    }

    /// A declared sheet holding more rows than its room shows scrolls to its last row: its body
    /// is capped at the room above its answers, and its scroll reaches the whole of what it holds,
    /// as a list of every app on a device does, whether the list was there when the sheet opened
    /// or arrived after.
    #[test]
    fn a_capped_modal_with_more_rows_than_fit_scrolls_to_its_last_row() {
        for (first, then) in [(80, 80), (10, 80)] {
            let held = ROW * then as f32;
            let (ends, reached) = wheeled_to_the_end(
                rows(first),
                (then != first).then(|| rows(then)),
                (1280.0, 800.0),
            );
            assert!(
                ends >= held - 0.5,
                "opened with {first} rows, holding {then}: the scroll ends at {ends} of {held}"
            );
            assert!(
                (reached - ends).abs() < 0.5,
                "opened with {first} rows, holding {then}: the wheel stops at {reached} of {ends}"
            );
        }
    }

    #[test]
    fn a_shortcut_guide_reaches_the_last_command_in_a_short_sheet() {
        use crate::widget::{InputHint, KeyHint, KeyHints};
        let hints = (1..=13)
            .map(|day| KeyHint::new(["Ctrl", "Shift", "Right"], format!("Move to day {day}")))
            .collect();
        let (end, reached) =
            wheeled_to_the_end(Box::new(KeyHints::new(hints)), None, (320.0, 300.0));
        let cap = InputHint::keycap_height(&tilo_ui_base::theme::Theme::dark());
        assert!(
            f64::from(end) >= 13.0 * cap,
            "all thirteen chords need room"
        );
        assert!(
            (reached - end).abs() < 0.5,
            "the wheel stops at {reached} of {end}"
        );
    }

    #[test]
    fn a_declared_dialog_routes_the_spoken_close_action_only_while_open() {
        let events = tilo_ui_base::Intents::default();
        let props = |open| ModalProps {
            title: "Contents".into(),
            open,
            dismiss: Event::View(tilo_ui_base::component::Intent::new(
                &events, "sheet", "dismiss",
            )),
            ..ModalProps::default()
        };
        let mut modal = DeclaredModal::new(props(true));
        let close = |modal: &mut DeclaredModal| {
            modal.perform_semantic_action(
                "modal.close",
                &tilo_ui_base::a11y::Action::Activate,
                &mut tilo_ui_base::widget::Edits::lend(&mut automerge::AutoCommit::new()),
                &automerge::ROOT,
            )
        };
        assert!(!modal.accessibility_hidden());
        assert!(close(&mut modal));
        assert!(modal.set_props(props(false)));
        assert!(modal.accessibility_hidden());
        assert!(!close(&mut modal));
        let fired = events.take();
        assert_eq!(fired.len(), 1);
        assert_eq!(fired[0].event, "dismiss");
    }

    #[test]
    fn a_sheet_keeps_its_picture_when_the_view_releases_the_body() {
        use crate::test_support::ms;
        use tilo_ui_base::motion::{frame_now, pin_frame_at};
        use tilo_ui_base::offscreen::OffscreenRenderer;
        use tilo_ui_base::presence::PresenceCtx;
        use vello::{Scene, kurbo::Affine, peniko::Color};

        let previous = tilo_ui_base::motion::input_source();
        tilo_ui_base::motion::note_input(&tilo_ui_base::synthetic_input::mouse_press());
        let mut renderer = OffscreenRenderer::new(320, 568);
        let mut text = tilo_ui_base::font_catalog::fixture_renderer();
        for reduced in [false, true] {
            let start = frame_now();
            let _at = pin_frame_at(start);
            let theme = tilo_ui_base::theme::Theme::dark().with_reduce_motion(reduced);
            let props = |open| ModalProps {
                title: "Go to location".into(),
                open,
                primary: Some("Go".into()),
                secondary: Some("Cancel".into()),
                ..ModalProps::default()
            };
            let mut modal = DeclaredModal::new(props(false));
            let mut frame = |modal: &mut DeclaredModal, change: Option<bool>| {
                if let Some(open) = change {
                    assert!(modal.set_props(props(open)));
                    let body = modal.part_views("body").unwrap();
                    if open {
                        body.insert(0, rows(4));
                    } else {
                        body.remove(0);
                    }
                }
                let mut tree = taffy::TaffyTree::<()>::new();
                let mut nodes = std::collections::HashMap::new();
                let node = modal.build_layout(&mut tree, &theme, &mut nodes);
                solve_in(modal, &mut tree, node, &nodes, &mut text, (320., 568.));
                let mut scene = Scene::new();
                modal.draw_overlay(&mut tilo_ui_base::DrawCtx::new(
                    &mut scene,
                    Affine::IDENTITY,
                    &mut text,
                    &theme,
                    PresenceCtx::empty().draw_env(),
                ));
                renderer.render(&scene, Color::WHITE)
            };
            let blank = frame(&mut modal, None);
            let _ = frame(&mut modal, Some(true));
            let _at = pin_frame_at(ms(start, 500));
            let open = frame(&mut modal, None);
            let top = modal.dialog().dialog_rect().y0;
            assert!(top > 0. && open != blank);
            let leaving = frame(&mut modal, Some(false));
            assert!(
                open == leaving,
                "closing changed the visible body before motion"
            );
            assert!(modal.modal_capture().is_none());
            let _at = pin_frame_at(ms(start, 545));
            let midway = frame(&mut modal, None);
            assert!(midway != open && midway != blank);
            // At the grip's original height, the sheet has either moved
            // away (uniform scrim) or is still fading in place.
            let row = tilo_ui_base::num::usize_of_f64(top + 16.);
            let grip = |pixels: &[u8]| {
                (row - 3..=row + 3).any(|line| {
                    let first = line * 320 * 4;
                    pixels[first + 160 * 4] != pixels[first + 80 * 4]
                })
            };
            assert!(grip(&open));
            assert_eq!(grip(&midway), reduced);
            let _ = frame(&mut modal, Some(true));
            let _at = pin_frame_at(ms(start, 1050));
            assert!(open == frame(&mut modal, None));
            let _ = frame(&mut modal, Some(false));
            let _at = pin_frame_at(ms(start, 1550));
            assert!(blank == frame(&mut modal, None));
            assert!(!modal.presents_modal());
        }
        tilo_ui_base::motion::note_source(previous);
    }

    #[test]
    fn pulling_a_sheet_by_its_grip_only_dismisses_on_a_deliberate_release() {
        use tilo_ui_base::component::Intent;
        use tilo_ui_base::synthetic_input::{cursor_moved, mouse_press, mouse_release};
        use tilo_ui_controls::testing::dispatch;
        use winit::event::{DeviceId, Touch, TouchPhase, WindowEvent};
        let _settled = tilo_ui_base::motion::testing::settled();
        let theme = tilo_ui_base::theme::Theme::dark();
        let mut text = tilo_ui_base::font_catalog::fixture_renderer();
        let events = tilo_ui_base::Intents::default();
        let mut modal = DeclaredModal::new(ModalProps {
            title: "Go to location".into(),
            open: true,
            primary: Some("Go".into()),
            secondary: Some("Cancel".into()),
            act_primary: Event::View(Intent::new(&events, "sheet", "go")),
            dismiss: Event::View(Intent::new(&events, "sheet", "dismiss")),
            body: vec![rows(5)],
            ..ModalProps::default()
        });
        let mut tree = taffy::TaffyTree::<()>::new();
        let mut nodes = std::collections::HashMap::new();
        let node = modal.build_layout(&mut tree, &theme, &mut nodes);
        solve_in(&mut modal, &mut tree, node, &nodes, &mut text, (320., 568.));
        let card = modal.dialog().dialog_rect();
        let go = modal.dialog().primary_rect().center();
        let y = card.y0 + 16.;
        assert!(card.y0 > 0.);
        assert!(modal.claims_raw_touch(Point::new(go.x, y)));
        assert!(!modal.claims_raw_touch(go));
        let finger = |phase, at| {
            WindowEvent::Touch(Touch {
                device_id: DeviceId::dummy(),
                phase,
                location: winit::dpi::PhysicalPosition::new(go.x, at),
                force: None,
                id: 1,
            })
        };
        for (end, at) in [
            (TouchPhase::Ended, y),
            (TouchPhase::Ended, y + 12.),
            (TouchPhase::Cancelled, go.y),
            (TouchPhase::Ended, go.y),
        ] {
            assert!(dispatch(&mut modal, &finger(TouchPhase::Started, y)));
            assert!(dispatch(&mut modal, &finger(TouchPhase::Moved, at)));
            assert!(modal.needs_animation_frame());
            assert!(dispatch(&mut modal, &finger(end, at)));
            let fired = events.take();
            if end == TouchPhase::Ended && at == go.y {
                assert_eq!(fired.len(), 1);
                assert_eq!(fired[0].event, "dismiss");
            } else {
                assert!(fired.is_empty());
            }
        }
        dispatch(&mut modal, &cursor_moved(go.x, y));
        dispatch(&mut modal, &mouse_press());
        dispatch(&mut modal, &cursor_moved(go.x, go.y));
        dispatch(&mut modal, &mouse_release());
        let fired = events.take();
        assert_eq!(fired.len(), 1);
        assert_eq!(fired[0].event, "dismiss");
    }

    #[test]
    fn a_short_declared_sheet_keeps_the_page_visible_on_a_phone() {
        let _settled = tilo_ui_base::motion::testing::settled();
        let theme = tilo_ui_base::theme::Theme::dark();
        let mut text = tilo_ui_base::font_catalog::fixture_renderer();
        for count in [2, 30] {
            let mut modal = DeclaredModal::new(ModalProps {
                title: "Selected passage".into(),
                open: true,
                primary: Some("Highlight".into()),
                secondary: Some("Dismiss".into()),
                body: vec![rows(count)],
                ..ModalProps::default()
            });
            let mut tree = taffy::TaffyTree::<()>::new();
            let mut nodes = std::collections::HashMap::new();
            let node = modal.build_layout(&mut tree, &theme, &mut nodes);
            solve_in(
                &mut modal,
                &mut tree,
                node,
                &nodes,
                &mut text,
                (390.0, 844.0),
            );
            let dialog = modal.dialog();
            let card = dialog.dialog_rect();
            assert!((card.y1 - 844.0).abs() < 1.0, "{card:?}");
            assert!(card.contains(dialog.primary_rect().center()));
            if count == 2 {
                assert!(card.y0 > 300.0, "{card:?}");
            } else {
                assert!(card.y0.abs() < 1.0, "{card:?}");
            }
        }
    }

    /// A sheet first solved in a short window measured its body in that room: solved again in the
    /// window it stands in, its body takes the larger room rather than keeping the smaller one.
    #[test]
    fn a_sheet_takes_the_room_of_the_window_it_stands_in() {
        let _settled = tilo_ui_base::motion::testing::settled();
        let mut modal = DeclaredModal::new(ModalProps {
            title: "Set up a backup".into(),
            open: true,
            primary: Some("Next".into()),
            secondary: Some("Cancel".into()),
            body: vec![rows(30)],
            ..ModalProps::default()
        });
        let theme = tilo_ui_base::theme::Theme::dark();
        let mut text = tilo_ui_base::font_catalog::fixture_renderer();
        let mut tree = taffy::TaffyTree::<()>::new();
        let mut nodes = std::collections::HashMap::new();
        let node = modal.build_layout(&mut tree, &theme, &mut nodes);
        for _ in 0..3 {
            solve_in(
                &mut modal,
                &mut tree,
                node,
                &nodes,
                &mut text,
                (1280.0, 300.0),
            );
        }
        let short = modal.dialog().content().content_viewport_rect().height();
        for _ in 0..3 {
            solve_in(
                &mut modal,
                &mut tree,
                node,
                &nodes,
                &mut text,
                (1280.0, 800.0),
            );
        }
        let tall = modal.dialog().content().content_viewport_rect().height();
        assert!(
            tall > short + 100.0,
            "the body grew from the short window's room {short} to the window's {tall}"
        );
    }

    /// A change of a declared modal's body changes the views it holds where they stand, so a
    /// field in an open sheet keeps what was typed in it.
    #[test]
    fn a_declared_modal_body_changes_where_it_stands() {
        let mut modal = DeclaredModal::new(ModalProps {
            title: "New connection".into(),
            open: true,
            body: vec![Box::new(tilo_ui_base::widget::Spacer::new()) as Element],
            ..ModalProps::default()
        });
        let views = <DeclaredModal as Described>::part_views(&mut modal, "body")
            .expect("the body's views stand in the column the sheet's scroll holds");
        assert_eq!(views.len(), 1, "the body holds the view the view declared");
    }
}
