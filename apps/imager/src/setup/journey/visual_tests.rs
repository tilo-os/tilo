use super::harness::{Walk, body_scroll_geometry, control, inspect_controls, paint_app};
use super::*;
use crate::hosting::testing::TestHost;

fn paint_screen(
    scenario: &str,
    ids: &[&str],
    viewport: (u32, u32),
    theme: Theme,
    tag: &str,
) -> TestHost {
    let mut app = TestHost::capture_at(Some(scenario), viewport);
    app.harness().set_theme(theme.with_reduce_motion(true));
    paint_app(&mut app, scenario, ids, viewport, tag);
    app
}

#[test]
fn viewport_growth_keeps_logical_type_and_controls_and_pointer_mapping() {
    fn heading_font(root: &mut dyn Widget, theme: &Theme) -> Option<f32> {
        if root.test_id() == Some("installer.heading") {
            let mut scene = Scene::new();
            root.draw_child(
                &mut scene,
                Affine::IDENTITY,
                &mut tilo_ui_base::TextRenderer::new(),
                theme,
                &tilo_ui_base::draw::DrawEnv::default(),
            );
            let runs = &scene.encoding().resources.glyph_runs;
            assert!(!runs.is_empty(), "the heading must paint real glyphs");
            let size = runs[0].font_size;
            assert!(runs.iter().all(|run| run.font_size == size));
            return Some(size);
        }
        root.children_mut()
            .into_iter()
            .find_map(|child| heading_font(child, theme))
    }
    for (theme_name, theme) in [("dark", Theme::dark()), ("light", Theme::light())] {
        let mut unscaled: Option<(f32, f64, f64)> = None;
        for host_scale in [1.0, 1.5, 2.0] {
            let initial = match host_scale {
                1.0 => (1180, 820),
                1.5 => (1770, 1230),
                _ => (2360, 1640),
            };
            let mut app = TestHost::capture_at(Some("installer-migrate"), initial);
            app.harness().set_theme(
                theme
                    .clone()
                    .with_ui_scale(host_scale)
                    .with_reduce_motion(true),
            );
            let mut original = None;
            for viewport in [initial, (5120, 2822), (3840, 2160), (2560, 1440)] {
                app.harness().resize(viewport).unwrap();
                paint_app(
                    &mut app,
                    "installer-migrate",
                    &["installer.ticket", "installer.next"],
                    viewport,
                    &format!("{theme_name}-logical-size-{host_scale}"),
                );
                let dimensions = app
                    .with_widget::<InstallerPreview, _>(|preview| {
                        let heading_size =
                            heading_font(preview, &theme.clone().with_ui_scale(host_scale))
                                .unwrap();
                        let name = control(preview, "installer.ticket").unwrap().get_rect();
                        let next = control(preview, "installer.next").unwrap().get_rect();
                        let metrics = &theme.tokens.metrics;
                        assert!(
                            (name.width() - f64::from(metrics.content_min_width * host_scale))
                                .abs()
                                < 1.0
                        );
                        // The column is centred in the room the page's scroll bar leaves: its
                        // gutter is kept on the trailing edge on every step.
                        let (body, _) = body_scroll_geometry(preview).unwrap();
                        let room = body.x1 - f64::from(metrics.scrollbar_gutter * host_scale);
                        assert!((name.center().x - f64::midpoint(body.x0, room)).abs() < 1.0);
                        (heading_size, name.height(), next.height())
                    })
                    .unwrap();
                if let Some(expected) = original {
                    assert_eq!(
                        dimensions, expected,
                        "viewport growth must add whitespace, not magnify: {viewport:?}"
                    );
                } else {
                    original = Some(dimensions);
                }
                if let Some((font, field, button)) = unscaled {
                    assert_eq!(dimensions.0, font * host_scale);
                    for (actual, base) in [(dimensions.1, field), (dimensions.2, button)] {
                        assert!(
                            (actual - base * f64::from(host_scale)).abs() < 0.01,
                            "host UI scale must apply exactly once: {actual}, {base}, {host_scale}"
                        );
                    }
                } else {
                    unscaled = Some(dimensions);
                }
                let next = app
                    .with_widget::<InstallerPreview, _>(|preview| {
                        control(preview, "installer.next")
                            .unwrap()
                            .get_rect()
                            .center()
                    })
                    .unwrap();
                app.harness().click_at(next.x, next.y);
                app.settle();
                app.with_widget::<InstallerPreview, _>(|preview| {
                    assert_eq!(
                        preview.journey.page,
                        Page::Devices,
                        "pointer coordinates must match the resized painted control"
                    );
                    preview.journey.page = Page::Password;
                    preview.dirty = true;
                })
                .unwrap();
                paint_app(
                    &mut app,
                    "installer-password",
                    &[
                        "installer.password",
                        "installer.confirmation",
                        "installer.next",
                    ],
                    viewport,
                    &format!("{theme_name}-logical-size-{host_scale}"),
                );
                app.harness().click_named("installer.back").unwrap();
                app.settle();
                app.with_widget::<InstallerPreview, _>(|preview| {
                    assert_eq!(preview.journey.page, Page::Migrate);
                })
                .unwrap();
            }
        }
    }
}

#[test]
#[cfg(unix)]
fn destination_review_edit_exposes_cancel_and_restores_choices_through_public_actions() {
    for (viewport, theme) in [((480, 800), Theme::dark()), ((1180, 820), Theme::light())] {
        let mut app = Walk::at(Page::Review, viewport, theme);
        app.edit(|preview| preview.capture = true);
        let original = app.read();
        assert_eq!(original["page"], "review");
        app.act([InstallerPreviewEffect::EditPreview {
            section: "destination".into(),
        }]);
        app.settle();
        app.view(|preview| {
            assert_eq!(preview.journey.page, Page::Destination);
            assert!(preview.journey.cancels_edit());
            inspect_controls(preview, &["installer.back", "installer.next"], viewport);
        });
        app.act([InstallerPreviewEffect::ChoosePreview {
            choice: "another".into(),
        }]);
        assert_eq!(app.read()["destination"], "another");
        app.act([InstallerPreviewEffect::BackInPreview]);
        let restored = app.read();
        assert_eq!(restored["page"], "review");
        for field in ["destination", "device_name"] {
            assert_eq!(
                restored[field], original[field],
                "changed {field} on cancel"
            );
        }
        app.act([InstallerPreviewEffect::EditPreview {
            section: "destination".into(),
        }]);
        app.settle();
        app.view(|preview| {
            assert_eq!(preview.journey.destination, Some(Destination::Computer));
            inspect_controls(preview, &["installer.back"], viewport);
        });
    }
}

fn paint_guided_pages(viewport: (u32, u32), scale: f32) {
    let screens: &[(&str, &[&str])] = &[
        (
            "installer-destination",
            &["installer.choice.computer", "installer.choice.another"],
        ),
        (
            "installer-migrate",
            &[
                "installer.ticket",
                "installer.migrate.sign-in",
                "installer.next",
            ],
        ),
        (
            "installer-password",
            &[
                "installer.password",
                "installer.confirmation",
                "installer.next",
            ],
        ),
        (
            "installer-devices",
            &["installer.device-name", "installer.next"],
        ),
        (
            "installer-review",
            &["installer.review.destination", "installer.next"],
        ),
    ];
    for (name, theme) in themes() {
        let theme = theme.with_ui_scale(scale);
        for (scenario, ids) in screens {
            paint_screen(scenario, ids, viewport, theme.clone(), name);
        }
    }
}

fn themes() -> [(&'static str, Theme); 3] {
    [
        ("dark", Theme::dark()),
        ("light", Theme::light()),
        ("high-contrast", Theme::high_contrast()),
    ]
}

const STORAGE_CONTROLS: &[&str] = &[
    "installer.storage.size",
    "installer.storage.slider",
    "installer.next",
];

fn open_disk_details(app: &mut TestHost, viewport: (u32, u32)) -> (f64, f64) {
    // At large text sizes the disk details can be below the fold. Keyboard
    // focus must reveal the whole button above the pinned navigation.
    let id = "installer.storage.details";
    app.harness()
        .perform_named(id, &tilo_ui_base::a11y::Action::Focus)
        .unwrap();
    app.settle();
    let point = app
        .with_widget::<InstallerPreview, _>(|preview| {
            inspect_controls(preview, &[id, "installer.next"], viewport);
            let rect = control(preview, id).unwrap().get_rect();
            let (body, _) = body_scroll_geometry(preview).unwrap();
            assert!(
                rect.y0 >= body.y0 && rect.y1 <= body.y1,
                "{rect:?} outside {body:?}"
            );
            rect.center()
        })
        .unwrap();
    app.harness().click_at(point.x, point.y);
    app.settle();
    app.with_widget::<InstallerPreview, _>(|preview| {
        assert!(control(preview, "installer.storage.capacity").is_some());
        assert!(control(preview, "installer.storage.before").is_some());
    })
    .unwrap();
    (point.x, point.y)
}

fn compact_storage_cases(mut check: impl FnMut((u32, u32), Theme, &str)) {
    for (name, theme) in themes() {
        for width in [320, 480, 640] {
            check((width, 800), theme.clone(), name);
            check(
                (width, 800),
                theme.clone().with_text_scale(2.0),
                &format!("{name}-text2"),
            );
        }
    }
}

#[test]
fn storage_at_compact_widths() {
    compact_storage_cases(|viewport, theme, tag| {
        let mut app = paint_screen("installer-storage", STORAGE_CONTROLS, viewport, theme, tag);
        open_disk_details(&mut app, viewport);
        paint_app(
            &mut app,
            "installer-storage-details",
            &["installer.storage.details", "installer.next"],
            viewport,
            tag,
        );
    });
}

#[cfg(unix)]
#[test]
fn storage_at_compact_widths_shows_the_full_resize_before_opening_details() {
    use super::super::internal_install_flow::RUNTIME_ALLOW_VAR;
    use super::super::staging::probe::HostFacts;
    use crate::backend::plan::tests::windows_basis;

    let viewport = (320, 568);
    let mut app = Walk::launched_with(&[(RUNTIME_ALLOW_VAR, "1")]);
    app.harness().resize(viewport).unwrap();
    app.edit(|preview| {
        preview.journey.destination = Some(Destination::Computer);
        preview.journey.page = Page::Storage;
        preview.media = None;
        preview.storage.accept(HostFacts {
            basis: Some(windows_basis(512, 500, 100, false)),
            bitlocker_protected: false,
            blockers: Vec::new(),
        });
    });
    app.act([InstallerPreviewEffect::SetStorageSize { gib: 120 }]);
    for (tag, theme) in themes() {
        app.harness().set_theme(theme.with_reduce_motion(true));
        paint_app(
            &mut app,
            "installer-storage-resize",
            STORAGE_CONTROLS,
            viewport,
            tag,
        );
        app.view(|preview| {
            let says = |id, gib| {
                let node = control(preview, id).unwrap().accessibility().unwrap();
                assert!(node.name.unwrap().contains(&sized(gib, Units::Gibibytes)));
            };
            let slider = control(preview, "installer.storage.slider").unwrap();
            assert_eq!(
                slider.accessibility().unwrap().value,
                Some(sized(162 << 30, Units::Gibibytes))
            );
            says("installer.storage.target", 120 << 30);
            says("installer.storage.temporary", 42 << 30);
            assert!(control(preview, "installer.storage.retained").is_some());
            assert!(control(preview, "installer.storage.keep").is_none());
            assert!(control(preview, "installer.storage.before").is_none());
            assert!(control(preview, "installer.storage.capacity").is_none());
        });
    }
}

#[cfg(unix)]
#[test]
fn storage_at_compact_widths_can_return_to_a_fit_without_resizing() {
    use crate::backend::plan::tests::windows_basis;
    use crate::setup::staging::probe::HostFacts;

    let viewport = (320, 568);
    let mut app = Walk::at(Page::Storage, viewport, Theme::light());
    let facts = || HostFacts {
        basis: Some(windows_basis(512, 420, 100, false)),
        bitlocker_protected: false,
        blockers: Vec::new(),
    };
    app.edit(|preview| preview.storage.accept(facts()));
    app.settle();
    let resizing = |preview: &mut InstallerPreview| {
        preview.storage.admit().unwrap();
        preview
            .storage
            .plan
            .as_ref()
            .unwrap()
            .as_ref()
            .unwrap()
            .shrink
            .is_some()
    };
    assert!(!app.view(resizing));
    let limit = app.view(|preview| preview.storage.selected());
    app.view(|preview| {
        let value = control(preview, "installer.storage.limit").unwrap();
        assert_eq!(
            value.accessibility().unwrap().name,
            Some(sized(91 << 30, Units::Gibibytes))
        );
    });
    paint_app(
        &mut app,
        "installer-storage-at-limit",
        STORAGE_CONTROLS,
        viewport,
        "light",
    );
    let slider = |preview: &mut InstallerPreview| {
        control(preview, "installer.storage.slider")
            .unwrap()
            .get_rect()
    };
    let track = app.view(slider);
    let unallocated = |preview: &mut InstallerPreview| {
        control(preview, "installer.storage.unallocated")
            .unwrap()
            .accessibility()
            .unwrap()
            .name
            .unwrap()
    };
    let at_limit = sized(1 << 30, Units::Binary);
    assert_eq!(app.view(unallocated), at_limit);
    app.act([InstallerPreviewEffect::SetStorageSize { gib: 40 }]);
    assert!(!app.view(resizing));
    paint_app(
        &mut app,
        "installer-storage-before-resize",
        &["installer.storage.keep", "installer.next"],
        viewport,
        "light",
    );
    assert_eq!(app.view(unallocated), sized(10 << 30, Units::Binary));
    app.click("installer.storage.keep");
    assert_eq!(app.view(unallocated), at_limit);
    assert!(!app.view(resizing));
    assert_eq!(app.view(|preview| preview.storage.selected()), limit);
    app.act([InstallerPreviewEffect::SetStorageSize { gib: 64 }]);
    app.edit(|preview| preview.storage.accept(facts()));
    app.settle();
    assert!(app.view(resizing));
    assert_eq!(app.view(slider), track);
    for (tag, theme, size) in [
        ("dark-text2", Theme::dark().with_text_scale(2.0), (320, 800)),
        ("dark", Theme::dark(), (1180, 820)),
        ("light", Theme::light(), viewport),
    ] {
        app.harness().resize(size).unwrap();
        app.harness().set_theme(theme.with_reduce_motion(true));
        app.settle();
        app.focus("installer.storage.keep");
        paint_app(
            &mut app,
            "installer-storage-fit",
            &["installer.storage.keep", "installer.next"],
            size,
            tag,
        );
    }
    app.click("installer.storage.keep");
    assert!(!app.view(resizing));
    // One more GiB crosses the alignment and staging boundary.
    assert_eq!(
        app.view(|preview| preview.storage.preferred_gib),
        Some(limit)
    );
    app.act([InstallerPreviewEffect::SetStorageSize { gib: limit + 1 }]);
    assert!(app.view(resizing));
}

#[cfg(unix)]
#[test]
fn storage_at_compact_widths_when_the_minimum_does_not_fit() {
    use super::super::internal_install_flow::RUNTIME_ALLOW_VAR;
    use crate::setup::staging::probe::{Blocker, HostFacts};

    let viewport = (320, 568);
    let mut app = Walk::launched_with(&[(RUNTIME_ALLOW_VAR, "1")]);
    app.harness().resize(viewport).unwrap();
    use crate::backend::plan::tests::{C_GUID, linux_basis, part, windows_basis};
    let fixed = part(1, C_GUID, 2048, (100_u64 << 30) / 512 - 1);
    for (case, basis, guidance) in [
        (
            "small",
            linux_basis(512, 60 << 30, vec![]),
            "installer-storage-small-disk",
        ),
        (
            "fixed",
            linux_basis(512, 128 << 30, vec![fixed]),
            "installer-storage-no-resize",
        ),
        (
            "full",
            windows_basis(128, 125, 100, false),
            "installer-preview-storage-shortfall",
        ),
    ] {
        app.edit(|preview| {
            preview.journey.destination = Some(Destination::Computer);
            preview.journey.page = Page::Storage;
            preview.media = None;
            preview.storage.accept(HostFacts {
                basis: Some(basis),
                bitlocker_protected: false,
                blockers: vec![Blocker::InsufficientSpace],
            });
        });
        for (tag, theme) in themes() {
            app.harness().set_theme(theme.with_reduce_motion(true));
            paint_app(
                &mut app,
                &format!("installer-storage-{case}"),
                &["installer.storage.recheck", "installer.back"],
                viewport,
                tag,
            );
            app.view(|preview| {
                let advice = control(preview, "installer.storage.guidance").unwrap();
                assert_eq!(advice.accessibility().unwrap().name, Some(t(guidance)));
                assert!(control(preview, "installer.storage.size").is_none());
                assert!(control(preview, "installer.next").is_none());
                assert!(!preview.effect_page_admitted("continue-preview"));
            });
        }
    }
}

#[test]
fn disk_details_at_compact_widths() {
    // Exercise keyboard focus and hit testing even on hosts without a graphics adapter.
    compact_storage_cases(|viewport, theme, _| {
        let mut app = TestHost::capture_at(Some("installer-storage"), viewport);
        app.harness().set_theme(theme.with_reduce_motion(true));
        app.settle();
        app.with_widget::<InstallerPreview, _>(|preview| {
            inspect_controls(preview, STORAGE_CONTROLS, viewport);
        })
        .unwrap();
        let (x, y) = open_disk_details(&mut app, viewport);
        // A second click without moving the pointer must collapse the same section.
        app.harness().click_at(x, y);
        app.settle();
        app.with_widget::<InstallerPreview, _>(|preview| {
            assert!(control(preview, "installer.storage.capacity").is_none());
        })
        .unwrap();
    });
}

#[test]
fn guided_pages_at_compact_width() {
    paint_guided_pages((480, 800), 1.0);
}

#[test]
fn guided_pages_at_desktop_sizes_and_scales() {
    for (viewport, scale) in [((800, 600), 1.0), ((1180, 820), 1.0), ((2560, 1440), 2.0)] {
        paint_guided_pages(viewport, scale);
        for (name, theme) in themes() {
            let mut app = TestHost::capture_at(Some("installer-storage"), viewport);
            app.harness()
                .set_theme(theme.with_ui_scale(scale).with_reduce_motion(true));
            paint_app(
                &mut app,
                "installer-storage",
                STORAGE_CONTROLS,
                viewport,
                name,
            );
            open_disk_details(&mut app, viewport);
        }
    }
}

#[test]
#[cfg(unix)]
fn resizing_or_changing_host_scale_discards_old_transition_geometry() {
    let mut app = Walk::launched();
    app.edit(|preview| {
        preview.live = false;
        preview.journey = Journey::new();
        preview.journey.destination = Some(Destination::Computer);
        preview.journey.history = vec![Page::Destination];
        preview.journey.page = Page::Migrate;
    });
    app.harness().resize((1180, 820)).unwrap();
    let mut theme = Theme::dark().with_reduce_motion(false);
    theme.tokens.motion.durations.base_ms = 30_000;
    app.harness().set_theme(theme.clone());
    app.settle();
    for change_scale in [false, true] {
        app.effect(&InstallerPreviewEffect::ContinuePreview)
            .unwrap();
        app.with_widget::<InstallerPreview, _>(|preview| {
            assert!(
                preview.slide.is_some(),
                "stable geometry retains page transitions"
            );
            assert!(preview.outgoing.is_some());
        })
        .unwrap();
        if change_scale {
            app.harness().set_theme(theme.clone().with_ui_scale(1.5));
        } else {
            app.harness().resize((5120, 2822)).unwrap();
        }
        app.settle();
        app.with_widget::<InstallerPreview, _>(|preview| {
            assert!(preview.slide.is_none());
            assert!(preview.outgoing.is_none());
            assert!(preview.pending_slide.is_none());
        })
        .unwrap();
        app.effect(&InstallerPreviewEffect::BackInPreview).unwrap();
        app.with_widget::<InstallerPreview, _>(|preview| {
            assert!(
                preview.slide.is_some(),
                "navigation resumes at the new geometry"
            );
            assert!(preview.outgoing.is_some());
            preview.slide = None;
            preview.outgoing = None;
        })
        .unwrap();
    }
}

/// A Linux host's first choice names the route it takes, and a host that cannot install from here
/// paints that honestly in every theme and refuses the published actions that would install.
#[cfg(target_os = "linux")]
#[test]
fn a_host_discloses_its_route_and_refuses_what_it_cannot_install() {
    use super::super::internal_install_flow::{BUILD_ALLOW, RUNTIME_ALLOW_VAR};
    fn live(variables: &[(&str, &str)], edit: impl FnOnce(&mut InstallerPreview)) -> Walk {
        let mut app = Walk::launched_with(variables);
        app.edit(|preview| {
            preview.live = true;
            preview.capture = false;
            preview.journey = Journey::new();
            edit(preview);
        });
        app
    }
    for runtime_check in ["0", "1"] {
        let mut app = live(&[(RUNTIME_ALLOW_VAR, runtime_check)], |_| {});
        app.settle();
        app.view(|preview| {
            assert_eq!(preview.journey.page, Page::Destination);
            let description = control(preview, "installer.choice.computer")
                .unwrap()
                .accessibility()
                .unwrap()
                .description
                .unwrap();
            let expected = if BUILD_ALLOW == Some("1") || runtime_check == "1" {
                t("installer-preview-computer-body")
            } else {
                t("installer-preview-computer-usb-body")
            };
            assert!(
                description.contains(&expected),
                "the first choice must disclose its actual route: {description}"
            );
        });
    }
    for (tag, theme) in [
        ("dark", Theme::dark()),
        ("light", Theme::light()),
        ("high-contrast", Theme::high_contrast()),
    ] {
        {
            let mut app = live(&[], |preview| {
                preview.capabilities.prepared_installation = false;
            });
            app.harness()
                .set_theme(theme.clone().with_reduce_motion(true));
            app.harness().resize((800, 600)).unwrap();
            app.settle();
            assert!(
                app.harness()
                    .inspection_json()
                    .unwrap()
                    .contains(&t("installer-guided-host-unavailable"))
            );
            app.view(|preview| {
                assert!(control(preview, "installer.choice.computer").is_none());
                assert!(!preview.guided_host_available());
            });
            assert!(
                app.effect(&InstallerPreviewEffect::ChoosePreview {
                    choice: "computer".into()
                })
                .is_err()
            );
            assert!(
                app.effect(&InstallerPreviewEffect::ContinuePreview)
                    .is_err()
            );
            app.settle();
            app.view(|preview| {
                assert!(control(preview, "installer.error").is_none());
            });
            paint_app(
                &mut app,
                "installer-guided-host-unavailable",
                &[],
                (800, 600),
                tag,
            );
        }
        let mut app = live(&[(RUNTIME_ALLOW_VAR, "1")], |preview| {
            preview.journey.destination = Some(Destination::Computer);
            preview.journey.page = Page::Review;
        });
        app.harness().set_theme(theme.with_reduce_motion(true));
        app.harness().resize((800, 600)).unwrap();
        app.settle();
        app.view(|preview| {
            assert!(!preview.direct_available());
            let button = control(preview, "installer.prepare-direct").unwrap();
            assert!(button.accessibility().unwrap().state.disabled);
        });
        assert!(
            app.effect(&InstallerPreviewEffect::PrepareDirectInstallation)
                .is_err()
        );
        paint_app(
            &mut app,
            "installer-direct-preparation-missing",
            &["installer.prepare-direct"],
            (800, 600),
            tag,
        );
    }
}

/// Every shot of the journey, and the image writer's progress, draws the real product and closes
/// through the canonical component lifecycle.
#[test]
fn guided_scenario_gallery_renders_and_closes_every_actual_component() {
    let scenarios = crate::hosting::scenarios();
    assert!(
        SCENARIOS
            .iter()
            .all(|scenario| scenarios.contains(scenario))
    );
    for scenario in SCENARIOS.iter().copied().chain(["progress"]) {
        let mut app = TestHost::capture_at(Some(scenario), (1180, 820));
        app.harness()
            .set_theme(Theme::dark().with_reduce_motion(true));
        app.settle();
        if scenario != "progress" {
            app.with_widget::<InstallerPreview, _>(|preview| {
                assert_eq!(preview.name(), "InstallerPreview");
                if preview.journey.page != Page::Destination && preview.journey.page != Page::Ready
                {
                    inspect_controls(preview, &["installer.back"], (1180, 820));
                }
                if let Some(next) = control(preview, "installer.next") {
                    let rect = next.get_rect();
                    if preview.journey.page == Page::Password {
                        assert!(next.accessibility().unwrap().state.disabled);
                    }
                    inspect_controls(preview, &["installer.next"], (1180, 820));
                    let (body, _) = body_scroll_geometry(preview).unwrap();
                    assert!(
                        body.y1 <= rect.y0,
                        "{scenario}: body cannot cover the footer"
                    );
                }
            })
            .expect("the guided gallery must use the actual guided product");
        }
        assert_eq!(app.harness().render_rgba().len(), 1180 * 820 * 4);
        app.harness().close_components();
        for report in app.harness().component_close_reports() {
            assert!(
                report.view_error.is_none(),
                "{scenario}: view close: {:?}",
                report.view_error
            );
            assert!(
                report.resource_error.is_none(),
                "{scenario}: record close: {:?}",
                report.resource_error
            );
            assert!(
                report.teardown_error.is_none(),
                "{scenario}: teardown: {:?}",
                report.teardown_error
            );
        }
    }
}
