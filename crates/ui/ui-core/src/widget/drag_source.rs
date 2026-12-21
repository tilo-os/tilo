//! `DragSource`: a view whose content a person can pick up and drag to another drop target in
//! the same window (a chat composer, a dock's run, a canvas).
//!
//! The toolkit already drags inside one window through the drag bus
//! ([`crate::widget::drag_bus`]): a run publishes what it lifted, every other run reads it, and
//! the release records the drop the run whose extent holds the pointer takes. What was missing
//! is a way for a *view* that is not a run's item — a search hit, a row of another view, a
//! message's attachment chip — to be the thing picked up. This widget is that: it wraps a
//! child, and a press that travels past [`DRAG_START_THRESHOLD_PX`] publishes the node's
//! `resource` on the bus with the node's `title` as the ghost's label.
//!
//! A press that does not travel is the child's own: the wrapper forwards it, so the row's
//! `activate`, the chip's `press` and every control inside keep working exactly as they would
//! without the wrapper.

use std::collections::HashMap;
use std::path::PathBuf;

use taffy::{NodeId, TaffyTree};
use vello::kurbo::{Point, Rect};
use winit::event::{ElementState, MouseButton, WindowEvent};
use winit::keyboard::{Key, NamedKey};

use tilo_ui_base::dnd::DRAG_START_THRESHOLD_PX;

use crate::widget::arrange::{Distribute, Part, Stack};
use tilo_ui_base::theme::Theme;
use tilo_ui_base::tokens::Rhythm;
use tilo_ui_base::{widget::Decorator, widget::DrawChild, widget::Element, widget::Widget};

/// What a `DragSource` carries on the drag bus: the kind its payload is written as, so a target
/// reads a resource id out of the blob without knowing which view made the drag.
pub const RESOURCE_PAYLOAD: &str = "resource";

/// What a `DragSource` that stands for device files and no resource carries on the bus: their
/// paths, each ended by a NUL, which no path holds.
pub const FILES_PAYLOAD: &str = "files";

/// The paths a [`FILES_PAYLOAD`] blob names.
#[must_use]
pub fn files_of(blob: &[u8]) -> Vec<String> {
    blob.split(|byte| *byte == 0)
        .filter(|path| !path.is_empty())
        .map(|path| String::from_utf8_lossy(path).into_owned())
        .collect()
}

#[path = "drag_source_component.rs"]
mod component;
pub use component::{DragMarkProps, DragSourceProps};

/// A press that may become a drag.
#[derive(Clone, Copy, Debug)]
struct Lift {
    start: Point,
    child_pressed: bool,
    /// The press travelled past the threshold: the drag is live.
    active: bool,
    /// The desktop carries it: the files went out as a real file drag, so nothing goes on the
    /// window's own bus.
    offered: bool,
}

/// One view a person can drag out of, as a source on the drag bus. See the module docs.
pub struct DragSource {
    /// The child, in a stack of one: the wrapper's layout node is that stack's, so what it
    /// draws and lays out is the child whatever the child is.
    column: Stack,
    /// The resource the drag carries, as its address (`chat.workspace/messages/<id>`): what a
    /// drop target names when the pointer is let go.
    resource: String,
    /// What the ghost under the pointer says.
    title: String,
    /// The device files the drag offers another app: a press that travels starts the desktop's
    /// own drag of them. Empty for a drag that stays in this window.
    files: Vec<PathBuf>,
    /// The view's own key: what the bus knows this source by, so its payload never lands back
    /// on itself.
    key: String,
    rect: Rect,
    handle: bool,
    opens_resource: bool,
    preview_tiles: Option<super::drag_bus::PreviewTiles>,
    lift: Option<Lift>,
    activate: tilo_ui_base::component::Event,
    /// Where the pointer last was, in this widget's logical coordinates.
    cursor: Point,
    focused: bool,
    dirty: bool,
}

impl DragSource {
    /// `child` dragged as the resource `resource`, shown under the pointer as `title`, known on
    /// the bus by `key`.
    pub fn new(
        key: impl Into<String>,
        child: Element,
        resource: impl Into<String>,
        title: impl Into<String>,
    ) -> Self {
        Self {
            column: Stack::stack()
                .stretch_content()
                .fill_width()
                .gap(Rhythm::None)
                .push_part(Part::new(child)),
            resource: resource.into(),
            title: title.into(),
            files: Vec::new(),
            key: key.into(),
            rect: Rect::ZERO,
            handle: false,
            opens_resource: false,
            preview_tiles: None,
            lift: None,
            activate: tilo_ui_base::component::Event::None,
            cursor: Point::ZERO,
            focused: false,
            dirty: true,
        }
    }

    /// Centre a label in a handle that takes the whole height of its band.
    #[must_use]
    pub(super) fn centered(mut self) -> Self {
        self.column = self.column.fill_height().distribute(Distribute::Center);
        self
    }

    fn links_resource(&self) -> bool {
        self.opens_resource && !self.activate.is_none() && !self.resource.is_empty()
    }

    /// What the drag carries.
    #[must_use]
    pub fn resource(&self) -> &str {
        &self.resource
    }

    /// The view the source wraps.
    #[must_use]
    pub fn content(&self) -> &dyn Widget {
        self.column
            .children()
            .into_iter()
            .next()
            .map_or_else(|| &self.column as &dyn Widget, |child| child)
    }

    /// The device files the drag offers another app, by path.
    #[must_use]
    pub fn with_files(mut self, files: Vec<PathBuf>) -> Self {
        self.files = files;
        self
    }

    /// Take new content, a resource, a title and the files it offers, as a rebuilt view gives
    /// them.
    pub(crate) fn set_content(
        &mut self,
        content: Option<Element>,
        resource: String,
        title: String,
        files: Vec<PathBuf>,
    ) {
        if let Some(content) = content {
            let _ = self.column.replace(0, content);
        }
        if self.resource != resource || self.title != title || self.files != files {
            self.dirty = true;
        }
        self.resource = resource;
        self.title = title;
        self.files = files;
    }

    /// What the drag publishes: the resource's address in the blob, or, for a source that stands
    /// for device files and no resource, their paths.
    fn payload(&self) -> tilo_ui_base::dnd::DragPayload {
        if self.resource.is_empty() && !self.files.is_empty() {
            let mut blob = Vec::new();
            for file in &self.files {
                blob.extend_from_slice(file.as_os_str().as_encoded_bytes());
                blob.push(0);
            }
            return tilo_ui_base::dnd::DragPayload::Custom {
                kind: FILES_PAYLOAD.to_owned(),
                blob,
            };
        }
        tilo_ui_base::dnd::DragPayload::Custom {
            kind: RESOURCE_PAYLOAD.to_owned(),
            blob: self.resource.as_bytes().to_vec(),
        }
    }

    /// The press took the widget at `point`, when it is one of this source's to take: a drag
    /// may follow. Whether it did.
    fn press(&mut self, point: Point, child_pressed: bool) -> bool {
        if !self.takes(point) {
            return false;
        }
        self.lift = Some(Lift {
            start: point,
            child_pressed,
            active: false,
            offered: false,
        });
        self.dirty = true;
        true
    }

    /// Whether a press at `point` is this source's: over the view it wraps. A press anywhere
    /// else — on a bar laid over the windows the source stands in — is not the source's to
    /// take: taking it lifted a view the pointer was nowhere near and held the pointer, so the
    /// release that would have clicked what was pressed went to the source instead.
    fn takes(&self, point: Point) -> bool {
        self.column.get_rect().contains(point)
    }

    /// The pointer moved: past the threshold the drag is live on the bus, and stays live until
    /// it is let go.
    fn travel(&mut self, point: Point) {
        let Some(lift) = self.lift.as_mut() else {
            return;
        };
        if !lift.active && lift.start.distance(point) > DRAG_START_THRESHOLD_PX {
            lift.active = true;
            // A drag of device files leaves the window: the desktop carries it, and another app
            // takes it. It is started here, where the press that began it still holds the
            // pointer, so the drag is the person's own.
            if !self.files.is_empty() && tilo_ui_base::dnd::start_file_drag(&self.files) {
                lift.offered = true;
                // Dropped back on this window, the files are this drag still: a target here
                // takes them as it takes any drag of its own window.
                crate::widget::drag_bus::offer(
                    self.key.clone(),
                    self.payload(),
                    self.title.clone(),
                    self.files.clone(),
                );
                self.dirty = true;
                return;
            }
        }
        if !lift.active {
            return;
        }
        let press = lift.start;
        self.dirty = true;
        super::drag_bus::carry_with_tiles(
            self.key.clone(),
            self.payload(),
            self.title.clone(),
            point,
            self.rect,
            self.preview_tiles.clone(),
        );
        if self.key.ends_with(super::canvas_place::HANDLE_KEY) {
            super::drag_bus::hold_frame(self.rect, press);
        }
    }

    /// Let go: the drop is recorded for whichever target's extent holds the pointer, and the
    /// press ends. `Some(true)` when a drag ran (the child sees no click), `Some(false)` when
    /// the press never travelled (the child may take the release as the click it is), `None`
    /// when there was no press here at all.
    fn release(&mut self) -> Option<bool> {
        let lift = self.lift.take()?;
        self.dirty = true;
        if lift.offered {
            // The desktop carries it, and its drop — here or in another app — is the desktop's
            // to say: this window's bus never held it in flight.
            return Some(true);
        }
        if lift.active {
            let landed = crate::widget::drag_bus::Landed {
                source: self.key.clone(),
                payload: self.payload(),
                pointer: self.cursor,
            };
            crate::widget::drag_bus::end(Some(landed));
        } else {
            crate::widget::drag_bus::end(None);
        }
        Some(lift.active)
    }
}

impl Decorator for DragSource {
    type Inner = Stack;

    fn inner(&self) -> &Stack {
        &self.column
    }

    fn inner_mut(&mut self) -> &mut Stack {
        &mut self.column
    }

    fn update(
        &mut self,
        state: &tilo_ui_base::widget::AppModel,
        path: &tilo_ui_base::widget::ModelPath,
    ) -> bool {
        let changed = self.column.update(state, path);
        changed | self.dirty
    }

    fn apply_layout(&mut self, taffy: &TaffyTree<()>, node: NodeId, origin: Point) {
        self.rect = tilo_ui_base::widget::layout_rect(taffy, node, origin);
        self.column.apply_layout(taffy, node, origin);
    }

    fn draw(&mut self, ctx: &mut tilo_ui_base::draw::DrawCtx<'_>) {
        #[allow(
            unused_variables,
            unused_mut,
            reason = "a draw binds only the parts it uses"
        )]
        let (scene, transform, text, theme, mut env) = ctx.parts();
        self.column.draw_child(scene, transform, text, theme, &env);
        if self.focused && self.links_resource() {
            tilo_ui_controls::widget::paint_focus_ring(
                scene,
                transform,
                self.rect,
                f64::from(theme.tokens.radii.control),
                theme,
            );
        }
        self.dirty = false;
    }

    fn needs_redraw(&self) -> bool {
        self.dirty || self.column.needs_redraw()
    }

    fn touch_claim(&self, point: Point) -> tilo_ui_base::interaction::TouchClaim {
        if self.handle && self.takes(point) {
            tilo_ui_base::interaction::TouchClaim::Drag
        } else {
            self.column.touch_claim(point)
        }
    }

    fn wants_pointer_capture(&self) -> bool {
        self.lift.is_some()
    }

    fn handle_event(&mut self, event: &WindowEvent, ctx: &mut tilo_ui_base::widget::EventCtx<'_>) {
        match event {
            WindowEvent::CursorMoved { position, .. } => {
                let point = ctx.logical(position);
                self.cursor = point;
                if self.lift.is_some() {
                    self.travel(point);
                    // A drag that started lets go of the child's press, so the release never
                    // also activates what was picked up.
                    if self.lift.is_some_and(|lift| lift.active) {
                        let away = WindowEvent::CursorLeft {
                            device_id: winit::event::DeviceId::dummy(),
                        };
                        self.column.handle_event(&away, ctx);
                        *ctx.handled = true;
                        return;
                    }
                }
            }
            WindowEvent::CursorLeft { .. } => {
                self.lift = None;
                self.dirty = true;
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Left,
                ..
            } => {
                // The press is the child's first — a button in it takes it as any button does —
                // and it is the source's too: a press that travels lifts the whole view, and one
                // that does not is the child's click, taken on the release below.
                self.column.handle_event(event, ctx);
                // The source is the view it wraps, and only that view: a press elsewhere is not
                // its to lift, nor to hold the pointer for.
                if self.press(self.cursor, *ctx.handled) {
                    *ctx.focus_target = Some(ctx.node_id);
                }
                return;
            }
            WindowEvent::MouseInput {
                state: ElementState::Released,
                button: MouseButton::Left,
                ..
            } => {
                let child_pressed = self.lift.is_some_and(|lift| lift.child_pressed);
                let dragged = self.release();
                if dragged == Some(true) {
                    *ctx.handled = true;
                    return;
                }
                // The press stayed put: its release is the child's own click, as though this
                // wrapper were not there, so a row still opens and a card still activates.
                self.column.handle_event(event, ctx);
                if dragged == Some(false)
                    && !child_pressed
                    && !*ctx.handled
                    && !self.activate.is_none()
                    && self.takes(self.cursor)
                {
                    self.activate.fire(None);
                    *ctx.handled = true;
                }
                return;
            }
            WindowEvent::KeyboardInput { event, .. }
                if self.focused
                    && self.links_resource()
                    && self.lift.is_none()
                    && event.state == ElementState::Pressed
                    && event.logical_key == Key::Named(NamedKey::Enter) =>
            {
                if !event.repeat {
                    self.activate.fire(None);
                }
                *ctx.handled = true;
                return;
            }
            WindowEvent::KeyboardInput { event, .. }
                if event.state == ElementState::Pressed
                    && event.logical_key == Key::Named(NamedKey::Escape)
                    && self.lift.is_some() =>
            {
                self.lift = None;
                self.dirty = true;
                crate::widget::drag_bus::end(None);
                *ctx.handled = true;
                return;
            }
            _ => {}
        }
        self.column.handle_event(event, ctx);
    }

    fn is_focusable(&self) -> bool {
        self.links_resource()
    }

    fn is_focused(&self) -> bool {
        self.focused && self.links_resource()
    }

    fn set_focus(&mut self, focused: bool) {
        self.dirty |= self.focused != focused;
        self.focused = focused;
    }

    fn accessibility(&self) -> Option<tilo_ui_base::a11y::AccessNode> {
        use tilo_ui_base::a11y::{AccessNode, AccessState, Role};
        if self.links_resource() {
            Some(
                AccessNode::new(Role::Link)
                    .with_state(AccessState::new().focusable(true).focused(self.focused))
                    .with_item(self.resource.clone())
                    .with_name(self.title.clone()),
            )
        } else {
            self.column.accessibility()
        }
    }

    fn perform_action(
        &mut self,
        action: &tilo_ui_base::a11y::Action,
        key_path: &[u64],
        state: &mut tilo_ui_base::widget::Edits<'_>,
        path: &tilo_ui_base::widget::ModelPath,
    ) -> bool {
        if self.links_resource()
            && key_path.is_empty()
            && matches!(action, tilo_ui_base::a11y::Action::Activate)
        {
            self.activate.fire(None);
            return true;
        }
        self.column.perform_action(action, key_path, state, path)
    }

    fn cursor_shape(&self, point: Point) -> Option<winit::window::CursorIcon> {
        self.column.cursor_shape(point).or_else(|| {
            (self.links_resource() && self.takes(point))
                .then_some(winit::window::CursorIcon::Pointer)
        })
    }

    fn get_rect(&self) -> Rect {
        self.column.get_rect()
    }

    fn name(&self) -> &'static str {
        "DragSource"
    }

    fn build_layout(
        &mut self,
        taffy: &mut TaffyTree<()>,
        theme: &Theme,
        node_map: &mut HashMap<NodeId, *mut dyn Widget>,
    ) -> NodeId {
        self.column.build_layout(taffy, theme, node_map)
    }

    fn for_each_child(&self, visit: &mut dyn FnMut(&dyn Widget)) {
        self.column.for_each_child(visit);
    }

    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }

    fn as_any_mut(&mut self) -> Option<&mut dyn std::any::Any> {
        Some(self)
    }
}

#[cfg(test)]
#[path = "drag_source_tests.rs"]
mod tests;

impl tilo_ui_base::component::PartViews for DragSource {
    fn len(&self) -> usize {
        1
    }

    fn view_mut(&mut self, index: usize) -> Option<&mut Element> {
        (index == 0).then_some(())?;
        self.column.child_mut(0)
    }

    fn insert(&mut self, index: usize, view: Element) {
        self.column.insert(index, Part::new(view));
    }

    fn remove(&mut self, index: usize) {
        self.column.remove(index);
    }

    fn move_view(&mut self, from: usize, to: usize) {
        self.column.move_part(from, to);
    }

    fn replace(&mut self, index: usize, view: Element) {
        let _ = self.column.replace(index, view);
    }
}
