//! Content above a bar docked at the foot of its column, as a described component.

use tilo_ui::widget::arrange::{Distribute, Fit, Page, Part, Sizing, Stack};
use tilo_ui_base::widget::Length;
use tilo_ui_base::{component::Component, component::Described, component::PartViews};
use tilo_ui_base::{widget::Decorator, widget::Element, widget::Widget};

/// Content that fills its column above a bar that stays at the column's foot: a
/// conversation above its composer.
#[derive(Component, Default)]
#[component(name = "Docked", role = "Group")]
pub struct DockedProps {
    /// Centre short content and its bar together, as for a conversation before the first message.
    pub centre: bool,
    /// What fills the column; it scrolls itself.
    #[component(part(default))]
    pub content: Option<Element>,
    /// The bar at the foot, as tall as it needs.
    #[component(part)]
    pub foot: Option<Element>,
}

/// [`DockedProps`] built: a stack filling its column, the content taking the height the foot
/// leaves.
pub struct Docked {
    stack: Stack,
    /// The part a host is changing: its place in the stack.
    editing: usize,
}

fn content_fit(centre: bool) -> Fit {
    if centre {
        // Let the introduction yield to a growing draft on a short screen.
        Fit::hug().height(Sizing::hug().min(Length::Dp(0.0)))
    } else {
        Fit::fill(1.0)
    }
}

fn part(element: Element, fit: Fit) -> Part {
    let mut part = Part::new(element);
    part.fit = fit;
    part
}

/// The readable column `node` holds its content in, at any depth: a page bounds what it
/// holds to a measure, and a list that reads its rows at one keeps it too.
#[derive(Clone, Copy, Default)]
struct Column {
    measure: Option<Length>,
    fixed_gutter: bool,
}

fn column_of(node: &dyn Widget) -> Option<Column> {
    let measure = node.readable_column();
    if node.name() == "Page" {
        return Some(Column {
            measure,
            fixed_gutter: true,
        });
    }
    measure
        .map(|_| Column {
            measure,
            fixed_gutter: false,
        })
        .or_else(|| node.children().into_iter().find_map(column_of))
}

fn bar(foot: Element, column: Column) -> Part {
    let mut page = Page::full();
    page.set_foot_column(column.measure, column.fixed_gutter);
    part(Box::new(page.push_part(Part::new(foot))), Fit::hug())
}

impl Described for Docked {
    type Props = DockedProps;

    fn from_props(_key: &str, props: DockedProps) -> Self {
        let DockedProps {
            centre,
            content,
            foot,
        } = props;
        let empty = || {
            Box::new(tilo_ui_base::widget::Spacer::token(
                tilo_ui_base::tokens::SpacingStep::S0,
            )) as Element
        };
        let content = content.unwrap_or_else(empty);
        // The bar stands in the column the content is read at: what follows those words in their
        // own column rather than across the window.
        let column = column_of(content.as_ref()).unwrap_or_default();
        let mut stack = Stack::stack()
            .fill_width()
            .fill_height()
            .distribute(Distribute::Center)
            .push_part(part(content, content_fit(centre)));
        // A dock with nothing at its foot draws no bar: an empty page would paint its band over
        // the content for no words at all.
        if let Some(foot) = foot {
            stack = stack.push_part(bar(foot, column));
        }
        Self { stack, editing: 0 }
    }

    fn set_props(&mut self, props: DockedProps) -> bool {
        let fit = content_fit(props.centre);
        if self.stack.part(0).is_some_and(|part| part.fit != fit) {
            // The same input keeps focus while its bar moves to the foot.
            self.stack.note_change();
            self.stack.set_placement(0, fit, 1, None);
        }
        true
    }

    fn part_views(&mut self, part: &str) -> Option<&mut dyn PartViews> {
        self.editing = match part {
            "content" => 0,
            "foot" => 1,
            _ => return None,
        };
        Some(self)
    }
}

/// The view of the part being changed: the content, or the foot.
impl PartViews for Docked {
    fn len(&self) -> usize {
        1
    }

    fn view_mut(&mut self, index: usize) -> Option<&mut Element> {
        if index != 0 {
            return None;
        }
        if self.editing == 0 {
            self.stack.child_mut(0)
        } else {
            self.foot_page()?.child_mut(0)
        }
    }

    fn insert(&mut self, _index: usize, view: Element) {
        self.put(view);
    }

    fn remove(&mut self, _index: usize) {
        if self.editing == 0 {
            self.put(Box::new(tilo_ui_base::widget::Spacer::token(
                tilo_ui_base::tokens::SpacingStep::S0,
            )));
        } else {
            // Nothing stands at the foot: the bar goes with what it held.
            self.stack.remove(1);
        }
    }

    fn move_view(&mut self, _from: usize, _to: usize) {}

    fn replace(&mut self, _index: usize, view: Element) {
        self.put(view);
    }
}

impl Decorator for Docked {
    type Inner = Stack;

    fn inner(&self) -> &Stack {
        &self.stack
    }

    fn inner_mut(&mut self) -> &mut Stack {
        &mut self.stack
    }

    fn name(&self) -> &'static str {
        "Docked"
    }

    /// A column adds no structure of its own: what changes is what it holds, and a change
    /// it can carry out in place (a list mounting the rows a scroll brought near) stays
    /// described, so the window keeps its tree.
    fn take_structure_change(&mut self) -> tilo_ui_base::widget::StructureChange {
        self.stack.take_structure_change()
    }
}

impl Docked {
    /// The page the foot stands in.
    fn foot_page(&mut self) -> Option<&mut Page> {
        self.stack
            .child_mut(1)?
            .as_any_mut()?
            .downcast_mut::<Page>()
    }

    /// Put `view` in the part being changed.
    fn put(&mut self, view: Element) {
        if self.editing == 0 {
            let _ = self.stack.replace(0, view);
            // The content is what says the column: a bar that adds to it stands where it is read,
            // whether the content came with the column or the host put it in after it was built.
            let column = self.column();
            if let Some(page) = self.foot_page() {
                page.set_foot_column(column.measure, column.fixed_gutter);
            }
        } else if let Some(page) = self.foot_page() {
            let _ = page.replace(0, view);
        } else {
            // The dock stood with nothing at its foot and is given something: the bar stands at
            // the column's foot, where the content is read.
            let column = self.column();
            let bar = bar(view, column);
            let stack = std::mem::replace(&mut self.stack, Stack::stack());
            self.stack = stack.push_part(bar);
        }
    }

    /// The content, to read it.
    #[must_use]
    pub fn content(&self) -> Option<&dyn Widget> {
        self.stack.children().into_iter().next()
    }

    /// The column the content is read in, as it stands now.
    #[must_use]
    fn column(&self) -> Column {
        self.content().and_then(column_of).unwrap_or_default()
    }
}
