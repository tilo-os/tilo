//! The resource state views read, kept current as the document changes.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use tilo_resource::{Demand, Doc, ModelError, Reader, Resource};

/// A shared handle to the current state of one resource.
///
/// The framework brings the state up to date when the document's heads move
/// — a local action, a member's edit, an undo — reading only what the
/// change touched ([`Resource::refresh`]), and bumps the revision so bound
/// widgets refresh. Views never write it: edits are actions.
///
/// A view of a large resource says what it shows with
/// [`demand`](Self::demand), and only that is read
/// ([`Resource::load`]).
pub struct Live<R: Resource> {
    inner: Rc<RefCell<Reader<R>>>,
    /// What the reader holds — its revision and its loads — as a generation
    /// that moves whenever either does. It belongs to no scope
    /// ([`tilo_ui_base::component_inputs::Shared`]), so a component's pass that
    /// read the state follows it and runs again when the framework reads more
    /// of the document, instead of resting on a state it no longer shows.
    generation: tilo_ui_base::component_inputs::Shared,
    /// The revision and loads `generation` last stood for.
    held: Cell<(u64, u64)>,
}

impl<R: Resource> Clone for Live<R> {
    fn clone(&self) -> Self {
        Self {
            inner: Rc::clone(&self.inner),
            generation: self.generation.clone(),
            held: Cell::new(self.held.get()),
        }
    }
}

impl<R: Resource> Live<R> {
    pub(crate) fn new(reader: Reader<R>) -> Self {
        let held = (reader.revision(), reader.loads());
        Self {
            inner: Rc::new(RefCell::new(reader)),
            generation: tilo_ui_base::component_inputs::Shared::new(0),
            held: Cell::new(held),
        }
    }

    /// Note what the reader holds now: a view that read the state follows
    /// this, so its pass takes up what the framework read after it.
    #[inline(never)]
    fn note_held(&self) {
        let held = {
            let reader = self.inner.borrow();
            (reader.revision(), reader.loads())
        };
        if self.held.get() != held {
            self.held.set(held);
            self.generation.moved();
        }
    }

    /// Follow the state this reads: the component's pass runs again when the
    /// framework reads more of it ([`Self::note_held`]).
    fn followed(&self) {
        let _ = self.generation.read();
    }

    /// The current state. Cheap: shares the materialised value.
    ///
    /// Keep it only as long as a frame needs it. A state still shared when
    /// the document next changes cannot be updated in place, so the
    /// framework reads the whole resource again instead; read through
    /// [`with`](Self::with) or call this again when you need it.
    pub fn get(&self) -> Rc<R::State> {
        self.followed();
        Rc::clone(self.inner.borrow().state())
    }

    /// The current state, when the document reads as the resource: `None`
    /// while it does not, so a caller publishing what the state says never
    /// reports the last state that read as if it were what the document
    /// holds.
    pub fn get_checked(&self) -> Option<Rc<R::State>> {
        self.followed();
        let inner = self.inner.borrow();
        inner
            .unreadable()
            .is_none()
            .then(|| Rc::clone(inner.state()))
    }

    /// Read the current state.
    pub fn with<T>(&self, read: impl FnOnce(&R::State) -> T) -> T {
        self.followed();
        read(self.inner.borrow().state())
    }

    /// Why the document stopped reading as the resource, if it did: the
    /// state is then the last one that read, and views show this instead.
    pub fn unreadable(&self) -> Option<tilo_resource::Unreadable> {
        self.followed();
        self.inner.borrow().unreadable().cloned()
    }

    /// Increases whenever what the state says changes. A view reading
    /// more of the same document ([`Self::demand`]) is no new revision.
    pub fn revision(&self) -> u64 {
        self.followed();
        self.inner.borrow().revision()
    }

    /// Increases whenever a demand read parts of the document the state did
    /// not hold yet: what a view of a large resource holds moved, not what
    /// the resource says.
    pub fn loads(&self) -> u64 {
        self.followed();
        self.inner.borrow().loads()
    }

    /// The state, when it changed or read more since `seen` (a window's
    /// record of what it last showed, `None` before the first time), which
    /// it updates: what a window built over a view shows of the document it
    /// follows.
    pub fn changed_since(&self, seen: &mut Option<(u64, u64)>) -> Option<Rc<R::State>> {
        let held = (self.revision(), self.loads());
        if *seen == Some(held) {
            return None;
        }
        *seen = Some(held);
        Some(self.get())
    }

    /// Whether the state is `doc` as it stands: no change arrived since the
    /// framework last synced it.
    pub fn follows(&self, doc: &Doc) -> bool {
        self.inner.borrow().follows(doc)
    }

    /// Whether `doc` moved on from the document the state was last synced
    /// with, rather than being another one (a past version, an empty host
    /// document).
    pub fn leads_to(&self, doc: &Doc) -> bool {
        self.inner.borrow().leads_to(doc)
    }

    /// Show the parts of a large resource `demand` names, reading those not
    /// read yet from `doc` — the document the view was synced with, which in
    /// History mode is the past version on screen. Returns whether the state
    /// read more ([`Self::loads`]). What the resource says is unchanged, so
    /// this is no revision and no change to follow.
    #[inline(never)]
    pub fn demand(&self, doc: &Doc, demand: Demand) -> Result<bool, ModelError>
    where
        R::State: Clone,
    {
        let read = self.inner.borrow_mut().demand(doc, demand);
        self.note_held();
        read
    }

    /// Ask everything bound to the state to take it again, unchanged. After
    /// an edit was refused or is waiting for confirmation, a surface that
    /// previewed it optimistically is re-presented the stored state.
    pub(crate) fn represent(&self) {
        self.inner.borrow_mut().represent();
        self.note_held();
    }

    /// What views currently demand.
    pub fn current_demand(&self) -> Demand {
        self.inner.borrow().current_demand().clone()
    }

    /// Apply what changed in `doc` since the last sync, reading only what
    /// changed. The framework does this before every frame; a surface calls
    /// it after an immediate edit ([`Dispatcher::apply_now`](super::Dispatcher::apply_now))
    /// to read its own result within the same event. Returns whether the
    /// state changed.
    #[inline(never)]
    pub fn sync(&self, doc: &Doc) -> Result<bool, ModelError> {
        let _profile = tilo_resource::profiling::Phase::start("framework.live_sync");
        let mut reader = self.inner.borrow_mut();
        let moved = reader.sync(doc)?;
        drop(reader);
        self.note_held();
        Ok(moved)
    }

    /// Read the state whole from `doc`, whatever the last sync said, so a
    /// change this reader cannot apply whole is noticed and reported: for a
    /// resource kept small enough to read that way, which nothing else
    /// would find out about. Returns whether the state changed.
    pub fn reread(&self, doc: &Doc) -> Result<bool, ModelError> {
        let mut reader = self.inner.borrow_mut();
        let moved = reader.reread_whole(doc)?;
        drop(reader);
        self.note_held();
        Ok(moved)
    }
}
