//! Development-only raster evidence from the production renderer and action path.

use super::harness::Walk;
use super::*;

pub(super) fn evidence(harness: &mut ui::headless::Driver, name: &str) {
    let Some(directory) = std::env::var_os("TILO_UI_SCREENSHOT_DIR") else {
        return;
    };
    let directory = std::path::PathBuf::from(directory).join("current-review");
    std::fs::create_dir_all(&directory).unwrap();
    harness.render_png(&directory.join(format!("{name}.png")));
    let theme = harness.theme();
    let mut metadata = format!(
        "ui_scale={} text_scale={}\n",
        theme.ui_scale, theme.text_scale
    );
    for (index, run) in harness
        .scene()
        .encoding()
        .resources
        .glyph_runs
        .iter()
        .enumerate()
    {
        let font_file = format!("font-{}-{}.bin", run.font.data.len(), run.font.index);
        metadata.push_str(&format!(
            "run={index} size={} face_index={} font_file={font_file}\n",
            run.font_size, run.font.index
        ));
        let path = directory.join(font_file);
        if path.exists() {
            assert_eq!(std::fs::read(&path).unwrap(), run.font.data.as_ref());
        } else {
            std::fs::write(path, run.font.data.as_ref()).unwrap();
        }
    }
    fn image_geometry(root: &dyn Widget, metadata: &mut String) {
        if root.name() == "Image" {
            metadata.push_str(&format!(
                "image_rect={:?} label={:?}\n",
                root.get_rect(),
                root.accessibility().and_then(|node| node.name)
            ));
        }
        for child in root.children() {
            image_geometry(child, metadata);
        }
    }
    if let Some(preview) =
        crate::hosting::testing::find::<InstallerPreview>(harness.root_widget_mut())
    {
        image_geometry(preview, &mut metadata);
    }
    std::fs::write(directory.join(format!("{name}.txt")), metadata).unwrap();
    eprintln!("current raster evidence: {name}");
}

#[test]
#[cfg(unix)]
fn current_migrate_password_and_review_raster_matrix() {
    // Use the same walk and filenames for quick design reviews and the full matrix.
    let identity_only = std::env::var("T_INPUT_SCREENS").as_deref() == Ok("identity");
    let private = tempfile::tempdir().unwrap();
    let mut environment = tilo_test_env::ScopedEnv::new();
    for key in [
        "HOME",
        "XDG_STATE_HOME",
        "XDG_CONFIG_HOME",
        "XDG_DATA_HOME",
        "XDG_CACHE_HOME",
        "XDG_RUNTIME_DIR",
    ] {
        let path = private.path().join(key);
        std::fs::create_dir_all(&path).unwrap();
        environment.set(key, path);
    }
    environment.remove("DISPLAY");
    environment.remove("WAYLAND_DISPLAY");
    for (tag, theme) in [
        ("dark", Theme::dark()),
        ("light", Theme::light()),
        ("high-contrast", Theme::high_contrast()),
    ] {
        for viewport in [(1180, 820), (640, 800), (320, 800)] {
            for text_scale in [1.0, 2.0] {
                if identity_only && !matches!((viewport.0, text_scale), (320, _) | (1180, 1.0)) {
                    continue;
                }
                let tag = format!("{tag}-{}x{}-text{text_scale}", viewport.0, viewport.1);
                let mut app = Walk::at(
                    Page::Migrate,
                    viewport,
                    theme.clone().with_text_scale(text_scale),
                );
                evidence(app.harness(), &format!("migrate-{tag}"));
                app.edit(|preview| preview.live = true);
                for choice in ["returning", "new"] {
                    app.effect(&InstallerPreviewEffect::ChoosePreview {
                        choice: choice.into(),
                    })
                    .unwrap();
                    evidence(app.harness(), &format!("migrate-{choice}-{tag}"));
                    if choice == "returning" {
                        app.effect(&InstallerPreviewEffect::BackInPreview).unwrap();
                    }
                }
                app.edit(|preview| preview.sign_in.complete_login());
                evidence(app.harness(), &format!("migrate-ready-{tag}"));
                app.act([InstallerPreviewEffect::ContinuePreview]);
                app.edit(|preview| preview.journey.page = Page::Review);
                evidence(app.harness(), &format!("review-identity-{tag}"));
                if identity_only {
                    continue;
                }
                app.with_widget::<InstallerPreview, _>(|preview| {
                    preview.live = false;
                    preview.journey.page = Page::Password;
                    preview.dirty = true;
                })
                .unwrap();
                app.harness()
                    .perform_named("installer.password", &tilo_ui_base::a11y::Action::Focus)
                    .unwrap();
                app.harness().type_text("short");
                app.harness().key("Tab");
                app.settle();
                app.with_widget::<InstallerPreview, _>(|preview| {
                    assert!(
                        harness::control(preview, "installer.password")
                            .unwrap()
                            .accessibility()
                            .unwrap()
                            .state
                            .invalid
                    );
                })
                .unwrap();
                evidence(app.harness(), &format!("password-blur-{tag}"));
                for effect in [
                    InstallerPreviewEffect::SetPreviewPassword {
                        value: "walnut telescope amber meadow".into(),
                    },
                    InstallerPreviewEffect::SetPreviewConfirmation {
                        value: "different unrelated installation words".into(),
                    },
                ] {
                    app.effect(&effect).unwrap();
                }
                app.settle();
                evidence(app.harness(), &format!("password-mismatch-{tag}"));
                app.effect(&InstallerPreviewEffect::SetPreviewConfirmation {
                    value: "walnut telescope amber meadow".into(),
                })
                .unwrap();
                app.with_widget::<InstallerPreview, _>(|preview| {
                    assert!(preview.password_continue_enabled())
                })
                .unwrap();
                evidence(app.harness(), &format!("password-corrected-{tag}"));
                app.effect(&InstallerPreviewEffect::ContinuePreview)
                    .unwrap();
                app.with_widget::<InstallerPreview, _>(|preview| {
                    assert_eq!(preview.journey.page, Page::Devices)
                })
                .unwrap();
                evidence(app.harness(), &format!("name-computer-{tag}"));
                app.with_widget::<InstallerPreview, _>(|preview| {
                    preview.live = true;
                    preview.journey.page = Page::Review;
                    preview.dirty = true;
                })
                .unwrap();
                app.settle();
                evidence(app.harness(), &format!("review-blocked-top-{tag}"));
                let body = app
                    .with_widget::<InstallerPreview, _>(|preview| {
                        harness::body_scroll_geometry(preview).unwrap().0
                    })
                    .unwrap();
                app.harness()
                    .send(&tilo_ui_base::synthetic_input::cursor_moved(
                        body.x0 + 2.0,
                        body.center().y,
                    ));
                for _ in 0..40 {
                    app.harness().scroll(0.0, -10.0);
                }
                app.settle();
                app.with_widget::<InstallerPreview, _>(|preview| {
                    assert_eq!(
                        preview.journey.page,
                        Page::Review,
                        "scrolling must not activate a review row"
                    )
                })
                .unwrap();
                evidence(app.harness(), &format!("review-blocked-bottom-{tag}"));
            }
        }
    }
}

#[test]
fn a_waiting_plan_shows_the_question_the_other_computer_sent() {
    for (name, theme, size) in [
        ("dark", Theme::dark(), (320, 568)),
        ("light", Theme::light(), (960, 720)),
    ] {
        let mut app = Walk::at(Page::Destination, size, theme);
        app.edit(|preview| {
            preview.journey.destination = None;
            let plan = machine::example().plan;
            preview.machine.waiting = vec![
                install_profile_model::plan::WaitingPlan {
                    plan,
                    drives: vec![],
                    asks: vec![install_profile_model::plan::Question {
                        choice: "disk".into(),
                        reason: "Two drives match. Choose the one to install on.".into(),
                    }],
                }
                .into(),
            ];
        });
        app.settle();
        let state = app.read();
        let waiting = &state["machine"]["waiting"][0];
        assert!(waiting["disk_answer"].is_null());
        assert!(
            waiting["questions"][0]["text"]
                .as_str()
                .unwrap()
                .contains("Two drives")
        );
        evidence(app.harness(), &format!("waiting-{name}"));
    }
}

#[test]
fn windows_checks_the_destination_before_opening_the_writer() {
    for (name, theme, viewport) in [
        ("dark", Theme::dark(), (320, 568)),
        ("light", Theme::light(), (960, 720)),
    ] {
        let mut app = Walk::at(Page::Destination, viewport, theme);
        app.edit(|preview| {
            preview.live = true;
            preview.linux = false;
            preview.full_os_host = true;
            preview.capabilities.prepared_installation = false;
            preview.journey.destination = None;
        });
        app.settle();
        evidence(app.harness(), &format!("windows-destination-{name}"));
        app.click("installer.choice.another");
        assert_eq!(app.read()["page"], "target");
        evidence(app.harness(), &format!("windows-target-{name}"));
        app.click("installer.target.use-model");
        for (field, value) in [
            ("manufacturer", "Example"),
            ("model", "Laptop"),
            ("variant", "Rev A"),
        ] {
            app.act([InstallerPreviewEffect::SetTargetIdentityField {
                field: field.into(),
                value: value.into(),
            }]);
        }
        app.act([InstallerPreviewEffect::ContinuePreview]);
        super::parity_tests::assert_writer_open(&mut app);
    }
}

#[test]
#[cfg(unix)]
fn an_unavailable_target_can_be_replaced_or_entered_manually() {
    let mut report = super::target_tests::report(
        Some("aarch64"),
        vec![super::target_tests::supported_graphics()],
    );
    report.identity.manufacturer = Some("Dell".into());
    report.identity.model = Some("Latitude 7455".into());
    report.identity.variant = Some("Snapdragon X Elite".into());
    report.identity.board = None;
    let bytes = report.to_json().unwrap();
    for (name, theme, viewport) in [
        ("dark", Theme::dark(), (320, 568)),
        ("light", Theme::light(), (1180, 820)),
    ] {
        let mut app = Walk::at(Page::Target, viewport, theme);
        app.edit(|preview| {
            preview.live = true;
            preview.capabilities.prepared_installation = true;
            preview.journey.destination = Some(Destination::Another);
        });
        app.settle();
        evidence(app.harness(), &format!("target-{name}"));
        app.click("installer.target.use-model");
        assert!(
            super::harness::control(
                app.harness().root_widget_mut(),
                "installer.target.manufacturer"
            )
            .is_some()
        );
        evidence(app.harness(), &format!("target-manual-{name}"));
        app.edit(|preview| preview.target.import_bytes(None, &bytes).unwrap());
        app.settle();
        evidence(app.harness(), &format!("target-report-{name}"));
        let root = app.harness().root_widget_mut();
        assert!(super::harness::control(root, "installer.target.media-unavailable").is_some());
        assert!(super::harness::control(root, "installer.next").is_none());
        super::harness::assert_model_guide(root, "#firmware=x1e80100-dell-latitude-7455");
        {
            let (services, recorder) = tilo_process_services::process::ProcessServices::recording();
            let _host = tilo_process_services::process::enter(&services);
            app.click(&t("installer-preview-target-open-export"));
            tilo_test_env::wait_until("the driver guide opens", || {
                !recorder.opened_uris().is_empty()
            });
            assert_eq!(
                recorder.opened_uris(),
                ["https://tilo.so/docs/install/#firmware=x1e80100-dell-latitude-7455"]
            );
        }
        // Replacing the report must replace the link too.
        for (vendor, model, variant, link) in [
            (
                "Microsoft",
                "Surface Pro 11",
                "Snapdragon X Elite",
                "?mode=os&family=os-snapdragon",
            ),
            ("Apple", "Mac16,10", "Apple M4", "#disk=apple-j773g"),
            ("Apple", "Mac16,11", "Apple M4 Pro", "#mac=Mac16,11"),
            (
                "Apple",
                "Mac16,10",
                "Apple M4 Pro",
                "?mode=os&family=os-mac",
            ),
            ("Raspberry Pi", "5", "Rev 1.0", "?mode=os&family=os-sbc"),
            ("Lenovo", "21N1", "OLED", "#disk=lenovo-21n1-oled"),
        ] {
            report.identity.manufacturer = Some(vendor.into());
            report.identity.model = Some(model.into());
            report.identity.variant = Some(variant.into());
            let replacement = report.to_json().unwrap();
            app.edit(|preview| preview.target.import_bytes(None, &replacement).unwrap());
            app.settle();
            super::harness::assert_model_guide(app.harness().root_widget_mut(), link);
            if variant == "Apple M4" {
                evidence(app.harness(), &format!("target-mac-{name}"));
            } else if model == "Mac16,11" {
                evidence(app.harness(), &format!("target-mac-no-disk-{name}"));
            }
        }
        app.click("installer.target.use-model");
        assert!(app.view(|preview| preview.target.report().is_none()));
        let model_rect = |app: &mut Walk| {
            super::harness::control(app.harness().root_widget_mut(), "installer.target.model")
                .unwrap()
                .get_rect()
        };
        let before = model_rect(&mut app);
        for (value, identifier) in [
            ("Mac16,1", "Mac16,1"),
            (" mac16,10 ", "Mac16,10"),
            ("Mac16,11", "Mac16,11"),
        ] {
            app.act([InstallerPreviewEffect::SetTargetIdentityField {
                field: "model".into(),
                value: value.into(),
            }]);
            app.settle();
            assert_eq!(
                model_rect(&mut app),
                before,
                "keep the input still while typing"
            );
            assert!(app.view(|preview| !preview.target.ready()));
            let root = app.harness().root_widget_mut();
            assert!(super::harness::control(root, "installer.next").is_none());
            let link =
                super::harness::control(root, &t("installer-preview-target-open-guide")).unwrap();
            let url = format!("https://tilo.so/docs/install/#mac={identifier}");
            assert_eq!(
                link.accessibility().unwrap().value.as_deref(),
                Some(url.as_str())
            );
            if identifier == "Mac16,10" {
                evidence(app.harness(), &format!("target-manual-mac-{name}"));
            }
        }
        app.act([InstallerPreviewEffect::SetTargetIdentityField {
            field: "manufacturer".into(),
            value: "Dell".into(),
        }]);
        app.settle();
        assert!(
            super::harness::control(
                app.harness().root_widget_mut(),
                &t("installer-preview-target-open-guide")
            )
            .is_none()
        );
        for (vendor, model, variant, disk) in [
            ("Dell", "XPS 13 9345", "", Some("dell-xps13-9345")),
            ("Lenovo", "83ED", "", Some("lenovo-83ed")),
            ("Lenovo", "21N1", "", None),
            ("Lenovo", "21N1", "LCD", Some("lenovo-21n1-lcd")),
            ("Lenovo", "21N1", "OLED", Some("lenovo-21n1-oled")),
        ] {
            if variant.is_empty() {
                app.act(
                    [("manufacturer", vendor), ("model", model)].map(|(field, value)| {
                        InstallerPreviewEffect::SetTargetIdentityField {
                            field: field.into(),
                            value: value.into(),
                        }
                    }),
                );
                app.settle();
            } else {
                app.click(&format!("installer.target.panel.{variant}"));
            }
            if variant == "OLED" {
                evidence(app.harness(), &format!("target-manual-thinkpad-{name}"));
            }
            let root = app.harness().root_widget_mut();
            assert!(super::harness::control(root, "installer.next").is_none());
            let link = super::harness::control(root, &t("installer-preview-target-ssd-guide"));
            assert_eq!(
                link.and_then(|link| link.accessibility().unwrap().value),
                disk.map(|key| format!("https://tilo.so/docs/install/#disk={key}"))
            );
            if vendor == "Dell" {
                evidence(app.harness(), &format!("target-manual-snapdragon-{name}"));
            }
        }
    }
}

#[test]
#[cfg(unix)]
fn hardware_report_is_available_before_choosing_a_destination() {
    for (name, theme, viewport) in [
        ("destination-dark", Theme::dark(), (320, 568)),
        ("destination-light", Theme::light(), (480, 800)),
        ("destination-wide", Theme::light(), (1180, 820)),
    ] {
        let mut app = Walk::at(Page::Destination, viewport, theme);
        app.edit(|preview| {
            preview.live = true;
            preview.journey.destination = None;
        });
        app.settle();
        evidence(app.harness(), name);
        assert!(
            super::harness::control(app.harness().root_widget_mut(), "installer.save-report")
                .is_some()
        );
    }
}

#[cfg(unix)]
#[test]
fn the_image_writer_can_save_a_report_without_choosing_an_image() {
    use crate::resource::ImagerEffect;
    use tilo_process_services::portal::PortalOutcome;
    let (_state, _environment) = super::harness::private_state();
    let (services, recorder) = tilo_process_services::process::ProcessServices::recording();
    let _host = tilo_process_services::process::enter(&services);
    for (name, theme, viewport) in [
        ("writer-dark", Theme::dark(), (320, 568)),
        ("writer-light", Theme::light(), (960, 720)),
    ] {
        let mut app = crate::hosting::testing::TestHost::launched(&[]);
        app.harness().resize(viewport).unwrap();
        app.harness().set_theme(theme.with_reduce_motion(true));
        app.settle();
        evidence(app.harness(), name);
        recorder.respond_to_pick(PortalOutcome::Cancelled);
        app.effect(&ImagerEffect::SaveHardwareReport).unwrap();
        app.settle();
        assert!(app.state().source.is_none());
    }
    assert_eq!(recorder.pick_requests().len(), 2);
}
