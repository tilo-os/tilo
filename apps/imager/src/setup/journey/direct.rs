//! The direct route: Full Tilo installed beside the system the person is using.
use super::native::NativeSetup;
use super::{Destination, InstallerPreview, Page};
use tilo_ui_base::format::{Formats, Units, sized, sized_of, sized_up};

/// The size picker and final review describe the same planned disk change.
pub(super) fn partition_effect(plan: &crate::backend::plan::Plan) -> String {
    use crate::setup::strings::{t, t_args};
    if let Some(shrink) = &plan.shrink {
        let partition = plan
            .basis
            .disk
            .partitions
            .iter()
            .find(|p| crate::backend::same_guid(&p.guid, &shrink.partition_guid))
            .expect("the reviewed shrink partition belongs to the probed disk");
        t_args(
            "installer-review-resize",
            &[
                ("partition", partition.number.to_string().into()),
                ("before", sized(shrink.from_bytes, Units::Gibibytes).into()),
                ("after", sized(shrink.to_bytes, Units::Gibibytes).into()),
            ],
        )
    } else {
        t("installer-review-unallocated")
    }
}

/// The verified download may need less staging space. The review sets the
/// upper bound on what the installer can take from the disk.
fn allocation(plan: &crate::backend::plan::Plan) -> (u64, u64) {
    use crate::setup::internal_install_flow::{staging_bytes, target_extent_bytes};
    let temporary = staging_bytes(plan);
    let total = target_extent_bytes(plan).saturating_add(temporary);
    (total, temporary)
}

pub(super) fn space_needed(plan: &crate::backend::plan::Plan) -> String {
    let (total, temporary) = allocation(plan);
    crate::setup::strings::t_args(
        "installer-storage-total",
        &[
            ("total", sized_up(total, Units::Gibibytes).into()),
            ("temporary", sized_up(temporary, Units::Gibibytes).into()),
        ],
    )
}

pub(super) fn disk_capacity(bytes: u64) -> String {
    crate::setup::strings::t_args(
        "installer-preview-storage-capacity",
        &[("capacity", sized(bytes, Units::Binary).into())],
    )
}

pub(super) fn disk_line(label: &str, amount: impl super::Widget + 'static) -> super::Row {
    use super::{Text, TextRole};
    disk_row(Text::new(label).with_role(TextRole::Label), amount)
}

fn disk_row(
    label: impl super::Widget + 'static,
    amount: impl super::Widget + 'static,
) -> super::Row {
    super::Row::new()
        .with_justify(taffy::JustifyContent::SpaceBetween)
        .with_align_items(taffy::AlignItems::Center)
        .push(Box::new(label))
        .push(Box::new(amount))
}

fn allocated_bytes(plan: &crate::backend::plan::Plan) -> u64 {
    let disk = &plan.basis.disk;
    disk.partitions
        .iter()
        .map(|part| part.extent().lbas() * disk.sector_bytes)
        .sum()
}

fn retained_bytes(plan: &crate::backend::plan::Plan) -> u64 {
    allocated_bytes(plan)
        - plan
            .shrink
            .as_ref()
            .map_or(0, |s| s.from_bytes - s.to_bytes)
}

/// The same upper bound as final review, with setup space included.
pub(super) fn drive_preview(plan: &crate::backend::plan::Plan) -> ui::widget::Column {
    use super::{
        Row, Text, TextRole,
        illustration::{DiskSpace, SetupArt},
        layout, t, t_args,
    };
    let (total, temporary) = allocation(plan);
    let impact = t_args(
        "installer-storage-allocation",
        &[("total", sized_up(total, Units::Gibibytes).into())],
    );
    let setup = t_args(
        "installer-storage-setup-amount",
        &[("temporary", sized_up(temporary, Units::Gibibytes).into())],
    );
    let retained = retained_bytes(plan);
    let disk = &plan.basis.disk;
    // Count GPT-usable sectors only, excluding space inside filesystems.
    let usable = (disk.last_usable_lba - disk.first_usable_lba + 1) * disk.sector_bytes;
    let remaining = usable - retained - total;
    let entry = |space, label: &str, value: Text| {
        let key = Row::new()
            .no_wrap()
            .with_intrinsic_width()
            .with_align_items(taffy::AlignItems::Center)
            .push(Box::new(SetupArt::key(space)))
            .push(Box::new(Text::new(&t(label)).with_role(TextRole::Label)));
        disk_row(key, value)
    };
    // The explanation can gain lines as the size changes. Keep it below
    // the picker so the controls stay under the pointer.
    let summary = layout::related()
        .push(Box::new(disk_line(
            &t("installer-storage-setup"),
            Text::new(&setup).with_id("installer.storage.temporary"),
        )))
        .push(Box::new(
            Text::new(&t("installer-storage-reclaim")).with_role(TextRole::Caption),
        ));
    let distribution = layout::related()
        .push(Box::new(
            Text::new(&partition_effect(plan)).with_id("installer.storage.effect"),
        ))
        .push(Box::new(SetupArt::drive(plan, true)))
        .push(Box::new(entry(
            DiskSpace::Tilo,
            "installer-storage-after",
            Text::new(&impact)
                .with_role(TextRole::Subheading)
                .tone(tilo_ui_base::widget::Tone::Info)
                .with_id("installer.storage.impact"),
        )))
        .push(Box::new(entry(
            DiskSpace::Existing,
            "installer-storage-retained",
            Text::new(&sized(retained, Units::Binary)).with_id("installer.storage.retained"),
        )))
        .push(Box::new(entry(
            DiskSpace::Unallocated,
            "installer-storage-unallocated",
            Text::new(&Formats::current().sized_down(remaining, Units::Binary))
                .with_id("installer.storage.unallocated"),
        )));
    layout::stack()
        .with_rhythm(super::Rhythm::Group)
        .push(Box::new(summary))
        .push(Box::new(distribution))
}

pub(super) fn disk_details(plan: &crate::backend::plan::Plan) -> ui::widget::Column {
    use super::{Text, illustration::SetupArt, layout, t};
    let disk = &plan.basis.disk;
    let allocated = allocated_bytes(plan);
    let used = sized_of(allocated, disk.size_bytes, Units::Binary);
    layout::related()
        .push(Box::new(disk_line(
            &t("installer-storage-before"),
            Text::new(&used).with_id("installer.storage.before"),
        )))
        .push(Box::new(SetupArt::drive(plan, false)))
}

impl InstallerPreview {
    /// The reviewed, secret-free installation preferences: the person's
    /// choices on top of the imager's own profile, without any password.
    pub(super) fn install_profile(&self) -> Result<crate::model::InstallProfile, &'static str> {
        let mut profile = self.install_preferences.clone();
        profile.device_label.clone_from(&self.journey.device_name);
        profile.purpose.clone_from(&self.journey.purpose);
        profile.user.password.clear();
        profile.encryption_passphrase.clear();
        profile
            .validate_media_profile()
            .map_err(|_| "installer-preview-install-profile-invalid")?;
        Ok(profile)
    }

    pub(super) fn direct_available(&self) -> bool {
        self.direct_blocker().is_none()
    }

    pub(super) fn direct_blocker(&self) -> Option<String> {
        use crate::setup::strings::t;
        let key = if !self.live
            || self.journey.page != Page::Review
            || self.journey.destination != Some(Destination::Computer)
        {
            "installer-review-not-ready"
        } else if !crate::setup::internal_install_flow::live_install_allowed() {
            "installer-preview-storage-release-blocked"
        } else {
            return self.direct_storage_blocker();
        };
        Some(t(key))
    }

    fn direct_storage_blocker(&self) -> Option<String> {
        use crate::setup::strings::t;
        let key = if let Some(facts) = &self.storage.facts {
            if !facts.offers_full_os() {
                return Some(
                    facts
                        .blockers
                        .iter()
                        .find(|blocker| !blocker.has_remedy())
                        .map_or_else(
                            || t("installer-review-storage-pending"),
                            |blocker| {
                                crate::setup::internal_install_flow::blocker_text(
                                    *blocker,
                                    facts.basis.as_ref().map_or(
                                        crate::setup::model::HostOs::Other,
                                        |basis| match basis.host_os() {
                                            crate::backend::plan::HostOs::Linux => {
                                                crate::setup::model::HostOs::Linux
                                            }
                                            crate::backend::plan::HostOs::Windows => {
                                                crate::setup::model::HostOs::Windows
                                            }
                                        },
                                    ),
                                )
                            },
                        ),
                );
            }
            if let Err(error) = self.storage.admit() {
                if let crate::backend::plan::PlanError::InsufficientSpace {
                    needed_bytes,
                    available_bytes,
                } = error
                {
                    let format = Formats::current();
                    let needed = format.sized_up(needed_bytes, Units::Binary);
                    let available = format.sized_down(available_bytes, Units::Binary);
                    return Some(crate::setup::strings::t_args(
                        "installer-review-storage-shortfall",
                        &[("needed", needed.into()), ("available", available.into())],
                    ));
                }
                "installer-review-storage-pending"
            } else {
                return None;
            }
        } else {
            "installer-review-storage-pending"
        };
        Some(t(key))
    }

    pub(super) fn review_storage_summary(&self) -> Option<String> {
        self.storage.admit().ok()?;
        let plan = self.storage.plan.as_ref()?.as_ref().ok()?;
        Some(format!("{} {}", space_needed(plan), partition_effect(plan)))
    }

    /// Hand the reviewed installation to the native Full Tilo setup. The
    /// person's password and workspace are set when the installed system first
    /// starts.
    pub(super) fn prepare_direct(&mut self) -> Result<(), &'static str> {
        if !self.direct_available() {
            return Err("installer-preview-storage-unavailable");
        }
        let profile = self.install_profile()?;
        let facts = self
            .storage
            .facts
            .clone()
            .ok_or("installer-preview-storage-unavailable")?;
        let plan = self
            .storage
            .plan
            .as_ref()
            .and_then(|plan| plan.as_ref().ok())
            .cloned()
            .ok_or("installer-preview-storage-unavailable")?;
        let native =
            NativeSetup::from_guided_review(crate::setup::internal_install_flow::ReviewedFullOs {
                facts,
                plan,
                profile,
                deferred: true,
            })
            .map_err(|_| "installer-preview-direct-review-unavailable")?;
        self.open_native(native, false);
        Ok(())
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    tilo_test_env::scenario! {
        fn the_direct_installation_follows_the_review_and_the_chosen_name;

        phase review_allocation_tracks_selected_space_and_method_without_granting_approval;
        {
            use crate::setup::strings::{t, t_args};
            use tilo_ui_base::theme::Theme;
            let mut preview = InstallerPreview::default();
            preview.journey.page = Page::Review;
            preview.journey.destination = Some(Destination::Computer);
            assert_eq!(
                preview.direct_storage_blocker(),
                Some(t("installer-review-storage-pending"))
            );
            assert!(preview.review_storage_summary().is_none());
            preview.storage.accept(crate::setup::staging::probe::HostFacts {
                basis: Some(crate::backend::plan::tests::windows_basis(2048, 500, 100, false)),
                bitlocker_protected: false,
                blockers: Vec::new(),
            });
            for size in [80, 120, 1024, 1025] {
                preview.storage.set_size(size).unwrap();
                let body = preview.body(&Theme::default());
                let row =
                    super::super::harness::control(&body, "installer.review.storage").unwrap();
                let node = row.accessibility().unwrap();
                let impact = super::super::harness::control(&body, "installer.review.impact").unwrap();
                let summary = impact.accessibility().unwrap().name.unwrap();
                assert!(summary.contains(&sized((size + 42) << 30, Units::Gibibytes)));
                assert!(summary.contains(&t("installer-review-unallocated")));
                assert!(format!("{node:?}").contains(&Formats::current().count(size)));
            }
            let basis = crate::backend::plan::tests::windows_basis(512, 500, 100, false);
            preview.storage.accept(crate::setup::staging::probe::HostFacts {
                basis: Some(basis),
                bitlocker_protected: false,
                blockers: Vec::new(),
            });
            preview.storage.set_size(120).unwrap();
            let shrink = preview
                .storage
                .plan
                .as_ref()
                .unwrap()
                .as_ref()
                .unwrap()
                .shrink
                .as_ref()
                .unwrap();
            let resize = t_args(
                "installer-review-resize",
                &[
                    ("partition", "3".into()),
                    ("before", sized(shrink.from_bytes, Units::Gibibytes).into()),
                    ("after", sized(shrink.to_bytes, Units::Gibibytes).into()),
                ]
            );
            assert!(preview.review_storage_summary().unwrap().contains(&resize));
            preview.journey.page = Page::Storage;
            let body = preview.body(&Theme::default());
            let effect = super::super::harness::control(&body, "installer.storage.effect").unwrap();
            assert_eq!(effect.accessibility().unwrap().name, Some(resize));
            preview.journey.page = Page::Review;
            preview
                .storage
                .plan
                .as_mut()
                .unwrap()
                .as_mut()
                .unwrap()
                .target_extent
                .first_lba += 2048;
            assert!(preview.storage.admit().is_err());
            assert!(preview.review_storage_summary().is_none());
            assert_eq!(
                preview.direct_storage_blocker(),
                Some(t("installer-review-storage-pending"))
            );
            assert!(!preview.direct_available());
            assert_eq!(
                preview.prepare_direct(),
                Err("installer-preview-storage-unavailable")
            );
            assert!(preview.native.is_none());
            preview.journey.edit("storage").unwrap();
            assert_eq!(preview.journey.page, Page::Storage);
            assert!(preview.journey.saving_edit());
        }

        phase live_review_blocker_matches_disabled_action_and_devices_edit_says_save;
        {
            use crate::setup::strings::t;
            use tilo_ui_base::theme::Theme;
            let mut env = tilo_test_env::ScopedEnv::new();
            env.set("TILO_IMAGER_ALLOW_INTERNAL_INSTALL", "1");
            let mut preview = InstallerPreview {
                live: true,
                ..Default::default()
            };
            preview.journey.page = Page::Review;
            preview.journey.destination = Some(Destination::Computer);
            let root = preview.composition(&Theme::default());
            let control = super::super::harness::control;
            assert!(
                control(root.as_ref(), "installer.prepare-direct")
                    .unwrap()
                    .accessibility()
                    .unwrap()
                    .state
                    .disabled
            );
            assert_eq!(
                preview.direct_blocker(),
                Some(t("installer-review-storage-pending"))
            );
            let blocker = control(root.as_ref(), "installer.review.blocker")
                .unwrap()
                .accessibility()
                .unwrap();
            assert_eq!(
                blocker.name.as_deref(),
                Some(t("installer-review-storage-pending").as_str())
            );
            assert!(control(root.as_ref(), "installer.review.storage").is_some());
            preview.journey.edit("devices").unwrap();
            assert!(preview.journey.saving_edit());
            let root = preview.composition(&Theme::default());
            let next = control(root.as_ref(), "installer.next")
                .unwrap()
                .accessibility()
                .unwrap();
            assert_eq!(
                next.name.as_deref(),
                Some(t("installer-preview-save").as_str())
            );
        }

        phase direct_refuses_missing_review_without_discarding_choices;
        {
            let mut preview = InstallerPreview {
                live: true,
                ..Default::default()
            };
            preview.journey.page = Page::Storage;
            preview.journey.destination = Some(Destination::Computer);
            preview.journey.device_name = "Chosen name".into();
            preview.journey.password = "private chosen password".into();
            assert_eq!(
                preview.prepare_direct(),
                Err("installer-preview-storage-unavailable")
            );
            assert_eq!(preview.journey.device_name, "Chosen name");
            assert_eq!(preview.journey.password, "private chosen password");
            assert!(preview.native.is_none());
        }

        phase chosen_device_name_reaches_the_media_profile;
        {
            let mut preview = InstallerPreview::default();
            preview.journey.device_name = "Ada’s workstation 🌿".into();
            let draft = preview.install_profile().unwrap();
            assert_eq!(draft.device_label, preview.journey.device_name);
            let media = crate::setup::staging::handoff::profile_from_install(&draft).unwrap();
            assert_eq!(media["device_label"], preview.journey.device_name);
            preview.journey.device_name = "é".repeat(32);
            assert_eq!(
                preview.install_profile().unwrap().device_label,
                preview.journey.device_name
            );
            preview.journey.device_name = "é".repeat(33);
            assert!(preview.install_profile().is_err());
            assert_eq!(preview.journey.device_name.len(), 66);
            preview.journey.device_name = "invalid\nname".into();
            assert!(preview.install_profile().is_err());
        }

        phase install_preferences_carry_no_passwords;
        {
            let mut preview = InstallerPreview::default();
            preview.install_preferences.user.password = "must not travel".into();
            preview.install_preferences.encryption_passphrase = "also private".into();
            let profile = preview.install_profile().unwrap();
            assert!(profile.user.password.is_empty());
            assert!(profile.encryption_passphrase.is_empty());
            preview.install_preferences.user.username = "root".into();
            assert!(preview.install_profile().is_err());
        }
    }
}
