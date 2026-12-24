//! A dock item can be laid out after the frame flying into it. Publish the
//! measured bounds during layout and resolve it at paint, within one tree.
use std::cell::RefCell;
use std::rc::{Rc, Weak};
use taffy::TaffyTree;
use vello::kurbo::{Point, Rect};

struct Target {
    name: String,
    layout: std::cell::Cell<Option<(*const TaffyTree<()>, Rect)>>,
}

thread_local! {
    static TARGETS: RefCell<Vec<Weak<Target>>> = const { RefCell::new(Vec::new()) };
}

/// A live destination owned by a single dock item.
pub struct Destination(Rc<Target>);

impl Destination {
    #[must_use]
    pub fn new(name: String) -> Self {
        let target = Rc::new(Target {
            name,
            layout: Default::default(),
        });
        TARGETS.with_borrow_mut(|items| items.push(Rc::downgrade(&target)));
        Self(target)
    }

    pub fn place(&self, tree: &TaffyTree<()>, centre: Point) {
        self.place_bounds(tree, Rect::from_points(centre, centre));
    }

    /// Publish the picture's bounds, excluding the overlaid app badge.
    pub fn place_bounds(&self, tree: &TaffyTree<()>, bounds: Rect) {
        self.0.layout.set(Some((std::ptr::from_ref(tree), bounds)));
    }

    #[must_use]
    pub fn name(&self) -> &str {
        &self.0.name
    }
}

impl Drop for Destination {
    fn drop(&mut self) {
        let _ = TARGETS.try_with(|items| {
            items
                .borrow_mut()
                .retain(|item| !std::ptr::eq(item.as_ptr(), Rc::as_ptr(&self.0)))
        });
    }
}

/// The tree address is only an identity for comparing layouts. Never dereferenced.
#[derive(Default)]
pub struct Flight {
    name: Option<String>,
    tree: Option<*const TaffyTree<()>>,
}

impl Flight {
    #[must_use]
    pub fn new(name: Option<String>) -> Self {
        Self { name, tree: None }
    }

    /// A stable destination on this layout tree, for motion across a rebuild.
    #[must_use]
    pub fn motion_key(&self) -> Option<String> {
        let name = self.name.as_deref().filter(|name| !name.is_empty())?;
        Some(format!("{:p}/{name}", self.tree?))
    }

    pub fn bind(&mut self, name: Option<String>) {
        self.name = name;
    }

    pub fn layout(&mut self, tree: &TaffyTree<()>) {
        self.tree = Some(std::ptr::from_ref(tree));
    }

    #[must_use]
    pub fn centre(&self) -> Option<Point> {
        self.bounds().map(|rect| rect.center())
    }

    /// The live landing area, or a zero-sized point for an unsized control.
    #[must_use]
    pub fn bounds(&self) -> Option<Rect> {
        let name = self.name.as_ref()?;
        let tree = self.tree?;
        TARGETS.with_borrow(|items| {
            items.iter().filter_map(Weak::upgrade).find_map(|item| {
                let (owner, bounds) = item.layout.get()?;
                (owner == tree && &item.name == name).then_some(bounds)
            })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_flight_tracks_its_live_item_only_on_its_own_desktop() {
        let first = TaffyTree::new();
        let second = TaffyTree::new();
        let mut flight = Flight::new(Some("writer".into()));
        flight.layout(&first);
        let other = Destination::new("writer".into());
        other.place(&second, Point::ZERO);
        let files = Destination::new("files".into());
        files.place(&first, Point::ZERO);
        assert_eq!(flight.centre(), None);
        let writer = Destination::new("writer".into());
        for at in [Point::new(745., 764.), Point::new(32., 530.)] {
            writer.place(&first, at);
            assert_eq!(flight.centre(), Some(at));
        }
        drop(writer);
        assert_eq!(flight.centre(), None);
    }
}
