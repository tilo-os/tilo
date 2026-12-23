use super::*;

fn occupied(filesystem: &str) -> Disk {
    let mut disk = Disk::samples().remove(0);
    disk.partitions.truncate(2);
    disk.partitions[1].filesystem = filesystem.into();
    disk.partitions[1].part_type = LINUX_FILESYSTEM_GUID.into();
    disk.partitions[1].label.clear();
    disk
}

fn fixture(filesystem: &str) -> (InstallerApp, AutoCommit, Arc<FakeBackend>) {
    let backend = FakeBackend::with_disks(vec![occupied(filesystem), Disk::samples().remove(1)]);
    let (mut app, doc) = app(&backend);
    app.step = Step::Disk;
    (app, doc, backend)
}

fn select(app: &mut InstallerApp, doc: &mut AutoCommit, device: &str) {
    let reply = invoke(
        app,
        doc,
        &format!("select-disk@installer.disk:{device}"),
        &json!({}),
    );
    assert!(refused(&reply).is_none(), "{reply}");
}

fn method(app: &mut InstallerApp, doc: &mut AutoCommit, method: &str) {
    let reply = invoke(app, doc, "set-method@installer", &json!({"method":method}));
    assert!(refused(&reply).is_none(), "{reply}");
}

macro_rules! filesystem_cases {
    ($module:ident, $filesystem:literal) => {
        mod $module {
            use super::*;

            tilo_test_env::scenario! {
                fn an_occupied_disks_method_follows_only_what_was_chosen_for_it;

                phase fresh_selection_keeps_existing_data;
                {
                    let (mut app, mut doc, _) = fixture($filesystem);
                    select(&mut app, &mut doc, "/dev/sda");
                    assert_eq!(app.install_method, InstallMethod::Alongside);
                    assert!(app.disk_method_choices.is_empty());
                }

                phase low_space_blocks_next_without_changing_method;
                {
                    let (mut app, mut doc, backend) = fixture($filesystem);
                    app.disks[0].partitions[1].size_bytes =
                        app.disks[0].size_bytes - app.disks[0].partitions[1].start_bytes - 1_048_576;
                    select(&mut app, &mut doc, "/dev/sda");
                    assert!(app.guided_alongside_plans().is_empty());
                    let reply = invoke(&mut app, &mut doc, "next@installer", &json!({}));
                    assert!(refused(&reply).is_some(), "{reply}");
                    assert_eq!(app.step, Step::Disk);
                    assert_eq!(app.install_method, InstallMethod::Alongside);
                    assert!(backend.installs.lock().unwrap().is_empty());
                }

                phase explicit_erase_survives_authenticated_refresh_but_not_confirmation;
                {
                    let (mut app, mut doc, _) = fixture($filesystem);
                    select(&mut app, &mut doc, "/dev/sda");
                    method(&mut app, &mut doc, "erase");
                    app.erase_confirmation.set("/dev/sda".into());
                    let reply = invoke(&mut app, &mut doc, "refresh-disks@installer", &json!({}));
                    assert!(refused(&reply).is_none(), "{reply}");
                    assert_eq!(app.selected_disk, Some(0));
                    assert_eq!(app.install_method, InstallMethod::Erase);
                    assert_eq!(local_text(&app.erase_confirmation), "");
                    assert!(!app.destructive_confirmation_ready());
                }

                phase another_occupied_disk_does_not_inherit_erase;
                {
                    let (mut app, mut doc, _) = fixture($filesystem);
                    let mut other = occupied($filesystem);
                    other.name = "/dev/sdb".into();
                    other.major_minor = "8:16".into();
                    other.serial = "SECOND-DISK".into();
                    app.disks.push(other);
                    select(&mut app, &mut doc, "/dev/sda");
                    method(&mut app, &mut doc, "erase");
                    select(&mut app, &mut doc, "/dev/sdb");
                    assert_eq!(app.install_method, InstallMethod::Alongside);
                    select(&mut app, &mut doc, "/dev/sda");
                    assert_eq!(app.install_method, InstallMethod::Erase);
                }

                phase replacement_at_same_path_does_not_inherit_erase;
                {
                    let (mut app, mut doc, _) = fixture($filesystem);
                    select(&mut app, &mut doc, "/dev/sda");
                    method(&mut app, &mut doc, "erase");
                    let mut replacement = app.disks.clone();
                    replacement[0].serial = "REPLACEMENT-DISK".into();
                    app.refresh_disks_with(replacement);
                    assert_eq!(app.selected_disk, None);
                    select(&mut app, &mut doc, "/dev/sda");
                    assert_eq!(app.install_method, InstallMethod::Alongside);
                }

                phase row_and_method_controls_record_disk_bound_intent;
                {
                    let (mut app, doc, _) = fixture($filesystem);
                    app.control(DestinationEffect::SelectDisk {
                        device: "/dev/sda".into(),
                    })
                    .fire();
                    app.sync(&doc, &automerge::ROOT);
                    assert_eq!(app.install_method, InstallMethod::Alongside);
                    app.control(DestinationEffect::SetMethod {
                        method: "erase".into(),
                    })
                    .fire();
                    app.sync(&doc, &automerge::ROOT);
                    assert_eq!(app.install_method, InstallMethod::Erase);
                    app.control(DestinationEffect::RefreshDisks).fire();
                    app.sync(&doc, &automerge::ROOT);
                    assert_eq!(app.selected_disk, Some(0));
                    assert_eq!(app.install_method, InstallMethod::Erase);
                    assert_eq!(app.disk_method_choices.len(), 1);
                }

                phase automatic_alongside_rechecks_geometry_after_refresh;
                {
                    let (mut app, mut doc, _) = fixture($filesystem);
                    select(&mut app, &mut doc, "/dev/sda");
                    assert!(!app.guided_alongside_plans().is_empty());
                    let mut disks = app.disks.clone();
                    disks[0].partitions[1].size_bytes =
                        disks[0].size_bytes - disks[0].partitions[1].start_bytes - 1_048_576;
                    app.refresh_disks_with(disks);
                    assert_eq!(app.selected_disk, Some(0));
                    assert_eq!(app.install_method, InstallMethod::Alongside);
                    assert!(app.guided_alongside_plans().is_empty());
                    assert!(!app.selected_disk_can_install_alongside());
                }
            }

        }
    };
}

filesystem_cases!(ext4, "ext4");
filesystem_cases!(btrfs, "btrfs");
filesystem_cases!(luks, "crypto_LUKS");
filesystem_cases!(ntfs, "ntfs");
filesystem_cases!(lvm, "LVM2_member");

tilo_test_env::scenario! {
    fn a_disk_method_choice_is_bound_to_the_disk_it_was_made_for;

    phase blank_disk_defaults_to_erase_without_inheriting_alongside;
    {
        let (mut app, mut doc, _) = fixture("ext4");
        select(&mut app, &mut doc, "/dev/sda");
        method(&mut app, &mut doc, "alongside");
        select(&mut app, &mut doc, "/dev/nvme0n1");
        assert_eq!(app.install_method, InstallMethod::Erase);
    }

    phase blank_disk_manual_alongside_survives_refresh;
    {
        let (mut app, mut doc, _) = fixture("ext4");
        select(&mut app, &mut doc, "/dev/nvme0n1");
        method(&mut app, &mut doc, "alongside");
        app.refresh_disks_with(app.disks.clone());
        assert_eq!(app.selected_disk, Some(1));
        assert_eq!(app.install_method, InstallMethod::Alongside);
    }

    phase reorder_preserves_identity_not_disk_index;
    {
        let (mut app, mut doc, _) = fixture("ext4");
        select(&mut app, &mut doc, "/dev/sda");
        method(&mut app, &mut doc, "erase");
        let mut disks = app.disks.clone();
        disks.reverse();
        app.refresh_disks_with(disks);
        assert_eq!(app.selected_disk, Some(1));
        assert_eq!(app.install_method, InstallMethod::Erase);
    }

    phase read_only_refresh_revokes_selection_and_preflight;
    {
        let (mut app, mut doc, _) = fixture("ext4");
        select(&mut app, &mut doc, "/dev/sda");
        method(&mut app, &mut doc, "erase");
        app.storage_preflight_passed = true;
        let mut disks = app.disks.clone();
        disks[0].read_only = true;
        app.refresh_disks_with(disks);
        assert_eq!(app.selected_disk, None);
        assert!(!app.storage_preflight_passed);
        let reply = invoke(
            &mut app,
            &mut doc,
            "select-disk@installer.disk:/dev/sda",
            &json!({}),
        );
        assert!(refused(&reply).is_some(), "{reply}");
    }

    phase a_disk_too_small_for_tilo_is_marked_and_refused_before_begin;
    {
        let (mut app, mut doc, _) = fixture("ext4");
        let mut disks = app.disks.clone();
        disks[0].size_bytes = crate::backend::MIN_TARGET_BYTES - 1;
        app.refresh_disks_with(disks);
        let reply = invoke(
            &mut app,
            &mut doc,
            "select-disk@installer.disk:/dev/sda",
            &json!({}),
        );
        let reason = reply.pointer("/error/message").and_then(Value::as_str).unwrap_or_default();
        assert!(
            reason.contains("too_small: This disk is too small: Tilo needs at least 35 GiB"),
            "{reply}"
        );
        assert_eq!(app.selected_disk, None);

        let mut disks = app.disks.clone();
        disks[0].size_bytes = crate::backend::MIN_TARGET_BYTES;
        app.refresh_disks_with(disks);
        select(&mut app, &mut doc, "/dev/sda");
        assert_eq!(app.selected_disk, Some(0));
    }

    phase missing_hardware_identity_never_remembers_erase;
    {
        let (mut app, mut doc, _) = fixture("ext4");
        let verified = app.disks.clone();
        app.disks[0].serial.clear();
        app.disks[0].wwn.clear();
        let reply = invoke(
            &mut app,
            &mut doc,
            "select-disk@installer.disk:/dev/sda",
            &json!({}),
        );
        assert!(refused(&reply).is_some(), "{reply}");
        assert!(app.selected_disk.is_none());
        method(&mut app, &mut doc, "erase");
        assert!(app.disk_method_choices.is_empty());
        app.refresh_disks_with(verified);
        select(&mut app, &mut doc, "/dev/sda");
        assert_eq!(app.install_method, InstallMethod::Alongside);
    }

    phase repartitioned_disk_requires_fresh_method_choice;
    {
        let (mut app, mut doc, _) = fixture("ext4");
        select(&mut app, &mut doc, "/dev/sda");
        method(&mut app, &mut doc, "erase");
        let mut disks = app.disks.clone();
        disks[0].partition_table_uuid = "new-table".into();
        app.refresh_disks_with(disks);
        select(&mut app, &mut doc, "/dev/sda");
        assert_eq!(app.install_method, InstallMethod::Alongside);
    }

    phase remembered_erase_still_requires_a_new_semantic_confirmation;
    {
        let (mut app, mut doc, backend) = fixture("ext4");
        select(&mut app, &mut doc, "/dev/sda");
        method(&mut app, &mut doc, "erase");
        app.erase_confirmation.set("/dev/sda".into());
        app.refresh_disks_with(app.disks.clone());
        app.step = Step::Review;
        app.username.set("owner".into());
        *app.password.lock().unwrap() = SECRET.into();
        *app.password_confirmation.lock().unwrap() = SECRET.into();
        app.recovery_ack = true;
        let reply = invoke(&mut app, &mut doc, "begin@installer.review", &json!({}));
        assert_eq!(
            refused(&reply),
            Some("action_confirmation_required"),
            "{reply}"
        );
        assert!(backend.installs.lock().unwrap().is_empty());
    }

    phase no_selected_disk_cannot_create_a_global_erase_preference;
    {
        let (mut app, mut doc, _) = fixture("ext4");
        method(&mut app, &mut doc, "erase");
        select(&mut app, &mut doc, "/dev/sda");
        assert_eq!(app.install_method, InstallMethod::Alongside);
        assert!(app.disk_method_choices.is_empty());
    }
}
