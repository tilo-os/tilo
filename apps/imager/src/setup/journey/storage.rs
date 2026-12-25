//! Read-only host inspection and the existing staging planner. No helper writes.
use std::sync::mpsc::{self, Receiver};

use super::super::staging::{self, planning_requirements as requirements, probe};
use crate::backend::plan;

pub(super) struct Storage {
    pub facts: Option<probe::HostFacts>,
    /// Whole-disk budget shown by both controls. Saved preferences and the
    /// staging API still use the permanent target size, excluding setup.
    pub budget: tilo_ui_base::LocalState<f64>,
    pub plan: Option<Result<plan::Plan, plan::PlanError>>,
    pub bounds: Option<(u64, u64)>,
    pub without_resize_gib: Option<u64>,
    pub details: bool,
    worker: Option<Receiver<probe::HostFacts>>,
    /// A preference is never a plan. Only a fresh probe can apply it.
    pub preferred_gib: Option<u64>,
    selected: u64,
}

impl Default for Storage {
    fn default() -> Self {
        let selected = staging::DEFAULT_TARGET_BYTES >> 30;
        Self {
            facts: None,
            budget: tilo_ui_base::LocalState::new(0.0),
            plan: None,
            bounds: None,
            without_resize_gib: None,
            details: false,
            worker: None,
            preferred_gib: None,
            selected,
        }
    }
}

/// Round up the aligned staging extents so a fractional GiB never makes
/// the disk change exceed the whole-GiB budget shown in the picker.
pub(super) fn setup_gib(plan: &plan::Plan) -> u64 {
    super::super::internal_install_flow::staging_bytes(plan).div_ceil(1 << 30)
}

impl Storage {
    pub fn checking(&self) -> bool {
        self.worker.is_some()
    }

    pub fn check(&mut self) {
        self.check_with(false);
    }

    pub fn review_capacity(&mut self) {
        self.check_with(true);
    }

    fn check_with(&mut self, elevated: bool) {
        if self.checking() {
            return;
        }
        let (tx, rx) = mpsc::channel();
        self.worker = Some(rx);
        self.facts = None;
        self.bounds = None;
        self.plan = None;
        std::thread::spawn(move || {
            let _ = tx.send(if elevated {
                staging::capacity_probe::review()
            } else {
                probe::probe()
            });
        });
    }

    pub fn poll(&mut self) -> bool {
        if let Some(worker) = &self.worker {
            match worker.try_recv() {
                Ok(facts) => {
                    self.worker = None;
                    self.accept(facts);
                    return true;
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.worker = None;
                    self.accept(probe::HostFacts::unsupported(
                        probe::Blocker::DiskUnsupported,
                    ));
                    return true;
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        let Some(Ok(plan)) = &self.plan else {
            return false;
        };
        let setup = setup_gib(plan);
        let budget = self.budget.get().round() as u64;
        budget != self.selected + setup && self.set_size(budget.saturating_sub(setup)).is_ok()
    }

    pub fn accept(&mut self, facts: probe::HostFacts) {
        self.facts = Some(facts);
        self.bounds = None;
        self.without_resize_gib = None;
        let Some(basis) = self.facts.as_ref().and_then(|facts| facts.basis.as_ref()) else {
            self.plan = None;
            return;
        };
        // If even the minimum does not fit, report that minimum. Planning
        // the default or a saved size here would inflate the shortfall.
        let bounds = match plan::target_bounds(basis, requirements(0)) {
            Ok(bounds) => bounds,
            Err(error) => {
                self.plan = Some(Err(error));
                return;
            }
        };
        let min = bounds.min_bytes.div_ceil(1 << 30);
        let max = bounds.max_bytes >> 30;
        self.bounds = (min <= max).then_some((min, max));
        if let Some((min, max)) = self.bounds {
            let free = bounds.without_resize_bytes >> 30;
            self.without_resize_gib = (free >= min).then_some(free);
            // A stale choice must not turn into a request for the whole disk.
            self.preferred_gib = self.preferred_gib.filter(|gib| (min..=max).contains(gib));
            self.selected = self.preferred_gib.unwrap_or_else(|| {
                (staging::DEFAULT_TARGET_BYTES >> 30)
                    .clamp(min, self.without_resize_gib.unwrap_or(max))
            });
        }
        self.recompute();
    }

    pub fn set_size(&mut self, gib: u64) -> Result<(), &'static str> {
        let (min, max) = self.bounds.ok_or("installer-preview-storage-unavailable")?;
        if !(min..=max).contains(&gib) {
            return Err("installer-preview-storage-range-error");
        }
        self.preferred_gib = Some(gib);
        self.selected = gib;
        self.recompute();
        Ok(())
    }

    fn recompute(&mut self) {
        self.plan = self
            .facts
            .as_ref()
            .and_then(|facts| facts.basis.as_ref())
            .map(|basis| {
                let selected = self.selected << 30;
                if selected < crate::backend::MIN_TARGET_BYTES {
                    Err(plan::PlanError::InsufficientSpace {
                        needed_bytes: crate::backend::MIN_TARGET_BYTES,
                        available_bytes: selected,
                    })
                } else {
                    let requirements = requirements(selected);
                    let plan = plan::compute(basis, requirements)?;
                    crate::backend::plan::admit_reviewed(&plan, requirements)?;
                    Ok(plan)
                }
            });
        if let Some(Ok(plan)) = &self.plan {
            self.budget.set((self.selected + setup_gib(plan)) as f64);
        }
    }

    /// Admission uses the same retained placement checker as review, not the
    /// presence of a cached successful preview alone.
    pub fn admit(&self) -> Result<(), plan::PlanError> {
        let plan = self
            .plan
            .as_ref()
            .ok_or_else(|| {
                plan::PlanError::Unsupported("Review storage capacity before continuing".into())
            })?
            .as_ref()
            .map_err(Clone::clone)?;
        crate::backend::plan::admit_reviewed(plan, requirements(self.selected << 30))
    }

    /// Free space inside a filesystem only helps when the planner can shrink it.
    pub fn shortfall(&self) -> Option<(&plan::PlanError, &'static str)> {
        let error = self.plan.as_ref()?.as_ref().err()?;
        let plan::PlanError::InsufficientSpace { needed_bytes, .. } = error else {
            return None;
        };
        let basis = self.facts.as_ref()?.basis.as_ref()?;
        let guidance = if basis.disk.size_bytes <= *needed_bytes {
            "installer-storage-small-disk"
        } else if basis.system_volume.is_some() || basis.linux_btrfs_volume.is_some() {
            "installer-preview-storage-shortfall"
        } else {
            "installer-storage-no-resize"
        };
        Some((error, guidance))
    }

    pub fn selected(&self) -> u64 {
        self.selected
    }

    /// Captures use a partitioned disk and the production planner, never host I/O.
    pub fn stage(&mut self) {
        use crate::backend::platform::{Disk, Partition};
        self.accept(probe::HostFacts {
            basis: Some(plan::Basis {
                linux_btrfs_volume: None,
                disk: Disk {
                    id: "capture-disk".into(),
                    guid: "11111111-2222-4333-8444-555555555555".into(),
                    size_bytes: 512 << 30,
                    sector_bytes: 512,
                    first_usable_lba: 34,
                    last_usable_lba: (512_u64 << 30) / 512 - 34,
                    partitions: vec![Partition {
                        number: 1,
                        guid: "aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee".into(),
                        type_guid: "0fc63daf-8483-4772-8e79-3d69d8477de4".into(),
                        first_lba: 2048,
                        last_lba: (128_u64 << 30) / 512 - 1,
                    }],
                },
                system_volume: None,
                firmware: plan::FirmwareFacts {
                    uefi: true,
                    secure_boot: false,
                    boot_current: Some("0001".into()),
                    boot_order: vec!["0001".into()],
                    boot_next: None,
                },
            }),
            bitlocker_protected: false,
            blockers: Vec::new(),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    tilo_test_env::scenario! {
        fn storage_admits_only_the_reviewed_plan;

        phase admission_refuses_shortage_and_modified_review_geometry;
        {
            let mut storage = Storage::default();
            storage.stage();
            assert!(storage.admit().is_ok());
            storage
                .plan
                .as_mut()
                .unwrap()
                .as_mut()
                .unwrap()
                .target_extent
                .first_lba += 2048;
            assert!(storage.admit().is_err());
        }

    }
}
