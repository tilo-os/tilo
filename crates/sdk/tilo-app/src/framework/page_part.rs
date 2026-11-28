//! A part of a painted page that is ordinary retained widgets (a row of
//! buttons, a grid of cards, a row of filter chips), embedded where the
//! page lays it out: how an app that paints its own surface shows the
//! framework's controls in it.
//!
//! The widgets own their hover, press, focus and accessibility; what they
//! ask for comes back as the app's own action. A part is rebuilt when its
//! key (everything it shows and does) changes.

use std::cell::RefCell;
use std::rc::Rc;

use tilo_ui_base::paint::PaintCtx;
use tilo_ui_base::presence::PresenceCtx;
use tilo_ui_base::{widget::Element, widget::Widget};
use tilo_ui_window_widgets::Embedded;
use ui_core::vello::kurbo::Rect;
use ui_core::widget::Column;
use ui_core::winit::event::WindowEvent;

/// Where a part's widgets leave the actions they ask for.
pub type Asked<A> = Rc<RefCell<Vec<A>>>;

/// A widget callback that asks for `action`.
pub fn asking<A: Clone + 'static>(asked: &Asked<A>, action: A) -> impl FnMut() + 'static {
    let asked = Rc::clone(asked);
    move || asked.borrow_mut().push(action.clone())
}

/// A retained widget laid out and painted where the page puts it. Only a
/// widget placed in view this frame takes input or answers for what is
/// under the pointer.
pub struct Placed<W: Widget> {
    host: Embedded<W>,
    placed: bool,
}

impl<W: Widget + 'static> Placed<W> {
    pub fn new(widget: W) -> Self {
        Self {
            host: Embedded::new(widget),
            placed: false,
        }
    }

    /// Swap in a rebuilt widget.
    pub fn replace(&mut self, widget: W) {
        self.host = Embedded::new(widget);
    }

    /// Forget this frame's placement; the next [`place`](Self::place)
    /// decides it again.
    pub fn unplace(&mut self) {
        self.placed = false;
    }

    pub fn widget(&self) -> &W {
        self.host.widget()
    }

    pub fn widget_mut(&mut self) -> &mut W {
        self.host.widget_mut()
    }

    /// The widget, while it is placed in view.
    pub fn visible(&self) -> Option<&W> {
        self.placed.then(|| self.host.widget())
    }

    /// The widget, while it is placed in view.
    pub fn visible_mut(&mut self) -> Option<&mut W> {
        self.placed.then(|| self.host.widget_mut())
    }

    pub fn layout(&mut self, rect: Rect, ctx: &mut PaintCtx<'_>) -> f64 {
        self.host.layout(rect, ctx.theme, ctx.text)
    }

    /// Paint the laid-out widget inside `clip` (the page's viewport) and
    /// count it as placed.
    pub fn draw(&mut self, ctx: &mut PaintCtx<'_>, clip: Rect) {
        let presence = PresenceCtx::default();
        let outer = presence.push_viewport(clip);
        self.host.draw(&mut tilo_ui_base::DrawCtx::new(
            ctx.scene,
            ctx.transform,
            ctx.text,
            ctx.theme,
            presence.draw_env(),
        ));
        presence.pop_viewport(outer);
        self.placed = true;
    }

    /// Lay the widget out from `top` across `[left, right]` and paint it
    /// where it meets `clip`. Returns the y below it.
    pub fn place(
        &mut self,
        ctx: &mut PaintCtx<'_>,
        (left, right): (f64, f64),
        top: f64,
        clip: Rect,
    ) -> f64 {
        let bottom = top + self.layout(Rect::new(left, top, right, top), ctx);
        if bottom > clip.y0 && top < clip.y1 {
            self.draw(ctx, clip);
        }
        bottom
    }

    /// Route one window event to the widget; one out of view takes none.
    pub fn handle_event(
        &mut self,
        event: &WindowEvent,
        ctx: &mut tilo_ui_base::widget::EventCtx<'_>,
    ) {
        if !self.placed {
            return;
        }
        self.host.handle_event(
            event,
            ctx.scale_factor,
            ctx.modifiers,
            &mut ctx.state,
            ctx.path,
            ctx.handled,
        );
    }

    pub fn tooltip_at(&self, point: ui_core::vello::kurbo::Point) -> Option<String> {
        fn find(widget: &dyn Widget, point: ui_core::vello::kurbo::Point) -> Option<String> {
            for child in widget.children() {
                if let Some(found) = find(child, point) {
                    return Some(found);
                }
            }
            (widget.get_rect().contains(point))
                .then(|| widget.tooltip().map(std::borrow::Cow::into_owned))
                .flatten()
        }
        find(self.visible()?, point)
    }
}

/// A part of the painted page: retained widgets the page lays out and
/// paints where it puts them. The painting app lists the part among its
/// children ([`Self::child`], [`Self::child_mut`]), so the window reaches its
/// controls as any retained child's: the actions they are bound to, what
/// they publish, and their accessibility, which the window's walk exports
/// where they are drawn and routes through the painting app's node.
pub struct PagePart<A> {
    pub host: Placed<Column>,
    key: String,
    asked: Asked<A>,
}

impl<A> Default for PagePart<A> {
    fn default() -> Self {
        Self::new()
    }
}

impl<A> PagePart<A> {
    #[must_use]
    pub fn new() -> Self {
        Self {
            host: Placed::new(Column::new().with_no_padding()),
            key: String::new(),
            asked: Rc::default(),
        }
    }

    /// The part's widgets while they are placed in view: one of the
    /// painting app's children.
    pub fn child(&self) -> Option<&dyn Widget> {
        self.host.visible().map(|column| column as &dyn Widget)
    }

    /// [`Self::child`], to route to.
    pub fn child_mut(&mut self) -> Option<&mut dyn Widget> {
        self.host
            .visible_mut()
            .map(|column| column as &mut dyn Widget)
    }

    /// Bring the part up to date: rebuild it with `build` when `key` says
    /// what it shows changed.
    pub fn update(&mut self, key: String, build: impl FnOnce(&Asked<A>) -> Element) {
        self.host.unplace();
        if key == self.key {
            return;
        }
        self.key = key;
        let widget = build(&self.asked);
        self.host.replace(
            Column::new()
                .with_no_padding()
                .with_intrinsic_height()
                .push(widget),
        );
    }

    /// What the part's widgets asked for since the last call.
    pub fn take_asked(&self) -> Vec<A> {
        std::mem::take(&mut *self.asked.borrow_mut())
    }

    /// Where the widget whose test id is `id` stands.
    pub fn find(&self, id: &str) -> Option<Rect> {
        tilo_ui_base::widget::find_test_id(self.host.widget(), id)
            .map(tilo_ui_base::widget::Widget::get_rect)
    }
}
