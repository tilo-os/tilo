//! What this device is still waiting for, and from which device.
//!
//! A copy of a workspace that arrived by join can hold writes it cannot open yet: sealed under
//! keys its person's other device has not let it into, or under a genesis that lost and that the
//! writing device has to make again under the winner's keys. Until they open, a list read from
//! them (the person's devices, their workspaces) is short, and an empty list reads as none at
//! all. So the device says what it waits for and from whom, and a view shows "still arriving
//! from" that device rather than a list that looks complete.

use std::collections::{BTreeMap, BTreeSet};

use super::Workspaces;

/// The resource a device's daemon publishes this reading under.
pub const STILL_ARRIVING: &str = "so.tilo.device/still-arriving";

/// What this device is still waiting for, by the device it waits on.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct StillArriving {
    #[serde(default)]
    pub waits: Vec<Waiting>,
}

/// One device this device waits on, in one workspace.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Waiting {
    /// The workspace it waits in.
    pub workspace: String,
    /// The device it waits on, its key in lowercase hex.
    pub device: String,
    /// The name that device gave itself, as the workspace certifies it; empty when the workspace
    /// names it nowhere yet.
    pub label: String,
    /// What it waits for.
    pub what: WaitingFor,
    /// How many records it waits for (keys: one).
    pub count: u64,
}

/// What a device waits on another for.
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
#[serde(rename_all = "kebab-case")]
pub enum WaitingFor {
    /// The keys of its person's own records, which their other device holds: what it writes of
    /// its own meanwhile waits with them.
    Keys,
    /// Records that device wrote, which this device holds and cannot open yet.
    Records,
}

/// One wait: the workspace, the device waited on, and what for.
type Wait = (String, [u8; 32], WaitingFor);

/// The waits of one service's workspaces: what [`Workspaces::still_arriving`] reads.
#[derive(Default)]
pub(super) struct Arrivals {
    waits: std::sync::Mutex<BTreeMap<Wait, BTreeSet<String>>>,
    moved: tokio::sync::watch::Sender<u64>,
}

impl Arrivals {
    /// `workspace` waits on `device` for `what`, `item` among it: a record's document, or the
    /// keys themselves.
    pub(super) fn hold(&self, workspace: &str, device: [u8; 32], what: WaitingFor, item: &str) {
        let added = self
            .waits
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .entry((workspace.to_owned(), device, what))
            .or_default()
            .insert(item.to_owned());
        if added {
            self.moved();
        }
    }

    /// `item` of `workspace` arrived, from whichever device it was waited on.
    pub(super) fn arrived(&self, workspace: &str, what: WaitingFor, item: &str) {
        let mut removed = false;
        {
            let mut waits = self
                .waits
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            waits.retain(|(held, _, kind), items| {
                if held == workspace && *kind == what {
                    removed |= items.remove(item);
                }
                !items.is_empty()
            });
        }
        if removed {
            self.moved();
        }
    }

    fn moved(&self) {
        self.moved
            .send_modify(|moved| *moved = moved.wrapping_add(1));
    }

    fn waits(&self) -> Vec<(Wait, u64)> {
        self.waits
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .iter()
            .map(|(key, items)| (key.clone(), u64::try_from(items.len()).unwrap_or(u64::MAX)))
            .collect()
    }
}

impl Workspaces {
    /// What this device is still waiting for, by the device it waits on, each named as its
    /// workspace certifies it.
    #[must_use]
    pub fn still_arriving(&self) -> StillArriving {
        let waits = self
            .inner
            .arrivals
            .waits()
            .into_iter()
            .map(|((workspace, device, what), count)| {
                let label = self
                    .read_now(&workspace, |peer| {
                        peer.certificates()
                            .into_iter()
                            .find(|cert| cert.device_public_key == device)
                            .map(|cert| cert.device_label)
                    })
                    .and_then(|(_, label)| label)
                    .unwrap_or_default();
                Waiting {
                    workspace,
                    device: hex::encode(device),
                    label,
                    what,
                    count,
                }
            })
            .collect();
        StillArriving { waits }
    }

    /// Moves each time what [`Self::still_arriving`] reads may have.
    #[must_use]
    pub fn still_arriving_changed(&self) -> tokio::sync::watch::Receiver<u64> {
        self.inner.arrivals.moved.subscribe()
    }
}
