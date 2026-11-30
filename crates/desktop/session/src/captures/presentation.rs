//! Whether the studio's layer is up: what the session opens and takes down, and
//! what the bar reads to animate its arrival and its leaving.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// Where the studio's bar is in its life.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Phase {
    /// Not on screen.
    #[default]
    Closed,
    /// On screen and taking input.
    Open,
    /// On its way out: still drawn, taking no input.
    Leaving,
}

/// The studio's presentation, as the session keeps it and the bar reads it.
#[derive(Clone, Default)]
pub struct Presentation(Rc<Inner>);

#[derive(Default)]
struct Inner {
    phase: Cell<Phase>,
    /// When the session last put the bar up: a key pressed before then is not an
    /// answer to it.
    opened_at: Cell<Option<tilo_process_services::time::Instant>>,
    /// How many times the session opened the bar: the bar shows each opening
    /// afresh.
    openings: Cell<u64>,
    /// The rectangle of the display the bar stands over, when the session named
    /// one: the one the person works on.
    place: Cell<Option<(i32, i32, i32, i32)>>,
    /// How much room the shell's dock takes at the foot of the display, in logical pixels, as the
    /// session measured it: the bar stands above it rather than over it.
    foot: Cell<i32>,
    /// What says the layer owes a frame: set when the bar is put up or taken
    /// down, so a studio nobody sees costs the loop nothing.
    dirty: RefCell<Option<Rc<Cell<bool>>>>,
}

impl Presentation {
    /// The bar put up or taken down wakes the layer through `dirty`.
    pub fn marked(&self, dirty: Rc<Cell<bool>>) {
        *self.0.dirty.borrow_mut() = Some(dirty);
    }

    fn changed(&self) {
        if let Some(dirty) = self.0.dirty.borrow().as_ref() {
            dirty.set(true);
        }
    }

    /// The session puts the bar up.
    pub fn open(&self, _by_keyboard: bool) {
        self.0.phase.set(Phase::Open);
        self.0
            .opened_at
            .set(Some(tilo_process_services::time::now()));
        self.0.openings.set(self.0.openings.get().wrapping_add(1));
        self.changed();
    }

    /// The session takes the bar down. `true` when it was up.
    pub fn close(&self) -> bool {
        let open = self.is_open();
        if open {
            self.0.phase.set(Phase::Leaving);
            self.changed();
        }
        open
    }

    pub fn phase(&self) -> Phase {
        self.0.phase.get()
    }

    /// Up and taking input.
    pub fn is_open(&self) -> bool {
        self.phase() == Phase::Open
    }

    /// Up or on its way out: something of it is drawn.
    pub fn is_drawn(&self) -> bool {
        self.phase() != Phase::Closed
    }

    /// Which opening the bar shows now.
    pub fn openings(&self) -> u64 {
        self.0.openings.get()
    }

    /// When the session last put the bar up: a key whose press began before
    /// then is not the person answering it. `None` while it was never up.
    pub fn opened_at(&self) -> Option<tilo_process_services::time::Instant> {
        self.0.opened_at.get()
    }

    /// The session puts the bar over `place` (`None`: over every display).
    pub fn place_at(&self, place: Option<(i32, i32, i32, i32)>) {
        self.0.place.set(place);
    }

    /// Where the session wants the bar now: a rectangle of the display, or
    /// `None` for wherever its layer covers.
    pub fn place(&self) -> Option<(i32, i32, i32, i32)> {
        self.0.place.get()
    }

    /// The room the shell's dock takes at the foot of the display, as the session measured it: the
    /// bar stands above it. Zero where the shell has none.
    pub fn foot(&self) -> i32 {
        self.0.foot.get()
    }

    /// Tell the studio how much room the shell's dock takes at the foot of the display.
    pub fn set_foot(&self, foot: i32) {
        if self.0.foot.replace(foot) != foot {
            self.changed();
        }
    }

    /// The bar dismissed itself (Escape, a press outside it, a choice). Its
    /// layer animates it out and calls [`Self::gone`] once nothing of it is
    /// drawn.
    pub fn dismissed(&self) {
        if self.is_open() {
            self.0.phase.set(Phase::Leaving);
            self.changed();
        }
    }

    /// Nothing of the bar is drawn any more.
    pub fn gone(&self) {
        if self.phase() != Phase::Closed {
            self.0.phase.set(Phase::Closed);
            self.changed();
        }
    }
}

impl std::fmt::Debug for Presentation {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Presentation")
            .field("phase", &self.phase())
            .field("openings", &self.openings())
            .finish_non_exhaustive()
    }
}
