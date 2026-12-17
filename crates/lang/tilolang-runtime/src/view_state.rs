//! View state (workspace-model.md, "The pieces" and "In the language"): what a view declares
//! with `state`.
//!
//! It belongs to one person: how their window shows its resource and where they are in it —
//! which view, sort, a filter, a draft they are typing — and it lives here, in the runtime,
//! keyed by the window's id, the person looking and the declaration's id. The runtime also
//! keeps slots of its own — a delivery, the lenses on a resource, a seen mark — keyed the
//! same way but declared by no view, and some of them one person's. A slot holds the value
//! in the form the guest hands it over: Int, Float and Bool boxed like `some_i`, everything
//! else as it is. Every change bumps the slot's generation, which is how a view that read the
//! slot knows to run again.
//!
//! What the person changes of a declared slot is kept under their entries of the workspace's
//! record of it, not in this process's memory: the host takes each change
//! ([`ViewStates::take_writes`]) and keeps it, and gives back what it kept when a window opens
//! ([`ViewStates::restore`]), so the place a person picked is still theirs after a restart and
//! on their other devices. What the runtime
//! itself keeps are platform readings (lenses present on a resource, seen marks, deliveries):
//! those are [`ViewStates::set`]'s, and are never written to a record.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::ids::Actor;
use crate::value::Value;

/// The window the lenses on each resource are kept under, as view state of no window: set by
/// the host as presence moves, read by `lenses(r)`.
pub const LENS_WINDOW: &str = "$lenses";

/// What the window key of a slot kept by a resource starts with.
const SHOWN: &str = "shown";

/// The window key of the slots the resource `address` keeps: what any window showing it keeps
/// its declared state at, and what another view of the resource reads.
#[must_use]
pub fn shown_window(address: &str) -> String {
    format!("{SHOWN}:{address}")
}

/// The window where each member's place in a resource's document is kept, as their app declared
/// it: set by the host as presence moves, read by `spots(r)`.
pub const SPOT_WINDOW: &str = "$spots";

/// One slot of view state.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct StateKey {
    pub window: String,
    /// The person the slot is one of: the person looking, for a declared state; the person a
    /// mark is of, for the runtime's own; `None` for a slot that is no one's.
    pub actor: Option<Actor>,
    /// The id of the `state` declaration, or what the runtime keeps in its own.
    pub state: String,
    /// Whether a view declares it, and the person's record keeps it, or the platform reads it.
    pub declared: bool,
}

impl StateKey {
    /// The slot of the `state` declaration `state` in `person`'s window.
    pub fn view(window: impl Into<String>, person: Actor, state: impl Into<String>) -> Self {
        Self {
            window: window.into(),
            actor: Some(person),
            state: state.into(),
            declared: true,
        }
    }

    /// The slot of the `state` declaration `state` kept by the resource `address`, as the
    /// window showing it declares it: what another view of that resource reads, whichever
    /// window shows it.
    pub fn shown(address: &str, person: Actor, state: impl Into<String>) -> Self {
        Self {
            window: shown_window(address),
            actor: Some(person),
            state: state.into(),
            declared: true,
        }
    }

    /// The resource this slot is kept by, when it is kept by one ([`StateKey::shown`]).
    pub fn shown_resource(&self) -> Option<&str> {
        self.window.strip_prefix(SHOWN)?.strip_prefix(':')
    }

    /// A slot the runtime keeps for itself, outside any view's declarations: a slot that
    /// moves when something views read of the host moves.
    pub fn runtime(
        window: impl Into<String>,
        actor: Option<Actor>,
        state: impl Into<String>,
    ) -> Self {
        Self {
            window: window.into(),
            actor,
            state: state.into(),
            declared: false,
        }
    }
}

/// The window an action was invoked from, and the view it was showing: what an action changes
/// with `window_state`, since the state it names is declared in that view.
#[derive(Clone, Debug)]
pub struct WindowContext {
    pub window: String,
    pub module: crate::ids::ModuleHash,
    pub view: String,
}

/// The slot a stream's state is a reading of, in `window`: the runtime's own, never a view's
/// declaration, filled from what the device's engine last pushed (`engine.state`).
pub(crate) fn stream_key(window: &str, job: &str) -> StateKey {
    StateKey::runtime(window, None, format!("stream:{job}"))
}

/// Every slot of view state the runtime holds.
#[derive(Default)]
pub struct ViewStates {
    slots: HashMap<StateKey, (Value, u64)>,
    scoped: std::collections::HashSet<StateKey>,
    /// The value a run stages a declaration at (`layout-check --state place=Task.today`), by
    /// the declaration's id: what a window that reads it shows until its person sets the slot.
    seeds: HashMap<String, (Value, u64)>,
    /// The staged declarations a view has read: what a check that staged a state the window
    /// never looks at reads as a check of the wrong picture, rather than passing.
    seeds_read: std::cell::RefCell<std::collections::HashSet<String>>,
    clock: u64,
    /// What the person changed here since the host last took it
    /// ([`ViewStates::take_writes`]), in the order they changed it.
    writes: Vec<(StateKey, Value)>,
    /// The declarations a field that hides what is typed in it binds, by id: a secret the person
    /// types is the window's alone, never handed over to keep nor put back from a record.
    secrets: std::collections::HashSet<String>,
    /// The slots put back from the person's record and not changed here since
    /// ([`Self::restore`]): what a secret drops once a field shows it is one.
    restored: std::collections::HashSet<StateKey>,
}

impl ViewStates {
    /// A field that hides what is typed in it binds `key`: its declaration is a secret from now
    /// on ([`Self::is_secret`]). What a record put back in it before the field showed is dropped,
    /// so the window never shows a secret a record kept.
    pub fn hold_secret(&mut self, key: &StateKey) {
        if !key.declared || !self.secrets.insert(key.state.clone()) {
            return;
        }
        let dropped: Vec<StateKey> = self
            .restored
            .iter()
            .filter(|held| held.state == key.state)
            .cloned()
            .collect();
        for held in dropped {
            self.restored.remove(&held);
            self.slots.remove(&held);
            self.clock = self.clock.saturating_add(1);
        }
    }

    /// Whether `key` is a slot a field that hides what is typed in it binds: a password, a
    /// key. What the person types there is never kept in their record nor carried to their
    /// other devices.
    pub fn is_secret(&self, key: &StateKey) -> bool {
        key.declared && self.secrets.contains(&key.state)
    }

    /// The value of a slot, when it was ever set.
    pub fn get(&self, key: &StateKey) -> Option<&Value> {
        self.slots.get(key).map(|(v, _)| v)
    }

    /// The slot's generation: 0 until it is first set, then larger after every change.
    pub fn generation(&self, key: &StateKey) -> u64 {
        let slot = self.slots.get(key).map_or(0, |(_, g)| *g);
        let seed = self.seeds.get(&key.state).map_or(0, |(_, g)| *g);
        slot.max(seed)
    }

    /// Stage the value the declaration `state` starts from, as a check or a capture does: a
    /// window that reads it shows it until the person sets the slot, and it is no one's change
    /// to keep.
    pub fn seed(&mut self, state: &str, value: Value) {
        self.clock = self.clock.saturating_add(1);
        self.seeds.insert(state.to_owned(), (value, self.clock));
    }

    /// The value a run staged the declaration `key` names at, when it staged one: what a window
    /// shows where the person has set nothing. A screen's states are the runtime's kept slots
    /// (`kept_state`), and a run stages them as it stages a view's declared ones.
    pub fn seeded(&self, key: &StateKey) -> Option<&Value> {
        let seeded = self.seeds.get(&key.state)?;
        self.seeds_read.borrow_mut().insert(key.state.clone());
        Some(&seeded.0)
    }

    /// The staged declarations no view read: a run that staged one the window never looks at
    /// showed a picture nobody asked for, and says so rather than passing.
    pub fn unread_seeds(&self) -> Vec<String> {
        let read = self.seeds_read.borrow();
        let mut unread: Vec<String> = self
            .seeds
            .keys()
            .filter(|state| !read.contains(*state))
            .cloned()
            .collect();
        unread.sort();
        unread
    }

    /// A number that moves with every change of any slot.
    pub fn clock(&self) -> u64 {
        self.clock
    }

    /// Change a slot the platform keeps here: a reading the host fills, not the person's state.
    pub fn set(&mut self, key: StateKey, value: Value) {
        self.clock = self.clock.saturating_add(1);
        if !key.declared && key.state.contains(tilolang::abi::KEPT_SCOPE) {
            self.scoped.insert(key.clone());
        }
        self.slots.insert(key, (value, self.clock));
    }

    /// Only after the entire frame settles can we tell whether another boundary
    /// still shows the same draft. Look only at slots written with a scope.
    pub(crate) fn release_scoped<'a>(
        &mut self,
        window: &str,
        viewer: &Actor,
        reads: impl Iterator<Item = &'a StateKey>,
    ) {
        if self.scoped.is_empty() {
            return;
        }
        let shown: std::collections::HashSet<_> =
            reads.filter(|key| self.scoped.contains(*key)).collect();
        self.scoped.retain(|key| {
            if key.window == window && key.actor.as_ref() == Some(viewer) && !shown.contains(key) {
                self.slots.remove(key);
                return false;
            }
            true
        });
    }

    /// Update a slot the person edited in a view. A `kept` declaration changes only in this
    /// window. The host saves other declared slots in the person's record. Writing the same
    /// value again leaves the slot's generation and the pending writes unchanged.
    pub fn write(&mut self, key: StateKey, value: Value) {
        if matches!(self.slots.get(&key), Some((slot, _)) if *slot == value) {
            return;
        }
        self.restored.remove(&key);
        if key.declared {
            self.writes.push((key.clone(), value.clone()));
        }
        self.set(key, value);
    }

    /// Give back what the person changed since this was last asked: what the host keeps in
    /// their entries of the workspace's record. A slot changed twice is handed over once,
    /// as it is now, and a secret never ([`Self::is_secret`]).
    pub fn take_writes(&mut self) -> Vec<(StateKey, Value)> {
        let mut writes: Vec<(StateKey, Value)> = Vec::new();
        for (key, _) in std::mem::take(&mut self.writes) {
            if self.is_secret(&key) {
                continue;
            }
            let Some((value, _)) = self.slots.get(&key) else {
                continue;
            };
            let value = value.clone();
            match writes.iter_mut().find(|(held, _)| *held == key) {
                Some((_, held)) => *held = value,
                None => writes.push((key, value)),
            }
        }
        writes
    }

    /// Put a slot the person changed elsewhere — another device of theirs, or an earlier run —
    /// back, without handing it back as a change of theirs. A slot already holding the value is
    /// left alone, so views that read it do not run again for nothing. A secret is never put
    /// back: a record that kept one is not believed.
    pub fn restore(&mut self, key: StateKey, value: Value) -> bool {
        if self.is_secret(&key) || self.get(&key) == Some(&value) {
            return false;
        }
        self.restored.insert(key.clone());
        self.set(key, value);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn view(state: &str) -> StateKey {
        StateKey::view("tasks", crate::ids::MemberId::person("ada").into(), state)
    }

    tilo_test_env::scenario! {
        fn view_state_hands_over_each_slot_once_and_keeps_only_the_persons;

        phase a_slot_changed_twice_is_handed_over_once_as_it_is_now;
        {
            let mut states = ViewStates::default();
            states.write(view("filter"), Value::text("All"));
            states.write(view("filter"), Value::text("Today"));
            assert_eq!(
                states.take_writes(),
                vec![(view("filter"), Value::text("Today"))]
            );
            assert_eq!(states.take_writes(), Vec::new(), "once");
        }

        phase a_reading_the_runtime_sets_is_never_kept_in_a_record;
        {
            let mut states = ViewStates::default();
            let present = StateKey::runtime("tasks", None, "present");
            states.set(present.clone(), Value::text("ada"));
            assert_eq!(states.take_writes(), Vec::new());
            assert_eq!(states.get(&present), Some(&Value::text("ada")));
        }

        phase a_slot_set_to_the_value_it_already_holds_is_no_change;
        {
            let mut states = ViewStates::default();
            states.write(view("filter"), Value::text("Today"));
            assert_eq!(
                states.take_writes(),
                vec![(view("filter"), Value::text("Today"))]
            );
            // A view that sets what its slot has while it runs changed nothing: the slot's
            // generation stands, and nothing is handed over to be kept in a record.
            let generation = states.generation(&view("filter"));
            states.write(view("filter"), Value::text("Today"));
            assert_eq!(states.generation(&view("filter")), generation);
            assert_eq!(states.take_writes(), Vec::new(), "the slot already had it");
        }

        phase restoring_a_slot_that_already_holds_its_value_leaves_it_alone;
        {
            let mut states = ViewStates::default();
            assert!(states.restore(view("filter"), Value::text("Today")));
            let generation = states.generation(&view("filter"));
            assert!(!states.restore(view("filter"), Value::text("Today")));
            assert_eq!(states.generation(&view("filter")), generation);
            assert_eq!(states.take_writes(), Vec::new(), "a restore is no change");
        }

        phase a_slot_kept_by_a_resource_names_it_and_is_kept_like_a_views;
        {
            let mut states = ViewStates::default();
            let key = StateKey::shown("so.tilo.notes/notes/n1", crate::ids::MemberId::person("ada").into(), "find");
            assert_eq!(key.shown_resource(), Some("so.tilo.notes/notes/n1"));
            assert_eq!(view("filter").shown_resource(), None, "a window keeps its own");
            states.write(key.clone(), Value::text("x"));
            assert_eq!(states.take_writes(), vec![(key.clone(), Value::text("x"))]);
            assert!(!states.restore(key, Value::text("x")));
        }
    }
}
