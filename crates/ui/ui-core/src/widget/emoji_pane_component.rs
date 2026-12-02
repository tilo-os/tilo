//! [`EmojiPicker`] as a pane: the whole picker a view places, not the button that opens one.
//!
//! The shell opens the picker over the windows with a chord, at the caret of the field the person
//! types into; a view that places this component draws the same card, with the same search,
//! groups, tones and recents every app's picker has, and hears each pick or its dismissal.

use std::collections::HashMap;

use taffy::{NodeId, Style, TaffyTree};
use vello::kurbo::{Point, Rect};
use winit::event::WindowEvent;

use tilo_ui_base::{
    component::Component, component::Described, component::Event, component::Value,
};

use tilo_ui_base::theme::Theme;
use tilo_ui_base::{widget::DrawChild, widget::EventCtx, widget::TaffyTreeExt, widget::Widget};

use super::emoji_picker::{EmojiPicker, PickerEvent};

/// The emoji picker as a card a view places: search, groups, tones and recents, writing each pick
/// into the field the person was typing in. It is modal while it is open.
#[derive(Component, Default)]
#[component(name = "EmojiPane", role = "Dialog", label = "label")]
pub struct EmojiPaneProps {
    /// Whether it is open; a closed pane paints nothing and takes no input.
    pub open: bool,
    /// What assistive technology calls it; the picker's own card name unless said.
    pub label: Option<String>,
    /// The search, where the view types it with keys of its own (an on-screen keyboard's): the
    /// card searches for it as if it were typed into its field.
    pub query: Option<String>,
    /// An emoji was picked: carries it.
    #[component(event(value = String))]
    pub pick: Event,
    /// It was closed without a pick (Escape, or a press outside it).
    #[component(event)]
    pub dismiss: Event,
}

/// The picker card a view places.
pub struct EmojiPane {
    picker: EmojiPicker,
    open: bool,
    rect: Rect,
    /// The theme the card is measured in, kept from the last layout pass: the card's height
    /// follows the text it sets, so a pass that has no room to give asks the picker for it.
    theme: Option<Theme>,
    pick: Event,
    dismiss: Event,
}

impl EmojiPane {
    /// The picker card, open as `open` says, reporting picks and its closing to `pick` and
    /// `dismiss`.
    #[must_use]
    pub fn new(open: bool, pick: Event, dismiss: Event) -> Self {
        let mut picker = EmojiPicker::sheet();
        if open {
            picker.reopen();
        } else {
            picker.close();
        }
        Self {
            picker,
            open,
            rect: Rect::ZERO,
            theme: None,
            pick,
            dismiss,
        }
    }

    #[must_use]
    pub fn is_open(&self) -> bool {
        self.open && self.picker.is_open()
    }

    /// Report what the person did to the card: a pick, or its closing.
    fn take_events(&mut self) {
        for happened in self.picker.take_events() {
            match happened {
                PickerEvent::Picked(text) => self.pick.fire(Some(Value::Text(text))),
                PickerEvent::Dismissed => self.dismiss.fire(None),
            }
        }
    }
}

impl Described for EmojiPane {
    type Props = EmojiPaneProps;

    fn from_props(_key: &str, props: EmojiPaneProps) -> Self {
        let mut pane = Self::new(props.open, props.pick, props.dismiss);
        if let Some(query) = props.query {
            pane.picker.set_query(&query);
        }
        pane
    }

    /// Opening or closing keeps what was typed and chosen where the card stays open; the events a
    /// pick or a closing reports change where the pane stands.
    fn set_props(&mut self, props: EmojiPaneProps) -> bool {
        if props.open != self.open {
            if props.open {
                self.picker.reopen();
            } else {
                self.picker.close();
            }
            self.open = props.open;
        }
        if let Some(query) = props.query
            && query != self.picker.query()
        {
            self.picker.set_query(&query);
        }
        self.pick = props.pick;
        self.dismiss = props.dismiss;
        true
    }
}

impl Widget for EmojiPane {
    fn build_layout(
        &mut self,
        taffy: &mut TaffyTree<()>,
        theme: &Theme,
        node_map: &mut HashMap<NodeId, *mut dyn Widget>,
    ) -> NodeId {
        // The card sizes itself: its height is the picker's own, measured from the text it sets,
        // so a parent that lays its children out by what they hold — a view's stack — gives it
        // that room. Asking the parent for the whole of it instead made a component in a stack
        // that sizes to its children ask for a hundredth of nothing: the pane stood nowhere and
        // the bar beside it took the room the person meant to type in.
        self.theme = Some(theme.clone());
        taffy.widget_leaf(Style::default(), node_map, self)
    }

    /// The picker's card, fitted into the room the solver offers: its own width and height when
    /// that room is unbounded (a stack laying its children by what they hold).
    #[allow(
        clippy::cast_possible_truncation,
        reason = "a card's size is a small logical-pixel count, far inside f32's range"
    )]
    fn measure(
        &mut self,
        _known: taffy::Size<Option<f32>>,
        available: taffy::Size<taffy::AvailableSpace>,
        _text_renderer: &mut tilo_ui_base::text_render::TextRenderer,
    ) -> taffy::Size<f32> {
        let Some(theme) = self.theme.clone() else {
            return taffy::Size::ZERO;
        };
        let extent = |space: taffy::AvailableSpace| match space {
            taffy::AvailableSpace::Definite(room) => f64::from(room).max(0.0),
            taffy::AvailableSpace::MinContent | taffy::AvailableSpace::MaxContent => f64::MAX,
        };
        let viewport = Rect::new(0.0, 0.0, extent(available.width), extent(available.height));
        self.picker.place_at(None, viewport, &theme);
        let (width, height) = self.picker.size(&theme);
        // Measured, the card stands where the pane was laid out again: a pane the window does not
        // draw (scrolled far out of view) is never placed by its paint, and a card left at the
        // corner the measure placed it in would stand over the window's own controls.
        self.picker.place_at(None, self.rect, &theme);
        let fit = |wanted: f64, space: taffy::AvailableSpace| match space {
            taffy::AvailableSpace::Definite(room) => wanted.min(f64::from(room)).max(0.0),
            taffy::AvailableSpace::MinContent | taffy::AvailableSpace::MaxContent => wanted,
        };
        taffy::Size {
            width: fit(width, available.width) as f32,
            height: fit(height, available.height) as f32,
        }
    }

    /// Its slot's size is its style's alone, and the card is placed inside it as it draws: it
    /// asks for a layout only until it has one.
    fn is_layout_dirty(&self) -> bool {
        self.rect == Rect::ZERO
    }

    fn apply_layout(&mut self, taffy: &TaffyTree<()>, node: NodeId, origin: Point) {
        self.rect = tilo_ui_base::widget::layout_rect(taffy, node, origin);
        // The card stands in the pane's slot from its layout, not only once it is drawn.
        if let Some(theme) = self.theme.clone() {
            self.picker.place_at(None, self.rect, &theme);
        }
    }

    fn get_rect(&self) -> Rect {
        self.rect
    }

    /// The input the window is reached with reaches the picker: its search field and card grow to
    /// the target the person presses.
    fn set_interaction_environment(
        &mut self,
        environment: tilo_ui_base::interaction::InteractionEnvironment,
    ) {
        self.picker.set_interaction_environment(environment);
    }

    fn draw(&mut self, ctx: &mut tilo_ui_base::draw::DrawCtx<'_>) {
        #[allow(
            unused_variables,
            unused_mut,
            reason = "a draw binds only the parts it uses"
        )]
        let (scene, transform, text, theme, mut env) = ctx.parts();
        if !self.open {
            return;
        }
        // The slot is the card's room: place the card inside it (centred when it has no caret)
        // before painting it.
        self.picker.place_at(None, self.rect, theme);
        self.picker.draw_child(scene, transform, text, theme, &env);
        self.take_events();
    }

    fn handle_event(&mut self, event: &WindowEvent, ctx: &mut EventCtx<'_>) {
        if !self.open {
            return;
        }
        self.picker.handle_event(event, ctx);
        self.take_events();
    }

    fn modal_capture(&self) -> Option<Rect> {
        self.is_open().then_some(self.picker.rect())
    }

    fn dismiss_presented_modal(&mut self) -> bool {
        if !self.is_open() {
            return false;
        }
        self.picker.close();
        self.dismiss.fire(None);
        true
    }

    /// A press outside the picker closes it, and the view hears it closed without a pick.
    fn dismiss_by_press_off(&mut self) -> bool {
        self.dismiss_presented_modal()
    }

    fn accessibility(&self) -> Option<tilo_ui_base::a11y::AccessNode> {
        if self.is_open() {
            self.picker.accessibility()
        } else {
            None
        }
    }

    fn ime_cursor_rect(&self) -> Option<Rect> {
        self.picker.ime_cursor_rect()
    }

    fn cursor_shape(&self, point: Point) -> Option<winit::window::CursorIcon> {
        self.picker.cursor_shape(point)
    }

    fn needs_animation_frame(&self) -> bool {
        self.picker.needs_animation_frame()
    }

    fn needs_redraw(&self) -> bool {
        (self.open && self.picker.needs_redraw()) || self.picker.needs_animation_frame()
    }

    fn mark_drawn(&mut self) {
        self.picker.mark_drawn();
    }

    fn name(&self) -> &str {
        "EmojiPane"
    }

    tilo_ui_base::described!();
}
