//! What the setup pages show: the Desktop install, the check of this
//! computer, and the Full Tilo install with its download, plan and blockers.

use hardware_report::SupportReport;
use tilo_ui_base::a11y::Politeness;
use ui::widget::{Banner, Column, ControlSize, Section, SectionHeader};

use super::native::{Handoff, NativeSetup};
use super::*;
use crate::resource::CATALOG;
use crate::setup::desktop_flow::{DesktopFailureKind, DesktopFlowState};
use crate::setup::internal_install_flow::{self as install_flow, HostCommand, Recovery, RunState};
use crate::setup::staging::helper::Action as HelperAction;
use crate::setup::staging::probe::Blocker;
use crate::setup::support_report_view::{self, Placement};
use tilo_ui_base::format::{Units, sized};
use tilo_ui_base::i18n::ArgValue;

/// A button of a setup page that presses `effect`, as every caller invokes it.
fn press(commands: &Commands, id: &str, key: &str, effect: InstallerPreviewEffect) -> Button {
    let commands = commands.clone();
    Button::new(id, &t(key))
        .control_size(ControlSize::Regular)
        .on_click(move || commands.borrow_mut().push(effect.clone()))
}

impl InstallerPreview {
    /// The page the review handed over to, with the way back the person
    /// takes once nothing it started is still running.
    pub(super) fn native_page(&self, native: &NativeSetup) -> Box<dyn Widget> {
        let back = self
            .button(
                "installer.back",
                "installer-preview-back",
                InstallerPreviewEffect::BackInPreview,
            )
            .role(ButtonRole::Plain)
            .with_enabled(native.navigation_allowed());
        let actions = native.nav(
            &self.commands,
            Row::new()
                .push(Box::new(back))
                .push(Box::new(Spacer::new())),
        );
        let notice = native
            .notice
            .as_ref()
            .map(|notice| Box::new(Banner::error(notice.clone())) as Box<dyn Widget>);
        GuidedPage::new(native.body(&self.commands))
            .cursor(self.cursor)
            .maybe_notice(notice)
            .actions(actions)
            .build()
    }
}

impl NativeSetup {
    pub(super) fn body(&self, commands: &Commands) -> Column {
        if self.handoff == Handoff::Check {
            let guide = self
                .internal_media_blocker()
                .zip(self.support_report.as_ref())
                .and_then(|(reason, report)| target::model_guide(reason, report));
            let heading = guide
                .as_ref()
                .and(self.support_report.as_ref())
                .and_then(|report| {
                    support_report_view::mac_heading(report)
                        .or_else(|| support_report_view::model_name(report))
                })
                .unwrap_or_else(|| t("imager-setup-check-title"));
            let mut body = layout::stack()
                .push(Box::new(
                    Text::new(&heading).with_role(TextRole::LargeTitle),
                ))
                .push(Box::new(
                    Text::new(&self.internal_readiness_text()).with_live(Politeness::Polite),
                ));
            if let (Some(guide), Some(report)) = (guide, &self.support_report) {
                body = body.push(Box::new(guide));
                for section in support_report_view::review_sections(
                    report,
                    &self.hardware_details,
                    Placement::ThisComputer,
                ) {
                    body = body.push(section);
                }
                return body;
            }
            if self.internal_install.can_prepare_host()
                && !self.internal_install.blockers().is_empty()
            {
                body = body.push(Box::new(self.internal_blockers_card(commands)));
            } else if self.check_ready() {
                body = body.push(Box::new(self.recheck_button(commands)));
            }
            for section in self.hardware_report_sections() {
                body = body.push(section);
            }
            return body;
        }
        let mut body = layout::stack();
        if self.handoff == Handoff::Desktop {
            return body.push(Box::new(self.desktop_install_card()));
        }
        let offered = self.internal_install.offers_full_os();
        if let Some(run) = self.internal_run_card() {
            body = body.push(Box::new(run));
        }
        let recovery = self.internal_install.recovery();
        let needs_download = matches!(recovery, Some((_, Recovery::Continue)));
        if let Some((record, next)) = recovery {
            body = body.push(Box::new(Self::recovery_summary(next)));
            if needs_download {
                body = body.push(Box::new(self.internal_download_card(commands)));
            }
            body = body.push(Box::new(
                press(
                    commands,
                    "setup.internal.remove",
                    "imager-setup-internal-resume-remove",
                    InstallerPreviewEffect::RemoveInternal {
                        operation_id: record.operation_id.clone(),
                    },
                )
                .role(ButtonRole::Plain)
                .with_enabled(self.can_recover(HelperAction::Remove)),
            ));
        }
        if offered {
            body = body.push(Box::new(self.internal_plan_card()));
            body = if self.internal_install.can_prepare_host()
                && !(self.internal_install.pending().is_some()
                    && self.internal_install.blockers() == [Blocker::PendingOperation])
            {
                body.push(Box::new(self.internal_blockers_card(commands)))
            } else {
                body.push(Box::new(self.recheck_button(commands)))
            };
        }
        if self.support_report.is_some() {
            for section in self.hardware_report_sections() {
                body = body.push(section);
            }
        }
        if !needs_download
            && (recovery.is_none()
                || self.internal_download_flow.as_ref().is_some_and(|flow| {
                    flow.has_pending_operation() || flow.can_discard() || flow.can_release()
                }))
        {
            body = body.push(Box::new(self.internal_download_card(commands)));
        }
        if !offered {
            body = body.push(Box::new(
                Section::new(vec![Box::new(
                    Text::new(&self.internal_readiness_text()).with_live(Politeness::Polite),
                )])
                .with_header(SectionHeader::heading(
                    CATALOG.t("imager-section-before-installing"),
                )),
            ));
        }
        body
    }

    pub(super) fn hardware_report_sections(&self) -> Vec<Box<dyn Widget>> {
        match &self.support_report {
            Some(report) => support_report_view::sections(report, Placement::ThisComputer),
            None => vec![support_report_view::checking()],
        }
    }

    /// The page's ways forward after its way back: the install, its
    /// cancel or recheck, the restart, or the check's continue.
    fn nav(&self, commands: &Commands, nav: Row) -> Row {
        let primary = |id: &str, key: &str, effect: InstallerPreviewEffect, enabled: bool| {
            Box::new(
                press(commands, id, key, effect)
                    .role(ButtonRole::Primary)
                    .with_enabled(enabled),
            )
        };
        match self.handoff {
            Handoff::Check if !self.check_ready() => nav.push(Box::new(
                self.recheck_button(commands)
                    .role(if self.internal_media_blocker().is_some() {
                        ButtonRole::Secondary
                    } else {
                        ButtonRole::Primary
                    }),
            )),
            Handoff::Check => nav.push(primary(
                "setup.check.continue",
                "installer-preview-continue",
                InstallerPreviewEffect::ContinuePreview,
                true,
            )),
            Handoff::Install if self.internal_install.offers_full_os() => {
                self.internal_nav(commands, nav)
            }
            Handoff::Install => nav.push(Box::new(
                Button::new(
                    "setup.internal.install-unavailable",
                    &t("imager-setup-internal-install"),
                )
                .control_size(ControlSize::Regular)
                .role(ButtonRole::Primary)
                .with_enabled(false),
            )),
            Handoff::Desktop => match self.desktop_flow.state() {
                DesktopFlowState::Ready(_) => nav.push(primary(
                    "setup.install",
                    "imager-setup-desktop-install",
                    InstallerPreviewEffect::InstallDesktop,
                    true,
                )),
                DesktopFlowState::Downloading(_) => nav.push(primary(
                    "setup.cancel-download",
                    "imager-setup-desktop-cancel",
                    InstallerPreviewEffect::CancelDesktopDownload,
                    true,
                )),
                DesktopFlowState::Failed { .. } | DesktopFlowState::Unavailable { .. } => {
                    nav.push(primary(
                        "setup.retry-desktop",
                        "imager-setup-desktop-recheck",
                        InstallerPreviewEffect::RecheckDesktop,
                        true,
                    ))
                }
                DesktopFlowState::Installed { .. } => nav,
                _ => nav.push(primary(
                    "setup.install",
                    "imager-setup-internal-installing",
                    InstallerPreviewEffect::InstallDesktop,
                    false,
                )),
            },
        }
    }

    fn desktop_install_card(&self) -> Section {
        let text = |value: &str| ArgValue::Text(value.to_owned());
        let phase = |key: &str, selection: &crate::setup::desktop_flow::DesktopSelection| {
            CATALOG.t_args(
                key,
                &[
                    ("version", text(&selection.release.version)),
                    ("host", text(&selection.host)),
                ],
            )
        };
        let detail = match self.desktop_flow.state() {
            DesktopFlowState::Checking => CATALOG.t("imager-desktop-checking"),
            DesktopFlowState::Unavailable { host, .. } => {
                CATALOG.t_args("imager-desktop-unavailable", &[("host", text(host))])
            }
            DesktopFlowState::Ready(selection) => phase(
                if selection.already_installed {
                    "imager-desktop-already-installed"
                } else {
                    "imager-desktop-ready"
                },
                selection,
            ),
            DesktopFlowState::Downloading(selection) => {
                phase("imager-desktop-downloading", selection)
            }
            DesktopFlowState::Authorizing(selection) => {
                phase("imager-desktop-authorizing", selection)
            }
            DesktopFlowState::Preparing(selection) => phase("imager-desktop-preparing", selection),
            DesktopFlowState::Installing(selection) => {
                phase("imager-desktop-installing", selection)
            }
            DesktopFlowState::Verifying(selection) => CATALOG.t_args(
                "imager-desktop-verifying",
                &[("host", text(&selection.host))],
            ),
            DesktopFlowState::Installed { selection, result } => CATALOG.t_args(
                "imager-desktop-installed",
                &[
                    ("version", text(&result.version)),
                    ("host", text(&selection.host)),
                ],
            ),
            DesktopFlowState::Failed { kind, message, .. } => {
                let what = CATALOG.t(match kind {
                    DesktopFailureKind::DownloadCancelled => "imager-desktop-download-cancelled",
                    DesktopFailureKind::AuthorizationCancelled => "imager-desktop-not-approved",
                    DesktopFailureKind::AuthorizationRefused => "imager-desktop-needs-admin",
                    DesktopFailureKind::WorkerLost => "imager-desktop-stopped-early",
                    DesktopFailureKind::Readiness => "imager-desktop-not-ready",
                    DesktopFailureKind::Download => "imager-desktop-download-failed",
                    DesktopFailureKind::NativeTransaction => "imager-desktop-install-failed",
                });
                CATALOG.t_args(
                    "imager-desktop-failed",
                    &[("what", ArgValue::Text(what)), ("detail", text(message))],
                )
            }
        };
        Section::new(vec![Box::new(
            layout::related()
                .push(Box::new(
                    Text::new(&detail)
                        .with_id("setup.desktop.status")
                        .with_live(Politeness::Polite),
                ))
                .push(Box::new(
                    Text::new(&t("installer-desktop-keep-existing")).dimmed(),
                )),
        )])
        .with_header(SectionHeader::heading(CATALOG.t("imager-section-desktop")))
    }

    pub(super) fn internal_download_card(&self, commands: &Commands) -> Section {
        let mut content = layout::related();
        let Some(flow) = &self.internal_download_flow else {
            let detail = self
                .internal_download_error
                .as_deref()
                .map_or_else(|| t("imager-desktop-cannot-download"), t);
            content = content.push(Box::new(
                Text::new(&detail)
                    .with_id("setup.internal.status")
                    .with_live(Politeness::Assertive),
            ));
            return Section::new(vec![Box::new(content)]).with_header(SectionHeader::heading(
                CATALOG.t("imager-section-full-download"),
            ));
        };
        let presentation = flow.presentation();
        let summary = if presentation.phase.is_none()
            && let Some(error) = flow.catalog_error()
        {
            t(error)
        } else {
            t(presentation.sentence_key)
        };
        content = content.push(Box::new(
            Text::new(&summary)
                .with_id("setup.internal.status")
                .with_live(Politeness::Polite),
        ));
        let mut actions = Row::new();
        let mut any = false;
        for (shown, id, key, effect) in [
            (
                flow.can_start(),
                "setup.internal.start",
                "imager-setup-action-start-download",
                InstallerPreviewEffect::StartInternalDownload,
            ),
            (
                flow.can_pause(),
                "setup.internal.pause",
                "imager-setup-action-pause-download",
                InstallerPreviewEffect::PauseInternalDownload,
            ),
            (
                flow.can_cancel(),
                "setup.internal.cancel",
                "imager-setup-action-cancel-download",
                InstallerPreviewEffect::CancelInternalDownload,
            ),
            (
                flow.can_resume(),
                "setup.internal.resume",
                "imager-setup-action-resume-download",
                InstallerPreviewEffect::ResumeInternalDownload,
            ),
            (
                flow.can_release(),
                "setup.internal.release",
                "imager-setup-action-release-download",
                InstallerPreviewEffect::ReleaseInternalDownload,
            ),
            (
                flow.can_discard(),
                "setup.internal.discard",
                "imager-setup-action-discard-download",
                InstallerPreviewEffect::DiscardInternalDownload,
            ),
        ] {
            if shown {
                actions = actions.push(Box::new(press(commands, id, key, effect)));
                any = true;
            }
        }
        if any {
            content = content.push(Box::new(actions));
        }
        Section::new(vec![Box::new(content)])
            .with_header(SectionHeader::heading(t(presentation.title_key)))
    }

    fn detail_row(text: Text, control: Option<Box<dyn Widget>>) -> Row {
        let mut row = Row::new().push(Box::new(
            Container::new()
                .with_no_padding()
                .with_flex_grow()
                .with_child(Box::new(
                    Column::new()
                        .with_no_padding()
                        .with_intrinsic_height()
                        .push(Box::new(text)),
                )),
        ));
        if let Some(control) = control {
            row = row.push(control);
        }
        row
    }

    fn internal_plan_card(&self) -> Section {
        let install = &self.internal_install;
        let host = install_flow::host_arg(install.host());
        let bytes_text = |bytes: u64| ArgValue::from(sized(bytes, Units::Gibibytes));
        let required_space = |bytes| tilo_ui_base::format::sized_up(bytes, Units::Gibibytes);
        let pending_plan = install.pending().map(|record| &record.plan);
        let plan = pending_plan
            .map(Ok)
            .or_else(|| install.plan().map(Result::as_ref));
        let summary = match plan {
            None => t("imager-setup-internal-plan-checking"),
            Some(Err(error)) => install_flow::plan_error(error),
            Some(Ok(plan)) => {
                let space = plan.shrink.as_ref().map_or_else(
                    || t("imager-setup-internal-plan-free"),
                    |shrink| {
                        t_args(
                            "imager-setup-internal-plan-shrink",
                            &[
                                ("host", host.into()),
                                (
                                    "shrink",
                                    required_space(
                                        shrink.from_bytes.saturating_sub(shrink.to_bytes),
                                    )
                                    .into(),
                                ),
                                ("from", bytes_text(shrink.from_bytes)),
                                ("to", bytes_text(shrink.to_bytes)),
                            ],
                        )
                    },
                );
                [
                    space,
                    t_args(
                        "imager-setup-internal-plan-target",
                        &[(
                            "target",
                            required_space(install_flow::target_extent_bytes(plan)).into(),
                        )],
                    ),
                    t_args(
                        "imager-setup-internal-plan-staging",
                        &[(
                            "staging",
                            required_space(install_flow::staging_bytes(plan)).into(),
                        )],
                    ),
                ]
                .join("\n")
            }
        };
        let mut content = layout::stack().push(Box::new(
            Text::new(&summary)
                .with_id("setup.internal.plan")
                .with_live(Politeness::Polite),
        ));
        if pending_plan.is_none()
            && let Some((min, max)) = install.bounds_gib()
        {
            let editable = !install.is_running() && !install.can_restart();
            content = content
                .push(Box::new(
                    Text::new(&t("imager-setup-internal-size-label")).with_role(TextRole::Label),
                ))
                .push(Box::new(
                    NumberInput::from_state(install.target_state())
                        .with_range(min as f64, max as f64)
                        .with_step(1.0)
                        .with_suffix("GiB")
                        .with_id("setup.internal.target-size")
                        .with_accessible_name(t("imager-setup-internal-size-label"))
                        .with_enabled(editable),
                ))
                .push(Box::new(
                    Text::new(&t_args(
                        "imager-setup-internal-size-help",
                        &[
                            ("min", min.into()),
                            ("max", max.into()),
                            ("host", host.into()),
                        ],
                    ))
                    .dimmed(),
                ));
        }
        content = content.push(Box::new(Text::new(&t_args(
            "imager-setup-internal-expect",
            &[("host", host.into())],
        ))));
        if install_flow::BUILD_ALLOW != Some("1") {
            content = content.push(Box::new(
                Text::new(&t("imager-setup-internal-unverified"))
                    .with_id("setup.internal.unverified")
                    .dimmed(),
            ));
        }
        Section::titled(
            t("imager-setup-internal-plan-title"),
            vec![Box::new(content)],
        )
    }

    fn recheck_button(&self, commands: &Commands) -> Button {
        press(
            commands,
            "setup.internal.recheck",
            "imager-setup-internal-recheck",
            InstallerPreviewEffect::RecheckInternal,
        )
        .with_enabled(
            self.internal_install.check()
                && !self.internal_install.is_probing()
                && !self.internal_install.is_running(),
        )
    }

    fn internal_blockers_card(&self, commands: &Commands) -> Section {
        let install = &self.internal_install;
        let idle_host = self.host_command_pending.is_none();
        let mut content = layout::stack();
        let explained = self.handoff == Handoff::Install && install.pending().is_some();
        if install.blockers().is_empty() {
            content = content.push(Box::new(
                Text::new(&t("imager-setup-internal-blockers-none"))
                    .with_id("setup.internal.blockers"),
            ));
        }
        for blocker in install.blockers() {
            if explained && *blocker == Blocker::PendingOperation {
                continue;
            }
            let remedy = match install.remedy(*blocker) {
                Some(HostCommand::FirmwareSettings { .. }) => Some((
                    "setup.internal.firmware-settings",
                    "imager-setup-internal-remedy-firmware",
                    InstallerPreviewEffect::InternalFirmwareSettings,
                )),
                Some(HostCommand::DisableFastStartup) => Some((
                    "setup.internal.disable-fast-startup",
                    "imager-setup-internal-remedy-fast-startup",
                    InstallerPreviewEffect::InternalDisableFastStartup,
                )),
                _ => None,
            };
            let control = remedy.map(|(id, key, effect)| {
                Box::new(press(commands, id, key, effect).with_enabled(idle_host))
                    as Box<dyn Widget>
            });
            content = content.push(Box::new(Self::detail_row(
                Text::new(&install_flow::blocker_text(*blocker, install.host()))
                    .with_id(format!(
                        "setup.internal.blocker.{}",
                        install_flow::blocker_key(*blocker)
                    ))
                    .with_live(Politeness::Polite),
                control,
            )));
        }
        if self.handoff == Handoff::Install {
            content = content.push(Box::new(self.recheck_button(commands)));
        }
        Section::titled(
            t("imager-setup-internal-blockers-title"),
            vec![Box::new(content)],
        )
    }

    fn recovery_summary(next: Recovery) -> Section {
        let title = if next == Recovery::RetryBoot {
            "imager-setup-internal-resume-ready"
        } else {
            "imager-setup-internal-resume-title"
        };
        Section::titled(
            t(title),
            vec![Box::new(
                Text::new(&t(next.message())).with_id("setup.internal.resume"),
            )],
        )
    }

    fn internal_run_card(&self) -> Option<Section> {
        let install = &self.internal_install;
        let host = install.host();
        let (title, detail, politeness) = match install.run_state() {
            RunState::Idle => return None,
            RunState::Running { progress, .. } => (
                t("imager-setup-internal-run-title"),
                progress.as_ref().map_or_else(
                    || t("imager-setup-internal-run-waiting"),
                    |progress| {
                        let step = t(&format!(
                            "imager-setup-internal-step-{}",
                            install_flow::step_key(progress.step)
                        ));
                        if progress.total_bytes == 0 {
                            t_args("imager-setup-internal-run-step", &[("step", step.into())])
                        } else {
                            t_args(
                                "imager-setup-internal-run-progress",
                                &[
                                    ("step", step.into()),
                                    ("done", sized(progress.done_bytes, Units::Binary).into()),
                                    ("total", sized(progress.total_bytes, Units::Binary).into()),
                                ],
                            )
                        }
                    },
                ),
                Politeness::Polite,
            ),
            RunState::Succeeded {
                action: HelperAction::Remove,
            } => (
                t("imager-setup-internal-run-title"),
                t("imager-setup-internal-removed"),
                Politeness::Polite,
            ),
            RunState::Succeeded { .. } => {
                let mut detail = t_args(
                    "imager-setup-internal-done",
                    &[("host", install_flow::host_arg(host).into())],
                );
                if install.restart_deferred() {
                    detail.push('\n');
                    detail.push_str(&t("imager-setup-internal-restart-deferred"));
                }
                (
                    t("imager-setup-internal-done-title"),
                    detail,
                    Politeness::Polite,
                )
            }
            RunState::Failed { failure, .. } => (
                t("imager-setup-internal-run-title"),
                install_flow::failure_text(failure, host),
                Politeness::Assertive,
            ),
        };
        Some(Section::titled(
            &title,
            vec![Box::new(
                Text::new(&detail)
                    .with_id("setup.internal.run")
                    .with_live(politeness),
            )],
        ))
    }

    fn internal_nav(&self, commands: &Commands, mut nav: Row) -> Row {
        let install = &self.internal_install;
        if install.can_restart() {
            if !install.restart_deferred() {
                nav = nav.push(Box::new(press(
                    commands,
                    "setup.internal.restart-later",
                    "imager-setup-internal-restart-later",
                    InstallerPreviewEffect::RestartInternalLater,
                )));
            }
            return nav.push(Box::new(
                press(
                    commands,
                    "setup.internal.restart",
                    "imager-setup-internal-restart-now",
                    InstallerPreviewEffect::RestartInternal,
                )
                .role(ButtonRole::Primary)
                .with_enabled(self.host_command_pending.is_none()),
            ));
        }
        if let Some((record, Recovery::RetryBoot)) = install.recovery() {
            return nav.push(Box::new(
                press(
                    commands,
                    "setup.internal.retry",
                    "imager-setup-internal-resume-retry",
                    InstallerPreviewEffect::RetryInternal {
                        operation_id: record.operation_id.clone(),
                    },
                )
                .role(ButtonRole::Primary)
                .with_enabled(self.can_recover(HelperAction::Arm)),
            ));
        }
        if matches!(
            install.recovery(),
            Some((_, Recovery::FinishRemoval | Recovery::Damaged))
        ) {
            return nav;
        }
        let key = if install.is_running() {
            "imager-setup-internal-installing"
        } else if install.pending().is_some() {
            "imager-setup-internal-continue"
        } else {
            "imager-setup-internal-install"
        };
        let reviewed = install.reviewed_digest().ok().flatten().unwrap_or_default();
        nav.push(Box::new(
            press(
                commands,
                "setup.internal.install",
                key,
                InstallerPreviewEffect::InstallInternal { reviewed },
            )
            .role(ButtonRole::Primary)
            .with_enabled(
                install
                    .install_blocker(self.internal_download_flow.as_ref().is_some_and(
                        crate::setup::internal_download_flow::InternalDownloadFlow::is_ready,
                    ))
                    .is_ok()
                    && !self
                        .support_report
                        .as_ref()
                        .is_some_and(SupportReport::blocks_install),
            ),
        ))
    }
}
