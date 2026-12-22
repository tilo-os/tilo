//! A disk the installer can write to, as one selectable row.

use tilo_ui_base::icons::Icon;
use ui::widget::ListRow;

use crate::backend::destination::disks::Disk;
use crate::setup::destination::control::{Bound, Control};
use tilo_ui_base::format::{Units, sized, sized_up};

pub fn capacity(disk: &Disk) -> String {
    if disk.size_bytes > 0 {
        sized(disk.size_bytes, Units::Binary)
    } else {
        disk.size.trim().to_string()
    }
}

/// Why Tilo cannot go on a disk at all: it is smaller than the room Tilo's partitions take.
pub fn too_small() -> String {
    crate::setup::strings::t_args(
        "installer-blocked-disk-too-small",
        &[(
            "minimum",
            tilo_ui_base::i18n::ArgValue::Text(sized_up(
                crate::backend::MIN_TARGET_BYTES,
                Units::Binary,
            )),
        )],
    )
}

fn unavailable(disk: &Disk) -> bool {
    disk.blocks_install() || disk.read_only || disk.too_small() || !disk.identity_ready()
}

fn notes(disk: &Disk) -> Vec<String> {
    let mut notes = Vec::new();
    if disk.hosts_staged_installer() {
        notes.push(crate::setup::strings::t("installer-prepared-drive"));
    } else if disk.is_system {
        notes.push(
            "Unavailable because this is the disk the live system is running from.".to_owned(),
        );
    }
    if disk.read_only {
        notes.push("Unavailable because this disk is read-only.".to_owned());
    }
    if disk.too_small() {
        notes.push(too_small());
    }
    if !disk.identity_ready() {
        notes.push(
            "Unavailable because the installer could not verify which physical disk this is. Refresh the disk list or reconnect it.".to_owned(),
        );
    }
    notes
}

pub fn disk_row(disk: &Disk, control: &Control, selected: bool) -> Bound {
    let model = disk.model.trim();
    let title = if model.is_empty() {
        crate::resource::CATALOG.t_args(
            "imager-storage-device",
            &[("size", tilo_ui_base::i18n::ArgValue::Text(capacity(disk)))],
        )
    } else {
        model.to_string()
    };
    let notes = notes(disk);
    let mut secondary = if disk.hosts_staged_installer() {
        disk.name.trim().to_owned()
    } else {
        crate::contents::drive_line(
            disk.name.trim(),
            disk.partitions.len(),
            &disk.partition_filesystems(),
        )
    };
    for note in &notes {
        secondary.push_str(". ");
        secondary.push_str(note.trim_end_matches('.'));
    }
    let fire = control.clone();
    let row = ListRow::new(disk.name.as_str(), title)
        .icon(if disk.removable {
            Icon::Usb
        } else {
            Icon::HardDrive
        })
        .secondary(secondary)
        .secondary_lines(if notes.is_empty() { 1 } else { 3 })
        .selected(selected)
        .checked(selected)
        .with_enabled(!unavailable(disk))
        .on_activate(move || fire.fire());
    // The fallback title already includes the capacity.
    let row = if model.is_empty() {
        row
    } else {
        row.meta(capacity(disk))
    };
    Bound::new(Box::new(row), [(control.effect().console_id(), control)]).activated_by_keys(control)
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use automerge::{AutoCommit, ROOT, ReadDoc};
    use taffy::TaffyTree;
    use tilo_ui_base::synthetic_input::named_key;
    use tilo_ui_base::theme::Theme;
    use tilo_ui_base::widget::Widget;
    use winit::keyboard::NamedKey;

    use super::*;
    use crate::setup::destination::control::Presses;
    use crate::setup::destination::effects::DestinationEffect;

    fn disk() -> Disk {
        Disk {
            size: "40.0 GiB".into(),
            partition_table: "gpt".into(),
            partition_table_uuid: "11111111-1111-1111-1111-111111111111".into(),
            major_minor: "252:16".into(),
            serial: "tilo-test-target".into(),
            ..Disk::blank("/dev/vdb", 40 * 1024 * 1024 * 1024)
        }
    }

    fn select() -> (Control, Presses) {
        Control::detached(DestinationEffect::SelectDisk {
            device: "/dev/vdb".into(),
        })
    }

    fn row(target: &Disk, selected: bool) -> Bound {
        disk_row(target, &select().0, selected)
    }

    fn assert_key_selects(key: NamedKey) {
        let (control, presses) = select();
        let mut row = disk_row(&disk(), &control, false);
        row.set_focus(true);
        let mut doc = AutoCommit::new();
        let mut taffy = TaffyTree::new();
        let mut node_map = HashMap::new();
        let node = row.build_layout(&mut taffy, &Theme::dark(), &mut node_map);
        ui::testing::Dispatch::new()
            .doc(&mut doc)
            .layout(&taffy, node)
            .send(&mut row, &named_key(key));
        assert!(
            presses.take().map(|press| press.effect)
                == Some(DestinationEffect::SelectDisk {
                    device: "/dev/vdb".into()
                })
        );
        assert_eq!(doc.length(ROOT), 0);
    }

    #[test]
    fn a_disk_row_never_reads_as_more_room_than_it_holds() {
        tilo_ui_base::format::region::install_here(
            Some(tilo_ui_base::format::RegionFormats::default()),
            None,
        );
        let mut disk = disk();
        // 29.87 GiB of room: it reads `29.8 GiB`, the room it holds, never `29.9 GiB`.
        disk.size_bytes = 32_070_000_000;
        assert_eq!(capacity(&disk), "29.8 GiB");
    }

    #[test]
    fn the_least_room_tilo_takes_reads_as_at_least_that_much() {
        tilo_ui_base::format::region::install_here(
            Some(tilo_ui_base::format::RegionFormats::default()),
            None,
        );
        // The minimum is a requirement, read through the upward rounding. The constant is a whole
        // 35 GiB today, so the string alone cannot separate it from rounding down; the assertion
        // pins the wording and fails if the message stops reading through the formatter.
        assert!(
            too_small().contains("35 GiB"),
            "a disk row says the least room: {}",
            too_small()
        );
    }

    #[test]
    fn disk_row_selection_is_one_action_for_keys_and_assistive_activation() {
        {
            assert_key_selects(NamedKey::Enter);
            assert_key_selects(NamedKey::Space);
        }
        {
            let mut target = disk();
            target.major_minor.clear();
            assert!(!row(&target, false).is_focusable());
        }
        {
            let (control, presses) = select();
            let mut row = disk_row(&disk(), &control, false);
            let mut doc = AutoCommit::new();

            crate::setup::destination::press(
                &mut row,
                &tilo_ui_base::a11y::Action::Activate,
                &mut doc,
            );
            assert!(
                presses.take().map(|press| press.effect)
                    == Some(DestinationEffect::SelectDisk {
                        device: "/dev/vdb".into()
                    })
            );
            assert_eq!(doc.length(ROOT), 0);
        }
        {
            let row = row(&disk(), false);
            let bindings = tilo_ui_base::widget::controls::control_action_bindings(&row);
            assert_eq!(bindings.len(), 1, "the row is listed as its select action");
            assert!(matches!(
                bindings[0].kind,
                tilo_ui_base::widget::ControlBindingKind::Action(_)
            ));
            assert_eq!(row.test_id(), Some("/dev/vdb"));
        }
    }

    #[test]
    fn disk_row_names_the_disk_and_every_barrier() {
        {
            let mut target = disk();
            target.model = "QEMU Fast Storage".into();
            target.wwn = "secret-wwn".into();
            let node = row(&target, true)
                .accessibility()
                .expect("disk selection semantics");
            // The row is named by its title; the disk and what it holds are said after it as its
            // description, so a person or an agent asking for the row by its model reaches it.
            assert_eq!(node.name.as_deref(), Some("QEMU Fast Storage"));
            let description = node.description.as_deref().unwrap_or_default();
            assert!(
                description.contains("/dev/vdb") && description.contains("Empty disk"),
                "{description}"
            );
            let value = node.value.as_deref().unwrap_or_default();
            assert!(value.contains("40 GiB"), "{value}");
            assert_eq!(node.state.checked, Some(true));
            assert!(!node.state.disabled);
            assert!(!description.contains("secret-wwn") && !description.contains("252:16"));
        }
        {
            let node = row(&disk(), false)
                .accessibility()
                .expect("disk selection semantics");
            assert_eq!(node.name.as_deref(), Some("40 GiB storage device"));
            let description = node.description.as_deref().unwrap_or_default();
            assert!(
                description.contains("/dev/vdb") && description.contains("Empty disk"),
                "{description}"
            );
            assert_eq!(node.state.checked, Some(false));
        }
        {
            let mut target = disk();
            target.is_system = true;
            target.read_only = true;
            target.major_minor.clear();
            let (control, presses) = select();
            let mut row = disk_row(&target, &control, false);

            let node = row.accessibility().expect("disabled disk semantics");
            let description = node.description.as_deref().expect("disabled reason");
            assert!(node.state.disabled);
            assert!(!row.is_focusable());
            assert!(description.contains("live system is running from"));
            assert!(description.contains("disk is read-only"));
            assert!(description.contains("could not verify which physical disk"));

            let mut doc = AutoCommit::new();
            assert!(!row.perform_action(
                &tilo_ui_base::a11y::Action::Activate,
                &[],
                &mut tilo_ui_base::widget::Edits::lend(&mut doc),
                &ROOT
            ));
            assert!(presses.take().is_none());
        }
        {
            let mut target = disk();
            target.size_bytes = 20 << 30;
            let row = row(&target, false);
            let node = row.accessibility().expect("too small disk semantics");
            assert!(node.state.disabled);
            assert!(!row.is_focusable());
            let description = node.description.as_deref().expect("too small reason");
            assert!(
                description.contains("too small: Tilo needs at least 35 GiB"),
                "{description}"
            );
        }
        {
            let mut target = disk();
            target.is_system = true;
            target.internal_plan = Some(crate::backend::destination::disks::GuidedAlongsidePlan {
                free_start_bytes: 1 << 30,
                free_size_bytes: 35 << 30,
                efi_start_bytes: 1 << 30,
                efi_size_bytes: 2 << 30,
                boot_start_bytes: 3 << 30,
                boot_size_bytes: 1 << 30,
                root_start_bytes: 4 << 30,
                root_size_bytes: 32 << 30,
            });
            let row = row(&target, false);
            let node = row.accessibility().expect("staged disk semantics");
            assert!(!node.state.disabled);
            assert!(row.is_focusable());
            let description = node.description.as_deref().expect("staged description");
            assert!(description.contains(&crate::setup::strings::t("installer-prepared-drive")));
            assert!(!description.contains("Unavailable"));
        }
    }
}
