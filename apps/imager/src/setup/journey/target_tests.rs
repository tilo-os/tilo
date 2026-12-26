//! Destination compatibility for another computer, through the production preview
//! effects.

use super::{Destination, InstallerPreview, InstallerPreviewEffect, Page};
use hardware_report::{
    Applicability, ComponentKind, ComponentSupport, DestinationIdentity, DeviceBinding, Evidence,
    EvidenceFact, EvidenceScope, REPORT_SCHEMA, Remedy, ReportSource, SupportReason, SupportReport,
    SupportState,
};

fn preview() -> InstallerPreview {
    let mut preview = InstallerPreview {
        live: true,
        linux: true,
        ..Default::default()
    };
    // These phases model the Linux route; a Windows host takes the native
    // Full Tilo setup straight from its destination.
    preview.full_os_host = false;
    preview.capabilities = super::capabilities::GuidedCapabilities::guided();
    preview.journey.destination = Some(Destination::Another);
    preview
}

fn component(
    kind: ComponentKind,
    name: &str,
    state: SupportState,
    reason: SupportReason,
    evidence: Vec<Evidence>,
    remedy: Option<Remedy>,
) -> ComponentSupport {
    ComponentSupport {
        kind,
        name: name.into(),
        present: true,
        state,
        applicability: if state == SupportState::Supported {
            Applicability::ReleaseVerified
        } else {
            Applicability::ObservationOnly
        },
        reason,
        evidence,
        remedy,
    }
}

fn evidence(name: &str, driver: &str) -> Evidence {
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

pub(super) fn report(
    architecture: Option<&str>,
    components: Vec<ComponentSupport>,
) -> SupportReport {
    SupportReport {
        schema: REPORT_SCHEMA.into(),
        identity: DestinationIdentity {
            source: ReportSource::LocalScan,
            manufacturer: Some("Prepared Vendor".into()),
            model: Some("Prepared Laptop 14".into()),
            variant: Some("PREPARED-BOARD".into()),
            board: Some("PREPARED-BOARD".into()),
            sku: None,
            firmware: None,
        },
        kernel: Some("7.2.7-test".into()),
        architecture: architecture.map(str::to_string),
        components,
    }
}

pub(super) fn supported_graphics() -> ComponentSupport {
    component(
        ComponentKind::Graphics,
        "Test graphics",
        SupportState::Supported,
        SupportReason::DriverBound {
            bindings: vec![DeviceBinding {
                device: "Test graphics".into(),
                driver: Some("test".into()),
            }],
        },
        vec![Evidence {
            scope: EvidenceScope::SelectedRelease,
            ..evidence("Test graphics", "test")
        }],
        None,
    )
}

tilo_test_env::scenario! {
    fn another_computers_compatibility_is_decided_before_media;

    phase another_destination_checks_compatibility_before_media;
    {
        let mut preview = preview();
        preview
            .apply(InstallerPreviewEffect::ContinuePreview)
            .unwrap();
        assert_eq!(preview.journey.page, Page::Target);
        assert!(preview.journey.password.is_empty());
        assert!(preview.storage.facts.is_none());
        assert!(preview.native.is_none());

        for (field, value) in [
            ("manufacturer", "Prepared Vendor"),
            ("model", "Prepared Laptop 14"),
            ("variant", "PREPARED-BOARD"),
        ] {
            preview
                .apply(InstallerPreviewEffect::SetTargetIdentityField {
                    field: field.into(),
                    value: value.into(),
                })
                .unwrap();
        }
        preview
            .apply(InstallerPreviewEffect::ContinuePreview)
            .unwrap();
        assert_eq!(preview.journey.page, Page::Migrate);
        assert_eq!(
            preview.journey.history,
            vec![Page::Destination, Page::Target]
        );
        assert!(preview.journey.password.is_empty());
    }

    phase model_only_never_authorizes_boot_partition_or_protection;
    {
        let mut preview = preview();
        preview
            .apply(InstallerPreviewEffect::ContinuePreview)
            .unwrap();
        preview
            .apply(InstallerPreviewEffect::SetTargetIdentityField {
                field: "manufacturer".into(),
                value: "Prepared Vendor".into(),
            })
            .unwrap();
        preview
            .apply(InstallerPreviewEffect::SetTargetIdentityField {
                field: "model".into(),
                value: "Prepared Laptop 14".into(),
            })
            .unwrap();
        preview
            .apply(InstallerPreviewEffect::SetTargetIdentityField {
                field: "variant".into(),
                value: "PREPARED-BOARD".into(),
            })
            .unwrap();
        let projection = preview.target.projection();
        assert_eq!(projection["ready"], true);
        assert_eq!(projection["source"], "declared-model");
        assert_eq!(projection["destination_check_required"], true);
        assert_eq!(projection["blocks_preparation"], false);
        assert_eq!(projection["report"]["components"], serde_json::json!([]));
        assert!(preview.storage.facts.is_none());

        preview.target.clear_report();
        for field in ["manufacturer", "model", "variant"] {
            preview
                .apply(InstallerPreviewEffect::SetTargetIdentityField {
                    field: field.into(),
                    value: String::new(),
                })
                .unwrap();
        }
        preview.journey.page = Page::Review;
        assert_eq!(
            preview.apply(InstallerPreviewEffect::PrepareUsb),
            Err("installer-preview-target-incomplete")
        );
        assert!(preview.native.is_none());
        assert!(preview.storage.facts.is_none());
    }

    phase imported_report_must_name_a_supported_architecture_and_model;
    {
        let mut preview = preview();
        preview
            .apply(InstallerPreviewEffect::ContinuePreview)
            .unwrap();
        let host = super::target::host_architecture();
        let other = if host == "aarch64" {
            "x86_64"
        } else {
            "aarch64"
        };
        let bytes = report(Some(host), vec![supported_graphics()])
            .to_json()
            .unwrap();
        preview
            .target
            .import_bytes(Some("prepared.json".into()), &bytes)
            .unwrap();
        let projection = preview.target.projection();
        assert_eq!(projection["source"], "imported");
        assert_eq!(projection["architecture"], host);
        assert_eq!(projection["ready"], true);
        assert_eq!(projection["destination_check_required"], true);

        let missing = report(None, vec![supported_graphics()]).to_json().unwrap();
        assert_eq!(
            preview
                .target
                .import_bytes(Some("old.json".into()), &missing),
            Err("installer-preview-target-report-missing-architecture")
        );
        assert_eq!(
            preview.target.projection()["architecture"],
            serde_json::json!(host),
            "a rejected file leaves the accepted report in place"
        );

        let other_architecture = report(Some(other), vec![supported_graphics()])
            .to_json()
            .unwrap();
        preview
            .target
            .import_bytes(Some("elsewhere.json".into()), &other_architecture)
            .unwrap();
        let projection = preview.target.projection();
        assert_eq!(projection["architecture"], other);
        assert_eq!(projection["ready"], true);
        assert_eq!(projection["destination_check_required"], true);
        assert_eq!(
            preview.apply(InstallerPreviewEffect::SetTargetArchitecture {
                architecture: other.into(),
            }),
            Ok(())
        );
        assert_eq!(
            preview.apply(InstallerPreviewEffect::SetTargetArchitecture {
                architecture: host.into(),
            }),
            Err("installer-preview-target-report-architecture-fixed")
        );

        let unsupported = report(Some("s390x"), vec![supported_graphics()])
            .to_json()
            .unwrap();
        assert_eq!(
            preview
                .target
                .import_bytes(Some("other.json".into()), &unsupported),
            Err("installer-preview-target-report-unsupported-architecture")
        );
    }

    phase removing_a_report_restores_the_manual_architecture_even_after_reopening;
    {
        let host = super::target::host_architecture();
        let other = if host == "aarch64" { "x86_64" } else { "aarch64" };
        let mut original = preview();
        original.apply(InstallerPreviewEffect::ContinuePreview).unwrap();
        original.apply(InstallerPreviewEffect::SetTargetArchitecture {
            architecture: other.into(),
        }).unwrap();
        let bytes = report(Some(host), vec![supported_graphics()]).to_json().unwrap();
        original.target.import_bytes(Some("device.json".into()), &bytes).unwrap();

        let mut reopened = preview();
        original.choices().restore(&mut reopened.journey, &mut reopened.target);
        reopened.apply(InstallerPreviewEffect::ContinuePreview).unwrap();
        for mut setup in [original, reopened] {
            assert_eq!(setup.target.architecture(), host);
            setup.apply(InstallerPreviewEffect::ClearTargetHardwareReport).unwrap();
            assert_eq!(setup.target.architecture(), other);
        }
    }

    phase architecture_boundaries_state_why_tilo_cannot_run_there;
    {
        let boundaries: [(&[&str], &str); 3] = [
            (
                &["i686", "i386", "armv7hl", "armhf"],
                "installer-preview-target-architecture-unsupported-processor-size",
            ),
            (
                &["s390x", "ppc64"],
                "installer-preview-target-architecture-unsupported-byte-order",
            ),
            (
                &["sparc64"],
                "installer-preview-target-architecture-unsupported-graphics",
            ),
        ];
        for (architectures, key) in boundaries {
            for architecture in architectures {
                assert_eq!(
                    crate::release::unqualified_architecture(architecture),
                    Some(key),
                    "{architecture} is refused with its reason"
                );
            }
        }

        for architecture in ["riscv64", "ppc64le", "x86_64", "aarch64"] {
            assert_eq!(
                crate::release::unqualified_architecture(architecture),
                None,
                "{architecture} is limited by its catalog, not by the processor"
            );
            for selected in [
                crate::release::bundled_releases_for_arch(architecture),
                crate::release::bundled_internal_releases_for_arch(architecture).map(|_| Vec::new()),
            ] {
                assert!(
                    selected.is_ok(),
                    "{architecture} resolves to a selection instead of an error"
                );
            }
        }
    }

    phase a_selected_or_imported_architecture_boundary_is_refused_with_its_reason;
    {
        let text = |key: &str| crate::setup::strings::t(key);
        let mut preview = preview();
        preview
            .apply(InstallerPreviewEffect::ContinuePreview)
            .unwrap();
        for (field, value) in [
            ("manufacturer", "Prepared Vendor"),
            ("model", "Prepared Laptop 14"),
            ("variant", "PREPARED-BOARD"),
        ] {
            preview
                .apply(InstallerPreviewEffect::SetTargetIdentityField {
                    field: field.into(),
                    value: value.into(),
                })
                .unwrap();
        }
        assert_eq!(
            preview.apply(InstallerPreviewEffect::SetTargetArchitecture {
                architecture: "ppc64".into(),
            }),
            Err("installer-preview-target-report-unsupported-architecture")
        );
        assert_eq!(
            preview.target.projection()["error"],
            serde_json::json!(text(
                "installer-preview-target-architecture-unsupported-byte-order"
            )),
            "the page names the boundary, and the selection is unchanged"
        );
        assert_ne!(preview.target.architecture(), "ppc64");

        let bytes = report(Some("i686"), vec![supported_graphics()])
            .to_json()
            .unwrap();
        assert_eq!(
            preview
                .target
                .import_bytes(Some("thirtytwobit.json".into()), &bytes),
            Err("installer-preview-target-report-unsupported-architecture")
        );
        assert_eq!(
            preview.target.projection()["error"],
            serde_json::json!(text(
                "installer-preview-target-architecture-unsupported-processor-size"
            ))
        );
        assert_eq!(preview.target.projection()["source"], "declared-model");
    }

    phase an_unsupported_essential_component_blocks_preparation_before_identity;
    {
        let mut preview = preview();
        preview
            .apply(InstallerPreviewEffect::ContinuePreview)
            .unwrap();
        let bytes = report(
            hardware_report::native_architecture().unwrap(),
            vec![component(
                ComponentKind::Graphics,
                "Test graphics",
                SupportState::Unsupported,
                SupportReason::DriverMissing {
                    devices: vec!["Test graphics".into()],
                },
                vec![Evidence {
                    scope: EvidenceScope::Observation,
                    fact: EvidenceFact::Device {
                        name: "Test graphics".into(),
                        driver: None,
                        firmware: None,
                        vendor: None,
                        product: None,
                        reported_problem: false,
                    },
                }],
                Some(Remedy::CheckDriver),
            )],
        )
        .to_json()
        .unwrap();
        preview
            .target
            .import_bytes(Some("blocked.json".into()), &bytes)
            .unwrap();
        assert_eq!(preview.target.projection()["blocks_preparation"], true);
        assert_eq!(
            preview.apply(InstallerPreviewEffect::ContinuePreview),
            Err("installer-preview-target-blocking")
        );
        assert_eq!(preview.journey.page, Page::Target);
    }

    phase recheck_stays_on_the_target_and_never_probes_this_computer;
    {
        let mut preview = preview();
        preview
            .apply(InstallerPreviewEffect::ContinuePreview)
            .unwrap();
        preview
            .apply(InstallerPreviewEffect::SetTargetIdentityField {
                field: "manufacturer".into(),
                value: "Prepared Vendor".into(),
            })
            .unwrap();
        preview
            .apply(InstallerPreviewEffect::SetTargetIdentityField {
                field: "model".into(),
                value: "Prepared Laptop 14".into(),
            })
            .unwrap();
        preview
            .apply(InstallerPreviewEffect::SetTargetIdentityField {
                field: "variant".into(),
                value: "PREPARED-BOARD".into(),
            })
            .unwrap();
        preview
            .apply(InstallerPreviewEffect::RecheckTargetHardware)
            .unwrap();
        assert_eq!(preview.journey.page, Page::Target);
        assert!(preview.native.is_none());
        assert!(preview.storage.facts.is_none());
        assert!(preview.target.ready());
        assert!(preview.target.projection()["error"].is_null());
    }

    phase an_incomplete_target_refuses_continue_and_reveals_the_first_field;
    {
        let mut preview = preview();
        preview
            .apply(InstallerPreviewEffect::ContinuePreview)
            .unwrap();
        assert_eq!(
            preview.apply(InstallerPreviewEffect::ContinuePreview),
            Err("installer-preview-target-incomplete")
        );
        assert_eq!(preview.journey.page, Page::Target);
        assert_eq!(
            preview.target.first_invalid_focus().as_deref(),
            Some("installer.target.manufacturer")
        );
    }

    phase going_back_from_the_target_keeps_the_destination_and_what_was_entered;
    {
        let mut preview = preview();
        preview
            .apply(InstallerPreviewEffect::ContinuePreview)
            .unwrap();
        for (field, value) in [
            ("manufacturer", "Prepared Vendor"),
            ("model", "Prepared Laptop 14"),
            ("variant", "PREPARED-BOARD"),
        ] {
            preview
                .apply(InstallerPreviewEffect::SetTargetIdentityField {
                    field: field.into(),
                    value: value.into(),
                })
                .unwrap();
        }
        preview
            .apply(InstallerPreviewEffect::BackInPreview)
            .unwrap();
        assert_eq!(preview.journey.page, Page::Destination);
        assert_eq!(preview.journey.destination, Some(Destination::Another));
        preview
            .apply(InstallerPreviewEffect::ContinuePreview)
            .unwrap();
        assert_eq!(preview.journey.page, Page::Target);
        assert_eq!(
            preview.target.projection()["report"]["manufacturer"],
            serde_json::json!("Prepared Vendor")
        );
    }

    phase a_board_or_sku_distinguishes_the_model_without_a_variant_name;
    {
        let mut preview = preview();
        preview
            .apply(InstallerPreviewEffect::ContinuePreview)
            .unwrap();
        for (field, value) in [
            ("manufacturer", "Prepared Vendor"),
            ("model", "Prepared Laptop 14"),
            ("board", "PREPARED-BOARD"),
        ] {
            preview
                .apply(InstallerPreviewEffect::SetTargetIdentityField {
                    field: field.into(),
                    value: value.into(),
                })
                .unwrap();
        }
        assert!(preview.target.ready());
        assert_eq!(preview.target.first_invalid_focus(), None);
        assert_eq!(
            preview.target.projection()["report"]["board"],
            serde_json::json!("PREPARED-BOARD")
        );
    }

    phase a_mac_report_or_manual_choice_cannot_route_to_generic_arm_media;
    {
        let mut setup = preview();
        setup.apply(InstallerPreviewEffect::ContinuePreview).unwrap();
        setup.target.set_fields("Apple", "MacBook Air", "M1", "", "");
        setup.target.set_architecture("aarch64".into()).unwrap();
        assert!(!setup.target.ready());
        assert_eq!(
            setup.apply(InstallerPreviewEffect::ContinuePreview),
            Err("installer-preview-target-apple-silicon")
        );
        setup.target.set_architecture("x86_64".into()).unwrap();
        setup.target.set_fields("Apple", "Mac mini", "Intel", "", "");
        assert!(setup.target.ready());

        // Even an older scan with no boot result must not offer generic media.
        let mut mac = report(Some("aarch64"), vec![supported_graphics()]);
        mac.identity.manufacturer = Some("Apple Inc.".into());
        mac.identity.model = Some("Mac16,10".into());
        mac.identity.variant = Some("Apple M4".into());
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("hardware.json");
        crate::helpers::save_report(&path, &mac).unwrap();
        let bytes = std::fs::read(&path).unwrap();
        setup.target.import_file(&path).unwrap();
        assert_eq!(setup.target.projection()["blocks_preparation"], true);
        assert_eq!(
            setup.apply(InstallerPreviewEffect::ContinuePreview),
            Err("installer-preview-target-apple-silicon")
        );
        assert_eq!(setup.journey.page, Page::Target);
        mac.identity.model = Some("Different".into());
        assert!(crate::helpers::save_report(&path, &mac).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), bytes);
        setup.target.clear_report();
        assert!(setup.target.ready());
    }

    phase the_writers_architecture_cannot_override_the_named_machine;
    {
        let mut setup = preview();
        setup.apply(InstallerPreviewEffect::ContinuePreview).unwrap();
        setup.target.set_architecture("x86_64".into()).unwrap();
        for (vendor, model, variant, reason) in [
            ("Apple", "Mac mini (M4, 2024)", "", "installer-preview-target-apple-silicon"),
            ("Apple", "Mac mini", "Apple M4 Pro", "installer-preview-target-apple-silicon"),
            ("Raspberry Pi", "5 Model B", "D0", "installer-preview-target-sd-board"),
            ("Dell", "XPS 13 9345", "OLED", "installer-preview-target-snapdragon-architecture"),
            ("Dell Inc.", "Latitude 7455", "", "installer-preview-target-snapdragon"),
            ("Dell Inc.", "Dell Latitude 7455", "", "installer-preview-target-snapdragon"),
            ("HP", "HP OmniBook X 14-fe0", "", "installer-preview-target-snapdragon"),
            ("Dell", "Inspiron 14 Plus 7441", "", "installer-preview-target-snapdragon"),
            ("Microsoft", "Surface Laptop", "Snapdragon® X Elite", "installer-preview-target-snapdragon"),
            ("Acer", "Swift SF14-11T-X8G1", "", "installer-preview-target-snapdragon"),
            ("Samsung", "NP940XMA-KB1DE", "", "installer-preview-target-snapdragon"),
            ("Samsung", "Galaxy Book4 Edge", "", "installer-preview-target-snapdragon"),
            ("ASUS", "Vivobook S 15 S5507QA_S5507QA", "", "installer-preview-target-snapdragon"),
            ("ASUS", "Zenbook A14 UX3407RA", "", "installer-preview-target-snapdragon"),
            ("HP", "HP EliteBook Ultra G1q", "", "installer-preview-target-snapdragon"),
            ("Medion", "SPRCHRGD 14 S1", "", "installer-preview-target-snapdragon"),
            ("ASUS", "Vivobook", "Snapdragon X", "installer-preview-target-snapdragon"),
            ("HP", "OmniBook", "X1E-78-100", "installer-preview-target-snapdragon"),
            ("Microsoft", "Surface Pro", "X1P64100", "installer-preview-target-snapdragon"),
            ("Lenovo", "21N1", "LCD", "installer-preview-target-snapdragon-architecture"),
            ("Lenovo", "Lenovo 83ED", "", "installer-preview-target-snapdragon"),
            ("Lenovo", "83ED", "Yoga Slim 7x", "installer-preview-target-snapdragon-architecture"),
        ] {
            setup.target.set_fields(vendor, model, variant, "", "");
            assert_eq!(setup.apply(InstallerPreviewEffect::ContinuePreview), Err(reason));
            assert_eq!(setup.journey.page, Page::Target);
        }
        for identifier in ["MacBookAir10,1", "Mac14,8", "Mac15,14", "Mac16,10"] {
            setup.target.set_fields("Apple", identifier, "2024", "", "");
            assert_eq!(setup.apply(InstallerPreviewEffect::ContinuePreview), Err("installer-preview-target-apple-silicon"));
        }
        setup.target.set_fields("Apple", "MacBook Pro", "", "MacBookPro16,3", "");
        assert!(setup.target.ready());
        setup.target.set_fields("Apple", "MacBook Pro", "", "MacBookPro18,3", "");
        assert_eq!(setup.target.blocking_reason(), Some("installer-preview-target-apple-silicon"));
        setup.target.set_fields("HP", "OmniBook", "", "", "X1E-78-100");
        assert_eq!(setup.target.blocking_reason(), Some("installer-preview-target-snapdragon"));
        for (model, sku) in [
            ("Microsoft Surface Laptop, 7th Edition", "Surface_Laptop_7th_Edition_2036"),
            ("Surface Laptop 7", "Surface_Laptop_7th_Edition_For_Business_2037"),
            ("Surface Pro", "Surface_Pro_11th_Edition_2076"),
            ("Surface Pro", "Surface_Pro_with_5G_11th_Edition_For_Business_2078"),
        ] {
            setup.target.set_fields("Microsoft Corporation", model, "", "", sku);
            assert_eq!(setup.apply(InstallerPreviewEffect::ContinuePreview), Err("installer-preview-target-snapdragon"));
            assert_eq!(setup.journey.page, Page::Target);
        }
        setup.target.set_fields("Microsoft", "Surface Laptop 7", "", "", "Surface_Laptop_7th_Edition_With_Intel_For_Business_2107");
        assert!(setup.target.ready());
        setup.target.set_fields("Microsoft", "Surface Laptop 7", "Intel", "", "");
        assert!(setup.target.ready());
        setup.target.set_fields("Lenovo", "ThinkPad T14s Gen 6", "Intel", "", "");
        assert!(setup.target.ready());
        setup.target.set_fields("HP", "EliteBook Ultra G1i", "Intel", "", "");
        assert!(setup.target.ready());
        setup.target.set_fields("Acer", "Swift 14 AI SF14-51", "Intel", "", "");
        assert!(setup.target.ready());
        setup.target.set_fields("Samsung", "Galaxy Book4 Ultra NP960XGL-XG3DE", "Intel", "", "");
        assert!(setup.target.ready());
        setup.target.set_fields("ASUS", "Vivobook S 15", "Intel", "", "");
        assert!(setup.target.ready());
        setup.target.set_fields("Dell", "Dell XPS 13 9340", "Intel", "", "");
        assert!(setup.target.ready());
        setup.target.set_fields("Lenovo", "ThinkPad X1", "Snapdragon X65 modem", "", "");
        assert!(setup.target.ready());
    }

    phase a_board_or_snapdragon_cannot_open_the_generic_writer;
    {
        let mut setup = preview();
        setup.apply(InstallerPreviewEffect::ContinuePreview).unwrap();
        let media = tilo_ui_base::LocalState::new(None);
        setup.media = Some(media.clone());
        let mut surface = report(Some("aarch64"), vec![supported_graphics()]);
        surface.identity.board = Some("microsoft,romulus13".into());
        surface.identity.variant = None;
        setup.target.import_bytes(None, &surface.to_json().unwrap()).unwrap();
        assert_eq!(setup.open_media_writer(), Err("installer-preview-target-snapdragon"));
        assert!(media.get().is_none());
        setup.apply(InstallerPreviewEffect::ClearTargetHardwareReport).unwrap();
        // An unfamiliar firmware vendor spelling must not override a Mac
        // identifier or device tree when excluding generic ARM64 media.
        for (model, board) in [
            ("MacBookAir10,1", None),
            ("Mac mini", Some("apple,j474s")),
            ("MacBook Pro", Some("apple,j514m")),
            ("Mac mini", Some("apple,j773g")),
        ] {
            let mut scan = report(Some("aarch64"), vec![supported_graphics()]);
            scan.identity.manufacturer = Some("Apple Computer, Inc.".into());
            scan.identity.model = Some(model.into());
            scan.identity.variant = board.is_none().then(|| "2020".into());
            scan.identity.board = board.map(str::to_owned);
            setup.target.import_bytes(None, &scan.to_json().unwrap()).unwrap();
            assert_eq!(setup.open_media_writer(), Err("installer-preview-target-apple-silicon"));
            assert!(media.get().is_none());
            setup.apply(InstallerPreviewEffect::ClearTargetHardwareReport).unwrap();
        }
        for board in [
            "raspberrypi,3-model-b-plus",
            "xunlong,orangepi-3b-v2.1",
            "xunlong,orangepi-5",
            "xunlong,orangepi-5-plus",
            "xunlong,orangepi-5-max",
            "xunlong,orangepi-5-ultra",
            "friendlyarm,nanopi-r6c",
            "friendlyarm,nanopi-r6s",
            "friendlyarm,nanopc-t6",
            "friendlyarm,nanopc-t6-lts",
            "hardkernel,odroid-m1s",
            "hardkernel,odroid-m2",
            "armsom,sige7",
            "pine64,quartz64-a",
            "pine64,quartz64-b",
            "pine64,soquartz",
            "pine64,soquartz-blade",
            "pine64,soquartz-cm4io",
            "radxa,cm3",
            "radxa,cm3-io",
            "radxa,rock-3c",
            "radxa,zero-3e",
            "radxa,zero-3w",
            "radxa,rock-5a",
            "radxa,rock-5b",
            "radxa,rock-5b-plus",
            "radxa,rock-5t",
            "radxa,rock-5c",
            "radxa,rock-5-itx",
            "friendlyarm,cm3588-nas",
            "coolpi,pi-4b",
            "indiedroid,nova",
        ] {
            let mut scan = report(Some("aarch64"), vec![supported_graphics()]);
            scan.identity.board = Some(board.into());
            setup.target.import_bytes(None, &scan.to_json().unwrap()).unwrap();
            assert_eq!(setup.open_media_writer(), Err("installer-preview-target-sd-board"));
            assert!(media.get().is_none());
            setup.apply(InstallerPreviewEffect::ClearTargetHardwareReport).unwrap();
        }
        for (vendor, model, variant, reason) in [
            ("Raspberry Pi", "5 Model B", "D0", "installer-preview-target-sd-board"),
            ("Orange Pi", "3B", "v2.1", "installer-preview-target-sd-board"),
            ("FriendlyELEC", "NanoPi R6C", "", "installer-preview-target-sd-board"),
            ("Hardkernel", "ODROID-M1S", "", "installer-preview-target-sd-board"),
            ("Hardkernel", "ODROID-M2", "", "installer-preview-target-sd-board"),
            ("PINE64", "Quartz64 Model A", "", "installer-preview-target-sd-board"),
            ("ArmSoM", "Sige7", "", "installer-preview-target-sd-board"),
            ("FriendlyELEC", "CM3588 NAS", "", "installer-preview-target-sd-board"),
            ("Cool Pi", "4B", "", "installer-preview-target-sd-board"),
            ("Indiedroid", "Nova", "", "installer-preview-target-sd-board"),
            ("PINE64", "SOQuartz", "", "installer-preview-target-sd-board"),
            ("Radxa", "CM3", "", "installer-preview-target-sd-board"),
            ("Radxa", "ROCK 5B", "", "installer-preview-target-sd-board"),
            ("HP", "EliteBook Ultra G1q 14 inch Notebook PC", "", "installer-preview-target-snapdragon"),
            ("Medion", "SPRCHRGD 14 S1", "", "installer-preview-target-snapdragon"),
            ("Acer", "Swift 14 AI", "", "installer-preview-target-snapdragon"),
            ("Acer", "SF14-11", "", "installer-preview-target-snapdragon"),
            ("SAMSUNG ELECTRONICS CO., LTD.", "960XMA", "", "installer-preview-target-snapdragon"),
            ("Samsung", "NP960XMB-KB1UK", "", "installer-preview-target-snapdragon"),
            ("Microsoft Corporation", "Surface Laptop, 7th Edition", "", "installer-preview-target-snapdragon"),
            ("Microsoft", "Surface Pro 11 (LCD)", "", "installer-preview-target-snapdragon"),
            ("Microsoft Corporation", "Microsoft Surface Laptop 7 (13.8″)", "", "installer-preview-target-snapdragon"),
            ("Microsoft", "Surface Pro, 11th Edition", "", "installer-preview-target-snapdragon"),
            ("Lenovo", "ThinkPad T14s Gen 6 (21N1, OLED)", "", "installer-preview-target-snapdragon"),
            ("Microsoft", "Surface Pro 11", "", "installer-preview-target-snapdragon"),
            ("Dell Inc.", "XPS 13 9345", "OLED", "installer-preview-target-payload-missing"),
            ("Lenovo", "21N1", "Snapdragon X", "installer-preview-target-payload-missing"),
            ("Lenovo", "21N1", "LCD", "installer-preview-target-payload-missing"),
            ("Lenovo", "21N1", "OLED", "installer-preview-target-payload-missing"),
            ("Lenovo", "83ED", "Yoga Slim 7x", "installer-preview-target-payload-missing"),
            ("Lenovo", "21N1CTO1WW", "", "installer-preview-target-snapdragon"),
            ("Dell Inc.", "Latitude 7455", "Snapdragon(R) X Elite", "installer-preview-target-snapdragon"),
        ] {
            let mut scan = report(Some("aarch64"), vec![supported_graphics()]);
            scan.identity.manufacturer = Some(vendor.into());
            scan.identity.model = Some(model.into());
            scan.identity.variant = (!variant.is_empty()).then(|| variant.into());
            setup.target.import_bytes(None, &scan.to_json().unwrap()).unwrap();
            assert_eq!(setup.apply(InstallerPreviewEffect::ContinuePreview), Err(reason));
            assert_eq!(setup.open_media_writer(), Err(reason));
            assert!(media.get().is_none());
            setup.apply(InstallerPreviewEffect::ClearTargetHardwareReport).unwrap();
        }
    }

    phase only_the_exact_firmware_model_selects_the_board_image;
    {
        let mut setup = preview();
        setup.target.set_fields("Lenovo", "83ED", "Yoga Slim 7x", "", "");
        setup.target.set_architecture("aarch64".into()).unwrap();
        assert_eq!(setup.target.media_profile(), Ok("lenovo-83ed"));
        let mut laptop = report(Some("aarch64"), vec![supported_graphics()]);
        for (vendor, model, variant, expected) in [
            ("LENOVO", "83ED2", "", Err("installer-preview-target-snapdragon")),
            ("Other", "83ED", "", Ok("generic")),
            ("LENOVO", "83ED", "", Ok("lenovo-83ed")),
            ("Dell Inc.", "XPS 13 9345", "", Ok("dell-xps13-9345")),
            ("Dell", "XPS 13 9345", "Snapdragon X Elite", Ok("dell-xps13-9345")),
            ("LENOVO", "21N1", "LCD", Ok("lenovo-21n1-lcd")),
            ("Lenovo", "21n1", "oled", Ok("lenovo-21n1-oled")),
            ("Lenovo", "21N1", "Snapdragon X", Err("installer-preview-target-thinkpad-panel")),
        ] {
            laptop.identity.manufacturer = Some(vendor.into());
            laptop.identity.model = Some(model.into());
            laptop.identity.variant = (!variant.is_empty()).then(|| variant.into());
            setup.target.import_bytes(None, &laptop.to_json().unwrap()).unwrap();
            assert_eq!(setup.target.media_profile(), expected);
        }
        laptop.identity.variant = Some("LCD".into());
        laptop.identity.board = Some("lenovo,thinkpad-t14s-oled".into());
        setup.target.import_bytes(None, &laptop.to_json().unwrap()).unwrap();
        assert_eq!(setup.target.blocking_reason(), Some("installer-preview-target-board-conflict"));
    }

    phase a_medium_for_another_architecture_never_falls_back_to_this_ones_payload;
    {
        let mut preview = preview();
        preview
            .apply(InstallerPreviewEffect::ContinuePreview)
            .unwrap();
        let host = super::target::host_architecture();
        let other = if host == "aarch64" {
            "x86_64"
        } else {
            "aarch64"
        };
        let bytes = report(Some(other), vec![supported_graphics()])
            .to_json()
            .unwrap();
        preview
            .target
            .import_bytes(Some("elsewhere.json".into()), &bytes)
            .unwrap();
        assert_eq!(preview.target.architecture(), other);
        let media = tilo_ui_base::LocalState::new(None);
        preview.media = Some(media.clone());
        preview.open_media_writer().unwrap();
        assert_eq!(media.get(), Some(super::MediaDestination::Target { architecture: other.to_owned(), profile: "generic" }));
        media.set(None);
        let catalog = tempfile::tempdir().unwrap();
        let path = catalog.path().join("catalog.json");
        std::fs::write(&path, r#"{"schema":2,"tag":"unreleased","releases":[]}"#).unwrap();
        let mut environment = tilo_test_env::ScopedEnv::new();
        environment.set("TILO_STAGING_TEST_CATALOG", &path);
        assert!(
            crate::release::bundled_releases_for_arch(other)
                .unwrap()
                .is_empty()
        );
        assert!(
            crate::release::bundled_internal_releases_for_arch(other)
                .unwrap()
                .is_empty()
        );
        preview.journey.page = Page::Review;
        assert_eq!(
            preview.apply(InstallerPreviewEffect::PrepareUsb),
            Err("installer-preview-target-payload-missing")
        );
    }

}

#[cfg(unix)]
#[test]
fn production_surface_paints_the_target_page_and_routes_its_semantic_effects() {
    use crate::hosting::testing::TestHost;

    let mut app = TestHost::launched(&["--setup"]);
    app.settle();
    app.with_widget::<InstallerPreview, _>(|preview| {
        preview.live = true;
        preview.capabilities.prepared_installation = true;
        preview.journey.destination = Some(Destination::Another);
        preview.journey.page = Page::Target;
        preview.dirty = true;
    })
    .unwrap();
    app.settle();
    for (field, value) in [
        ("manufacturer", "Prepared Vendor"),
        ("model", "Prepared Laptop 14"),
        ("variant", "PREPARED-BOARD"),
    ] {
        app.effect(&InstallerPreviewEffect::SetTargetIdentityField {
            field: field.into(),
            value: value.into(),
        })
        .unwrap();
    }
    app.settle();
    let inspection = app.harness().inspection_json().unwrap();
    for id in [
        "installer.target.manufacturer",
        "installer.target.model",
        "installer.target.variant",
        "installer.target.import",
        "installer.target.architecture.aarch64",
    ] {
        assert!(inspection.contains(id), "missing {id}");
    }
    let status = app
        .effect(&InstallerPreviewEffect::ReadPreview)
        .unwrap()
        .value
        .unwrap();
    assert_eq!(status["page"], "target");
    assert_eq!(status["target"]["source"], "declared-model");
    assert_eq!(status["target"]["destination_check_required"], true);
}

#[test]
fn saving_a_report_waits_for_consent_and_leaves_the_destination_alone() {
    use tilo_process_services::portal::PortalOutcome;
    let (services, recorder) = tilo_process_services::process::ProcessServices::recording();
    let _host = tilo_process_services::process::enter(&services);
    let mut setup = preview();
    recorder.respond_to_pick(PortalOutcome::Cancelled);
    let (tx, scans) = std::sync::mpsc::channel();
    setup
        .report_export
        .choose_with(move || {
            tx.send(()).unwrap();
            report(Some("aarch64"), vec![supported_graphics()])
        })
        .unwrap();
    assert_eq!(
        setup.apply(InstallerPreviewEffect::SaveHardwareReport),
        Err("installer-preview-target-busy")
    );
    tilo_test_env::wait_until("picker cancellation", || setup.report_export.poll());
    assert!(scans.try_recv().is_err());
    assert_eq!(recorder.pick_requests().len(), 1);

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("hardware.json");
    recorder.respond_to_pick(PortalOutcome::Opened(path.clone()));
    setup
        .report_export
        .choose_with(|| report(Some("aarch64"), vec![supported_graphics()]))
        .unwrap();
    tilo_test_env::wait_until("local report", || setup.report_export.poll());
    assert!(setup.target.report().is_none());
    setup
        .apply(InstallerPreviewEffect::ContinuePreview)
        .unwrap();
    assert_eq!(
        setup.apply(InstallerPreviewEffect::SaveHardwareReport),
        Err("installer-preview-wrong-page")
    );
    setup.target.import_file(&path).unwrap();
    assert_eq!(
        setup.target.report().unwrap().identity.model.as_deref(),
        Some("Prepared Laptop 14")
    );
}
