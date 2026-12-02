//! `DrawnWindow`: a window the shell draws itself, whose pixels are also its picture.
//!
//! A place that shows its resource through the resource's own view is drawn by the shell, in the
//! shell's own scene: no client buffer holds it. A view that shows windows small (the overview,
//! the switcher) still needs its pixels, and so does the flight that carries a window into such a
//! view. The shell wraps such a place's body in a `DrawnWindow`: it lays out and draws exactly as
//! its body does, and each time it draws (which is whenever something in the window changed), it
//! hands what it drew to the host's [`DrawnWindows`], keyed by the window's key in the reading.
//! The host renders a window's picture from that, at the size the picture is shown at, and only
//! while a view pictures the window: nothing is laid out or drawn a second time.
//!
//! What a window drew stays with the host after the window's widget leaves the tree (the overview
//! takes the places' room while it is up), so the picture is the window as it last stood.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::collections::HashMap;
use std::rc::Rc;

use taffy::{NodeId, TaffyTree};
use vello::Scene;
use vello::kurbo::{Point, Rect};

use tilo_ui_base::component::{Component, Described, PartViews};
use tilo_ui_base::theme::Theme;
use tilo_ui_base::widget::{DrawChild, Element, Spacer, Widget};

/// What one window drew the last time it was drawn.
#[derive(Clone)]
pub struct Drawing {
    /// What it drew, in the drawing frame's device pixels.
    pub scene: Rc<Scene>,
    /// Where it stands in that frame, in its logical pixels.
    pub rect: Rect,
    /// Device pixels per logical pixel of that frame.
    pub scale: f64,
    /// Moves with every draw: a picture rendered from an older one is out of date.
    pub generation: u64,
}

impl Drawing {
    /// Where it stands in the frame's device pixels.
    #[must_use]
    pub fn bounds(&self) -> Rect {
        self.rect.scale_from_origin(self.scale)
    }
}

/// One window as the host keeps it.
struct Kept {
    drawing: Drawing,
    /// Its widget stands on the tree.
    standing: bool,
    /// When its widget left the tree, while it is not standing.
    left: Option<tilo_ui_base::time::Instant>,
}

/// How long a window that left the tree still stands where it stood: a view that comes up in its
/// room (the overview) is laid out and names its picture within a few frames of the window
/// leaving, and flies it from there. One that left longer ago stands nowhere.
const LINGERS: std::time::Duration = std::time::Duration::from_millis(500);

#[derive(Default)]
struct Held {
    windows: BTreeMap<String, Kept>,
    /// Moves with every draw of any window.
    generation: u64,
}

/// Where the windows a tree draws itself hand what they drew, shared with the host that renders
/// their pictures: a cheap handle, every clone the same.
///
/// A host installs it ([`install`]) around the passes that lay out and draw its tree. With none
/// installed a [`DrawnWindow`] draws straight into the frame and keeps nothing.
#[derive(Clone, Default)]
pub struct DrawnWindows {
    held: Rc<RefCell<Held>>,
}

impl DrawnWindows {
    /// A handle no window drew into yet.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// What window `key` drew last, if it ever drew here.
    #[must_use]
    pub fn drawing(&self, key: &str) -> Option<Drawing> {
        self.held
            .borrow()
            .windows
            .get(key)
            .map(|kept| kept.drawing.clone())
    }

    /// Where window `key` stood when its widget was last on the tree, in the frame's logical
    /// pixels, while it stands there now or left it moments ago ([`LINGERS`]): a window the
    /// overview just took the room of still stood there a few frames ago, and one on another
    /// workspace has stood nowhere for a long time.
    #[must_use]
    pub fn standing(&self, key: &str) -> Option<Rect> {
        let held = self.held.borrow();
        let kept = held.windows.get(key)?;
        let now = tilo_ui_base::motion::frame_now();
        let lingers = kept
            .left
            .is_some_and(|left| now.saturating_duration_since(left) < LINGERS);
        (kept.standing || lingers).then_some(kept.drawing.rect)
    }

    /// The windows that drew here, by key.
    #[must_use]
    pub fn keys(&self) -> Vec<String> {
        self.held.borrow().windows.keys().cloned().collect()
    }

    /// Whether no window drew here.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.held.borrow().windows.is_empty()
    }

    /// Forget every window `keep` refuses: it closed, or it may not be pictured.
    pub fn retain(&self, mut keep: impl FnMut(&str) -> bool) {
        self.held.borrow_mut().windows.retain(|key, _| keep(key));
    }

    /// Moves with every draw of any window here.
    #[must_use]
    pub fn generation(&self) -> u64 {
        self.held.borrow().generation
    }

    fn drew(&self, key: &str, scene: Scene, rect: Rect, scale: f64) {
        let mut held = self.held.borrow_mut();
        held.generation = held.generation.wrapping_add(1);
        let drawing = Drawing {
            scene: Rc::new(scene),
            rect,
            scale,
            generation: held.generation,
        };
        held.windows.insert(
            key.to_owned(),
            Kept {
                drawing,
                standing: true,
                left: None,
            },
        );
    }

    fn stands(&self, key: &str) {
        if let Some(kept) = self.held.borrow_mut().windows.get_mut(key) {
            kept.standing = true;
        }
    }

    fn leaves(&self, key: &str) {
        if let Some(kept) = self.held.borrow_mut().windows.get_mut(key) {
            kept.standing = false;
            kept.left = Some(tilo_ui_base::motion::frame_now());
        }
    }
}

thread_local! {
    /// The handle the host on this thread installed ([`install`]).
    static CURRENT: RefCell<Option<DrawnWindows>> = const { RefCell::new(None) };
}

/// Hand what every [`DrawnWindow`] drawn on this thread draws to `windows` until the guard is
/// dropped. A guard installed inside another nests and restores the one before.
#[must_use = "the windows report only while the guard lives"]
pub fn install(windows: DrawnWindows) -> Installed {
    let previous = CURRENT.with(|current| current.borrow_mut().replace(windows));
    Installed { previous }
}

/// The handle installed by [`install`], restored when dropped.
pub struct Installed {
    previous: Option<DrawnWindows>,
}

impl Drop for Installed {
    fn drop(&mut self) {
        let previous = self.previous.take();
        CURRENT.with(|current| *current.borrow_mut() = previous);
    }
}

fn installed() -> Option<DrawnWindows> {
    CURRENT.with(|current| current.borrow().clone())
}

/// A window the shell draws itself: its body, drawn here as any view is, is also its window's
/// picture wherever a view shows the window small.
#[derive(Component, Default)]
#[component(
    name = "DrawnWindow",
    role = "Group",
    not_in_gallery = "it is a window of the shell's own, which a gallery has none of"
)]
pub struct DrawnWindowProps {
    /// The window it is: its key in the shell's reading (`Win.key`), the place's key.
    #[component(required, positional)]
    #[component(data)]
    pub window: String,
    /// What the window shows.
    #[component(part(default))]
    pub body: Option<Element>,
}

/// See the module docs.
pub struct DrawnWindow {
    window: String,
    child: Element,
    rect: Rect,
    /// The handle it last reported to, so it says it left even when it leaves outside a pass.
    reported: Option<DrawnWindows>,
}

impl DrawnWindow {
    /// Window `window`, showing `child`.
    #[must_use]
    pub fn new(window: impl Into<String>, child: Element) -> Self {
        Self {
            window: window.into(),
            child,
            rect: Rect::ZERO,
            reported: None,
        }
    }

    /// The window it is.
    #[must_use]
    pub fn window(&self) -> &str {
        &self.window
    }

    fn empty() -> Element {
        Box::new(Spacer::token(tilo_ui_base::tokens::SpacingStep::S0))
    }
}

impl Drop for DrawnWindow {
    fn drop(&mut self) {
        if let Some(windows) = &self.reported {
            windows.leaves(&self.window);
        }
    }
}

impl Described for DrawnWindow {
    type Props = DrawnWindowProps;

    fn from_props(_key: &str, props: DrawnWindowProps) -> Self {
        Self::new(props.window, props.body.unwrap_or_else(Self::empty))
    }

    fn set_props(&mut self, props: DrawnWindowProps) -> bool {
        if self.window != props.window {
            if let Some(windows) = &self.reported {
                windows.leaves(&self.window);
            }
            self.window = props.window;
        }
        true
    }

    fn part_views(&mut self, part: &str) -> Option<&mut dyn PartViews> {
        (part == "body").then_some(self as &mut dyn PartViews)
    }
}

impl PartViews for DrawnWindow {
    fn len(&self) -> usize {
        1
    }

    fn view_mut(&mut self, index: usize) -> Option<&mut Element> {
        (index == 0).then_some(&mut self.child)
    }

    fn insert(&mut self, _index: usize, view: Element) {
        self.child = view;
    }

    fn remove(&mut self, _index: usize) {
        self.child = Self::empty();
    }

    fn move_view(&mut self, _from: usize, _to: usize) {}

    fn replace(&mut self, _index: usize, view: Element) {
        self.child = view;
    }
}

impl Widget for DrawnWindow {
    tilo_ui_base::described!();

    fn set_interaction_environment(
        &mut self,
        environment: tilo_ui_base::interaction::InteractionEnvironment,
    ) {
        self.child.set_interaction_environment(environment);
    }

    fn update(
        &mut self,
        state: &tilo_ui_base::widget::AppModel,
        path: &tilo_ui_base::widget::ModelPath,
    ) -> bool {
        self.child.update(state, path)
    }

    fn build_layout(
        &mut self,
        taffy: &mut TaffyTree<()>,
        theme: &Theme,
        node_map: &mut HashMap<NodeId, *mut dyn Widget>,
    ) -> NodeId {
        self.child.build_layout(taffy, theme, node_map)
    }

    fn apply_layout(&mut self, taffy: &taffy::TaffyTree<()>, node: NodeId, origin: Point) {
        self.child.apply_layout(taffy, node, origin);
        self.rect = self.child.get_rect();
        // Laid out again, it stands on the tree: where it stands is what its next draw says,
        // as a scroll or a pan moves it without laying it out.
        if let Some(windows) = installed() {
            windows.stands(&self.window);
        }
    }

    fn draw(&mut self, ctx: &mut tilo_ui_base::draw::DrawCtx<'_>) {
        #[allow(
            unused_variables,
            unused_mut,
            reason = "a draw binds only the parts it uses"
        )]
        let (scene, transform, text, theme, env) = ctx.parts();
        let Some(windows) = installed() else {
            self.child.draw_child(scene, transform, text, theme, &env);
            return;
        };
        // The body is drawn into a scene of its own and appended: the same encoding is the
        // frame's and the picture's, so nothing is drawn twice. Material drawn inside it takes
        // what lies below it once appended, as a cached subtree's does; a part over the windows
        // drawn inside it stays in the window, under the windows stacked over it.
        let mut drawn = Scene::new();
        tilo_ui_base::part_paint::backdrop::nest_picture(&drawn);
        self.child
            .draw_child(&mut drawn, transform, text, theme, &env);
        tilo_ui_base::part_paint::backdrop::append_nested(
            scene,
            &drawn,
            vello::kurbo::Affine::IDENTITY,
        );
        let scale = transform.determinant().abs().sqrt();
        let origin = transform * self.rect.origin();
        let rect = Rect::from_origin_size(
            Point::new(origin.x / scale, origin.y / scale),
            self.rect.size(),
        );
        windows.drew(&self.window, drawn, rect, scale);
        self.reported = Some(windows);
    }

    fn handle_event(
        &mut self,
        event: &winit::event::WindowEvent,
        ctx: &mut tilo_ui_base::widget::EventCtx<'_>,
    ) {
        self.child.handle_event(event, ctx);
    }

    fn needs_animation_frame(&self) -> bool {
        self.child.needs_animation_frame()
    }

    fn needs_redraw(&self) -> bool {
        self.child.needs_redraw()
    }

    fn mark_drawn(&mut self) {
        self.child.mark_drawn();
    }

    fn get_rect(&self) -> Rect {
        self.rect
    }

    fn children(&self) -> Vec<&dyn Widget> {
        vec![self.child.as_ref()]
    }

    fn children_mut(&mut self) -> Vec<&mut (dyn Widget + '_)> {
        vec![self.child.as_mut()]
    }

    fn is_layout_dirty(&self) -> bool {
        self.child.is_layout_dirty()
    }

    fn layout_needs_measure(&self) -> bool {
        self.child.layout_needs_measure()
    }

    fn layout_measured(&mut self) {
        self.child.layout_measured();
    }

    fn take_structure_dirty(&mut self) -> bool {
        tilo_ui_base::widget::defaults::take_structure_dirty(self.children_mut())
    }

    fn name(&self) -> &'static str {
        "DrawnWindow"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A window keeps what it drew after its widget leaves, and stands where it stood for a
    /// moment after, so a view coming up in its room flies it from there.
    #[test]
    fn a_window_keeps_its_drawing_and_stands_where_it_stood_as_it_leaves() {
        use tilo_ui_base::time::testing::with_monotonic_time;
        let windows = DrawnWindows::new();
        windows.drew("7", Scene::new(), Rect::new(10.0, 20.0, 110.0, 220.0), 2.0);
        let drawn = windows.drawing("7").expect("it drew");
        assert_eq!(drawn.bounds(), Rect::new(20.0, 40.0, 220.0, 440.0));
        assert_eq!(windows.standing("7"), Some(drawn.rect));
        let left = tilo_ui_base::time::now();
        with_monotonic_time(left, || windows.leaves("7"));
        let at = |after: u64| left + std::time::Duration::from_millis(after);
        assert_eq!(
            with_monotonic_time(at(0), || windows.standing("7")),
            Some(drawn.rect),
            "it just left"
        );
        assert_eq!(
            with_monotonic_time(at(200), || windows.standing("7")),
            Some(drawn.rect),
            "it left a few frames ago"
        );
        assert_eq!(
            with_monotonic_time(at(600), || windows.standing("7")),
            None,
            "it stands nowhere now"
        );
        assert!(windows.drawing("7").is_some(), "what it drew is kept");
        windows.drew("7", Scene::new(), drawn.rect, 2.0);
        assert!(
            windows.drawing("7").expect("it drew").generation > drawn.generation,
            "a new draw is a newer drawing"
        );
        windows.retain(|key| key != "7");
        assert!(windows.is_empty());
    }
}
