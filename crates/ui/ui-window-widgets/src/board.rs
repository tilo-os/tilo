//! `Board`: cards in lists, moved between them by dragging (a kanban board, a pipeline, a hand of tasks
//! by status).

use std::collections::HashMap;

use taffy::{NodeId, TaffyTree};
use vello::kurbo::{Affine, Point, Rect, RoundedRect, Stroke};
use vello::peniko::Fill;
use winit::event::{ElementState, MouseButton, WindowEvent};

use tilo_ui::color_compat::ColorCompat as _;
use tilo_ui_base::dnd::DRAG_START_THRESHOLD_PX;

use tilo_ui::widget::virtual_list::ListModel as _;
use tilo_ui::widget::{CardWidth, Scrollable};
use tilo_ui_base::motion::{Thumb, frame_now};
use tilo_ui_base::theme::Theme;
use tilo_ui_base::tokens::{MotionSource, Rhythm};
use tilo_ui_base::widget::DrawChild;
use tilo_ui_base::{widget::Element, widget::EventCtx, widget::Widget};
use tilo_ui_controls::{widget::Column, widget::Container, widget::Row};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BoardDrop {
    pub card: String,
    pub list: String,
    pub before: Option<String>,
}

/// One list's keys, in the order its widgets sit.
struct ListKeys {
    key: String,
    cards: Vec<String>,
    heading: bool,
    /// The list's cards are a list that builds only the cards in view
    /// ([`Board::long_list`]), not a column holding every one.
    listed: bool,
}

/// The cards of a list that builds them as they come into view: each card's key, and the
/// list over them.
type ListedCards = tilo_ui::widget::VirtualList<tilo_ui::widget::VecListModel<String, String>>;

/// How tall a card is taken to be until it is laid out: a title row and a row of details.
fn card_estimate() -> f32 {
    tilo_ui_base::tokens::Metrics::BASE.panel_row_height * 2.0
}

/// A card's estimated height, as the board measures what it shows through.
#[cfg(any(test, feature = "test-support"))]
pub fn card_estimate_for_tests() -> f32 {
    card_estimate()
}

/// A board's lists, the cards they show and the width they share, for a test
/// outside this crate.
#[cfg(any(test, feature = "test-support"))]
impl Board {
    /// Each list's rectangle, in list order.
    pub fn list_rects_for_tests(&self) -> Vec<Rect> {
        self.list_rects()
    }

    /// Each card shown in list `list`, with its key, in order.
    pub fn shown_cards_for_tests(&self, list: usize) -> Vec<(String, Rect)> {
        self.shown_cards(list)
    }

    /// Each card laid out in list `list`.
    pub fn card_rects_for_tests(&self, list: usize) -> Vec<Rect> {
        self.card_rects(list)
    }

    /// The width `lists` lists share in a pane `width` wide.
    pub fn lists_width_for_tests(theme: &Theme, width: f64, lists: usize) -> f32 {
        Self::lists_width(theme, width, lists)
    }
}

struct Drag {
    card: String,
    source: usize,
    lift: Thumb,
    // Record just the picked card once. Scrolling may unmount its row.
    preview: Option<Box<vello::Scene>>,
    rect: Rect,
    grab: Point,
    start: Point,
    active: bool,
    /// The list and the card it would go before, while over a list.
    target: Option<(usize, Option<String>)>,
}

#[path = "board_component.rs"]
mod component;
pub use component::{BoardCardProps, BoardListProps, BoardProps};

pub struct Board {
    row: Row,
    lists: Vec<ListKeys>,
    drag: Option<Drag>,
    cursor: Point,
    dirty: bool,
    on_drop: Option<Box<dyn FnMut(BoardDrop)>>,
    /// What each drop asks the host for, where the app bound one.
    drops: Option<tilo_ui_base::widget::ActionEmitter<BoardDrop>>,
    pub(crate) name: Option<String>,
    id: String,
    /// The theme the lists were last sized in: a list's width follows the pane the board is
    /// given, which is known only once it is laid out (`Board::size_lists`).
    theme: Option<Theme>,
    sized: Option<f32>,
    pane: Option<f64>,
}

impl Default for Board {
    fn default() -> Self {
        Self::new()
    }
}

impl Board {
    #[must_use]
    pub fn new() -> Self {
        Self {
            // The lists stand the height of the board, so each one's cards scroll under its
            // header instead of the whole board growing past the pane. They keep a gutter at
            // the board's sides too: a board scrolled to either end stands its first or last
            // list a gutter in from the pane's edge, the air it began with before the first.
            row: Row::new()
                .no_wrap()
                .with_align_items(taffy::AlignItems::Stretch)
                .with_padding_rhythm(Some(Rhythm::Group), None),
            lists: Vec::new(),
            drag: None,
            cursor: Point::ZERO,
            dirty: false,
            on_drop: None,
            drops: None,
            name: None,
            id: String::new(),
            theme: None,
            sized: None,
            pane: None,
        }
    }

    /// Add a list keyed `key`, headed by `header` where it has one, holding `cards` (each
    /// with its key) in order, and `foot` at the list's end under them: what adds to
    /// the list, always in reach while the cards scroll above it.
    ///
    /// A list with no heading starts its cards at its top, where a list's first row stands. The
    /// board's owner gives a list without a name of its own the heading row of the lists beside
    /// it — an empty one — where they have headings, so every list's cards line up.
    #[must_use]
    pub fn list(
        mut self,
        key: impl Into<String>,
        header: Option<Element>,
        cards: Vec<(String, Element)>,
        foot: Option<Element>,
    ) -> Self {
        self.push_list(key.into(), header, cards, foot);
        self
    }

    /// Add a list keyed `key` whose cards, named by `cards` in order, are built by `build` only
    /// as they come into view: a list of thousands of cards builds and lays out the few its pane
    /// shows, and the rest as the list scrolls to them. Otherwise as [`Self::list`].
    #[must_use]
    pub fn long_list(
        mut self,
        key: String,
        header: Option<Element>,
        cards: Vec<String>,
        build: Box<dyn Fn(&str) -> Element>,
        foot: Option<Element>,
    ) -> Self {
        // Keys name cards once; a key given twice keeps its first place.
        let mut seen = std::collections::HashSet::new();
        let cards: Vec<String> = cards
            .into_iter()
            .filter(|card| seen.insert(card.clone()))
            .collect();
        let model = tilo_ui::widget::VecListModel::new(cards.clone(), Clone::clone)
            .unwrap_or_else(|_| tilo_ui::widget::VecListModel::empty());
        let list = ListedCards::new(model, card_estimate(), move |_, _, key| {
            // The gap a column of cards keeps between them, under each card.
            Box::new(
                Column::new()
                    .with_no_padding()
                    .with_intrinsic_height()
                    .with_rhythm(Rhythm::Sibling)
                    .push(build(key))
                    .push(Box::new(tilo_ui_base::widget::Spacer::token(
                        tilo_ui_base::tokens::SpacingStep::S0,
                    ))),
            ) as Element
        })
        .flush()
        .reading()
        .fitting_rows();
        self.push_list_body(key, header, Box::new(list), cards, true, foot);
        self
    }

    pub(crate) fn push_list(
        &mut self,
        key: String,
        header: Option<Element>,
        cards: Vec<(String, Element)>,
        foot: Option<Element>,
    ) {
        let mut cards_column = Column::new()
            .with_no_padding()
            .with_intrinsic_height()
            .with_rhythm(Rhythm::Sibling);
        let mut keys = Vec::with_capacity(cards.len());
        for (card, widget) in cards {
            keys.push(card);
            cards_column = cards_column.push(widget);
        }
        self.push_list_body(key, header, Box::new(cards_column), keys, false, foot);
    }

    fn push_list_body(
        &mut self,
        key: String,
        header: Option<Element>,
        body: Element,
        keys: Vec<String>,
        listed: bool,
        foot: Option<Element>,
    ) {
        // The cards fill the list under its header and scroll there when they
        // outgrow it, so the header (and what it offers) always stays in
        // reach and a list holding more cards than the pane shows scrolls
        // instead of losing them.
        let scrolling = Scrollable::new_vertical()
            .fit_content_height()
            .with_child(body);
        let heading = header.is_some();
        // A board with its own heading and footer controls can sit flush
        // against the window. Inset the whole run so columns stay aligned.
        if heading && foot.is_some() {
            self.row = std::mem::take(&mut self.row)
                .with_padding_rhythm(Some(Rhythm::Group), Some(Rhythm::Sibling));
        }
        let mut stack = Column::new().with_no_padding().with_rhythm(Rhythm::Related);
        if let Some(header) = header {
            stack = stack.push(header);
        }
        let stack = stack.push(Box::new(scrolling));
        let stack = match foot {
            Some(foot) => stack.push(foot),
            None => stack,
        };
        let list = Container::new()
            .with_no_padding()
            .filling()
            .with_width(0.0)
            .with_child(Box::new(stack));
        self.row = std::mem::take(&mut self.row).push(Box::new(list));
        self.lists.push(ListKeys {
            key,
            cards: keys,
            heading,
            listed,
        });
    }

    pub(crate) fn set_lists(
        &mut self,
        lists: Vec<(
            String,
            Option<Element>,
            Vec<(String, Element)>,
            Option<Element>,
        )>,
    ) {
        let mut row = Row::new()
            .no_wrap()
            .with_align_items(taffy::AlignItems::Stretch)
            .with_padding_rhythm(Some(Rhythm::Group), None);
        if !self.id.is_empty() {
            row = row.with_id(self.id.clone());
        }
        self.row = row;
        self.lists.clear();
        for (key, header, cards, foot) in lists {
            self.push_list(key, header, cards, foot);
        }
        self.dirty = true;
    }

    pub(crate) fn set_on_drop(&mut self, on_drop: Box<dyn FnMut(BoardDrop)>) {
        self.on_drop = Some(on_drop);
    }

    /// Called with each drop.
    #[must_use]
    pub fn on_drop(mut self, on_drop: impl FnMut(BoardDrop) + 'static) -> Self {
        self.on_drop = Some(Box::new(on_drop));
        self
    }

    /// Each drop asks the host for `binding`: the app's own action, so the
    /// move is confirmed, undone and permitted like every other.
    #[must_use]
    pub fn on_drop_binding(mut self, binding: tilo_actions::ActionBinding<BoardDrop>) -> Self {
        self.drops = Some(tilo_ui_base::widget::ActionEmitter::new(
            tilo_ui_controls::Bind::bound(binding),
        ));
        self
    }

    fn drop_card(&mut self, drop: BoardDrop) {
        if let Some(drops) = &mut self.drops {
            if let Err(error) = drops.emit(drop) {
                tracing::warn!(%error, "a drop refused its card");
            }
        } else if let Some(on_drop) = &mut self.on_drop {
            on_drop(drop);
        }
    }

    #[must_use]
    pub fn with_id(mut self, id: impl Into<String>) -> Self {
        let id = id.into();
        self.row = std::mem::take(&mut self.row).with_id(id.clone());
        self.id = id;
        self
    }

    #[must_use]
    pub fn is_dragging(&self) -> bool {
        self.drag.as_ref().is_some_and(|drag| drag.active)
    }

    /// Each list's rect, in list order.
    pub(crate) fn list_rects(&self) -> Vec<Rect> {
        self.row
            .children()
            .iter()
            .map(|list| list.get_rect())
            .collect()
    }

    /// A column stacks its optional header, the card scroller and its optional footer.
    fn card_scroll(&self, list: usize) -> Option<&dyn Widget> {
        let column = self.row.children().into_iter().nth(list)?;
        let stack = column.children().into_iter().next()?;
        stack
            .children()
            .into_iter()
            .nth(usize::from(self.lists.get(list)?.heading))
    }

    /// Each card shown in list order, excluding rows hidden behind the header or footer.
    fn shown_cards(&self, list: usize) -> Vec<(String, Rect)> {
        let (Some(keys), Some(scrolling)) = (self.lists.get(list), self.card_scroll(list)) else {
            return Vec::new();
        };
        let band = scrolling.get_rect();
        let scrolled = scrolling.children();
        let Some(cards) = scrolled.first() else {
            return Vec::new();
        };
        if keys.listed {
            let Some(list) = cards
                .as_any()
                .and_then(|any| any.downcast_ref::<ListedCards>())
            else {
                return Vec::new();
            };
            return list
                .mounted_rows()
                .filter_map(|index| {
                    let key = list.model().key_at(index)?;
                    let rect = list.row_rect(&key)?;
                    Some((key, rect))
                })
                .filter(|(_, card)| card.intersect(band).area() > 0.0)
                .collect();
        }
        cards
            .children()
            .iter()
            .zip(&keys.cards)
            .map(|(card, key)| (key.clone(), card.get_rect()))
            .filter(|(_, card)| card.intersect(band).area() > 0.0)
            .collect()
    }

    /// Each card shown in list `list`, in order.
    #[cfg(any(test, feature = "test-support"))]
    pub(crate) fn card_rects(&self, list: usize) -> Vec<Rect> {
        self.shown_cards(list)
            .into_iter()
            .map(|(_, rect)| rect)
            .collect()
    }

    fn card_at(&self, point: Point) -> Option<(usize, String, Rect)> {
        (0..self.lists.len()).find_map(|list| {
            self.shown_cards(list)
                .into_iter()
                .find(|(_, rect)| rect.contains(point))
                .map(|(key, rect)| (list, key, rect))
        })
    }

    /// Find the same card in the mounted children of an ordinary or virtual list.
    /// For a long list only the mounted rows participate, in mounted order.
    fn picked<'a>(
        row: &'a mut Row,
        list: &ListKeys,
        drag: &Drag,
    ) -> Option<&'a mut (dyn Widget + 'a)> {
        let column = row.children_mut().into_iter().nth(drag.source)?;
        let stack = column.children_mut().into_iter().next()?;
        let scroll = stack
            .children_mut()
            .into_iter()
            .nth(usize::from(list.heading))?;
        let cards = scroll.children_mut().into_iter().next()?;
        let slot = if list.listed {
            let mounted = cards.as_any()?.downcast_ref::<ListedCards>()?;
            mounted
                .mounted_rows()
                .position(|i| list.cards.get(i) == Some(&drag.card))?
        } else {
            list.cards.iter().position(|key| *key == drag.card)?
        };
        let card = cards.children_mut().into_iter().nth(slot)?;
        // A virtual row also holds the gap after the card.
        if list.listed {
            card.children_mut().into_iter().next()
        } else {
            Some(card)
        }
    }

    fn target_at(&self, point: Point, dragged: &str) -> Option<(usize, Option<String>)> {
        let list = self
            .list_rects()
            .iter()
            .position(|rect| point.x >= rect.x0 && point.x < rect.x1)?;
        let before = self
            .shown_cards(list)
            .into_iter()
            .filter(|(key, _)| key.as_str() != dragged)
            .find(|(_, rect)| point.y < rect.center().y)
            .map(|(key, _)| key);
        Some((list, before))
    }

    /// The width a card reads best in a list (`metrics.board_list_width`), never below the
    /// measure a card's own text needs at this theme's type size.
    fn comfortable_list(theme: &Theme) -> f64 {
        f64::from(theme.tokens.metrics.board_list_width).max(CardWidth::Regular.min_width(theme))
    }

    /// Fit the whole board when every list can keep its readable minimum.
    /// On longer boards fit the visible group, so the trailing fade covers
    /// only the next list. Leave surplus space beside a short board.
    pub(crate) fn lists_width(theme: &Theme, width: f64, lists: usize) -> f32 {
        let gutter = f64::from(theme.tokens.spacing.rhythm.get(Rhythm::Group));
        let gap = f64::from(theme.tokens.spacing.rhythm.get(Rhythm::Sibling));
        let least = f64::from(CardWidth::Regular.min_width(theme));
        let comfortable = Self::comfortable_list(theme);
        let spare = (width - 2.0 * gutter).max(0.0);
        #[allow(
            clippy::cast_precision_loss,
            reason = "a board holds a handful of lists"
        )]
        let count = lists.max(1) as f64;
        let capacity = ((spare + gap) / (least + gap)).floor().max(1.0);
        let visible = if count <= capacity {
            count
        } else {
            // Keep the comfortable measure when it already fills the pane.
            capacity.min(((spare + gap) / (comfortable + gap)).ceil().max(1.0))
        };
        // Even at large text sizes, one column stays inside both gutters.
        let list = ((spare - gap * (visible - 1.0)) / visible).min(comfortable);
        #[allow(clippy::cast_possible_truncation, reason = "a list width fits f32")]
        {
            list as f32
        }
    }

    fn set_list_widths(&mut self, width: f32) {
        for list in self.row.children_mut() {
            if let Some(list) = list
                .as_any_mut()
                .and_then(|list| list.downcast_mut::<Container>())
            {
                list.set_width(width);
            }
        }
    }

    /// How wide each list is on a board `width` wide: a comfortable measure where the width is
    /// not yet known.
    fn list_width_at(&self, width: taffy::AvailableSpace) -> Option<f32> {
        let theme = self.theme.as_ref()?;
        #[allow(clippy::cast_possible_truncation, reason = "a list width fits f32")]
        Some(match width {
            taffy::AvailableSpace::Definite(width) => {
                Self::lists_width(theme, f64::from(width), Widget::children(&self.row).len())
            }
            _ => Self::comfortable_list(theme) as f32,
        })
    }

    fn line_rect(&self, (list, before): &(usize, Option<String>), theme: &Theme) -> Option<Rect> {
        let band = self.card_scroll(*list)?.get_rect();
        let shown = self.shown_cards(*list);
        let gap = f64::from(theme.tokens.spacing.s2);
        let line = f64::from(theme.tokens.metrics.drag_line_px);
        let y = match before {
            Some(before) => shown.iter().find(|(key, _)| key == before)?.1.y0 - gap / 2.0,
            None => shown.last().map_or(band.y0, |(_, row)| row.y1 + gap / 2.0),
        };
        Some(Rect::new(band.x0, y - line / 2.0, band.x1, y + line / 2.0))
    }

    /// The pointer left every card: a drag started, so the press that began
    /// it is not a click.
    fn cancel_child_press(&mut self, event_ctx: &mut EventCtx<'_>) {
        let away = WindowEvent::CursorMoved {
            device_id: winit::event::DeviceId::dummy(),
            position: winit::dpi::PhysicalPosition::new(-1.0e6, -1.0e6),
        };
        Widget::handle_event(&mut self.row, &away, event_ctx);
    }

    fn pointer(&self, position: winit::dpi::PhysicalPosition<f64>, scale: f64) -> Point {
        let _ = self;
        Point::new(position.x / scale, position.y / scale)
    }
}

impl tilo_ui_base::widget::controls::ActionControls for Board {
    /// A card dragged over the board lands where it is let go: that release, anywhere on the
    /// board, reaches the drop the app bound. With no card dragged a press reaches none, and the
    /// cards answer for themselves.
    fn action_addresses_at(&self, point: Point) -> Option<Vec<tilo_actions::ActionAddress>> {
        let drops = self.drops.as_ref()?;
        self.fires_event_at("drop", point)
            .then(|| vec![drops.binding().address().clone()])
    }

    /// The release of a dragged card fires the drop its list or the card it lands before takes.
    fn fires_event_at(&self, event: &str, point: Point) -> bool {
        event == "drop" && self.is_dragging() && Widget::get_rect(self).contains(point)
    }

    /// The board answers for its drop while a card is dragged, and its cards in their places.
    fn held_action_bindings(&self) -> Vec<tilo_ui_base::widget::ControlBindingMetadata> {
        tilo_ui_base::widget::controls::ActionControls::action_control_bindings(self)
    }

    fn attach_controls(
        &mut self,
        domain: &tilo_ui_base::ControlDomain,
        attachment: tilo_ui_base::control_domain::DomainAttachment,
    ) {
        if let Some(drops) = &mut self.drops {
            let _ = drops.attach(domain, attachment);
        }
        for child in Widget::children_mut(self) {
            tilo_ui_base::widget::controls::attach_controls(child, domain, attachment);
        }
    }

    fn take_control_invocation(&mut self) -> Option<tilo_actions::ControlInvocation> {
        if let Some(invocation) = self
            .drops
            .as_mut()
            .and_then(tilo_ui_base::widget::ActionEmitter::take)
        {
            return Some(invocation);
        }
        Widget::children_mut(self)
            .into_iter()
            .find_map(tilo_ui_base::widget::controls::take_control_invocation)
    }

    fn control_action_bindings(&self) -> Vec<tilo_ui_base::widget::ControlBindingMetadata> {
        let mut bindings = Vec::new();
        if let Some(drops) = &self.drops {
            let control = Widget::test_id(self).unwrap_or("board").to_owned();
            bindings.push(drops.metadata(control));
        }
        for child in Widget::children(self) {
            bindings.extend(tilo_ui_base::widget::controls::control_action_bindings(
                child,
            ));
        }
        bindings
    }

    fn refresh_control_action_availability(
        &mut self,
        allowed: &std::collections::HashSet<tilo_actions::ActionAddress>,
    ) {
        if let Some(drops) = &mut self.drops {
            drops.refresh_availability(allowed);
        }
        for child in Widget::children_mut(self) {
            tilo_ui_base::widget::controls::refresh_control_action_availability(child, allowed);
        }
    }
}

impl tilo_ui_base::widget::Decorator for Board {
    type Inner = Row;

    fn inner(&self) -> &Row {
        &self.row
    }

    fn inner_mut(&mut self) -> &mut Row {
        &mut self.row
    }

    fn provide<'a>(&'a self, request: &mut tilo_ui_base::widget::capability::Request<'a, '_>) {
        // The board answers for its drop while a card is dragged, bound or fired as its
        // component's event, wherever that drop lands.
        if request.wants::<dyn tilo_ui_base::widget::controls::ActionControls>() {
            request.provide::<dyn tilo_ui_base::widget::controls::ActionControls>(self);
            return;
        }
        self.row.provide(request);
    }

    fn provide_mut<'a>(
        &'a mut self,
        request: &mut tilo_ui_base::widget::capability::RequestMut<'a, '_>,
    ) {
        if request.wants::<dyn tilo_ui_base::widget::controls::ActionControls>() {
            request.provide::<dyn tilo_ui_base::widget::controls::ActionControls>(self);
            return;
        }
        self.row.provide_mut(request);
    }

    fn needs_redraw(&self) -> bool {
        self.dirty
            || self
                .drag
                .as_ref()
                .is_some_and(|d| d.active && d.lift.is_moving(frame_now()))
            || Widget::needs_redraw(&self.row)
    }

    fn touch_claim(&self, point: Point) -> tilo_ui_base::interaction::TouchClaim {
        if self.card_at(point).is_some() {
            tilo_ui_base::interaction::TouchClaim::HoldDrag
        } else {
            Widget::touch_claim(&self.row, point)
        }
    }

    fn accessibility(&self) -> Option<tilo_ui_base::a11y::AccessNode> {
        use tilo_ui_base::{a11y::AccessNode, a11y::Role};
        self.name
            .as_ref()
            .map(|name| AccessNode::new(Role::Group).with_optional_name(Some(name.clone())))
    }

    /// A list a page at a time where the pane is too narrow to show two lists side by side: the
    /// board offers each list's leading edge, less the air it keeps before the first, so the
    /// view showing it settles a list at a time. A pane wide enough for its lists shows them
    /// side by side and offers none: it scrolls freely.
    fn snap_points(&self, axis: tilo_ui_base::widget::ScrollAxis, out: &mut Vec<f32>) {
        if !matches!(axis, tilo_ui_base::widget::ScrollAxis::Horizontal) {
            return;
        }
        let (Some(theme), Some(pane), Some(list)) = (&self.theme, self.pane, self.sized) else {
            return;
        };
        if f64::from(list) * 2.0 <= pane {
            return;
        }
        let gutter = f64::from(theme.tokens.spacing.rhythm.get(Rhythm::Group));
        let leading = Widget::get_rect(self).x0;
        out.extend(Widget::children(&self.row).iter().map(|list| {
            tilo_ui_base::num::f32_of_f64(Widget::get_rect(*list).x0 - leading - gutter)
        }));
    }

    fn build_layout(
        &mut self,
        taffy: &mut TaffyTree<()>,
        theme: &Theme,
        node_map: &mut HashMap<NodeId, *mut dyn Widget>,
    ) -> NodeId {
        if let Some(drag) = &mut self.drag
            && self.theme.as_ref() != Some(theme)
        {
            drag.preview = None;
        }
        self.theme = Some(theme.clone());
        #[allow(clippy::cast_possible_truncation, reason = "a list width fits f32")]
        let width = self.sized.unwrap_or(Self::comfortable_list(theme) as f32);
        self.set_list_widths(width);
        let node = Widget::build_layout(&mut self.row, taffy, theme, node_map);
        let _ = taffy.set_restyled_for_width(node, true);
        node
    }

    /// The board is as wide as the pane it is in, so the solve hands it the pane's width; lists
    /// it cannot fit side by side stand past its edge, where the pane scrolls to them.
    fn size_before_solve(
        &mut self,
        taffy: &mut TaffyTree<()>,
        node: NodeId,
        _text: &mut tilo_ui_base::text_render::TextRenderer,
    ) {
        if let Ok(current) = taffy.style(node)
            && current.size.width != taffy::Dimension::percent(1.0)
        {
            let mut style = current.clone();
            style.size.width = taffy::Dimension::percent(1.0);
            let _ = taffy.set_style(node, style);
        }
    }

    /// Each list as wide as [`Self::lists_width`] says for the pane's width.
    fn style_for_width(
        &mut self,
        styles: &mut taffy::Restyle<'_>,
        width: taffy::AvailableSpace,
        _text: &mut tilo_ui_base::text_render::TextRenderer,
    ) {
        let Some(list) = self.list_width_at(width) else {
            return;
        };
        let node = styles.node();
        for list_node in styles.children(node).to_vec() {
            let mut style = styles.style(list_node).clone();
            style.size.width = taffy::Dimension::length(list);
            // Lists past the board's edge keep their width: the pane scrolls to them.
            style.flex_shrink = 0.0;
            styles.set_style(list_node, style);
        }
    }

    fn apply_layout(&mut self, taffy: &TaffyTree<()>, node: NodeId, origin: Point) {
        let width = taffy.layout(node).map_or(0.0, |layout| layout.size.width);
        self.pane = Some(f64::from(width));
        if let Some(list) = self.list_width_at(taffy::AvailableSpace::Definite(width)) {
            self.sized = Some(list);
            self.set_list_widths(list);
        }
        Widget::apply_layout(&mut self.row, taffy, node, origin);
    }

    fn handle_event(&mut self, event: &WindowEvent, ctx: &mut EventCtx<'_>) {
        match event {
            WindowEvent::CursorMoved { position, .. } => {
                self.cursor = self.pointer(*position, ctx.scale_factor);
                let cursor = self.cursor;
                let mut started = false;
                if let Some(drag) = self.drag.as_mut() {
                    if !drag.active && drag.start.distance(cursor) > DRAG_START_THRESHOLD_PX {
                        drag.active = true;
                        started = true;
                    }
                    if drag.active {
                        let card = drag.card.clone();
                        let target = self.target_at(cursor, &card);
                        if let Some(drag) = self.drag.as_mut() {
                            drag.target = target;
                        }
                        self.dirty = true;
                        if started {
                            self.cancel_child_press(ctx);
                        }
                        *ctx.handled = true;
                        return;
                    }
                }
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Left,
                ..
            } => {
                if let Some((source, card, rect)) = self.card_at(self.cursor) {
                    self.drag = Some(Drag {
                        card,
                        source,
                        lift: Thumb::at(0.0),
                        preview: None,
                        rect,
                        grab: Point::new(self.cursor.x - rect.x0, self.cursor.y - rect.y0),
                        start: self.cursor,
                        active: false,
                        target: None,
                    });
                }
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Right,
                ..
            } if self.drag.is_some() => {
                self.drag = None;
                self.dirty = true;
            }
            WindowEvent::MouseInput {
                state: ElementState::Released,
                button: MouseButton::Left,
                ..
            } => {
                if let Some(drag) = self.drag.take()
                    && drag.active
                {
                    self.dirty = true;
                    if let Some((list, before)) = drag.target
                        && let Some(keys) = self.lists.get(list)
                    {
                        let drop = BoardDrop {
                            card: drag.card,
                            list: keys.key.clone(),
                            before,
                        };
                        self.drop_card(drop);
                    }
                    *ctx.handled = true;
                    return;
                }
            }
            WindowEvent::KeyboardInput { event, .. }
                if event.state == ElementState::Pressed
                    && event.logical_key
                        == winit::keyboard::Key::Named(winit::keyboard::NamedKey::Escape)
                    && self.is_dragging() =>
            {
                self.drag = None;
                self.dirty = true;
                *ctx.handled = true;
                return;
            }
            _ => {}
        }
        Widget::handle_event(&mut self.row, event, ctx);
    }

    fn draw(&mut self, ctx: &mut tilo_ui_base::draw::DrawCtx<'_>) {
        let (scene, transform, text_renderer, theme, mut env) = ctx.parts();
        // Paint the destination behind the cards, leaving the header and
        // its controls at full contrast.
        if let Some((index, _)) = self.drag.as_ref().and_then(|drag| drag.target.as_ref())
            && let Some(column) = self.row.children().into_iter().nth(*index)
            && let Some(scroll) = self.card_scroll(*index)
        {
            let mut band = column.get_rect();
            band.y0 = scroll.get_rect().y0;
            scene.fill(
                Fill::NonZero,
                transform,
                theme.tokens.colors.intent.selection.with_alpha_factor(0.35),
                None,
                &RoundedRect::from_rect(band, theme.radius_standard),
            );
        }
        DrawChild::draw_child(&mut self.row, scene, transform, text_renderer, theme, &env);
        self.dirty = false;
        let Some(drag) = self.drag.as_ref().filter(|drag| drag.active) else {
            return;
        };
        let colors = &theme.tokens.colors.intent;
        let radius = theme.radius_standard;
        let line_px = f64::from(theme.tokens.metrics.drag_line_px);
        // The source remains in the layout to reserve its place until the
        // drop is accepted. Soften only the part visible inside its lane.
        if let Some(scroll) = self.card_scroll(drag.source)
            && let Some((_, rect)) = self
                .shown_cards(drag.source)
                .into_iter()
                .find(|(key, _)| key == &drag.card)
        {
            scene.fill(
                Fill::NonZero,
                transform,
                theme.tokens.colors.surfaces.content.with_alpha_factor(0.65),
                None,
                &RoundedRect::from_rect(rect.intersect(scroll.get_rect()), radius),
            );
        }
        if let Some(target) = &drag.target
            && let Some(line) = self.line_rect(target, theme)
        {
            scene.fill(
                Fill::NonZero,
                transform,
                colors.accent,
                None,
                &RoundedRect::from_rect(line, line_px / 2.0),
            );
        }
        let Some(drag) = self.drag.as_mut() else {
            return;
        };
        let now = frame_now();
        if theme.motion().reduced() {
            drag.lift.snap(1.0);
        } else if drag.lift.target() == 0.0 {
            drag.lift
                .go(1.0, theme.motion(), MotionSource::Pointer, now);
        }
        if drag.preview.is_none()
            && let Some(list) = self.lists.get(drag.source)
            && let Some(card) = Self::picked(&mut self.row, list, drag)
        {
            // Keep text, icons and badges in the card's own coordinate space.
            let mut preview = vello::Scene::new();
            let bounds = card.get_rect();
            env.viewport = Some(bounds);
            card.draw_child(
                &mut preview,
                Affine::translate(-bounds.origin().to_vec2()),
                text_renderer,
                theme,
                &env,
            );
            drag.preview = Some(Box::new(preview));
        }
        let origin = Point::new(self.cursor.x - drag.grab.x, self.cursor.y - drag.grab.y);
        let ghost = Rect::from_origin_size(origin, drag.rect.size());
        let shape = RoundedRect::from_rect(ghost, radius);
        // Raise about the grab point so the card follows every pointer sample exactly.
        let lift = drag.lift.get(now);
        let raised = transform * Affine::scale_about(1.0 + 0.018 * lift, self.cursor);
        tilo_ui_base::surface::floating_shadow(scene, raised, ghost, radius, 1.0, theme);
        scene.fill(
            Fill::NonZero,
            raised,
            theme.tokens.colors.surfaces.content,
            None,
            &shape,
        );
        if let Some(preview) = &drag.preview {
            tilo_ui_base::surface::push_card_clip(scene, raised, ghost, radius);
            scene.append(preview, Some(raised * Affine::translate(origin.to_vec2())));
            scene.pop_layer();
        }
        scene.stroke(&Stroke::new(line_px), raised, colors.accent, None, &shape);
    }
}
