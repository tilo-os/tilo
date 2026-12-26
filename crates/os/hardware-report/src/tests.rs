use super::assemble::assemble;
use super::*;

fn write(root: &std::path::Path, path: &str, contents: &str) {
    let path = root.join(path);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, contents).unwrap();
}

#[cfg(unix)]
fn link(root: &std::path::Path, target: &str, path: &str) {
    let path = root.join(path);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let target = root.join(target);
    std::fs::create_dir_all(&target).unwrap();
    std::os::unix::fs::symlink(target, path).unwrap();
}

#[cfg(target_os = "linux")]
#[allow(
    clippy::too_many_lines,
    reason = "one machine's sysfs, written out file by file"
)]
fn hybrid_laptop() -> tempfile::TempDir {
    let root = tempfile::tempdir().unwrap();
    for (name, value) in [
        ("sys_vendor", "Test Vendor"),
        ("product_name", "Test Laptop 15"),
        ("product_version", "1.0"),
        ("product_sku", "SKU-1"),
        ("board_vendor", "Test Vendor"),
        ("board_name", "TESTBOARD"),
        ("board_version", "1.0"),
        ("bios_vendor", "Test Firmware"),
        ("bios_version", "1.2.3"),
        ("bios_date", "01/01/2026"),
    ] {
        write(root.path(), &format!("sys/class/dmi/id/{name}"), value);
    }
    write(root.path(), "proc/sys/kernel/osrelease", "7.2.7-test\n");

    write(root.path(), "sys/class/drm/card1/device/vendor", "0x1002\n");
    write(root.path(), "sys/class/drm/card1/device/device", "0x15bf\n");
    write(root.path(), "sys/class/drm/card1/device/boot_vga", "1\n");
    link(
        root.path(),
        "sys/bus/pci/drivers/amdgpu",
        "sys/class/drm/card1/device/driver",
    );
    write(root.path(), "sys/class/drm/card0/device/vendor", "0x10de\n");
    write(root.path(), "sys/class/drm/card0/device/device", "0x2860\n");
    write(root.path(), "sys/class/drm/card0/device/boot_vga", "0\n");
    link(
        root.path(),
        "sys/bus/pci/drivers/nvidia",
        "sys/class/drm/card0/device/driver",
    );
    write(
        root.path(),
        "sys/class/drm/card1-eDP-1/status",
        "connected\n",
    );
    write(
        root.path(),
        "sys/class/drm/card1-eDP-1/enabled",
        "enabled\n",
    );
    write(
        root.path(),
        "sys/class/drm/card0-DP-1/status",
        "connected\n",
    );
    write(root.path(), "sys/class/drm/card0-DP-1/enabled", "enabled\n");
    write(
        root.path(),
        "sys/class/drm/card0-HDMI-A-1/status",
        "disconnected\n",
    );

    write(root.path(), "sys/class/net/wlp4s0/wireless/uevent", "");
    link(
        root.path(),
        "sys/bus/pci/drivers/iwlwifi",
        "sys/class/net/wlp4s0/device/driver",
    );
    write(
        root.path(),
        "sys/class/net/wlp4s0/device/firmware/version",
        "89.test\n",
    );
    link(
        root.path(),
        "sys/bus/pci/drivers/r8169",
        "sys/class/net/enp3s0/device/driver",
    );
    write(root.path(), "sys/class/net/lo/uevent", "DEVTYPE=loopback\n");

    link(
        root.path(),
        "sys/bus/usb/drivers/btusb",
        "sys/class/bluetooth/hci0/device/driver",
    );

    write(root.path(), "sys/class/sound/card0/id", "Generic\n");
    link(
        root.path(),
        "sys/bus/pci/drivers/snd_hda_intel",
        "sys/class/sound/card0/device/driver",
    );
    std::fs::create_dir_all(root.path().join("sys/class/sound/pcmC0D0p")).unwrap();
    std::fs::create_dir_all(root.path().join("sys/class/sound/pcmC0D0c")).unwrap();

    write(
        root.path(),
        "sys/class/video4linux/video0/name",
        "Integrated Camera\n",
    );
    link(
        root.path(),
        "sys/bus/usb/drivers/uvcvideo",
        "sys/class/video4linux/video0/device/driver",
    );
    write(
        root.path(),
        "sys/class/video4linux/video1/name",
        "Integrated Camera\n",
    );

    write(
        root.path(),
        "sys/bus/usb/devices/1-2/product",
        "Fingerprint Sensor\n",
    );
    write(root.path(), "sys/bus/usb/devices/1-2/idVendor", "1234\n");
    write(root.path(), "sys/bus/usb/devices/1-2/idProduct", "5678\n");

    write(root.path(), "sys/class/power_supply/BAT1/type", "Battery\n");
    write(root.path(), "sys/class/power_supply/BAT1/capacity", "80\n");
    write(
        root.path(),
        "sys/class/power_supply/BAT1/status",
        "Charging\n",
    );
    write(
        root.path(),
        "sys/class/power_supply/BAT1/model_name",
        "Test battery\n",
    );
    write(
        root.path(),
        "sys/class/power_supply/BAT1/energy_full",
        "90000000\n",
    );
    write(
        root.path(),
        "sys/class/power_supply/BAT1/energy_full_design",
        "100000000\n",
    );
    write(root.path(), "sys/class/power_supply/ACAD/type", "Mains\n");
    write(root.path(), "sys/class/power_supply/ACAD/online", "1\n");
    write(root.path(), "sys/power/state", "freeze mem disk\n");

    std::fs::create_dir_all(root.path().join("sys/firmware/efi")).unwrap();
    write(
        root.path(),
        "sys/firmware/efi/efivars/SecureBoot-8be4df61-93ca-11d2-aa0d-00e098032b8c",
        "\0\0\0\0\0",
    );
    write(root.path(), "sys/firmware/acpi/tables/DSDT", "fixture");
    write(root.path(), "sys/class/tpm/tpm0/tpm_version_major", "2\n");

    write(
        root.path(),
        "sys/class/block/nvme0n1/device/model",
        "Test NVMe\n",
    );
    write(root.path(), "sys/class/block/nvme0n1/size", "3907029168\n");
    link(
        root.path(),
        "sys/bus/pci/drivers/nvme",
        "sys/class/block/nvme0n1/device/driver",
    );
    write(root.path(), "sys/class/block/nvme0n1p1/partition", "1\n");
    write(root.path(), "sys/class/block/zram0/size", "1024\n");

    write(
        root.path(),
        "sys/class/input/input0/name",
        "AT Translated Set 2 keyboard\n",
    );
    write(
        root.path(),
        "sys/class/input/input1/name",
        "Test touchpad\n",
    );
    root
}

tilo_test_env::scenario! {
    /// The support report of the fixture laptop.
    /// Each phase was a test of its own and builds its own fixture.
    #[cfg(target_os = "linux")]
    fn the_linux_fixture_report_names_the_model_and_carries_no_identifiers;

    phase fixture_laptop_reports_model_hybrid_graphics_and_component_evidence;
    {
        let root = hybrid_laptop();
        let report = linux::probe_root(root.path());
        assert_eq!(report.identity.manufacturer.as_deref(), Some("Test Vendor"));
        assert_eq!(report.identity.model.as_deref(), Some("Test Laptop 15"));
        assert_eq!(report.identity.variant.as_deref(), Some("TESTBOARD"));
        assert!(report.identity.is_specific());
        assert_eq!(report.kernel.as_deref(), Some("7.2.7-test"));
        assert_eq!(report.architecture.as_deref(), Some(std::env::consts::ARCH));
        report.validate().unwrap();

        let graphics = component(&report, ComponentKind::Graphics);
        // A driver bound in the running system is not proof that the selected
        // Tilo release ships that driver or firmware.
        assert_eq!(graphics.state, SupportState::Unverified);
        assert_eq!(graphics.applicability, Applicability::ObservationOnly);
        assert!(matches!(
            graphics.reason,
            SupportReason::HybridGraphics { .. }
        ));
        assert!(
            graphics
                .evidence
                .iter()
                .any(|evidence| matches!(&evidence.fact, EvidenceFact::Device { driver: Some(driver), .. } if driver == "amdgpu"))
        );
        assert!(
            graphics
                .evidence
                .iter()
                .any(|evidence| matches!(&evidence.fact, EvidenceFact::Device { driver: Some(driver), .. } if driver == "nvidia"))
        );

        let display = component(&report, ComponentKind::Display);
        assert_eq!(display.state, SupportState::Unverified);
        assert!(matches!(
            display.reason,
            SupportReason::DisplaysActive {
                internal: 1,
                external: 1,
                ..
            }
        ));

        for kind in [
            ComponentKind::Wifi,
            ComponentKind::Ethernet,
            ComponentKind::Bluetooth,
            ComponentKind::Audio,
            ComponentKind::Microphone,
            ComponentKind::Camera,
            ComponentKind::Power,
            ComponentKind::Acpi,
            ComponentKind::Boot,
            ComponentKind::Storage,
            ComponentKind::Input,
        ] {
            let component = component(&report, kind);
            assert_eq!(component.state, SupportState::Unverified, "{}", kind.key());
            assert_eq!(component.applicability, Applicability::ObservationOnly);
        }
        let fingerprint = component(&report, ComponentKind::Fingerprint);
        assert_eq!(fingerprint.state, SupportState::Limited);
        assert!(fingerprint.present);
        assert_eq!(fingerprint.remedy, Some(Remedy::PasswordSignIn));
        assert!(!report.blocks_install());
        assert_eq!(report.summary().supported, 0);
        assert_eq!(report.summary().limited, 1);
    }

    phase a_loopback_feed_neither_invents_a_camera_nor_hides_a_real_one;
    {
        let root = tempfile::tempdir().unwrap();
        let sys = root.path();
        link(sys, "sys/devices/virtual/video4linux/video42", "sys/class/video4linux/video42");
        write(sys, "sys/class/video4linux/video42/name", "Tilo Remote Camera\n");
        let report = linux::probe_root(sys);
        assert!(!component(&report, ComponentKind::Camera).present);

        // Same name, later in the scan, with an actual USB driver.
        link(sys, "sys/devices/pci/usb/video4linux/video5", "sys/class/video4linux/video5");
        write(sys, "sys/class/video4linux/video5/name", "Tilo Remote Camera\n");
        link(sys, "sys/bus/usb/drivers/uvcvideo", "sys/class/video4linux/video5/device/driver");
        let report = linux::probe_root(sys);
        let camera = component(&report, ComponentKind::Camera);
        assert!(camera.present);
        assert!(matches!(camera.reason, SupportReason::DriverBound { .. }));
        assert_eq!(camera.state, SupportState::Unverified);
    }

    phase board_without_smbios_can_export_an_identifiable_report;
    {
        let root = tempfile::tempdir().unwrap();
        let path = "sys/firmware/devicetree/base/compatible";
        write(root.path(), "sys/firmware/devicetree/base/serial-number", "PRIVATE");
        write(root.path(), path, "raspberrypi,5-model-b-d0\0brcm,bcm2712-d0\0");
        let bytes = linux::probe_root(root.path()).to_json().unwrap();
        let report = SupportReport::import_json(&bytes).unwrap();
        assert_eq!(report.identity.label(), "Raspberry Pi 5 Model B (D0)");
        assert_eq!(report.identity.development_guide().as_deref(), Some("raspberry-pi-5-d0"));
        let mut conflicting = report.identity;
        conflicting.board = Some("raspberrypi,5-model-b".into());
        assert!(conflicting.development_guide().is_none());
        conflicting.model = Some("5 Model B".into());
        assert!(conflicting.development_guide().is_none());
        assert!(!String::from_utf8(bytes).unwrap().contains("PRIVATE"));

        for revision in ["v1.1", "v2.1"] {
            let compatible = format!("xunlong,orangepi-3b-{revision}\0xunlong,orangepi-3b\0rockchip,rk3566\0");
            write(root.path(), path, &compatible);
            assert_eq!(linux::probe_root(root.path()).identity.label(), format!("Orange Pi 3B {revision}"));
        }
        write(root.path(), path, "xunlong,orangepi-3b\0rockchip,rk3566\0");
        assert!(!linux::probe_root(root.path()).identity.is_specific());

        for (board, soc, label) in [
            ("xunlong,orangepi-5", "rk3588s", "Orange Pi 5"),
            ("xunlong,orangepi-5-plus", "rk3588", "Orange Pi 5 Plus"),
            ("xunlong,orangepi-5-max", "rk3588", "Orange Pi 5 Max"),
            ("xunlong,orangepi-5-ultra", "rk3588", "Orange Pi 5 Ultra"),
            ("friendlyarm,nanopi-r6c", "rk3588s", "FriendlyELEC NanoPi R6C"),
            ("friendlyarm,nanopi-r6s", "rk3588s", "FriendlyELEC NanoPi R6S"),
            ("friendlyarm,nanopc-t6", "rk3588", "FriendlyELEC NanoPC-T6"),
            ("friendlyarm,nanopc-t6-lts", "rk3588", "FriendlyELEC NanoPC-T6 LTS"),
            ("hardkernel,odroid-m1s", "rk3566", "Hardkernel ODROID-M1S"),
            ("hardkernel,odroid-m2", "rk3588s", "Hardkernel ODROID-M2"),
            ("armsom,sige7", "rk3588", "ArmSoM Sige7"),
            ("pine64,quartz64-a", "rk3566", "PINE64 Quartz64 Model A"),
            ("pine64,quartz64-b", "rk3566", "PINE64 Quartz64 Model B"),
            ("pine64,soquartz-cm4io", "rk3566", "PINE64 SOQuartz on CM4 IO"),
            ("radxa,cm3-io", "rk3566", "Radxa CM3 on CM3 IO"),
            ("radxa,rock-3c", "rk3566", "Radxa ROCK 3C"),
            ("radxa,zero-3e", "rk3566", "Radxa ZERO 3E"),
            ("radxa,zero-3w", "rk3566", "Radxa ZERO 3W"),
            ("radxa,rock-5a", "rk3588s", "Radxa ROCK 5A"),
            ("radxa,rock-5b", "rk3588", "Radxa ROCK 5B"),
            ("radxa,rock-5b-plus", "rk3588", "Radxa ROCK 5B+"),
            ("radxa,rock-5t", "rk3588", "Radxa ROCK 5T"),
            ("radxa,rock-5c", "rk3588s", "Radxa ROCK 5C"),
            ("radxa,rock-5-itx", "rk3588", "Radxa ROCK 5 ITX"),
            ("friendlyarm,cm3588-nas", "rk3588", "FriendlyELEC CM3588 NAS"),
            ("coolpi,pi-4b", "rk3588s", "Cool Pi 4B"),
            ("indiedroid,nova", "rk3588s", "Indiedroid Nova"),
        ] {
            write(root.path(), path, &format!("{board}\0rockchip,{soc}\0"));
            let bytes = linux::probe_root(root.path()).to_json().unwrap();
            let identity = SupportReport::import_json(&bytes).unwrap().identity;
            assert_eq!(identity.board.as_deref(), Some(board));
            assert_eq!(identity.label(), label);
        }

        // A generic family or a fallback must never identify a specific model.
        for invalid in ["unknown,board\0raspberrypi,5-model-b\0", "raspberrypi,400", "brcm,bcm2712\0"] {
            write(root.path(), path, invalid);
            assert!(!linux::probe_root(root.path()).identity.is_specific());
        }

        write(root.path(), "sys/class/dmi/id/sys_vendor", "Firmware vendor");
        write(root.path(), "sys/class/dmi/id/product_name", "ARM64 platform");
        for (board, model) in [
            ("model-zero-2-w", "Zero 2 W"),
            ("3-model-a-plus", "3 Model A+"),
            ("3-model-b", "3 Model B"),
            ("3-model-b-plus", "3 Model B+"),
        ] {
            write(root.path(), path, &format!("raspberrypi,{board}\0brcm,bcm2837\0"));
            let identity = linux::probe_root(root.path()).identity;
            assert_eq!(identity.manufacturer.as_deref(), Some("Raspberry Pi"));
            assert_eq!(identity.model.as_deref(), Some(model));
        }
    }

    phase a_boot_card_cannot_override_the_firmware_product;
    {
        let root = tempfile::tempdir().unwrap();
        let path = "sys/firmware/devicetree/base/compatible";
        let scan = || {
            let bytes = linux::probe_root_for_arch(root.path(), "aarch64").to_json().unwrap();
            SupportReport::import_json(&bytes).unwrap().identity
        };
        write(root.path(), path, "raspberrypi,500\0brcm,bcm2712\0");
        assert_eq!(scan().label(), "Raspberry Pi 500");
        assert_eq!(scan().development_guide().as_deref(), Some("raspberry-pi-500"));
        write(root.path(), path, "xunlong,orangepi-5b\0rockchip,rk3588s\0");
        assert_eq!(scan().label(), "Orange Pi 5B");
        assert_eq!(scan().development_guide().as_deref(), Some("orangepi-5b"));

        write(root.path(), path, "xunlong,orangepi-5\0rockchip,rk3588s\0");
        write(root.path(), "sys/class/dmi/id/product_name", "5B");
        let identity = scan();
        assert_eq!(identity.label(), "Orange Pi 5B");
        assert_eq!(identity.board.as_deref(), Some("xunlong,orangepi-5"));
        assert!(identity.development_guide().is_none());

        write(root.path(), "sys/class/dmi/id/product_name", "Orange Pi 5");
        assert_eq!(scan().development_guide().as_deref(), Some("orangepi-5"));
        write(root.path(), "sys/class/dmi/id/sys_vendor", "Radxa");
        write(root.path(), "sys/class/dmi/id/product_name", "5");
        assert!(scan().development_guide().is_none());
    }

    phase a_snapdragon_tree_names_the_panel_but_cannot_supply_a_firmware_product_id;
    {
        let root = tempfile::tempdir().unwrap();
        let path = "sys/firmware/devicetree/base/compatible";
        write(root.path(), path, "lenovo,thinkpad-t14s-oled\0lenovo,thinkpad-t14s\0qcom,x1e78100\0qcom,x1e80100\0");
        let report = linux::probe_root(root.path());
        report.validate().unwrap();
        assert_eq!(report.identity.label(), "Lenovo ThinkPad T14s Gen 6 OLED (Snapdragon X)");
        write(root.path(), path, "lenovo,yoga-slim7x\0qcom,x1e80100\0");
        assert_eq!(linux::probe_root(root.path()).identity.model.as_deref(), Some("Yoga Slim 7x"));
        write(root.path(), "sys/class/dmi/id/sys_vendor", "LENOVO");
        write(root.path(), "sys/class/dmi/id/product_name", "83ED");
        assert_eq!(linux::probe_root(root.path()).identity.label(), "LENOVO 83ED (Snapdragon X)");
    }

    phase surface_pro_needs_the_oled_tree_to_identify_the_firmware_guide;
    {
        let root = tempfile::tempdir().unwrap();
        write(root.path(), "sys/firmware/devicetree/base/compatible", "microsoft,denali-oled\0qcom,x1e80100\0");
        let mut report = linux::probe_root(root.path());
        report.architecture = Some("aarch64".into());
        assert_eq!(report.firmware_guide(), Some("x1e80100-microsoft-denali-oled"));
        assert!(report.identity.development_guide().is_none());
    }

    phase imported_snapdragon_report_keeps_the_product_and_known_boot_board_separate;
    {
        let root = tempfile::tempdir().unwrap();
        let sys = root.path();
        let path = "sys/firmware/devicetree/base/compatible";
        write(sys, "sys/class/dmi/id/sys_vendor", "LENOVO");
        write(sys, "sys/class/dmi/id/product_name", "21N1");
        let imported = || {
            let bytes = linux::probe_root(sys).to_json().unwrap();
            SupportReport::import_json(&bytes).unwrap().identity
        };

        write(sys, path, "lenovo,yoga-slim7x\0qcom,x1e80100\0");
        let identity = imported();
        assert_eq!(identity.model.as_deref(), Some("21N1"));
        assert_eq!(identity.board.as_deref(), Some("lenovo,yoga-slim7x"));

        write(sys, path, "private,unknown-board\0qcom,x1e80100\0");
        assert!(imported().board.is_none());

        write(sys, path, "lenovo,thinkpad-t14s-oled\0qcom,x1e78100\0");
        write(sys, "sys/class/dmi/id/board_name", "Firmware board");
        assert_eq!(imported().board.as_deref(), Some("Firmware board"));
    }

    phase report_carries_no_device_serial_or_network_address;
    {
        let root = hybrid_laptop();
        let report = linux::probe_root(root.path());
        let json = String::from_utf8(report.to_json().unwrap()).unwrap();
        for field in ["serial", "wwid", "mac", "MAC"] {
            assert!(!json.contains(field), "{field} must not be published");
        }
        assert!(!json.contains("TESTBOARD/"));
    }
}

fn component(report: &SupportReport, kind: ComponentKind) -> &ComponentSupport {
    report
        .components
        .iter()
        .find(|component| component.kind == kind)
        .unwrap()
}

fn observed_device(name: &str, driver: &str) -> Evidence {
    Evidence {
        scope: EvidenceScope::Observation,
        fact: EvidenceFact::Device {
            name: name.into(),
            driver: Some(driver.into()),
            firmware: None,
            vendor: None,
            product: None,
            reported_problem: false,
        },
    }
}

fn report_with(components: Vec<ComponentSupport>) -> SupportReport {
    SupportReport {
        schema: REPORT_SCHEMA.into(),
        identity: DestinationIdentity {
            source: ReportSource::LocalScan,
            manufacturer: Some("Test Vendor".into()),
            model: Some("Test Laptop 15".into()),
            variant: Some("TESTBOARD".into()),
            board: None,
            sku: None,
            firmware: None,
        },
        kernel: Some("7.2.7-test".into()),
        architecture: Some("aarch64".into()),
        components,
    }
}

tilo_test_env::scenario! {
    /// How a support report classifies a machine's components.
    /// Each phase was a test of its own and builds its own fixture.
    fn a_support_report_classifies_components_by_checked_evidence;

    phase a_supported_component_requires_evidence_checked_against_the_release;
    {
        let mut report = report_with(vec![ComponentSupport {
            kind: ComponentKind::Graphics,
            name: "Test graphics".into(),
            present: true,
            state: SupportState::Supported,
            applicability: Applicability::ObservationOnly,
            reason: SupportReason::DriverBound {
                bindings: vec![DeviceBinding {
                    device: "Test graphics".into(),
                    driver: Some("test".into()),
                }],
            },
            evidence: vec![observed_device("Test graphics", "test")],
            remedy: None,
        }]);
        assert!(
            report.validate().is_err(),
            "an observation alone cannot claim release support"
        );
        report.components[0].applicability = Applicability::ReleaseVerified;
        assert!(
            report.validate().is_err(),
            "observation evidence cannot become release evidence by relabelling"
        );
        report.components[0].evidence[0].scope = EvidenceScope::SelectedRelease;
        report.validate().unwrap();

        // A release-verified fact is the only evidence that may claim support.
        let mut release_fact = report.clone();
        release_fact.components[0].evidence = Vec::new();
        assert!(release_fact.validate().is_err());
    }

    phase absent_optional_devices_do_not_block_but_absent_essentials_do;
    {
        let optional = |kind| ComponentSupport {
            kind,
            name: String::new(),
            present: false,
            state: SupportState::Unverified,
            applicability: Applicability::Unknown,
            reason: SupportReason::NotDetected,
            evidence: Vec::new(),
            remedy: Some(Remedy::Connect),
        };
        let essential = |kind| ComponentSupport {
            kind,
            name: String::new(),
            present: false,
            state: SupportState::Unsupported,
            applicability: Applicability::ObservationOnly,
            reason: SupportReason::NotDetected,
            evidence: Vec::new(),
            remedy: Some(Remedy::RunOnDestination),
        };
        let mut report = report_with(vec![
            optional(ComponentKind::Wifi),
            optional(ComponentKind::Bluetooth),
            optional(ComponentKind::Camera),
        ]);
        report.validate().unwrap();
        assert!(!report.blocks_install());
        assert_eq!(report.summary().blocking, 0);
        assert_eq!(report.attention().count(), 0);
        assert_eq!(report.working().count(), 0);

        report.components.push(essential(ComponentKind::Storage));
        report.validate().unwrap();
        assert!(report.blocks_install());
        assert_eq!(report.summary().blocking, 1);
    }

    phase imported_report_is_relabelled_and_requires_specific_identity_and_evidence;
    {
        let report = report_with(vec![ComponentSupport {
            kind: ComponentKind::Graphics,
            name: "Test graphics".into(),
            present: true,
            state: SupportState::Unverified,
            applicability: Applicability::ObservationOnly,
            reason: SupportReason::DriverBound {
                bindings: vec![DeviceBinding {
                    device: "Test graphics".into(),
                    driver: Some("test".into()),
                }],
            },
            evidence: vec![observed_device("Test graphics", "test")],
            remedy: None,
        }]);
        let bytes = report.to_json().unwrap();
        let imported = SupportReport::import_json(&bytes).unwrap();
        assert_eq!(imported.identity.source, ReportSource::Imported);
        assert!(imported.validate().is_ok());

        let mut unspecific = report;
        unspecific.identity.variant = None;
        unspecific.identity.board = None;
        unspecific.identity.sku = None;
        assert!(unspecific.validate().is_err());
        assert!(SupportReport::declared_model("Test Vendor", "Test Laptop", "").is_err());
        let declared = SupportReport::declared_model("Test Vendor", "Test Laptop", "Board 1").unwrap();
        assert_eq!(declared.identity.source, ReportSource::DeclaredModel);
        assert!(declared.components.is_empty());
        assert!(!declared.blocks_install());
        assert_eq!(declared.architecture, None);
        let detailed = SupportReport::declared_model_with(
            "Test Vendor",
            "Test Laptop",
            "Board 1",
            Some("TESTBOARD"),
            Some("SKU-1"),
        )
        .unwrap();
        assert_eq!(detailed.identity.board.as_deref(), Some("TESTBOARD"));
        assert_eq!(detailed.identity.sku.as_deref(), Some("SKU-1"));
        assert!(detailed.identity.is_specific());

        // A report from an older schema is refused rather than interpreted.
        let mut older: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        older["schema"] = serde_json::json!("tilo.hardware-report.v1");
        assert!(SupportReport::import_json(&serde_json::to_vec(&older).unwrap()).is_err());
    }

    phase declared_model_is_not_component_evidence;
    {
        let declared = SupportReport::declared_model_with(
            "Test Vendor",
            "Test Laptop",
            "",
            Some("TESTBOARD"),
            None,
        )
        .unwrap();
        assert!(declared.components.is_empty());
        assert_eq!(declared.summary().supported, 0);
        assert_eq!(declared.summary().unverified, 0);
        assert!(!declared.blocks_install());
    }

    phase a_device_without_a_driver_is_limited_not_supported;
    {
        let raw = RawReport {
            identity: RawIdentity::default(),
            architecture: Some("x86_64".into()),
            wifi: vec![RawNetwork {
                name: "wlan0".into(),
                driver: None,
                firmware: None,
            }],
            ..RawReport::default()
        };
        let report = assemble(raw);
        let wifi = component(&report, ComponentKind::Wifi);
        assert_eq!(wifi.state, SupportState::Limited);
        assert!(matches!(wifi.reason, SupportReason::DriverMissing { .. }));
    }

    phase windows_preserves_the_snapdragon_variant_and_the_board;
    {
        let raw = windows_json::parse(r#"{
            "manufacturer":"Dell Inc.","model":"XPS 13 9345","boardProduct":"BOARD",
            "processor":"Snapdragon(R) X Elite - X1E80100"
        }"#).unwrap();
        let report = raw.into_report();
        let imported = SupportReport::import_json(&report.to_json().unwrap()).unwrap();
        assert_eq!(imported.identity.variant.as_deref(), Some("Snapdragon(R) X Elite - X1E80100"));
        assert_eq!(imported.identity.board.as_deref(), Some("BOARD"));

        let raw = windows_json::parse(r#"{"processor":"Qualcomm X1E-80-100","boardProduct":"BOARD"}"#).unwrap();
        let identity = raw.into_report().identity;
        assert_eq!(identity.variant.as_deref(), Some("Qualcomm X1E-80-100"));
        assert_eq!(identity.board.as_deref(), Some("BOARD"));
    }

    phase driver_export_guides_require_an_exact_laptop_and_never_offer_a_disk;
    {
        let scan = |vendor: &str, product: &str, sku: &str, board: &str| {
            let observation = serde_json::json!({
                "manufacturer": vendor, "model": product, "sku": sku, "boardProduct": board,
                "processor": "Snapdragon(R) X Elite - X1E80100"
            });
            let mut raw = windows_json::parse(&observation.to_string()).unwrap();
            raw.architecture = Some("aarch64".into());
            SupportReport::import_json(&raw.into_report().to_json().unwrap()).unwrap()
        };
        let laptop = "Surface Laptop, 7th Edition";
        let sku = "Surface_Laptop_7th_Edition_2036";
        let asus = "ASUSTeK COMPUTER INC.";
        for (vendor, model, sku, profile) in [
            (asus, "ASUS Vivobook S 15 S5507QA_S5507QA", "", "asus-vivobook-s15"),
            (asus, "Zenbook A14 UX3407RA", "", "asus-zenbook-a14"),
            ("Dell Inc.", "Dell Inspiron 14 Plus 7441", "", "dell-inspiron-14-plus-7441"),
            ("Dell", "Latitude 7455", "", "dell-latitude-7455"),
            ("HP", "HP EliteBook Ultra G1q 14 inch Notebook PC", "", "hp-elitebook-ultra-g1q"),
            ("HP", "HP OmniBook X 14-fe0xxx", "", "hp-omnibook-x14"),
            ("Medion", "SPRCHRGD 14 S1", "", "medion-sprchrgd-14-s1"),
            ("Microsoft Corporation", laptop, sku, "microsoft-romulus13"),
            ("Microsoft", laptop, "Surface_Laptop_7th_Edition_for_Business_2037", "microsoft-romulus15"),
        ] {
            let mut report = scan(vendor, model, sku, "SMBIOS product");
            assert_eq!(report.firmware_guide(), Some(format!("x1e80100-{profile}").as_str()), "{model}");
            assert!(report.identity.development_guide().is_none());
            report.architecture = Some("x86_64".into());
            assert!(report.firmware_guide().is_none());
        }
        for report in [
            scan("Microsoft", laptop, sku, "microsoft,romulus15"),
            scan("Microsoft", laptop, "", ""),
            scan("Microsoft", "Surface Pro 11", "Surface_Pro_11th_Edition_2076", ""),
            scan(asus, "S5507QA UX3407RA", "", ""),
            scan(asus, "Vivobook S 15", "", ""),
            scan("Dell", "Latitude 7455", "", "dell,xps13-9345"),
        ] {
            assert!(report.firmware_guide().is_none());
        }
    }

    phase windows_observation_parses_actual_model_drivers_and_optional_devices;
    {
        let json = r#"{
      "manufacturer":"Test Vendor","model":"Test Laptop 15","sku":"SKU-1",
      "biosVendor":"Test Firmware","biosVersion":"1.2.3","biosDate":"01/01/2026",
      "boardVendor":"Test Vendor","boardProduct":"TESTBOARD","boardVersion":"1.0",
      "osVersion":"Microsoft Windows NT 10.0.26100.0",
      "firmwareType":"Uefi","secureBoot":true,
      "graphics":[
        {"name":"Test Integrated Graphics","vendor":"Test Vendor","driverVersion":"1.2.3","deviceId":"PCI\\VEN_1002&DEV_15BF"},
        {"name":"Test Discrete Graphics","vendor":"Test Vendor","driverVersion":"4.5.6","deviceId":"PCI\\VEN_10DE&DEV_2860"}
      ],
      "network":[
        {"name":"Test Wi-Fi","type":"Wireless","enabled":true,"id":"PCI\\VEN_8086&DEV_2725"},
        {"name":"Test Ethernet","type":"Ethernet 802.3","enabled":true,"id":"PCI\\VEN_10EC&DEV_8168"}
      ],
      "battery":[{"name":"Test battery","capacity":80,"status":6}],
      "devices":[
        {"name":"Test Bluetooth Adapter","class":"Bluetooth","status":"OK","id":"USB\\VID_1234&PID_0001"},
        {"name":"Test Camera","class":"Camera","status":"OK","id":"USB\\VID_1234&PID_0002"},
        {"name":"Test Fingerprint Sensor","class":"Biometric","status":"OK","id":"USB\\VID_1234&PID_0003"},
        {"name":"Test Speakers","class":"AudioEndpoint","status":"OK","id":"SWD\\MMDEVAPI\\TEST"},
        {"name":"Test Microphone","class":"AudioEndpoint","status":"OK","id":"SWD\\MMDEVAPI\\MIC"},
        {"name":"Test Keyboard","class":"Keyboard","status":"OK","id":"HID\\VID_1234&PID_0004"}
      ],
      "monitors":[{"name":"DISPLAY\\TEST\\MONITOR0","active":true}],
      "disks":[{"name":"Test NVMe","size":"2000398934016","type":"NVMe","status":"OK"}],
      "tpm":[{"spec":"2.0","enabled":true}],
      "drivers":[
        {"deviceId":"PCI\\VEN_1002&DEV_15BF","provider":"Test Vendor","version":"1.2.3"},
        {"deviceId":"PCI\\VEN_10DE&DEV_2860","provider":"Test Vendor","version":"4.5.6"},
        {"deviceId":"PCI\\VEN_8086&DEV_2725","provider":"Test Vendor","version":"10.0.1"},
        {"deviceId":"PCI\\VEN_10EC&DEV_8168","provider":"Test Vendor","version":"10.0.2"},
        {"deviceId":"USB\\VID_1234&PID_0001","provider":"Test Vendor","version":"2.0.0"},
        {"deviceId":"USB\\VID_1234&PID_0002","provider":"Test Vendor","version":"3.0.0"}
      ]
    }"#;
        let raw = windows_json::parse(json).unwrap();
        let report = raw.into_report();
        assert_eq!(report.identity.manufacturer.as_deref(), Some("Test Vendor"));
        assert_eq!(report.identity.model.as_deref(), Some("Test Laptop 15"));
        assert_eq!(report.identity.variant.as_deref(), Some("TESTBOARD"));
        assert_eq!(
            report.kernel.as_deref(),
            Some("Microsoft Windows NT 10.0.26100.0")
        );
        report.validate().unwrap();
        // Windows device-manager drivers are evidence about Windows, not about
        // the Tilo release; every observed component stays not verified.
        for kind in [
            ComponentKind::Graphics,
            ComponentKind::Wifi,
            ComponentKind::Bluetooth,
            ComponentKind::Camera,
            ComponentKind::Boot,
        ] {
            assert_eq!(
                component(&report, kind).state,
                SupportState::Unverified,
                "{}",
                kind.key()
            );
        }
        assert_eq!(
            component(&report, ComponentKind::Fingerprint).state,
            SupportState::Limited
        );
        assert!(!report.blocks_install());
    }
}

#[cfg(target_os = "linux")]
fn boot_chain_root(board: Option<&str>) -> tempfile::TempDir {
    let root = hybrid_laptop();
    std::fs::create_dir_all(root.path().join("sys/class/misc/kvm")).unwrap();
    write(root.path(), "proc/cpuinfo", "flags\t\t: sse2 vmx\n");
    if let Some(board) = board {
        write(root.path(), "usr/lib/tilo/hardware-profile.json", board);
    }
    root
}

tilo_test_env::scenario! {
    /// What a support report says about an image and the machine's architecture.
    /// Each phase was a test of its own and builds its own fixture.
    #[cfg(target_os = "linux")]
    fn a_report_says_whether_an_image_can_start_on_this_architecture;

    phase a_generic_image_says_which_architecture_it_starts_on_and_that_it_starts;
    {
        let root = boot_chain_root(None);
        let report = linux::probe_root(root.path());
        let boot = component(&report, ComponentKind::Boot);
        // A generic image carries no board profile, so the firmware alone
        // describes the machine and the boot chain is not in question.
        assert_ne!(boot.state, SupportState::Unsupported);
        assert!(matches!(
            &boot.reason,
            SupportReason::StartsHere { board: None, .. }
        ));
        assert!(boot.evidence.iter().any(|evidence| matches!(
            &evidence.fact,
            EvidenceFact::Architecture { name } if name == std::env::consts::ARCH
        )));
        // The jump to a virtual machine is a fact, not a verdict: it is never a
        // reason to refuse an install.
        report.validate().unwrap();
    }

    phase an_existing_linux_efi_chain_on_a_mac_does_not_make_generic_media_bootable;
    {
        let root = tempfile::tempdir().unwrap();
        let sys = root.path();
        std::fs::create_dir_all(sys.join("sys/firmware/efi")).unwrap();
        let path = "sys/firmware/devicetree/base/compatible";
        write(sys, "sys/firmware/devicetree/base/model", "private device name\0");
        write(sys, "sys/firmware/devicetree/base/serial-number", "private serial\0");
        for (board, soc, label) in [
            ("j313", "t8103", "Apple MacBook Air (M1)"),
            ("j180d", "t6022", "Apple Mac Pro (M2 Ultra)"),
            ("j514m", "t6034", "Apple MacBook Pro (M3 Max)"),
            ("j773g", "t8132", "Apple Mac mini (M4)"),
            ("j575c", "t6041", "Apple Mac Studio (M4 Max)"),
        ] {
            write(sys, path, &format!("apple,{board}\0apple,{soc}\0apple,arm-platform\0"));
            let scan = linux::probe_root_for_arch(sys, "aarch64");
            let saved = scan.to_json().unwrap();
            assert!(!String::from_utf8_lossy(&saved).contains("private"));
            let report = SupportReport::import_json(&saved).unwrap();
            assert_eq!(report.identity.label(), label);
            assert_eq!(report.identity.board, Some(format!("apple,{board}")));
            assert_eq!(report.identity.development_guide(), Some(format!("apple-{board}")));
            let boot = component(&report, ComponentKind::Boot);
            assert_eq!(boot.reason, SupportReason::AppleSilicon);
            assert!(boot.blocks_install());
            assert!(report.components.iter().any(|c| c.kind == ComponentKind::Storage));
        }
        // This MacBook and the Studio share a chip. The Studio's USB-A
        // disk is not a boot path for the MacBook.
        write(sys, path, "apple,j614c\0apple,t6041\0apple,arm-platform\0");
        let laptop = linux::probe_root_for_arch(sys, "aarch64");
        let laptop = SupportReport::import_json(&laptop.to_json().unwrap()).unwrap();
        assert_eq!(laptop.identity.mac_identifier(), Some("Mac16,6"));
        assert_eq!(laptop.identity.mac_model(), Some(("MacBook Pro", "M4 Max")));
        assert_eq!(laptop.identity.development_guide(), None);
        assert!(laptop.blocks_install());
        for other in [
            "apple,j313\0apple,t8112\0apple,arm-platform\0",
            "apple,j160\0apple,t8012\0apple,arm-platform\0",
            "apple,j313\0apple,t8103",
            "vendor,other\0apple,j313\0apple,t8103\0",
        ] {
            write(sys, path, other);
            assert!(!linux::probe_root_for_arch(sys, "aarch64").identity.is_specific());
        }
    }

    phase an_image_built_for_another_architecture_cannot_start_here;
    {
        let other = if std::env::consts::ARCH == "aarch64" {
            "x86_64"
        } else {
            "aarch64"
        };
        let root = boot_chain_root(Some(&format!(
            "{{\"schema_version\": 1, \"id\": \"other-board\", \"architecture\": \"{other}\", \"devicetree\": null}}"
        )));
        let report = linux::probe_root(root.path());
        let boot = component(&report, ComponentKind::Boot);
        assert_eq!(boot.state, SupportState::Unsupported);
        assert!(matches!(
            &boot.reason,
            SupportReason::OtherArchitecture { architecture, running }
                if architecture == other && running == std::env::consts::ARCH
        ));
        assert_eq!(boot.remedy, Some(Remedy::RunOnDestination));
        // The boot chain is essential, so this is what stops the install.
        assert!(ComponentKind::Boot.critical());
    }

    phase an_arm64_image_without_a_device_tree_cannot_describe_its_board;
    {
        // The reason must exist for the architecture it describes, so it is
        // built directly rather than through a host that is not ARM64.
        let component = ComponentSupport {
            kind: ComponentKind::Boot,
            name: String::new(),
            present: true,
            state: SupportState::Unsupported,
            applicability: Applicability::ObservationOnly,
            reason: SupportReason::BoardWithoutDevicetree {
                board: "unlisted-board".into(),
                architecture: "aarch64".into(),
            },
            evidence: Vec::new(),
            remedy: Some(Remedy::RunOnDestination),
        };
        let report = SupportReport {
            schema: REPORT_SCHEMA.into(),
            identity: DestinationIdentity {
                source: ReportSource::LocalScan,
                manufacturer: Some("Test Vendor".into()),
                model: Some("Test Laptop 15".into()),
                variant: Some("TESTBOARD".into()),
                board: None,
                sku: None,
                firmware: None,
            },
            kernel: None,
            architecture: Some("aarch64".into()),
            components: vec![component],
        };
        report.validate().unwrap();
        assert!(report.blocks_install());
    }
}
