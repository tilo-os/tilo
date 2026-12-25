//! Daily model spend accounting and the running turn's in-flight reservations.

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
    InsufficientBudget {
        estimated_micros: u64,
        remaining_micros: u64,
    },
    Unreadable,
}

/// The allowance left when a turn starts. All of its model calls, including
/// retries and inline workers, share the same holds. The task keeps the
/// actual spend across turns, so this balance never goes into the day log.
#[derive(Clone)]
pub struct TurnBudget {
    limit_micros: u64,
    balance: Arc<Mutex<Balance>>,
}

#[derive(Default)]
struct Balance {
    spent: u64,
    held: u64,
}

impl TurnBudget {
    #[must_use]
    pub fn new(limit_micros: u64) -> Self {
        Self {
            limit_micros,
            balance: Arc::default(),
        }
    }

    /// The cost of completed calls, excluding outstanding reservations.
    #[must_use]
    pub fn spent_micros(&self) -> u64 {
        self.balance.lock_recover().spent
    }

    fn reserve(&self, estimate: Option<u64>) -> Result<u64, ReserveRefusal> {
        let mut balance = self.balance.lock_recover();
        let remaining = self
            .limit_micros
            .saturating_sub(balance.spent)
            .saturating_sub(balance.held);
        // An unpriced call still counts any cost it reports. Only the day log
        // takes an exclusive hold for a model without a price.
        let hold = checked_hold(estimate.unwrap_or(0), remaining)?;
        balance.held = balance.held.saturating_add(hold);
        drop(balance);
        Ok(hold)
    }
}

fn checked_hold(estimated_micros: u64, remaining_micros: u64) -> Result<u64, ReserveRefusal> {
    if remaining_micros == 0 || estimated_micros > remaining_micros {
        return Err(ReserveRefusal::InsufficientBudget {
            estimated_micros,
            remaining_micros,
        });
    }
    Ok(estimated_micros)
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

#[derive(Default)]
struct State {
    people: BTreeMap<PathBuf, Days>,
    in_flight: BTreeMap<(PathBuf, String, String), u64>,
}

#[derive(Default)]
pub(super) struct Log {
    state: Mutex<State>,
}

fn day_counted<'a>(days: &'a Days, spender: &Spender) -> Option<&'a Counted> {
    days.get(&spender.key()).filter(|c| c.day == spender.day)
}

/// Like the workspace's agent counter, this counter only moves forward.
/// The first reservation on a new day closes the old day to fresh calls,
/// even before the new day's first answer arrives.
fn current_day<'a>(days: &'a mut Days, spender: &Spender) -> Option<&'a mut Counted> {
    let counted = days.entry(spender.key()).or_default();
    match counted.day.cmp(&spender.day) {
        std::cmp::Ordering::Greater => return None,
        std::cmp::Ordering::Equal => {}
        std::cmp::Ordering::Less => {
            *counted = Counted {
                day: spender.day.clone(),
                ..Counted::default()
            };
        }
    }
    Some(counted)
}

/// The workspace total can include calls from other devices. This host's
/// log can include calls the workspace has yet to record. Both count the
/// same day, so keep the higher total and add pending holds separately.
fn observe_day(
    days: &mut Days,
    spender: &Spender,
    prior: u64,
    require_accounting: bool,
) -> Result<u64, ReserveRefusal> {
    let Some(counted) = current_day(days, spender) else {
        return if require_accounting || spender.limit_micros.is_some() {
            Err(ReserveRefusal::InsufficientBudget {
                estimated_micros: 0,
                remaining_micros: 0,
            })
        } else {
            Ok(prior)
        };
    };
    counted.micros = counted.micros.max(prior);
    Ok(counted.micros)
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
            .copied()
            .unwrap_or_default()
    }

    /// Inspect one payer under the same mutex as reserve. Even a day rollover
    /// or a higher workspace counter affects only this temporary view.
    pub(super) fn check_analysis_reserve(
        &self,
        root: &Path,
        spender: &Spender,
        prior: u64,
        estimate: u64,
    ) -> Result<(), ReserveRefusal> {
        let state = self.state.lock_recover();
        let mut cold = BTreeMap::new();
        let days = match state.people.get(root) {
            Some(days) => days,
            None => load_days(&mut cold, root).map_err(|_| ReserveRefusal::Unreadable)?,
        };
        let key = spender.key();
        let mut preview = Days::new();
        if let Some(counted) = days.get(&key) {
            preview.insert(key.clone(), counted.clone());
        }
        let spent = observe_day(&mut preview, spender, prior, true)?;
        let held = state
            .in_flight
            .get(&(root.to_path_buf(), key, spender.day.clone()))
            .copied()
            .unwrap_or_default();
        drop(state);
        if let Some(limit) = spender.limit_micros {
            checked_hold(estimate, limit.saturating_sub(spent.saturating_add(held)))?;
        }
        Ok(())
    }

    pub(super) fn check_available(
        &self,
        root: &Path,
        spenders: &[(Spender, u64)],
    ) -> Result<(), ReserveRefusal> {
        if spenders.is_empty() {
            return Ok(());
        }
        let mut state = self.state.lock_recover();
        let State { people, in_flight } = &mut *state;
        let Ok(days) = load_days(people, root) else {
            drop(state);
            return if spenders.iter().any(|(s, _)| s.limit_micros.is_some()) {
                Err(ReserveRefusal::Unreadable)
            } else {
                Ok(())
            };
        };
        for (spender, prior) in spenders {
            let Some(limit_micros) = spender.limit_micros else {
                continue;
            };
            let spent = observe_day(days, spender, *prior, false)?;
            let reserved = in_flight
                .get(&(root.to_path_buf(), spender.key(), spender.day.clone()))
                .copied()
                .unwrap_or_default();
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
        spenders: Vec<(Spender, u64)>,
        estimate: Option<u64>,
        turn: Option<&TurnBudget>,
        require_accounting: bool,
    ) -> Result<Reservation, ReserveRefusal> {
        let mut reservation = Reservation {
            log: Arc::clone(self),
            root,
            entries: Vec::new(),
            turn: None,
            settled: false,
        };
        if let Some(turn) = turn {
            reservation.turn = Some((turn.clone(), turn.reserve(estimate)?));
        }
        if spenders.is_empty() {
            return Ok(reservation);
        }
        let root = &reservation.root;
        reservation.entries = {
            let mut state = self.state.lock_recover();
            let State { people, in_flight } = &mut *state;
            let Ok(days) = load_days(people, root) else {
                drop(state);
                // A signed review must always have a chargeable ledger, even
                // when the payer has no daily ceiling.
                return if require_accounting
                    || spenders.iter().any(|(s, _)| s.limit_micros.is_some())
                {
                    Err(ReserveRefusal::Unreadable)
                } else {
                    Ok(reservation)
                };
            };
            let (mut planned, mut entries) = (
                BTreeMap::<(String, String), u64>::new(),
                Vec::with_capacity(spenders.len()),
            );
            for (spender, prior) in spenders {
                let key = spender.key();
                let spent = observe_day(days, &spender, prior, require_accounting)?;
                let existing = in_flight
                    .get(&(root.clone(), key.clone(), spender.day.clone()))
                    .copied()
                    .unwrap_or_default();
                let extra = planned
                    .get(&(key.clone(), spender.day.clone()))
                    .copied()
                    .unwrap_or_default();
                let committed = spent.saturating_add(existing).saturating_add(extra);
                let hold_micros = if let Some(limit_micros) = spender.limit_micros {
                    if committed >= limit_micros {
                        return Err(ReserveRefusal::DayLimitReached {
                            agent: spender.name.clone(),
                            limit_micros,
                            spent_micros: committed,
                        });
                    }
                    let remaining = limit_micros.saturating_sub(committed);
                    // Only an unpriced call may reserve the entire remainder
                    // without a known estimate. A priced call must fit in full.
                    checked_hold(estimate.unwrap_or(remaining), remaining)?
                } else {
                    0
                };
                if hold_micros > 0 {
                    let p = planned.entry((key, spender.day.clone())).or_default();
                    *p = p.saturating_add(hold_micros);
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
                    *f = f.saturating_add(e.hold_micros);
                }
            }
            entries
        };
        Ok(reservation)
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
    turn: Option<(TurnBudget, u64)>,
    settled: bool,
}

impl Reservation {
    fn settle_turn(&mut self, actual_cost: u64) {
        if let Some((turn, held)) = self.turn.take() {
            let mut balance = turn.balance.lock_recover();
            balance.held = balance.held.saturating_sub(held);
            balance.spent = balance.spent.saturating_add(actual_cost);
        }
    }

    pub(super) fn reconcile(mut self, actual_cost: u64, cost_unknown: bool) -> Option<u64> {
        self.settled = true;
        self.settle_turn(actual_cost);
        if self.entries.is_empty() {
            return None;
        }
        let mut state = self.log.state.lock_recover();
        release_entries(&mut state.in_flight, &self.root, &self.entries);
        let Ok(days) = load_days(&mut state.people, &self.root) else {
            return None;
        };
        let mut first_total = None;
        for (index, entry) in self.entries.iter().enumerate() {
            // A late answer still costs its turn and releases its own hold.
            // It cannot reset a newer day or count toward the new limit.
            let Some(counted) = current_day(days, &entry.spender) else {
                continue;
            };
            counted.micros = counted.micros.saturating_add(actual_cost);
            if cost_unknown {
                counted.unknown_calls = counted.unknown_calls.saturating_add(1);
            }
            if index == 0 {
                first_total = Some(counted.micros);
            }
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
        self.settle_turn(0);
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
    in_flight: &mut BTreeMap<(PathBuf, String, String), u64>,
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
            *flight = flight.saturating_sub(entry.hold_micros);
            if *flight == 0 {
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
