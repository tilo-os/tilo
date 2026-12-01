//! Per-person daily model spend accounting with atomic in-flight reservations.

use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};
use tilo_lock::MutexRecover as _;

/// The file of a store where agents' days are kept.
const FILE: &str = "model-spend.json";

/// Whose day a call spends: an agent in a workspace, and the limit the workspace
/// set it. A piece of an agent's work that its person bounded on its own (an
/// event, a task) is a spender too, under an id no agent has, so the same
/// call counts on the agent's day and on that work's.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Spender {
    /// The workspace the agent works in, by its id spelled out.
    pub workspace: String,
    /// The agent's id in the workspace's record of its agents, or the id a
    /// piece of its work keeps its day under (`event:<id>`).
    pub agent: String,
    /// Its name, as its person reads it.
    pub name: String,
    /// The day counted, `YYYY-MM-DD`, as the agent's record counts its days.
    pub day: String,
    /// The most it may spend that day, in millionths of the currency; none
    /// spends unmetered, and is still counted.
    pub limit_micros: Option<u64>,
}

impl Spender {
    fn key(&self) -> String {
        format!("{}/{}", self.workspace, self.agent)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpendError {
    Unreadable,
}

impl std::fmt::Display for SpendError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unreadable => f.write_str("spending file is unreadable"),
        }
    }
}

impl std::error::Error for SpendError {}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum ReserveRefusal {
    DayLimitReached {
        agent: String,
        limit_micros: u64,
        spent_micros: u64,
    },
    Unreadable,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ReserveEstimate {
    Explicit(u64),
    Estimated(Option<u64>),
}

#[allow(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde skip_serializing_if passes by reference"
)]
const fn is_zero(value: &u64) -> bool {
    *value == 0
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
struct Counted {
    day: String,
    micros: u64,
    #[serde(default, skip_serializing_if = "is_zero")]
    unknown_calls: u64,
}

type Days = BTreeMap<String, Counted>;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct InFlight {
    reserved_micros: u64,
    active_calls: usize,
}

#[derive(Default)]
struct State {
    people: BTreeMap<PathBuf, Days>,
    in_flight: BTreeMap<(PathBuf, String, String), InFlight>,
}

#[derive(Default)]
pub(super) struct Log {
    state: Mutex<State>,
}

fn day_counted<'a>(days: &'a Days, spender: &Spender) -> Option<&'a Counted> {
    days.get(&spender.key()).filter(|c| c.day == spender.day)
}

impl Log {
    pub(super) fn try_spent(&self, root: &Path, spender: &Spender) -> Result<u64, SpendError> {
        let mut state = self.state.lock_recover();
        let days = load_days(&mut state.people, root)?;
        let total = day_counted(days, spender).map_or(0, |c| c.micros);
        drop(state);
        Ok(total)
    }

    pub(super) fn spent(&self, root: &Path, spender: &Spender) -> u64 {
        self.try_spent(root, spender)
            .unwrap_or_else(|_| spender.limit_micros.unwrap_or(u64::MAX))
    }

    pub(super) fn unknown_calls(&self, root: &Path, spender: &Spender) -> Result<u64, SpendError> {
        let mut state = self.state.lock_recover();
        let days = load_days(&mut state.people, root)?;
        let total = day_counted(days, spender).map_or(0, |c| c.unknown_calls);
        drop(state);
        Ok(total)
    }

    pub(super) fn reserved(&self, root: &Path, spender: &Spender) -> u64 {
        self.state
            .lock_recover()
            .in_flight
            .get(&(root.to_path_buf(), spender.key(), spender.day.clone()))
            .map_or(0, |f| f.reserved_micros)
    }

    pub(super) fn check_available(
        &self,
        root: &Path,
        spenders: &[Spender],
    ) -> Result<(), ReserveRefusal> {
        if spenders.is_empty() {
            return Ok(());
        }
        let mut state = self.state.lock_recover();
        let State { people, in_flight } = &mut *state;
        let Ok(days) = load_days(people, root) else {
            drop(state);
            return if spenders.iter().any(|s| s.limit_micros.is_some()) {
                Err(ReserveRefusal::Unreadable)
            } else {
                Ok(())
            };
        };
        for spender in spenders {
            let Some(limit_micros) = spender.limit_micros else {
                continue;
            };
            let spent = day_counted(days, spender).map_or(0, |c| c.micros);
            let reserved = in_flight
                .get(&(root.to_path_buf(), spender.key(), spender.day.clone()))
                .map_or(0, |f| f.reserved_micros);
            let committed = spent.saturating_add(reserved);
            if committed >= limit_micros {
                drop(state);
                return Err(ReserveRefusal::DayLimitReached {
                    agent: spender.name.clone(),
                    limit_micros,
                    spent_micros: committed,
                });
            }
        }
        drop(state);
        Ok(())
    }

    pub(super) fn reserve(
        self: &Arc<Self>,
        root: PathBuf,
        spenders: Vec<Spender>,
        estimate: ReserveEstimate,
    ) -> Result<Reservation, ReserveRefusal> {
        let noop = |unreadable| Reservation {
            log: Arc::clone(self),
            root: root.clone(),
            entries: Vec::new(),
            unreadable,
            settled: true,
        };
        if spenders.is_empty() {
            return Ok(noop(false));
        }
        let entries = {
            let mut state = self.state.lock_recover();
            let State { people, in_flight } = &mut *state;
            let Ok(days) = load_days(people, &root) else {
                drop(state);
                return if spenders.iter().any(|s| s.limit_micros.is_some()) {
                    Err(ReserveRefusal::Unreadable)
                } else {
                    Ok(noop(true))
                };
            };
            let (mut planned, mut entries) = (
                BTreeMap::<(String, String), InFlight>::new(),
                Vec::with_capacity(spenders.len()),
            );
            for spender in spenders {
                let (key, spent) = (
                    spender.key(),
                    day_counted(days, &spender).map_or(0, |c| c.micros),
                );
                let existing = in_flight
                    .get(&(root.clone(), key.clone(), spender.day.clone()))
                    .copied()
                    .unwrap_or_default();
                let extra = planned
                    .get(&(key.clone(), spender.day.clone()))
                    .copied()
                    .unwrap_or_default();
                let committed = spent
                    .saturating_add(existing.reserved_micros)
                    .saturating_add(extra.reserved_micros);
                let active_calls = existing.active_calls.saturating_add(extra.active_calls);
                let hold_micros = if let Some(limit_micros) = spender.limit_micros {
                    let over = || ReserveRefusal::DayLimitReached {
                        agent: spender.name.clone(),
                        limit_micros,
                        spent_micros: committed,
                    };
                    if committed >= limit_micros {
                        return Err(over());
                    }
                    let remaining = limit_micros.saturating_sub(committed);
                    match estimate {
                        ReserveEstimate::Explicit(est) if est > remaining => return Err(over()),
                        ReserveEstimate::Explicit(est) => est,
                        ReserveEstimate::Estimated(Some(est @ 1..)) if est <= remaining => est,
                        ReserveEstimate::Estimated(Some(1..)) if active_calls > 0 => {
                            return Err(over());
                        }
                        ReserveEstimate::Estimated(_) => remaining,
                    }
                } else {
                    0
                };
                if hold_micros > 0 {
                    let p = planned.entry((key, spender.day.clone())).or_default();
                    (p.reserved_micros, p.active_calls) = (
                        p.reserved_micros.saturating_add(hold_micros),
                        p.active_calls.saturating_add(1),
                    );
                }
                entries.push(ReservedEntry {
                    spender,
                    hold_micros,
                });
            }
            for e in &entries {
                if e.hold_micros > 0 {
                    let f = in_flight
                        .entry((root.clone(), e.spender.key(), e.spender.day.clone()))
                        .or_default();
                    (f.reserved_micros, f.active_calls) = (
                        f.reserved_micros.saturating_add(e.hold_micros),
                        f.active_calls.saturating_add(1),
                    );
                }
            }
            entries
        };
        Ok(Reservation {
            log: Arc::clone(self),
            root,
            entries,
            unreadable: false,
            settled: false,
        })
    }
}

struct ReservedEntry {
    spender: Spender,
    hold_micros: u64,
}

pub(super) struct Reservation {
    log: Arc<Log>,
    root: PathBuf,
    entries: Vec<ReservedEntry>,
    unreadable: bool,
    settled: bool,
}

impl Reservation {
    pub(super) fn reconcile(mut self, actual_cost: u64, cost_unknown: bool) -> Option<u64> {
        self.settled = true;
        if self.unreadable || self.entries.is_empty() {
            return None;
        }
        let mut state = self.log.state.lock_recover();
        release_entries(&mut state.in_flight, &self.root, &self.entries);
        let Ok(days) = load_days(&mut state.people, &self.root) else {
            return None;
        };
        let mut first_total = None;
        for entry in &self.entries {
            let counted = days.entry(entry.spender.key()).or_default();
            if counted.day != entry.spender.day {
                *counted = Counted {
                    day: entry.spender.day.clone(),
                    micros: 0,
                    unknown_calls: 0,
                };
            }
            counted.micros = counted.micros.saturating_add(actual_cost);
            if cost_unknown {
                counted.unknown_calls = counted.unknown_calls.saturating_add(1);
            }
            first_total.get_or_insert(counted.micros);
        }
        let write_err = (actual_cost > 0 || cost_unknown)
            .then(|| keep(&self.root, days).err())
            .flatten();
        drop(state);
        if let Some(error) = write_err {
            tracing::warn!(%error, "a person's agents' spending was counted and not written");
        }
        first_total
    }

    pub(super) fn release(mut self) {
        self.release_inner();
    }

    fn release_inner(&mut self) {
        if self.settled {
            return;
        }
        self.settled = true;
        if self.entries.iter().any(|e| e.hold_micros > 0) {
            release_entries(
                &mut self.log.state.lock_recover().in_flight,
                &self.root,
                &self.entries,
            );
        }
    }
}

impl Drop for Reservation {
    fn drop(&mut self) {
        self.release_inner();
    }
}

fn release_entries(
    in_flight: &mut BTreeMap<(PathBuf, String, String), InFlight>,
    root: &Path,
    entries: &[ReservedEntry],
) {
    for entry in entries {
        if entry.hold_micros == 0 {
            continue;
        }
        let key = (
            root.to_path_buf(),
            entry.spender.key(),
            entry.spender.day.clone(),
        );
        if let Some(flight) = in_flight.get_mut(&key) {
            flight.reserved_micros = flight.reserved_micros.saturating_sub(entry.hold_micros);
            flight.active_calls = flight.active_calls.saturating_sub(1);
            if flight.active_calls == 0 && flight.reserved_micros == 0 {
                in_flight.remove(&key);
            }
        }
    }
}

fn load_days<'a>(
    people: &'a mut BTreeMap<PathBuf, Days>,
    root: &Path,
) -> Result<&'a mut Days, SpendError> {
    if !people.contains_key(root) {
        let bytes = match std::fs::read(root.join(FILE)) {
            Ok(b) => Some(b),
            Err(e) if e.kind() == io::ErrorKind::NotFound => None,
            Err(error) => {
                tracing::warn!(%error, "a person's agents' spending file could not be read");
                return Err(SpendError::Unreadable);
            }
        };
        let days = match bytes {
            None => Days::new(),
            Some(b) => serde_json::from_slice(&b).map_err(|error| {
                tracing::warn!(%error, "a person's agents' spending file could not be parsed");
                SpendError::Unreadable
            })?,
        };
        people.insert(root.to_path_buf(), days);
    }
    people.get_mut(root).ok_or(SpendError::Unreadable)
}

fn keep(root: &Path, days: &Days) -> io::Result<()> {
    let bytes = serde_json::to_vec(days).map_err(io::Error::other)?;
    tilo_files::native::atomic::write_private(&root.join(FILE), &bytes)
}
