//! The handle table.
//!
//! Guest code names structured values by `i32` handles. Each invocation of guest code runs in
//! a [`Frame`] with its own table; a handle encodes the serial of its frame, so a number from
//! another invocation (or another module's invocation) is refused instead of aliasing a
//! value. Frames die with the call; only values the host moves into the retained table
//! (action references kept by a view tree) outlive it. A resource or action reference records
//! the module whose code made it, and keeps that author when it is passed to other code: that
//! is the authorship chain the authority decides on.

use std::collections::{HashMap, HashSet};

use crate::ids::{Actor, ModuleHash, RunId};
use crate::run::{Clock, Journal, JournalEntry};
use crate::space::Space;
use crate::store::Txn;
use crate::value::{ActionRef, ResourceRef, Value, same_value};
use crate::view::NodeBuild;
use crate::view_state::StateKey;

/// Bits of a handle that index the frame's table.
const INDEX_RANGE: u32 = 0x10_0000;
/// Frame serials wrap at this many.
const SERIAL_RANGE: u32 = 0x800;

/// A value the host keeps beyond one invocation.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Retained(pub u64);

pub struct ActionState {
    pub txn: Txn,
    pub action: String,
    /// The first resource passed in; the home of the effects the action declares.
    pub primary: Option<ResourceRef>,
    /// The actor the runtime authenticated for this invocation: what `invoker` reads.
    pub invoker: Actor,
    /// The actions the action suggested (`suggest act(args)`), asked once it has committed: the
    /// call that asks a person is its own, never part of this action's transaction.
    pub suggestions: Vec<(Actor, ActionRef)>,
    /// Blocks to evaluate once the action has committed (`run_block`).
    pub queued: Vec<QueuedBlock>,
    /// Set for a scenario's action, the only one that may act as a named person.
    pub scenario: bool,
    /// The invocations a scenario runs in (`invoke(act(args), by: mia, at: time, from: r)`),
    /// innermost last: `invoker` and `now` read the last one, or the invocation's own actor
    /// and time when it names none.
    pub invocations: Vec<Invocation>,
    /// What the change records about its cause; a scenario commits each invocation under it, as
    /// the person and at the time it names.
    pub note: Box<crate::store::ChangeNote>,
    /// The resources the transaction changed, as [`ResourceRef::id_string`] writes them.
    pub touched: std::collections::BTreeSet<String>,
    /// The run this action is: its journal, where a call to another action leaves it. An action
    /// that calls nothing completes in one attempt and commits one change.
    pub run: Box<RunState>,
}

/// One invocation a scenario runs: who acts, when, and the resource what it makes was made
/// from, each where the scenario names one.
#[derive(Clone, Debug)]
pub struct Invocation {
    pub who: Actor,
    pub at: Option<String>,
    pub from: Option<ResourceRef>,
}

/// A block an action asked the host to run after it commits.
pub struct QueuedBlock {
    /// The resource whose `invocation` field records the outcome.
    pub part: ResourceRef,
    pub field: String,
    pub source: String,
}

/// The run the code now executing is part of: an action's, or an agent program's. Its journal
/// is what a suspension and the resumption that follows replay, and where the reads of a run
/// that may suspend are recorded. Its id is the run's identity: what its outside effects are
/// keyed by, the same on every replica that runs the invocation.
pub struct RunState {
    pub run: RunId,
    pub journal: Journal,
    pub cursor: usize,
    pub invoker: Actor,
    /// The clock and the person's zone, read once per run: a run resumed tomorrow reads the
    /// moment it started ([`JournalEntry::Clock`]).
    pub clock: Option<Clock>,
    /// Whether the code may invoke another action, and so may suspend and be run again: only
    /// then are its reads journaled. An action that calls nothing reads what it likes and
    /// commits one change.
    pub journaled: bool,
}

impl RunState {
    /// The entry the run recorded for the read it is making now, when it made it before: a
    /// replay's answer.
    pub fn next_entry(&mut self) -> Option<JournalEntry> {
        let entry = self.journal.entries.get(self.cursor)?.clone();
        self.cursor = self.cursor.saturating_add(1);
        Some(entry)
    }

    /// Records an entry for the run to replay.
    pub fn push(&mut self, entry: JournalEntry) {
        self.journal.entries.push(entry);
        self.cursor = self.cursor.saturating_add(1);
    }

    /// Whether the code now running is answered from the journal: the run is where it already
    /// was, and what it asks of the world has happened before.
    pub fn replaying(&self) -> bool {
        self.journaled && self.journal.entries.get(self.cursor).is_some()
    }

    /// The key the outside effect being queued now is held under: the run's identity and how
    /// many effects it queued before it, so that a device running the same invocation queues each
    /// effect under the same key as the device that ran it first, and the record holds one. A
    /// notice a run writes is the record of its key ([`crate::notify`]).
    pub fn next_effect_key(&mut self) -> String {
        let ordinal = self.journal.effects;
        self.journal.effects = ordinal.saturating_add(1);
        format!("{}:{ordinal}", self.run)
    }
}

#[allow(
    clippy::struct_excessive_bools,
    reason = "each bool is an independent fact of the run: its row's document, its row's menu, what it read"
)]
pub struct ViewState {
    /// The package declaring this view's bindings. A written view's frame names its
    /// author for action permissions, while the compiled module owns the declarations.
    pub declarations: ModuleHash,
    /// The space this run of the view was offered.
    pub space: Space,
    /// Whether the row this run of the view is for stands open into its document: a slot that
    /// holds the document is built only then.
    pub open: bool,
    /// Whether the menu of an item a row shows is built in this run: it is, but in a row of a list
    /// whose host has not asked for it, which says only that the item offers one.
    pub menu: bool,
    /// The window the view runs in: what its `state` is kept under.
    pub window: String,
    /// The person looking: whose `state` the view reads.
    pub viewer: Actor,
    /// Every view state slot read, with its generation at the time.
    pub state_reads: Vec<(StateKey, u64)>,
    /// The value each slot read had, its default included while it was never set.
    pub state_seen: Vec<(StateKey, Value)>,
    /// Every `space` field read, with the value it had.
    pub space_reads: Vec<(String, f64)>,
    /// Whether it showed anything only the window knows: what it calls a member
    /// (`who.name()`), a day or a time of day in the person's formats, a word in the language
    /// their window speaks. A boundary runs again when the person's environment changes, and no
    /// other does.
    pub person_reads: bool,
    /// Every `(resource, field)` read (the resource as `ResourceRef::id_string`), the view's
    /// dependencies.
    pub reads: Vec<(String, String)>,
    /// Whether this run decides what an action shows or may do on a resource — a requirement, an
    /// `applies` condition or a presentation — rather than drawing one: what it reads is kept as
    /// an answer another turn reads again ([`crate::runtime::Reading`]), so a collection it
    /// filters is the field it reads, which no item's own read names.
    pub decides: bool,
    /// Whether the run decides a requirement for the program this device's daemon launched for
    /// the person who holds the action's app's connection, as its host verified: what
    /// `invoker.holds_connection()` reads while the requirement runs before the action does.
    pub holds_connection: bool,
    /// When the time it read (`today` in a query or a filter) next reads differently, in
    /// seconds since 1970 (UTC): it runs again then. `None` when it read no time.
    pub changes_at: Option<i64>,
    /// What the view saw of the collections it read item by item.
    pub(crate) colls: Vec<crate::colls::CollSeen>,
    /// Fully walked collections from this boundary's preceding render.
    pub(crate) walked: Vec<crate::colls::Walked>,
    /// The listings of those collections, read once per run.
    pub(crate) listings: Vec<crate::colls::ViewListing>,
    /// Where the person looking is in a document this run draws, as the view declared it with
    /// `presence`: the resource, and the point and what they selected, in the document's own
    /// units. The host says it of the person after the view is drawn.
    pub declared_spot: Option<(crate::value::ResourceRef, [f64; 6])>,
    pub nodes: Vec<NodeBuild>,
}

impl ViewState {
    /// A run of a view `viewer` looks at, offered no space yet.
    #[must_use]
    pub fn of(viewer: Actor, declarations: ModuleHash) -> Self {
        Self {
            declarations,
            space: Space::default(),
            open: false,
            menu: true,
            window: String::new(),
            viewer,
            state_reads: Vec::new(),
            state_seen: Vec::new(),
            space_reads: Vec::new(),
            person_reads: false,
            reads: Vec::new(),
            decides: false,
            holds_connection: false,
            changes_at: None,
            colls: Vec::new(),
            walked: Vec::new(),
            listings: Vec::new(),
            declared_spot: None,
            nodes: Vec::new(),
        }
    }

    /// Note that this run showed something only the window knows: a member's name, a day or
    /// a time of day in the person's formats, a word in the language their window speaks.
    pub(crate) fn read_person(&mut self) {
        self.person_reads = true;
    }
}

pub enum FrameKind {
    Pure,
    Action(ActionState),
    /// An agent's program: a run whose changes are all made through the host's invoker, so it
    /// opens no transaction of its own.
    Program(Box<RunState>),
    View(ViewState),
    /// The frame of a call into another package's `fn`: it runs as that package's own code, so
    /// what it creates is authored there, and what it reads is what the view that called it
    /// showed.
    Call,
}

pub struct Frame {
    serial: u32,
    vals: Vec<Value>,
    /// First positions for repeated membership checks in a large list of IDs.
    /// The first lookup scans normally. Only a second lookup builds the index.
    text_positions: HashMap<i32, Option<HashMap<String, usize>>>,
    /// The module whose code runs in this frame: the author of what it creates.
    pub module: ModuleHash,
    pub kind: FrameKind,
    /// The handles holding a record value this frame's action was handed, rather than a
    /// resource it names: what it reads, and what a change to fails there ([`Frames::hand`]).
    handed: HashSet<i32>,
}

#[derive(Default)]
pub struct Frames {
    stack: Vec<Frame>,
    next_serial: u32,
    retained: HashMap<u64, Value>,
    next_retained: u64,
    /// The time `now` reads in the running invocation: read from the clock at its first use
    /// and kept until the outermost frame returns, so one invocation sees one time.
    pub now: Option<String>,
}

impl Frames {
    pub fn push(&mut self, module: ModuleHash, kind: FrameKind) {
        self.next_serial = self.next_serial.wrapping_add(1);
        self.stack.push(Frame {
            serial: self.next_serial.checked_rem(SERIAL_RANGE).unwrap_or(0),
            vals: Vec::new(),
            text_positions: HashMap::new(),
            module,
            kind,
            handed: HashSet::new(),
        });
    }

    pub fn pop(&mut self) -> Option<Frame> {
        let frame = self.stack.pop();
        if self.stack.is_empty() {
            self.now = None;
        }
        frame
    }

    ///
    /// # Errors
    ///
    /// A message when no guest frame is running.
    pub fn top(&self) -> Result<&Frame, String> {
        self.stack
            .last()
            .ok_or_else(|| "import called with no guest frame".to_owned())
    }

    ///
    /// # Errors
    ///
    /// A message when no guest frame is running.
    pub fn top_mut(&mut self) -> Result<&mut Frame, String> {
        self.stack
            .last_mut()
            .ok_or_else(|| "import called with no guest frame".to_owned())
    }

    /// Put a value in the current frame and return its handle.
    pub fn alloc(&mut self, v: Value) -> Result<i32, String> {
        let frame = self.top_mut()?;
        let index = u32::try_from(frame.vals.len())
            .ok()
            .and_then(|n| n.checked_add(1))
            .filter(|n| *n < INDEX_RANGE)
            .ok_or_else(|| "handle table full: too many values in one invocation".to_owned())?;
        frame.vals.push(v);
        let handle = frame.serial.wrapping_mul(INDEX_RANGE).wrapping_add(index);
        i32::try_from(handle).map_err(|_| "handle out of range".to_owned())
    }

    /// Mark `h` as holding a record value the frame's action was handed: one the action reads,
    /// whose change is refused rather than written to a copy the frame drops.
    ///
    /// # Errors
    ///
    /// A message when no guest frame is running.
    pub fn hand(&mut self, h: i32) -> Result<(), String> {
        self.top_mut()?.handed.insert(h);
        Ok(())
    }

    /// Whether `h` holds a record value the frame's action was handed.
    pub fn handed(&self, h: i32) -> bool {
        self.slot(h)
            .is_ok_and(|(frame, _)| frame.handed.contains(&h))
    }

    fn slot(&self, h: i32) -> Result<(&Frame, usize), String> {
        let frame = self.top()?;
        let raw = u32::try_from(h).map_err(|_| format!("invalid handle {h}"))?;
        let serial = raw.checked_div(INDEX_RANGE).unwrap_or(0);
        let index = raw.checked_rem(INDEX_RANGE).unwrap_or(0);
        if index == 0 || serial != frame.serial {
            return Err(format!("invalid handle {h}: not issued to this invocation"));
        }
        let at = usize::try_from(index.saturating_sub(1)).map_err(|e| e.to_string())?;
        Ok((frame, at))
    }

    ///
    /// # Errors
    ///
    /// A message when the handle was not issued to the running invocation.
    pub fn get(&self, h: i32) -> Result<&Value, String> {
        let (frame, at) = self.slot(h)?;
        frame
            .vals
            .get(at)
            .ok_or_else(|| format!("invalid handle {h}"))
    }

    ///
    /// # Errors
    ///
    /// A message when the handle was not issued to the running invocation.
    pub fn get_mut(&mut self, h: i32) -> Result<&mut Value, String> {
        let (_, at) = self.slot(h)?;
        let frame = self.top_mut()?;
        frame.text_positions.remove(&h);
        frame
            .vals
            .get_mut(at)
            .ok_or_else(|| format!("invalid handle {h}"))
    }

    /// Find a list item, leaving store-backed collections to their listing.
    /// Never retain an index outside the issuing frame, or across a mutable borrow.
    pub(crate) fn list_position(&mut self, h: i32, want: &Value) -> Result<Option<usize>, String> {
        use std::collections::hash_map::Entry;
        let (_, at) = self.slot(h)?;
        let frame = self.top_mut()?;
        let value = frame
            .vals
            .get(at)
            .ok_or_else(|| format!("invalid handle {h}"))?;
        let items = match value {
            Value::List(items) => items,
            other => return Err(format!("expected a list, got {}", other.kind_name())),
        };
        if let Value::Text(key) = want
            && items.len() >= 64
        {
            match frame.text_positions.entry(h) {
                Entry::Vacant(slot) => {
                    slot.insert(None);
                }
                Entry::Occupied(mut slot) => {
                    let positions = slot.get_mut().get_or_insert_with(|| {
                        let mut first = HashMap::new();
                        for (i, item) in items.iter().enumerate() {
                            if let Value::Text(text) = item {
                                first.entry(text.clone()).or_insert(i);
                            }
                        }
                        first
                    });
                    return Ok(positions.get(key).copied());
                }
            }
        }
        Ok(items.iter().position(|item| same_value(item, want)))
    }

    /// Keep a value beyond the current invocation.
    pub fn retain(&mut self, v: Value) -> Retained {
        self.next_retained = self.next_retained.wrapping_add(1);
        self.retained.insert(self.next_retained, v);
        Retained(self.next_retained)
    }

    pub fn retained(&self, r: Retained) -> Option<&Value> {
        self.retained.get(&r.0)
    }

    pub fn release(&mut self, r: Retained) {
        self.retained.remove(&r.0);
    }

    pub fn depth(&self) -> usize {
        self.stack.len()
    }

    /// How many calls into other packages' code are running: one per frame a `call_fn` pushed.
    pub fn calls(&self) -> usize {
        self.stack
            .iter()
            .filter(|f| matches!(f.kind, FrameKind::Call))
            .count()
    }

    /// The innermost frame that decides what the code running sees: a call into another
    /// package's `fn` sees who its caller sees, and reads what its caller reads.
    pub fn deciding(&self) -> Option<&Frame> {
        self.stack
            .iter()
            .rev()
            .find(|f| !matches!(f.kind, FrameKind::Call))
    }

    /// The state of the view being run, looking past the frames of pure code and of calls into
    /// other packages' code: those read what the view showed, and the view runs again when what
    /// they read changes, as if it had read it itself. None when the code running was not called
    /// from a view (an action's, a program's, a block's).
    pub fn view(&self) -> Option<&ViewState> {
        for frame in self.stack.iter().rev() {
            match &frame.kind {
                FrameKind::Call | FrameKind::Pure => {}
                FrameKind::View(vs) => return Some(vs),
                FrameKind::Action(_) | FrameKind::Program(_) => return None,
            }
        }
        None
    }

    /// The action being run, under whatever calls and views it went through: the transaction its
    /// writes are made in, which a lookup inside it reads first. `None` where no action runs.
    pub fn action(&self) -> Option<&ActionState> {
        for frame in self.stack.iter().rev() {
            match &frame.kind {
                FrameKind::Call | FrameKind::Pure | FrameKind::View(_) => {}
                FrameKind::Action(state) => return Some(state),
                FrameKind::Program(_) => return None,
            }
        }
        None
    }

    /// [`Self::view`], to record in.
    pub fn view_mut(&mut self) -> Option<&mut ViewState> {
        for frame in self.stack.iter_mut().rev() {
            match &mut frame.kind {
                FrameKind::Call | FrameKind::Pure => {}
                FrameKind::View(vs) => return Some(vs),
                FrameKind::Action(_) | FrameKind::Program(_) => return None,
            }
        }
        None
    }

    /// The run the code running is part of, looking past the frames of pure code and of calls
    /// into other packages' code: what such a call reads the run read, and a run that is run
    /// again reads it from the journal it made then, rather than from a store the run itself has
    /// since changed. None in a view or outside one, which read the host live.
    pub fn run(&self) -> Option<&RunState> {
        for frame in self.stack.iter().rev() {
            match &frame.kind {
                FrameKind::Call | FrameKind::Pure => {}
                FrameKind::Action(a) => return Some(a.run.as_ref()),
                FrameKind::Program(p) => return Some(p),
                FrameKind::View(_) => return None,
            }
        }
        None
    }

    /// Whether the code running is an agent's program rather than an app's action.
    pub fn program(&self) -> bool {
        for frame in self.stack.iter().rev() {
            match &frame.kind {
                FrameKind::Call | FrameKind::Pure => {}
                FrameKind::Action(_) | FrameKind::View(_) => return false,
                FrameKind::Program(_) => return true,
            }
        }
        false
    }

    /// [`Self::run`], to journal a read in.
    /// The run `run` on the stack, wherever it stands under the runs it called.
    pub fn run_named_mut(&mut self, run: &str) -> Option<&mut RunState> {
        self.stack
            .iter_mut()
            .rev()
            .find_map(|frame| match &mut frame.kind {
                FrameKind::Action(a) if a.run.run == run => Some(a.run.as_mut()),
                FrameKind::Program(p) if p.run == run => Some(p.as_mut()),
                _ => None,
            })
    }

    pub fn run_mut(&mut self) -> Option<&mut RunState> {
        for frame in self.stack.iter_mut().rev() {
            match &mut frame.kind {
                FrameKind::Call | FrameKind::Pure => {}
                FrameKind::Action(a) => return Some(a.run.as_mut()),
                FrameKind::Program(p) => return Some(p),
                FrameKind::View(_) => return None,
            }
        }
        None
    }

    pub fn retained_count(&self) -> usize {
        self.retained.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn module() -> ModuleHash {
        ModuleHash("m".into())
    }

    tilo_test_env::scenario! {
        fn handles_resolve_only_in_the_frame_that_issued_them;

        phase handles_are_scoped_to_their_frame;
        {
            let mut f = Frames::default();
            f.push(module(), FrameKind::Pure);
            let h = f.alloc(Value::Int(7)).unwrap();
            assert_eq!(f.get(h).unwrap(), &Value::Int(7));
            f.push(module(), FrameKind::Pure);
            assert!(
                f.get(h).is_err(),
                "an outer frame's handle must not resolve"
            );
            f.pop();
            assert!(f.get(h).is_ok());
            f.pop();
            f.push(module(), FrameKind::Pure);
            assert!(
                f.get(h).is_err(),
                "a cleared frame's handle must not resolve"
            );
            assert!(f.get(0).is_err());
            assert!(f.get(-1).is_err());
        }

        phase a_list_appended_after_a_lookup_uses_the_new_contents;
        {
            let mut f = Frames::default();
            f.push(module(), FrameKind::Pure);
            let h = f.alloc(Value::List(vec![Value::text("one"); 100])).unwrap();
            let two = Value::text("two");
            assert_eq!(f.list_position(h, &two).unwrap(), None);
            assert_eq!(f.list_position(h, &two).unwrap(), None);
            if let Value::List(items) = f.get_mut(h).unwrap() {
                items.push(two.clone());
            }
            assert_eq!(f.list_position(h, &two).unwrap(), Some(100));
            assert_eq!(f.list_position(h, &Value::text("one")).unwrap(), Some(0));
        }

        phase handles_stay_scoped_to_their_frame_when_serials_wrap;
        // Frame serials wrap ([`SERIAL_RANGE`]). A frame of every serial, the wrapped ones and
        // zero included, resolves the handles it issued and no handle of the frame around it or
        // of the frame that ended inside it.
        {
            let mut f = Frames::default();
            let mut outer_serials = std::collections::HashSet::new();
            let mut inner_serials = std::collections::HashSet::new();
            // Three frames a round, and the range is no multiple of three: in as many rounds as
            // there are serials, every serial is an outer frame's once and an inner frame's once.
            for round in 0..SERIAL_RANGE {
                f.push(module(), FrameKind::Pure);
                outer_serials.insert(f.top().unwrap().serial);
                let outer = f.alloc(Value::Int(7)).unwrap();
                assert_eq!(f.get(outer).unwrap(), &Value::Int(7), "round {round}");
                f.push(module(), FrameKind::Pure);
                inner_serials.insert(f.top().unwrap().serial);
                assert!(
                    f.get(outer).is_err(),
                    "round {round}: an outer frame's handle must not resolve"
                );
                let inner = f.alloc(Value::Int(8)).unwrap();
                assert_eq!(f.get(inner).unwrap(), &Value::Int(8), "round {round}");
                f.pop();
                assert!(
                    f.get(inner).is_err(),
                    "round {round}: an ended frame's handle must not resolve"
                );
                assert_eq!(f.get(outer).unwrap(), &Value::Int(7), "round {round}");
                f.pop();
                // A frame between the rounds: the next round starts on another serial.
                f.push(module(), FrameKind::Pure);
                f.pop();
            }
            let every = usize::try_from(SERIAL_RANGE).unwrap();
            assert_eq!(outer_serials.len(), every, "an outer frame of every serial");
            assert_eq!(inner_serials.len(), every, "an inner frame of every serial");
            assert!(inner_serials.contains(&0), "a frame of serial zero");
        }

        phase a_number_the_frame_did_not_issue_is_refused;
        // A number the running frame did not issue is refused, to read and to write: one past the
        // values it holds, its serial with no index, another serial with an index it holds, a
        // number that is no handle; and every number while no frame runs.
        {
            let mut f = Frames::default();
            assert!(f.alloc(Value::Int(7)).is_err(), "no frame holds the value");
            assert!(f.get(1).is_err(), "a read while no frame runs");
            assert!(f.get_mut(1).is_err(), "a write while no frame runs");

            f.push(module(), FrameKind::Pure);
            let held = f.alloc(Value::Int(7)).unwrap();
            *f.get_mut(held).unwrap() = Value::Int(8);
            assert_eq!(f.get(held).unwrap(), &Value::Int(8));
            let range = i32::try_from(INDEX_RANGE).unwrap();
            for (forged, what) in [
                (held.checked_add(1), "one past the values the frame holds"),
                (held.checked_sub(1), "the frame's serial with no index"),
                (held.checked_add(range), "the next serial"),
                (held.checked_sub(range), "serial zero"),
                (Some(0), "zero"),
                (Some(-1), "a negative number"),
                (Some(i32::MAX), "the largest number"),
                (Some(i32::MIN), "the smallest number"),
            ] {
                let forged = forged.unwrap();
                assert_ne!(forged, held, "{what}");
                assert!(f.get(forged).is_err(), "{what} read a value");
                assert!(f.get_mut(forged).is_err(), "{what} wrote a value");
            }
            assert_eq!(f.get(held).unwrap(), &Value::Int(8), "what it holds stays");

            f.push(module(), FrameKind::Pure);
            assert!(
                f.get_mut(held).is_err(),
                "an outer frame's handle must not write"
            );
            f.pop();
            assert!(f.get_mut(held).is_ok());
            f.pop();
            assert!(f.get(held).is_err(), "a read after the frame ended");
            assert!(f.get_mut(held).is_err(), "a write after the frame ended");
        }

        phase retained_values_outlive_frames;
        {
            let mut f = Frames::default();
            f.push(module(), FrameKind::Pure);
            let r = f.retain(Value::text("keep"));
            f.pop();
            assert_eq!(f.retained(r), Some(&Value::text("keep")));
            f.release(r);
            assert_eq!(f.retained_count(), 0);
        }
    }
}
