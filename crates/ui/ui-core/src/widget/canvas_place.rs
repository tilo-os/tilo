//! `Place`: a resource's view on a canvas as content, not in a window (canvas.md §2).
//!
//! A place is its view on the window surface's own ground — rounded, with the surface's soft
//! edge and shadow — and nothing else: no title bar, no border of a window. Its handle (what it
//! is, the resource's actions, pin and close) comes in a band over its top edge, at its trailing
//! end, while the pointer is over it or something in it holds focus, the way a message's toolbar
//! does, and fades away after. The band is kept whether the handle shows or not, so the handle
//! never covers the view's first line and showing it moves nothing. Picking the handle up carries the place's resource on the drag bus, so
//! letting it go over the canvas moves the place there and over a composer attaches it.
//!
//! The look is the theme's: the surface is [`SurfaceLevel::Window`], the handle a floating
//! surface of the hover toolbar's, the title a label in the theme's secondary ink.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use taffy::{NodeId, TaffyTree};
use vello::kurbo::{Point, Rect, RoundedRect};
use vello::peniko::{BlendMode, Fill};
use winit::event::WindowEvent;

use tilo_ui_base::{component::Component, component::Described};

use crate::widget::arrange::{Align, Distribute, Fit, Part, Stack};
use crate::widget::primitives::{SurfaceLevel, paint_surface};
use crate::{widget::ContextMenuArea, widget::DragSource, widget::HoverToolbar, widget::MenuEntry};
use tilo_ui_base::{tokens::Rhythm, tokens::SpacingStep, tokens::TextRole};
use tilo_ui_base::{
    widget::Decorator, widget::DrawChild, widget::Element, widget::Spacer, widget::Widget,
};
use tilo_ui_controls::{widget::MenuItemProps, widget::Text};

/// A resource's view on a canvas: the view on the window surface, with a handle shown
/// over its corner on hover and focus that names it, holds its controls and moves it.
#[derive(Component, Default)]
#[component(name = "Place", role = "Group", label = "name")]
pub struct PlaceProps {
    /// What the place shows, as its handle names it and assistive technology reads it.
    pub name: Option<String>,
    /// The resource the place shows, by its published address: what picking the handle up
    /// carries, so letting it go on the canvas moves the place and on a composer attaches it.
    #[component(data)]
    pub carries: Option<String>,
    /// The handle's controls after the name: the resource's actions, pin and close.
    #[component(part)]
    pub controls: Option<Element>,
    /// The view the place shows, filling it.
    #[component(part(default))]
    pub body: Option<Element>,
    /// The resource the place shows, whose published actions its menu lists, which the host
    /// fills as it fills a `ui.MenuButton`'s: a right-click on the place opens them, and typing
    /// there filters them as every context menu does (`canvas.md` §1, "Right-click keeps its
    /// menu"). A right-click on content with a menu of its own (a field, a row) is that
    /// content's.
    pub target: Option<tilo_ui_base::component::ResourceId>,
    /// The place's menu: the commands the host filled from its target.
    #[component(part)]
    pub items: Vec<MenuItemProps>,
}

/// How tall the band a place keeps over its view for its handle stands, in logical pixels: a
/// control's row in a floating surface, a tight step above the view. The canvas stands a place's
/// pin this much over the point it was put at, so the view's own top is at the point.
pub const PLACE_BAND: f64 = tilo_ui_base::tokens::Metrics::BASE.panel_row_height as f64;

/// What a place's handle is keyed by, after the place's own key: a resource dragged from a key
/// ending so is a place being moved by its handle.
pub const HANDLE_KEY: &str = "\u{1f}handle";

/// See the module docs.
pub struct CanvasPlace {
    /// The place's menu around its view and its handle, so a right-click on either opens it.
    menu: ContextMenuArea,
    /// The name its handle shows, and the resource the handle carries: what it was built with.
    name: String,
    carries: String,
    /// The commands its menu offers, as the props last gave them.
    items: Rc<RefCell<Vec<MenuItemProps>>>,
    /// Where its ground was last drawn: the band over it is what the place is taken by.
    ground_at: Rc<Cell<Rect>>,
    /// The band its handle shows in, as last drawn.
    band: Rect,
    /// The pointer rests on the band.
    on_band: bool,
    /// Where the place stands for the shell's control hints, as a window does.
    anchor: crate::control_hints::anchors::WindowAnchor,
}

fn empty() -> Element {
    Box::new(Spacer::token(SpacingStep::S0))
}

impl Described for CanvasPlace {
    type Props = PlaceProps;

    fn from_props(key: &str, props: PlaceProps) -> Self {
        let PlaceProps {
            name,
            carries,
            controls,
            body,
            target: _,
            items,
        } = props;
        let items = Rc::new(RefCell::new(items));
        let props_name = name.clone();
        let props_carries = carries.clone().unwrap_or_default();
        let title = title_of(name.as_deref());
        // What the place shows, said quietly at rest in its band: the caption's size, in the
        // theme's secondary ink, wrapped and said in full (a turn's caption is the person's whole
        // question), the band growing to hold it. It is what a person picks the place up by: a
        // press on it that travels carries the place's resource.
        let said = Text::new(&title)
            .with_role(TextRole::Caption)
            .dimmed()
            .with_wrap_mode(tilo_ui_base::text_render::TextWrapMode::WordOrGlyph);
        // Keep the whole band draggable, even when its words are already
        // visible in the card. Centre a single line beside the controls.
        let repeated = Rc::new(Cell::new(false));
        let label: Element = Box::new(PlaceCaption {
            text: said,
            repeated: Rc::clone(&repeated),
        });
        let caption: Element = match carries {
            Some(resource) if !resource.is_empty() => Box::new(
                DragSource::new(format!("{key}{HANDLE_KEY}"), label, resource, title.clone())
                    .centered(),
            ),
            _ => Box::new(
                Stack::stack()
                    .fill_width()
                    .fill_height()
                    .distribute(Distribute::Center)
                    .push(label),
            ),
        };
        // The handle: the resource's actions, pin and close, on hover and focus only.
        let handle = Stack::row()
            .align(Align::Center)
            .gap(Rhythm::Tight)
            .push(controls.unwrap_or_else(empty));
        let mut part = Part::new(body.unwrap_or_else(empty));
        part.fit = Fit::fill(1.0);
        let ground_at = Rc::new(Cell::new(Rect::ZERO));
        let ground = PlaceGround {
            repeated,
            at: Rc::clone(&ground_at),
            name: name.clone(),
            column: Stack::stack()
                .fill_width()
                .fill_height()
                .gap(Rhythm::None)
                .push_part(part),
        };
        // The place's menu: the resource's own actions, read when it opens so it offers what
        // is true then. It stands around the view and the handle both, so a right-click on the
        // handle — or on a part of the view that has no menu of its own — opens it.
        let offered = Rc::clone(&items);
        let toolbar = HoverToolbar::above_captioned(
            Box::new(ground),
            vec![Box::new(handle)],
            PLACE_BAND,
            caption,
        );
        let menu = ContextMenuArea::new(Box::new(toolbar), move |_| {
            offered
                .borrow()
                .iter()
                .cloned()
                .map(MenuEntry::from)
                .collect()
        });
        Self {
            menu,
            name: title_of(props_name.as_deref()),
            carries: props_carries,
            items,
            ground_at,
            band: Rect::ZERO,
            on_band: false,
            anchor: crate::control_hints::anchors::WindowAnchor::new(),
        }
    }

    /// The same place told it again keeps its view, its handle and the hover it is in: only
    /// another name, another resource or new views in its parts build it again.
    fn set_props(&mut self, props: PlaceProps) -> bool {
        let kept = props.controls.is_none()
            && props.body.is_none()
            && title_of(props.name.as_deref()) == self.name
            && props.carries.unwrap_or_default() == self.carries;
        if kept {
            *self.items.borrow_mut() = props.items;
        }
        kept
    }
}

/// The name a place's handle shows.
fn title_of(name: Option<&str>) -> String {
    name.unwrap_or_default().to_owned()
}

impl Decorator for CanvasPlace {
    type Inner = ContextMenuArea;

    fn inner(&self) -> &ContextMenuArea {
        &self.menu
    }

    fn inner_mut(&mut self) -> &mut ContextMenuArea {
        &mut self.menu
    }

    fn name(&self) -> &'static str {
        "Place"
    }

    /// Resting on the band is where a place is taken to move it, as a window's bar is: the
    /// shell's control hints hear it ([`crate::control_hints`]).
    fn handle_event(&mut self, event: &WindowEvent, ctx: &mut tilo_ui_base::widget::EventCtx<'_>) {
        let on = match event {
            WindowEvent::CursorMoved { position, .. } => {
                Some(self.band.contains(ctx.logical(position)))
            }
            WindowEvent::CursorLeft { .. } => Some(false),
            _ => None,
        };
        if let Some(on) = on {
            if on && !self.on_band {
                crate::control_hints::performed::note(
                    crate::control_hints::performed::Performed::HoveredWindowBar,
                );
            }
            self.on_band = on;
        }
        Widget::handle_event(&mut self.menu, event, ctx);
    }

    /// The place, then where it stands for the shell's control hints: whole, its band as its bar,
    /// and while a hint may show, where it shows text and controls, which a hint never covers.
    #[expect(
        clippy::disallowed_methods,
        reason = "a decorator is the widget it wraps: that widget draws under the decorator's key"
    )]
    fn draw(&mut self, ctx: &mut tilo_ui_base::draw::DrawCtx<'_>) {
        let transform = ctx.parts().1;
        Widget::draw(&mut self.menu, ctx);
        let rect = Widget::get_rect(&self.menu);
        if rect.width() <= 0.0 || rect.height() <= 0.0 {
            return;
        }
        let ground = self.ground_at.get();
        self.band = Rect::new(rect.x0, rect.y0, rect.x1, ground.y0.clamp(rect.y0, rect.y1));
        let ink = crate::control_hints::anchors::wants_ink()
            .then(|| crate::control_hints::ink::of(&*self).unwrap_or_else(|| vec![rect]));
        self.anchor
            .state(false, self.on_band, !self.carries.is_empty());
        self.anchor.drawn(transform, rect, self.band, ink);
    }
}

/// Only the words disappear. The handle keeps its geometry, drag source
/// and the accessible name on the group when the view supplies the title.
struct PlaceCaption {
    text: Text,
    repeated: Rc<Cell<bool>>,
}

impl Decorator for PlaceCaption {
    type Inner = Text;

    fn inner(&self) -> &Text {
        &self.text
    }

    fn inner_mut(&mut self) -> &mut Text {
        &mut self.text
    }

    fn name(&self) -> &'static str {
        "PlaceCaption"
    }

    fn accessibility_hidden(&self) -> bool {
        self.repeated.get()
    }

    fn accessibility(&self) -> Option<tilo_ui_base::a11y::AccessNode> {
        let mut label = self.text.accessibility()?;
        label.state.hidden = self.repeated.get();
        Some(label)
    }

    fn draw(&mut self, ctx: &mut tilo_ui_base::draw::DrawCtx<'_>) {
        if !self.repeated.get() {
            let (scene, transform, text, theme, env) = ctx.parts();
            self.text.draw_child(scene, transform, text, theme, &env);
        }
    }
}

/// Look only in the top row. A matching section or list item further
/// down the page says nothing about the name of the card.
fn first_heading(widget: &dyn Widget, region: Rect) -> Option<String> {
    let rect = widget.get_rect();
    if rect.area() > 0.0 && rect.intersect(region).area() <= 0.0 {
        return None;
    }
    if let Some(text) = widget.as_any().and_then(|a| a.downcast_ref::<Text>())
        && text.role().is_title()
        && rect.area() > 0.0
    {
        return Some(text.resolved_label());
    }
    let mut found = None;
    widget.for_each_child(&mut |child| {
        if found.is_none() {
            found = first_heading(child, region);
        }
    });
    found
}

/// The place's ground: the window surface under its view, which is cut at the surface's rounded
/// edge so nothing it holds is seen past it. It is the place as assistive technology reads it,
/// named for what it shows: the place's surface, where it was put, its handle's band over it.
struct PlaceGround {
    repeated: Rc<Cell<bool>>,
    /// Where it was last drawn, for the place around it.
    at: Rc<Cell<Rect>>,
    name: Option<String>,
    column: Stack,
}

impl Decorator for PlaceGround {
    type Inner = Stack;

    fn inner(&self) -> &Stack {
        &self.column
    }

    fn inner_mut(&mut self) -> &mut Stack {
        &mut self.column
    }

    fn name(&self) -> &'static str {
        "PlaceGround"
    }

    fn apply_layout(&mut self, taffy: &TaffyTree<()>, node: NodeId, origin: Point) {
        self.column.apply_layout(taffy, node, origin);
        let mut top = self.column.get_rect();
        top.y1 = top.y1.min(top.y0 + PLACE_BAND);
        let name = self.name.as_deref().unwrap_or_default().trim();
        self.repeated.set(
            !name.is_empty()
                && first_heading(&self.column, top).is_some_and(|heading| heading.trim() == name),
        );
    }

    fn accessibility(&self) -> Option<tilo_ui_base::a11y::AccessNode> {
        Some(
            tilo_ui_base::a11y::AccessNode::new(tilo_ui_base::a11y::Role::Group)
                .with_optional_name(self.name.clone()),
        )
    }

    fn child_clip_rect(&self) -> Option<Rect> {
        let rect = self.column.get_rect();
        (rect.width() > 0.0).then_some(rect)
    }

    fn draw(&mut self, ctx: &mut tilo_ui_base::draw::DrawCtx<'_>) {
        #[allow(
            unused_variables,
            unused_mut,
            reason = "a draw binds only the parts it uses"
        )]
        let (scene, transform, text, theme, mut env) = ctx.parts();
        let rect = self.column.get_rect();
        self.at.set(rect);
        if rect.width() <= 0.0 || rect.height() <= 0.0 {
            return;
        }
        let radius = SurfaceLevel::Window.radius(theme).min(rect.height() / 2.0);
        let on = paint_surface(scene, transform, rect, SurfaceLevel::Window, theme);
        scene.push_layer(
            Fill::NonZero,
            BlendMode::default(),
            1.0,
            transform,
            &RoundedRect::from_rect(rect, radius),
        );
        self.column.draw_child(scene, transform, text, &on, &env);
        scene.pop_layer();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_place_keeps_its_handle_and_only_omits_a_repeated_heading() {
        fn find<'a>(widget: &'a dyn Widget, name: &str) -> Option<&'a dyn Widget> {
            if widget.name() == name {
                return Some(widget);
            }
            widget
                .children()
                .into_iter()
                .find_map(|child| find(child, name))
        }

        let check = |heading, role| {
            let mut place = CanvasPlace::from_props(
                "folder",
                PlaceProps {
                    name: Some("Field guide".into()),
                    carries: Some("files".into()),
                    body: Some(Box::new(
                        Stack::stack()
                            .fill_width()
                            .push(Box::new(Text::new(heading).with_role(role))),
                    )),
                    ..PlaceProps::default()
                },
            );
            let mut text = tilo_ui_base::font_catalog::fixture_renderer();
            tilo_ui_base::widget::layout::lay_out_detached(
                &mut place,
                Rect::new(0.0, 0.0, 500.0, 404.0),
                &tilo_ui_base::theme::Theme::dark(),
                &mut text,
            )
            .expect("place lays out");
            let handle = find(&place, "DragSource").expect("handle").get_rect();
            let caption = find(&place, "PlaceCaption").expect("caption label");
            let label = caption.accessibility_root().expect("caption semantics");
            assert_eq!(caption.accessibility_hidden(), label.state.hidden);
            assert!((handle.height() - PLACE_BAND).abs() < 0.5);
            assert!((caption.get_rect().center().y - handle.center().y).abs() < 1.0);
            label.state.hidden
        };
        assert!(check("Field guide", TextRole::Heading));
        assert!(!check("Another folder", TextRole::Heading));
        assert!(!check("Field guide", TextRole::Body));
    }
}
