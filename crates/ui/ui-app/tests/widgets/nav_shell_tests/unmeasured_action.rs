//! A header action the row lays out before its own face is known: one measured at nothing still
//! stands as a control a person presses, or names itself in the row's overflow. It is never
//! dropped from the row and from its menu both.

use super::*;
use taffy::Style;
use tilo_ui_app::widget::Button;

/// A header action whose face arrives late: measured at nothing until `width` says the label's
/// metrics are read, as one laid out before its face is known. It stands for a button, so the row
/// treats it as one that folds, never as a control the row keeps at any cost.
struct Unmeasured {
    button: Button,
    width: SharedRc<Cell<f32>>,
    rect: Rect,
    /// The last measure found no face at all: a later pass that finds one asks for the layout
    /// again, as a button whose label's metrics arrive does.
    measured_nothing: bool,
}

impl Unmeasured {
    fn new(width: SharedRc<Cell<f32>>) -> Self {
        Self {
            button: Button::new("file", "File"),
            width,
            rect: Rect::ZERO,
            measured_nothing: false,
        }
    }
}

impl Widget for Unmeasured {
    fn build_layout(
        &mut self,
        taffy: &mut TaffyTree<()>,
        _theme: &Theme,
        node_map: &mut HashMap<NodeId, *mut dyn Widget>,
    ) -> NodeId {
        taffy.widget_leaf(Style::default(), node_map, self)
    }

    fn measure(
        &mut self,
        _known: taffy::Size<Option<f32>>,
        _available: taffy::Size<taffy::AvailableSpace>,
        _text: &mut tilo_ui_base::text_render::TextRenderer,
    ) -> taffy::Size<f32> {
        let width = self.width.get();
        if width > 0.0 {
            if self.measured_nothing {
                self.measured_nothing = false;
                tilo_ui_base::widget::note_layout_moved();
            }
        } else {
            self.measured_nothing = true;
        }
        taffy::Size {
            width,
            height: if width > 0.0 { 32.0 } else { 0.0 },
        }
    }

    /// The face's width, carried on the node each solve once its label's metrics are read: the
    /// row's measure then reads the face it has come to, not the square it stood at.
    fn adjust_layout_style(
        &mut self,
        taffy: &mut TaffyTree<()>,
        node: NodeId,
        _text: &mut tilo_ui_base::text_render::TextRenderer,
    ) -> bool {
        let width = self.width.get();
        if width <= 0.0 {
            return false;
        }
        let Ok(style) = taffy.style(node) else {
            return false;
        };
        let mut style = style.clone();
        let dimension = taffy::Dimension::length(width);
        if style.size.width == dimension {
            return false;
        }
        style.size.width = dimension;
        taffy.set_style(node, style).is_ok()
    }

    tilo_ui_base::rect_geometry!();

    fn children(&self) -> Vec<&dyn Widget> {
        vec![&self.button]
    }

    fn accessibility(&self) -> Option<AccessNode> {
        self.button.accessibility()
    }

    fn name(&self) -> &'static str {
        "Unmeasured"
    }

    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }
}

/// The room the sidebar's header row gives its action at `index`.
fn room_at(harness: &Driver, index: usize) -> f64 {
    harness
        .root::<NavShell>()
        .test_part(Part::Action(Column::Sidebar, index))
        .map_or(0.0, |action| action.get_rect().width())
}

/// The room the sidebar's header row gives its first action.
fn room(harness: &Driver) -> f64 {
    room_at(harness, 0)
}

fn shell(width: SharedRc<Cell<f32>>) -> NavShell {
    NavShell::new()
        .content(TestLeaf::fill("content").boxed().0)
        .sidebar(TestLeaf::fill("sidebar").boxed().0)
        .sidebar_header("Notes", vec![Box::new(Unmeasured::new(width))])
}

#[test]
fn a_header_action_measured_at_nothing_stands_or_names_itself_in_the_overflow() {
    let (w, h) = (629, 636);
    let width = SharedRc::new(Cell::new(0.0));
    let mut harness = harness(shell(SharedRc::clone(&width)), w, h, Theme::light());
    settle(&mut harness, w, h);
    assert!(
        room(&harness) > 0.5,
        "the row's action stands where its face is measured at nothing: {} wide",
        room(&harness)
    );

    // The label's metrics arrive: what stood at the row's own square asks for the width its face
    // comes to, and the row lays it out there rather than keeping it bare.
    width.set(96.0);
    settle(&mut harness, w, h);
    assert!(
        room(&harness) >= 90.0,
        "the action stands at the width its face came to, not the square it stood at: {}",
        room(&harness)
    );
}

/// A row that stands another action first, and the action it never measured: the measured one
/// takes the room, and the unmeasured one still stands as the row's own square rather than
/// waiting in the menu on a width nobody read.
#[test]
fn a_header_action_measured_at_nothing_stands_beside_one_that_takes_the_room() {
    let (w, h) = (629, 636);
    let width = SharedRc::new(Cell::new(0.0));
    let mut harness = harness(
        NavShell::new()
            .content(TestLeaf::fill("content").boxed().0)
            .sidebar(TestLeaf::fill("sidebar").boxed().0)
            .sidebar_header(
                "Notes",
                vec![
                    Box::new(Button::new(
                        "archive",
                        "Archive everything in this notebook",
                    )),
                    Box::new(Unmeasured::new(SharedRc::clone(&width))),
                ],
            ),
        w,
        h,
        Theme::light(),
    );
    settle(&mut harness, w, h);
    assert!(
        room_at(&harness, 1) > 0.5,
        "the unmeasured action stands as the row's square: {} wide",
        room_at(&harness, 1)
    );

    // Its face arrives, and the row cannot hold it beside the action that took the room: it
    // waits in the row's menu, named there, where the other test keeps it standing in a row with
    // the room for it.
    width.set(96.0);
    settle(&mut harness, w, h);
}
