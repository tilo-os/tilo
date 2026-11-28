use super::flow::{Flow, flow_builders, flow_capabilities, flow_widget_methods};
use std::any::Any;
use taffy::style_helpers::{length, percent};
use taffy::{NodeId, Style, TaffyTree};
use tilo_ui_base::text_render::TextRenderer;
use tilo_ui_base::theme::Theme;
use tilo_ui_base::widget::TaffyTreeExt;
use tilo_ui_base::widget::Widget;

/// Keep the small savings from coalescing adjacent row children without turning sparse
/// animation damage into a broad horizontal strip.
const MAX_DAMAGE_MERGE_OVERDRAW: f64 = 1.25;

fn can_merge_damage(a: vello::kurbo::Rect, b: vello::kurbo::Rect) -> bool {
    let covered_area = a.width() * a.height() + b.width() * b.height();
    covered_area > 0.0
        && a.union(b).width() * a.union(b).height() <= covered_area * MAX_DAMAGE_MERGE_OVERDRAW
}

#[tilo_ui_base::component::not_a_component(layout, "the language's `row`")]
pub struct Row {
    flow: Flow,
    /// When set, the row keeps all children on one line (no flex wrap) —
    /// the right choice for a toolbar of fixed-size buttons.
    no_wrap: bool,
    /// When set, the row grows to fill the remaining main-axis space of
    /// its parent (`flex_grow:1`) and stretches its children to its height —
    /// the right choice for a sidebar|content body row.
    fill_height: bool,
    horizontal_padding: f32,
    vertical_padding: f32,
    /// See [`Row::with_justify`]. `None` leaves taffy's start packing.
    justify: Option<taffy::JustifyContent>,
    /// See [`Row::with_align_items`]. `None` keeps the fill-height /
    /// toolbar default below.
    align_items_override: Option<taffy::AlignItems>,
    /// Align intrinsic-height children to the top edge. The default remains
    /// centred for toolbars and compact control rows.
    align_start: bool,
    /// See [`Row::with_min_height`]: resolved from the theme at layout.
    min_height: Option<super::ControlSize>,

    intrinsic_width: bool,
    /// The gap, padding (across, along) and minimum height the last layout
    /// resolved from the theme, for [`Widget::measure`].
    resolved: (f32, f32, f32, f32),
}

impl Default for Row {
    fn default() -> Self {
        Self::new()
    }
}

impl Row {
    pub fn new() -> Self {
        Self {
            flow: Flow::new(),
            no_wrap: false,
            fill_height: false,
            horizontal_padding: 0.0,
            vertical_padding: 0.0,
            justify: None,
            align_items_override: None,
            align_start: false,
            min_height: None,
            intrinsic_width: false,
            resolved: (0.0, 0.0, 0.0, 0.0),
        }
    }

    flow_builders!();

    pub fn apply_graph_props(&mut self, id: &str, no_wrap: bool, fill_remaining_height: bool) {
        self.flow.id = Some(id.to_owned());
        self.no_wrap = no_wrap;
        self.fill_height = fill_remaining_height;
        self.flow.invalidate();
    }

    #[must_use]
    pub fn no_wrap(mut self) -> Self {
        self.no_wrap = true;
        self
    }

    #[must_use]
    pub fn with_fill_remaining_height(mut self) -> Self {
        self.fill_height = true;
        self
    }

    /// The row is as wide as its children, shrinking when a parent caps it.
    #[must_use]
    pub fn with_intrinsic_width(mut self) -> Self {
        self.intrinsic_width = true;
        self
    }

    /// The row's child of type `T`, to change in place over [`Described::set_props`](tilo_ui_base::component::Described::set_props).
    pub fn child_mut<T: 'static>(&mut self) -> Option<&mut T> {
        self.flow
            .children
            .iter_mut()
            .find_map(|child| child.as_any_mut()?.downcast_mut::<T>())
    }

    #[must_use]
    pub fn with_padding(mut self, horizontal: f32, vertical: f32) -> Self {
        self.flow.padding_rhythm = None;
        self.horizontal_padding = horizontal.max(0.0);
        self.vertical_padding = vertical.max(0.0);
        self
    }

    /// Override the gap between children (and between wrapped lines; default
    /// `theme.gap_standard`, `s3`).
    #[must_use]
    pub fn with_gap(mut self, px: f32) -> Self {
        self.flow.gap_override = Some(px.max(0.0));
        self.flow.rhythm = None;
        self
    }

    /// Place children along the row: `SpaceBetween` for a title on the left and actions on the
    /// right, `End` for a trailing action group, `Center` for a centred pager.
    #[must_use]
    pub fn with_justify(mut self, justify: taffy::JustifyContent) -> Self {
        self.justify = Some(justify);
        self
    }

    /// Align children across the row (default: centred, or stretched for a
    /// [`Row::with_fill_remaining_height`] body row).
    #[must_use]
    pub fn with_align_items(mut self, align: taffy::AlignItems) -> Self {
        self.align_items_override = Some(align);
        self
    }

    /// Stand at least as tall as a control of `size`, resolved from the
    /// theme at layout (it follows text size and density): rows of a list
    /// whose controls differ (a keycap, a recorder field) keep one rhythm
    /// without a pixel literal.
    #[must_use]
    pub fn with_min_height(mut self, size: super::ControlSize) -> Self {
        self.min_height = Some(size);
        self
    }

    #[must_use]
    pub fn align_start(mut self) -> Self {
        self.align_start = true;
        self
    }
}

impl Widget for Row {
    tilo_ui_base::provides!(dyn tilo_ui_base::presence::capability::PublishesPresence);

    flow_widget_methods!();

    /// A row of one caption and controls ("Background ··· switch") names each control that has
    /// no name of its own by its caption, as a label written beside a control does.
    fn accessibility_child_name(&self, child_index: usize) -> Option<String> {
        /// What `widget` shows when it is words, through the holders (panes) that wrap it.
        fn words(mut widget: &dyn Widget) -> Option<&dyn Widget> {
            loop {
                if widget.name() == "Text" {
                    return Some(widget);
                }
                let children = widget.children();
                let [only] = children.as_slice() else {
                    return None;
                };
                widget = *only;
            }
        }
        /// Whether the text `widget` is a typographic caption — a readout such as a match count —
        /// rather than a label written for the row's controls.
        fn is_readout(widget: &dyn Widget) -> bool {
            widget
                .as_any()
                .and_then(|any| any.downcast_ref::<crate::widget::Text>())
                .is_some_and(|text| text.role() == tilo_ui_base::tokens::TextRole::Caption)
        }
        let children = self.children();
        let child = *children.get(child_index)?;
        // A caption, or static words such as a person's chip, is no control to name.
        if words(child).is_some()
            || child
                .accessibility()
                .is_some_and(|node| node.role == tilo_ui_base::a11y::Role::StaticText)
        {
            return None;
        }
        // A typographic caption is a readout, not a label for the row's controls: a find's match
        // count sits in its row yet names neither the field before it nor the replacement after.
        let mut captions = children.iter().filter_map(|child| {
            let text = words(*child)?;
            (!is_readout(text)).then_some(text)
        });
        let first = captions.next()?;
        if captions.next().is_some() {
            return None;
        }
        first.accessibility()?.name
    }

    fn build_layout(
        &mut self,
        taffy: &mut TaffyTree<()>,
        theme: &Theme,
        node_map: &mut std::collections::HashMap<NodeId, *mut dyn Widget>,
    ) -> NodeId {
        self.flow.build_children(taffy, theme, node_map);
        yield_full_width_children(taffy, &self.flow.child_nodes);

        let gap = self.flow.gap(theme);
        let (pad_x, pad_y) = self
            .flow
            .rhythm_padding(theme)
            .unwrap_or((self.horizontal_padding, self.vertical_padding));
        let min_height = self.min_height.map_or(0.0, |size| {
            tilo_ui_base::num::f32_of_f64(size.height(theme))
        });
        self.resolved = (gap, pad_x, pad_y, min_height);

        let style = Style {
            display: taffy::Display::Flex,
            flex_direction: taffy::FlexDirection::Row,
            flex_wrap: if self.no_wrap {
                taffy::FlexWrap::NoWrap
            } else {
                taffy::FlexWrap::Wrap
            },
            // Stretch children to the row height when it is a fill-body
            // row (so the file list spans the available height);
            // otherwise centre them (toolbar/button rows).
            align_items: Some(self.align_items_override.unwrap_or(if self.fill_height {
                taffy::AlignItems::Stretch
            } else if self.align_start {
                taffy::AlignItems::FlexStart
            } else {
                taffy::AlignItems::Center
            })),
            justify_content: self.justify,
            flex_shrink: if self.intrinsic_width { 1.0 } else { 0.0 }, // Never vertically squashed
            gap: taffy::Size {
                width: length(gap),
                height: length(gap),
            },
            size: taffy::Size {
                width: if self.intrinsic_width {
                    taffy::Dimension::auto()
                } else {
                    percent(1.0_f32)
                },
                height: taffy::Dimension::auto(),
            },
            min_size: taffy::Size {
                width: taffy::Dimension::auto(),
                height: if self.min_height.is_some() {
                    length(min_height)
                } else {
                    taffy::Dimension::auto()
                },
            },
            box_sizing: taffy::BoxSizing::BorderBox,
            padding: tilo_ui_base::widget::layout::insets_xy(pad_x, pad_y),
            ..Default::default()
        };
        // A body row that fills what its parent's column leaves takes that width and no more
        // (`tilo_ui_base::widget::layout::filling`), its children sharing it.
        let style =
            tilo_ui_base::widget::layout::filling(style, if self.fill_height { 1.0 } else { 0.0 });
        let node = taffy.parent_node(style, &self.flow.child_nodes);
        node_map.insert(node, std::ptr::from_mut::<dyn Widget>(self));
        node
    }

    /// The row's own intrinsic size, from its children's, for a host that measures a control
    /// before laying it out (a form field deciding whether it fits beside its label).
    fn measure(
        &mut self,
        known: taffy::Size<Option<f32>>,
        available: taffy::Size<taffy::AvailableSpace>,
        text_renderer: &mut TextRenderer,
    ) -> taffy::Size<f32> {
        let (gap, pad_x, pad_y, min_height) = self.resolved;
        let sizes: Vec<taffy::Size<f32>> = self
            .flow
            .children
            .iter_mut()
            .map(|child| Widget::measure(child.as_mut(), known, available, text_renderer))
            .collect();
        let count = u16::try_from(sizes.len()).unwrap_or(u16::MAX);
        let gaps = gap * f32::from(count.saturating_sub(1));
        let line = sizes.iter().map(|size| size.width).sum::<f32>() + gaps;
        let width = if self.no_wrap || matches!(available.width, taffy::AvailableSpace::MaxContent)
        {
            line
        } else {
            sizes.iter().map(|size| size.width).fold(0.0, f32::max)
        };
        let height = sizes.iter().map(|size| size.height).fold(0.0, f32::max);
        taffy::Size {
            width: width + 2.0 * pad_x,
            height: (height + 2.0 * pad_y).max(min_height),
        }
    }

    fn collect_damage(&self, regions: &mut Vec<vello::kurbo::Rect>) {
        let first = regions.len();
        for child in &self.flow.children {
            child.collect_damage(regions);
        }
        // Adjacent row children can share a pass, but unconditionally unioning them turns the
        // two narrow endpoints of an indeterminate ProgressBar's wrap into a full-width strip.
        let mut merged = Vec::with_capacity(regions.len().saturating_sub(first));
        for candidate in regions.drain(first..) {
            if let Some(previous) = merged.last_mut()
                && can_merge_damage(*previous, candidate)
            {
                *previous = previous.union(candidate);
            } else {
                merged.push(candidate);
            }
        }
        regions.extend(merged);
    }

    fn name(&self) -> &'static str {
        "Row"
    }

    fn as_any_mut(&mut self) -> Option<&mut dyn Any> {
        Some(self)
    }
}

flow_capabilities!(Row);

/// Along a row's axis, children ask only for the width they need: * A child that claims its
/// parent's full width and refuses to shrink — a nested `Row`, a fluid `Container` — keeps a
/// `Column` from squashing it vertically, but beside siblings in a row the same style takes the
/// whole row on top of them and overflows it, starving any spacer to nothing.
fn yield_full_width_children(taffy: &mut TaffyTree<()>, children: &[NodeId]) {
    for &child in children {
        let Ok(style) = taffy.style(child) else {
            continue;
        };
        let full_width = style.size.width == percent(1.0_f32);
        let grows_from_its_least = style.flex_grow > 0.0
            && style.flex_basis == length(0.0_f32)
            && style.size.width == taffy::Dimension::auto()
            && style.min_size.width.into_option().is_some();
        if !full_width && !grows_from_its_least {
            continue;
        }
        let mut style = style.clone();
        if grows_from_its_least {
            style.size.width = style.min_size.width;
        } else {
            // A child that claims its parent's whole width takes what the row leaves beside its
            // siblings, not the whole row: from a zero basis it neither squeezes them nor
            // overflows the row it stands in.
            style.size.width = taffy::Dimension::auto();
            style.flex_grow = 1.0;
            style.flex_basis = length(0.0_f32);
            style.flex_shrink = 1.0;
        }
        let _ = taffy.set_style(child, style);
    }
}

/// The row's children are its slot: a component that holds a row takes the views it is given
/// where they stand, and the row lays them out again.
impl tilo_ui_base::component::PartViews for Row {
    fn len(&self) -> usize {
        self.flow.children.len()
    }

    fn view_mut(&mut self, index: usize) -> Option<&mut tilo_ui_base::widget::Element> {
        self.flow.children.get_mut(index)
    }

    fn insert(&mut self, index: usize, view: tilo_ui_base::widget::Element) {
        let at = index.min(self.flow.children.len());
        self.flow.children.insert(at, view);
        self.flow.children_changed();
    }

    fn remove(&mut self, index: usize) {
        if index < self.flow.children.len() {
            self.flow.children.remove(index);
            self.flow.children_changed();
        }
    }

    fn move_view(&mut self, from: usize, to: usize) {
        let len = self.flow.children.len();
        if from < len && to < len {
            let view = self.flow.children.remove(from);
            self.flow.children.insert(to, view);
            self.flow.children_changed();
        }
    }

    fn replace(&mut self, index: usize, view: tilo_ui_base::widget::Element) {
        if let Some(slot) = self.flow.children.get_mut(index) {
            *slot = view;
            self.flow.children_changed();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::widget::Text;
    use vello::kurbo::Point;

    /// Same five-pass layout the `Column` tests use, with the real text
    /// renderer measuring the `Text` children.
    fn lay_out(root: &mut dyn Widget, width: f32) -> Vec<vello::kurbo::Rect> {
        let mut taffy: TaffyTree<()> = TaffyTree::new();
        let mut nodes: std::collections::HashMap<NodeId, *mut dyn Widget> =
            std::collections::HashMap::new();
        let mut tr = TextRenderer::new();
        let node = root.build_layout(&mut taffy, &Theme::dark(), &mut nodes);
        taffy
            .compute_layout_with_measure(
                node,
                taffy::Size {
                    width: taffy::AvailableSpace::Definite(width),
                    height: taffy::AvailableSpace::Definite(200.0),
                },
                |known, available, node_id, _, _| {
                    if let Some(&ptr) = nodes.get(&node_id) {
                        unsafe { (*ptr).measure(known, available, &mut tr) }
                    } else {
                        taffy::Size::ZERO
                    }
                },
            )
            .unwrap();
        root.apply_layout(&taffy, node, Point::ZERO);
        root.children().iter().map(|c| c.get_rect()).collect()
    }

    tilo_test_env::scenario! {
        /// A row: its height, its children, its wrap and its damage.
        /// Each phase was a test of its own and builds its own fixture.
        fn a_row_sizes_wraps_places_and_merges_damage;

        phase a_row_stands_at_least_a_control_high;
        // A row of short content stands as tall as the control size it names,
        // so a list mixing keycaps and recorder fields keeps one rhythm.
        {
            let regular = crate::widget::ControlSize::Regular.height(&Theme::dark());
            let mut plain = two_texts();
            lay_out(&mut plain, 400.0);
            assert!(plain.get_rect().height() < regular, "text alone is shorter");
            let mut row = two_texts().with_min_height(crate::widget::ControlSize::Regular);
            lay_out(&mut row, 400.0);
            assert!(
                (row.get_rect().height() - regular).abs() < 0.5,
                "{} vs {regular}",
                row.get_rect().height()
            );
        }

        phase a_full_width_child_beside_a_spacer_stays_inside_the_row;
        // A label, a spacer and a full-width child (a nested row of buttons,
        // a fluid container) stay inside the row instead of overflowing it.
        {
            use crate::{widget::Button, widget::Container};
            use tilo_ui_base::widget::Spacer;
            let buttons = || {
                Row::new()
                    .no_wrap()
                    .with_gap(4.0)
                    .push(Box::new(Button::new("a", "Alpha")))
                    .push(Box::new(Button::new("b", "Beta")))
            };
            let nested = Row::new()
                .no_wrap()
                .push(Box::new(Text::new("Label")))
                .push(Box::new(Spacer::new()))
                .push(Box::new(buttons()));
            let fluid = Row::new()
                .no_wrap()
                .push(Box::new(Text::new("Label")))
                .push(Box::new(Spacer::new()))
                .push(Box::new(
                    Container::new()
                        .with_no_padding()
                        .with_child(Box::new(buttons())),
                ));
            for mut row in [nested, fluid] {
                let rects = lay_out(&mut row, 400.0);
                let right = rects.iter().map(|rect| rect.x1).fold(0.0, f64::max);
                assert!(right <= 400.5, "the row overflows its 400 px: {rects:?}");
                assert!(
                    rects[2].width() >= 100.0,
                    "the trailing child keeps its content's width: {rects:?}"
                );
                assert!(
                    rects[2].x1 > 390.0,
                    "the spacer pushes the trailing child to the far end: {rects:?}"
                );
                assert!(
                    rects[0].width() > 20.0,
                    "the label keeps its text: {rects:?}"
                );
            }
        }

        phase a_growing_child_does_not_widen_a_row_measured_for_its_content;
        // A child growing into the leftover width from the least it names
        // does not make a row measured for its content (no scrollable above
        // it) as wide as that child's longest label.
        {
            use crate::widget::{Button, Column, Container};
            let label = "A long layer name that would not fit in a narrow panel at all";
            let row = Row::new()
                .no_wrap()
                .push(Box::new(
                    Container::new()
                        .with_no_padding()
                        .with_flex_grow()
                        .with_min_width(0.0)
                        .with_child(Box::new(Text::new(label))),
                ))
                .push(Box::new(Button::new("eye", "Eye")));
            let mut panel = Container::new()
                .with_no_padding()
                .with_width(240.0)
                .with_child(Box::new(Column::new().with_no_padding().push(Box::new(
                    Column::new().with_intrinsic_height().push(Box::new(row)),
                ))));
            lay_out(&mut panel, 600.0);
            let mut widest: f64 = 0.0;
            let mut stack: Vec<&dyn Widget> = vec![&panel];
            while let Some(widget) = stack.pop() {
                widest = widest.max(widget.get_rect().x1);
                stack.extend(widget.children());
            }
            assert!(
                widest <= 240.5,
                "the row overflows its 240 px panel: {widest}"
            );
        }

        phase a_line_of_buttons_wraps_before_it_overlaps;
        // A line of buttons that runs out of width moves the buttons that do
        // not fit onto lines of their own, one gap apart, rather than letting
        // them overlap or run past the edge.
        {
            use crate::widget::Button;
            let mut row = Row::new()
                .with_rhythm(tilo_ui_base::tokens::Rhythm::Related)
                .align_start()
                .push(Box::new(Button::new("up", "Move earlier")))
                .push(Box::new(Button::new("down", "Move later")))
                .push(Box::new(Button::new("delete", "Delete workspace")));
            let wide = lay_out(&mut row, 600.0);
            assert!(
                wide.iter().all(|rect| (rect.y0 - wide[0].y0).abs() < 0.5),
                "three buttons share one line at 600 px: {wide:?}"
            );
            let narrow = lay_out(&mut row, 240.0);
            let lines = narrow
                .iter()
                .filter(|rect| rect.y0 > narrow[0].y0 + 0.5)
                .count();
            assert!(lines >= 1, "a 240 px row wraps: {narrow:?}");
            for (index, a) in narrow.iter().enumerate() {
                assert!(a.x1 <= 240.5, "{a:?} runs past the edge");
                for b in &narrow[index + 1..] {
                    assert!(a.intersect(*b).area() <= 0.0, "{a:?} and {b:?} overlap");
                }
            }
            let gap = narrow
                .iter()
                .filter(|rect| rect.y0 > narrow[0].y0 + 0.5)
                .map(|rect| rect.y0 - narrow[0].y1)
                .fold(f64::INFINITY, f64::min);
            assert!(gap >= 4.0, "wrapped lines keep a gap: {gap}");
        }

        phase row_gap_justify_and_alignment_place_children;
        {
            {
                let theme = Theme::dark();
                let rects = lay_out(&mut two_texts(), 600.0);
                assert!(
                    (rects[1].x0 - rects[0].x1 - f64::from(theme.gap_standard)).abs() < 0.5,
                    "default gap is gap_standard: {rects:?}"
                );
                assert!(
                    (rects[0].x0).abs() < 0.5,
                    "children start at the leading edge: {rects:?}"
                );
            }

            {
                let rects = lay_out(&mut two_texts().with_gap(4.0), 600.0);
                assert!((rects[1].x0 - rects[0].x1 - 4.0).abs() < 0.5, "{rects:?}");
                let tight = lay_out(&mut two_texts().with_gap(0.0), 600.0);
                assert!((tight[1].x0 - tight[0].x1).abs() < 0.5, "{tight:?}");
            }

            {
                let rects = lay_out(
                    &mut two_texts().with_justify(taffy::JustifyContent::SpaceBetween),
                    600.0,
                );
                assert!((rects[0].x0).abs() < 0.5, "{rects:?}");
                assert!((rects[1].x1 - 600.0).abs() < 0.5, "{rects:?}");
                let end = lay_out(
                    &mut two_texts().with_justify(taffy::JustifyContent::End),
                    600.0,
                );
                assert!((end[1].x1 - 600.0).abs() < 0.5, "{end:?}");
                assert!(
                    end[0].x0 > 300.0,
                    "both children sit at the trailing end: {end:?}"
                );
            }

            {
                let tall = Box::new(
                    crate::widget::Container::new()
                        .with_no_padding()
                        .with_size(40.0, 80.0),
                );
                let centred = lay_out(
                    &mut Row::new()
                        .no_wrap()
                        .push(Box::new(Text::new("x")))
                        .push(tall),
                    600.0,
                );
                let text_mid = centred[0].y0.midpoint(centred[0].y1);
                let tall_mid = centred[1].y0.midpoint(centred[1].y1);
                assert!(
                    (text_mid - tall_mid).abs() < 1.0,
                    "default centres the short child: {centred:?}"
                );

                let tall = Box::new(
                    crate::widget::Container::new()
                        .with_no_padding()
                        .with_size(40.0, 80.0),
                );
                let start = lay_out(
                    &mut Row::new()
                        .no_wrap()
                        .with_align_items(taffy::AlignItems::Start)
                        .push(Box::new(Text::new("x")))
                        .push(tall),
                    600.0,
                );
                assert!(
                    (start[0].y0 - start[1].y0).abs() < 0.5,
                    "Start aligns the short child's top with the tall child's: {start:?}"
                );
            }
        }

    }

    fn two_texts() -> Row {
        Row::new()
            .no_wrap()
            .push(Box::new(Text::new("lead")))
            .push(Box::new(Text::new("trail")))
    }
}
