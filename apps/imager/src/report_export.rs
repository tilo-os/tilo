//! A local scan to take to the computer preparing the installation.
//! This never changes the selected destination or enters the saved setup draft.

use std::sync::mpsc::{self, Receiver, TryRecvError};

use hardware_report::SupportReport;
use tilo_process_services::portal::{FileFilter, PickRequest, PortalOutcome};
use tilo_ui_base::a11y::Politeness;

use crate::layout;
use crate::setup::strings::t;
use tilo_ui_base::tokens::TextRole;
use ui::widget::{Button, ButtonRole, Column, Text};

pub(super) fn report_filter() -> FileFilter {
    FileFilter::new(&t("installer-preview-target-file-filter"))
        .glob("*.json")
        .mimetype("application/json")
}

enum Outcome {
    Saved,
    Cancelled,
    Failed,
}

#[derive(Default)]
pub(super) struct ReportExport {
    pending: Option<Receiver<Outcome>>,
    notice: Option<String>,
}

impl ReportExport {
    pub(super) fn pending(&self) -> bool {
        self.pending.is_some()
    }

    pub(super) fn choose(&mut self) -> Result<(), &'static str> {
        self.choose_with(SupportReport::probe)
    }

    pub(super) fn choose_with(
        &mut self,
        probe: impl FnOnce() -> SupportReport + Send + 'static,
    ) -> Result<(), &'static str> {
        if self.pending() {
            return Err("installer-preview-target-busy");
        }
        let picker = PickRequest::save(
            &t("installer-report-save-title"),
            &t("installer-report-save"),
            "tilo-hardware.json",
        )
        .filter(report_filter())
        .send();
        let (tx, rx) = mpsc::channel();
        std::thread::Builder::new()
            .name("imager-save-report".into())
            .spawn(move || {
                let result = match picker.recv() {
                    Ok(PortalOutcome::Opened(path)) => {
                        match crate::helpers::save_report(&path, &probe()) {
                            Ok(()) => Outcome::Saved,
                            Err(_) => Outcome::Failed,
                        }
                    }
                    Ok(PortalOutcome::Cancelled) => Outcome::Cancelled,
                    Ok(PortalOutcome::Failed(_)) | Err(_) => Outcome::Failed,
                };
                let _ = tx.send(result);
            })
            .map_err(|_| "installer-report-failed")?;
        self.notice = None;
        self.pending = Some(rx);
        Ok(())
    }

    pub(super) fn poll(&mut self) -> bool {
        let Some(rx) = &self.pending else {
            return false;
        };
        self.notice = match rx.try_recv() {
            Err(TryRecvError::Empty) => return false,
            Ok(Outcome::Cancelled) => None,
            Ok(Outcome::Saved) => Some(t("installer-report-saved")),
            Ok(Outcome::Failed) | Err(TryRecvError::Disconnected) => {
                Some(t("installer-report-failed"))
            }
        };
        self.pending = None;
        true
    }
    pub(super) fn control(&self, button: Button) -> Column {
        let hint = if self.pending() {
            t("installer-report-saving")
        } else {
            self.notice
                .clone()
                .unwrap_or_else(|| t("installer-report-hint"))
        };
        layout::related()
            .push(Box::new(
                button
                    .with_icon(tilo_ui_base::icons::Icon::Download)
                    .role(ButtonRole::Plain)
                    .with_enabled(!self.pending()),
            ))
            .push(Box::new(
                Text::new(&hint)
                    .with_role(TextRole::Caption)
                    .with_live(Politeness::Polite),
            ))
    }
}
