//! Bringing a person's things over before installing. Someone new to Tilo makes their identity
//! here: this computer's daemon founds the person, and their own workspace with them, as
//! `tilo login --new-identity` has it do. Someone who already uses Tilo signs in with a ticket
//! from `tilo device add`. Either way the migration app then brings over what this computer
//! holds. Both are optional; installing works without them.

use std::process::Command;
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::Duration;
use tilo_device_identity::login::{DeviceCodeError, Ticket};
use zeroize::{Zeroize, Zeroizing};

use super::*;

/// These links carry no credentials or permission to transfer anything.
#[derive(Clone, Copy)]
pub(super) enum DestinationApp {
    Migrations,
    Accounts,
    IdentityBackup,
    WorkspaceBackups,
}

impl DestinationApp {
    fn uri(self) -> &'static str {
        match self {
            Self::Migrations => "tilo://open#/me/so.tilo.migrate",
            Self::Accounts => "settings://accounts",
            Self::IdentityBackup => "settings://devices_sync",
            Self::WorkspaceBackups => "tilo://open#/me/so.tilo.backups",
        }
    }
}

/// Whether the person has used Tilo before.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Arrival {
    /// First time: their identity is made here.
    New,
    /// They have a device of theirs that issues a ticket.
    Returning,
}

impl Arrival {
    fn of(choice: &str) -> Option<Self> {
        match choice {
            "new" => Some(Self::New),
            "returning" => Some(Self::Returning),
            _ => None,
        }
    }

    const fn key(self) -> &'static str {
        match self {
            Self::New => "new",
            Self::Returning => "returning",
        }
    }
}

#[derive(Default)]
pub(super) struct SignIn {
    /// Whether the person said they used Tilo before; nothing is asked until they say.
    pub arrival: Option<Arrival>,
    /// The ticket as typed; it reaches only the `tilo login` child process.
    pub ticket: String,
    /// The name a new identity goes by, as workspaces show it.
    pub name: String,
    signing_in: Option<Receiver<Result<(), String>>>,
    opening: Option<(DestinationApp, tilo_process_services::portal::LaunchChannel)>,
    pub(super) signed_in: bool,
    /// What the last sign-in or opening answered, shown on the page.
    status: Option<String>,
    status_is_error: bool,
}

/// A device ticket must stay out of both the process list and diagnostics.
fn login(mut command: Command, ticket: Option<&str>) -> Result<(), String> {
    if ticket.is_some() {
        command.arg("-");
    }
    let output = bounded_command::run_prepared(
        command,
        ticket.map(str::as_bytes),
        64 * 1024,
        Duration::from_secs(600),
    )
    .map_err(|error| error.to_string())?;
    if output.status.success() {
        Ok(())
    } else if ticket.is_some() {
        // Even a partial echo from a failing helper would disclose the ticket.
        Err(String::new())
    } else {
        Err(output.stderr_diagnostic())
    }
}

impl SignIn {
    pub(super) fn busy(&self) -> bool {
        self.signing_in.is_some() || self.opening.is_some()
    }

    pub(super) fn page_copy(&self) -> (&'static str, &'static str) {
        match (self.signed_in, self.arrival) {
            (true, Some(Arrival::New)) => (
                "installer-preview-migrate-heading",
                "installer-migrate-new-backup",
            ),
            (true, _) => (
                "installer-preview-migrate-heading",
                "installer-migrate-next",
            ),
            (false, Some(Arrival::New)) => (
                "installer-migrate-new-heading",
                "installer-migrate-new-help",
            ),
            (false, Some(Arrival::Returning)) => (
                "installer-migrate-link-heading",
                "installer-migrate-ticket-help",
            ),
            (false, None) => (
                "installer-preview-identity-heading",
                "installer-preview-migrate-intro",
            ),
        }
    }

    /// The name can be edited again. Never restore a one-time code on return.
    fn clear_ticket_and_status(&mut self) {
        self.ticket.zeroize();
        self.status = None;
        self.status_is_error = false;
    }

    /// The person says whether they used Tilo before (`new`, `returning`); false when `choice`
    /// is no answer to that.
    pub(super) fn choose(&mut self, choice: &str) -> bool {
        let Some(arrival) = Arrival::of(choice) else {
            return false;
        };
        if self.arrival != Some(arrival) {
            self.signed_in = false;
            self.clear_ticket_and_status();
        }
        self.arrival = Some(arrival);
        true
    }

    pub(super) fn set_ticket(&mut self, ticket: String) {
        if ticket != self.ticket && self.arrival == Some(Arrival::Returning) {
            self.signed_in = false;
        }
        self.ticket = ticket;
    }

    pub(super) fn set_name(&mut self, name: String) {
        self.name = name;
    }

    /// Whether what the chosen way in needs is entered.
    fn ready(&self) -> bool {
        match self.arrival {
            Some(Arrival::New) => !self.name.trim().is_empty(),
            Some(Arrival::Returning) => !self.ticket.trim().is_empty(),
            None => false,
        }
    }

    /// Make the person's identity here, or sign in with the ticket, through `tilo login` off the
    /// UI thread; [`Self::poll`] reads its answer.
    pub(super) fn start(&mut self, program: &std::path::Path) -> Result<(), &'static str> {
        if self.busy() {
            return Err("installer-migrate-busy");
        }
        let mut command = Command::new(program);
        command.arg("login");
        let (starting, input) = match self.arrival {
            None => return Err("installer-migrate-arrival-required"),
            Some(Arrival::New) => {
                let name = self.name.trim();
                if name.is_empty() {
                    return Err("installer-migrate-name-required");
                }
                command.args(["--new-identity", "--name", name]);
                ("installer-migrate-creating", None)
            }
            Some(Arrival::Returning) => {
                let ticket = self.ticket.trim();
                if ticket.is_empty() {
                    return Err("installer-migrate-ticket-required");
                }
                let code = Ticket::parse_device_code(ticket).map_err(|error| match error {
                    DeviceCodeError::Invalid => "installer-migrate-ticket-invalid",
                    DeviceCodeError::Approval => "installer-migrate-ticket-approval",
                })?;
                (
                    "installer-migrate-signing-in",
                    Some(Zeroizing::new(code.encode())),
                )
            }
        };
        let (sender, receiver) = std::sync::mpsc::channel();
        std::thread::Builder::new()
            .name("installer-tilo-login".into())
            .spawn(move || {
                let result = login(command, input.as_ref().map(|ticket| ticket.as_str()));
                let _ = sender.send(result);
            })
            .map_err(|_| "installer-migrate-sign-in-failed")?;
        self.ticket.zeroize();
        self.signing_in = Some(receiver);
        self.status = Some(t(starting));
        self.status_is_error = false;
        Ok(())
    }

    pub(super) fn open(&mut self, destination: DestinationApp) -> Result<(), &'static str> {
        if self.busy() {
            return Err("installer-migrate-busy");
        }
        if !self.signed_in {
            return Err("installer-migrate-login-required");
        }
        self.status = None;
        self.status_is_error = false;
        self.opening = Some((
            destination,
            tilo_process_services::portal::send_open_uri(destination.uri()),
        ));
        Ok(())
    }

    /// Take the answers of a finished sign-in or opening; true when one arrived.
    pub(super) fn poll(&mut self) -> bool {
        let mut changed = false;
        if let Some(receiver) = &self.signing_in {
            let result = match receiver.try_recv() {
                Ok(result) => Some(result),
                Err(TryRecvError::Empty) => None,
                Err(TryRecvError::Disconnected) => Some(Err(String::new())),
            };
            if let Some(result) = result {
                self.signing_in = None;
                match result {
                    Ok(()) => {
                        self.signed_in = true;
                        self.status = Some(t(if self.arrival == Some(Arrival::New) {
                            "installer-migrate-created"
                        } else {
                            "installer-migrate-signed-in"
                        }));
                        self.status_is_error = false;
                    }
                    Err(reason) if reason.is_empty() => {
                        self.status = Some(t(if self.arrival == Some(Arrival::Returning) {
                            "installer-migrate-ticket-failed"
                        } else {
                            "installer-migrate-sign-in-failed"
                        }));
                        self.status_is_error = true;
                    }
                    Err(reason) => {
                        self.status = Some(t_args(
                            "installer-migrate-sign-in-refused",
                            &[("reason", reason.into())],
                        ));
                        self.status_is_error = true;
                    }
                }
                changed = true;
            }
        }
        if let Some((destination, opening)) = &self.opening {
            let outcome = match opening.try_recv() {
                Ok(outcome) => Some(outcome),
                Err(TryRecvError::Empty) => None,
                Err(TryRecvError::Disconnected) => Some(
                    tilo_process_services::portal::LaunchOutcome::Failed(String::new()),
                ),
            };
            if let Some(outcome) = outcome {
                let destination = *destination;
                self.opening = None;
                if let tilo_process_services::portal::LaunchOutcome::Failed(_) = outcome {
                    self.status = Some(t(match destination {
                        DestinationApp::Migrations => "installer-migrate-open-failed",
                        DestinationApp::Accounts => "installer-migrate-accounts-failed",
                        DestinationApp::IdentityBackup => "installer-migrate-backup-failed",
                        DestinationApp::WorkspaceBackups => {
                            "installer-review-workspace-backup-failed"
                        }
                    }));
                    self.status_is_error = true;
                }
                changed = true;
            }
        }
        changed
    }

    #[cfg(test)]
    pub(super) fn complete_login(&mut self) {
        if self.arrival.is_none() {
            assert!(self.choose("returning"));
        }
        let (sender, receiver) = std::sync::mpsc::channel();
        self.signing_in = Some(receiver);
        sender.send(Ok(())).unwrap();
        assert!(self.poll());
    }

    pub(super) fn projection(&self) -> serde_json::Value {
        serde_json::json!({
            "arrival": self.arrival.map(Arrival::key),
            "signing_in": self.signing_in.is_some(),
            "signed_in": self.signed_in,
            "opening": self.opening.is_some(),
            "status": self.status,
            "failed": self.status_is_error,
        })
    }
}

impl InstallerPreview {
    pub(super) fn in_login_form(&self) -> bool {
        self.journey.page == Page::Migrate
            && !self.sign_in.signed_in
            && self.sign_in.arrival.is_some()
    }

    pub(super) fn leave_login_form(&mut self) {
        self.sign_in.clear_ticket_and_status();
        self.field_values[0].set(String::new());
    }

    /// The install profile carries neither the host's identity nor its workspace data.
    pub(super) fn review_offers_backups(&self) -> bool {
        self.live
            && self.journey.page == Page::Review
            && self.journey.destination == Some(Destination::Computer)
            && self.sensitive_handoff_deferred()
            && self.sign_in.signed_in
    }

    pub(super) fn review_needs_identity_backup(&self) -> bool {
        self.review_offers_backups() && self.sign_in.arrival == Some(Arrival::New)
    }

    pub(super) fn backup_reminder(&self) -> ui::widget::Column {
        let mut rows = layout::related();
        if self.review_needs_identity_backup() {
            rows = rows.push(Box::new(self.migration_row(DestinationApp::IdentityBackup)));
        }
        rows = rows.push(Box::new(
            self.migration_row(DestinationApp::WorkspaceBackups),
        ));
        self.with_migration_status(rows)
    }

    pub(super) fn migrate_content(&self) -> ui::widget::Column {
        if !self.sign_in.signed_in {
            return self.with_migration_status(self.migration_login());
        }
        let mut content = self.with_migration_status(layout::related());
        for app in [
            DestinationApp::IdentityBackup,
            DestinationApp::Migrations,
            DestinationApp::Accounts,
        ] {
            content = content.push(Box::new(self.migration_row(app)));
        }
        content
    }

    fn with_migration_status(&self, mut content: ui::widget::Column) -> ui::widget::Column {
        if let Some(status) = &self.sign_in.status {
            let mut text = Text::new(status)
                .with_id("installer.migrate.status")
                .with_live(if self.sign_in.status_is_error {
                    tilo_ui_base::a11y::Politeness::Assertive
                } else {
                    tilo_ui_base::a11y::Politeness::Polite
                });
            if !self.sign_in.status_is_error {
                text = text.with_role(TextRole::Caption);
            }
            content = content.push(Box::new(text));
        }
        content
    }

    fn migration_row(&self, app: DestinationApp) -> ListRow {
        let busy = self.sign_in.busy();
        let (icon, title, description, id, effect) = match app {
            DestinationApp::IdentityBackup => (
                Icon::Archive,
                "installer-migrate-backup",
                if self.journey.page == Page::Review {
                    "installer-review-backup-help"
                } else {
                    "installer-migrate-backup-help"
                },
                "installer.migrate.backup",
                InstallerPreviewEffect::OpenIdentityBackupSettings,
            ),
            DestinationApp::WorkspaceBackups => (
                Icon::HardDrive,
                "installer-review-workspace-backup",
                "installer-review-workspace-backup-help",
                "installer.review.workspace-backup",
                InstallerPreviewEffect::OpenWorkspaceBackups,
            ),
            DestinationApp::Migrations => (
                Icon::Layers,
                "installer-migrate-open",
                "installer-migrate-review",
                "installer.migrate.open",
                InstallerPreviewEffect::OpenMigrations,
            ),
            DestinationApp::Accounts => (
                Icon::Cloud,
                "installer-migrate-accounts",
                "installer-migrate-accounts-review",
                "installer.migrate.accounts",
                InstallerPreviewEffect::OpenAccounts,
            ),
        };
        let mut row = ListRow::new(id, t(title))
            .icon(icon)
            .two_line_title()
            .emphasized(true)
            .secondary(t(description))
            .secondary_lines(4)
            .disclosure()
            .with_enabled(!busy);
        if self.live && !busy {
            let commands = self.commands.clone();
            row = row.on_activate(move || {
                commands.borrow_mut().push(effect.clone());
            });
        }
        row
    }

    fn migration_login(&self) -> ui::widget::Column {
        let (field, sign_in) = match self.sign_in.arrival {
            None => {
                return layout::related()
                    .push(Box::new(self.arrival_row(Arrival::New)))
                    .push(Box::new(self.arrival_row(Arrival::Returning)));
            }
            Some(Arrival::New) => (
                self.field("name", &self.sign_in.name, TextInputKind::Name),
                "installer-migrate-create",
            ),
            Some(Arrival::Returning) => (
                self.field("ticket", &self.sign_in.ticket, TextInputKind::Code),
                "installer-migrate-sign-in",
            ),
        };
        let submit = self
            .button(
                "installer.migrate.sign-in",
                sign_in,
                InstallerPreviewEffect::SignInForMigration,
            )
            .role(ButtonRole::Primary)
            .control_size(ui::widget::ControlSize::Large)
            .with_enabled(self.live && !self.sign_in.busy() && self.sign_in.ready());
        layout::stack()
            .with_rhythm(Rhythm::Group)
            .push(Box::new(field))
            .push(Box::new(submit))
    }

    fn arrival_row(&self, arrival: Arrival) -> ListRow {
        let key = arrival.key();
        let title = t(&format!("installer-preview-{key}-title"));
        let description = t(&format!("installer-preview-{key}-body"));
        let icon = match arrival {
            Arrival::New => Icon::UserPlus,
            Arrival::Returning => Icon::MonitorSmartphone,
        };
        let commands = self.commands.clone();
        ListRow::new(format!("installer.choice.{key}"), title)
            .icon(icon)
            .two_line_title()
            .secondary(description)
            .secondary_lines(4)
            .emphasized(true)
            .disclosure()
            .on_activate(move || {
                commands
                    .borrow_mut()
                    .push(InstallerPreviewEffect::ChoosePreview {
                        choice: key.to_owned(),
                    });
            })
    }
}

#[cfg(test)]
#[test]
fn device_login_rejects_approval_and_incomplete_codes_before_launch() {
    use tilo_device_identity::login::{Direction, Reached};
    let approval = Ticket::in_direction(
        Direction::SignIn,
        Reached {
            endpoint: [7; 32],
            relay: None,
            direct: vec![],
        },
    )
    .encode();
    let mut sign_in = SignIn::default();
    assert!(sign_in.choose("returning"));
    for (input, error) in [
        ("tilo1unfinished", "installer-migrate-ticket-invalid"),
        (approval.as_str(), "installer-migrate-ticket-approval"),
    ] {
        sign_in.set_ticket(input.into());
        assert_eq!(sign_in.start(std::path::Path::new("")), Err(error));
        assert!(!sign_in.busy());
        assert!(!sign_in.projection().to_string().contains(input));
    }
}

#[cfg(all(test, unix))]
#[test]
fn device_login_keeps_the_ticket_out_of_arguments_and_refusal_messages() {
    let mut login_cli = Command::new("sh");
    login_cli.args([
        "-c",
        r#"test "$#" = 2 && test "$1" = login && test "$2" = - && test "$(cat)" = one-use"#,
        "tilo",
        "login",
    ]);
    login(login_cli, Some("one-use")).unwrap();

    let mut refusing = Command::new("sh");
    refusing.args(["-c", "cat >&2; exit 1", "tilo", "login"]);
    assert_eq!(login(refusing, Some("one-use")), Err(String::new()));
}

#[test]
fn declined_app_launch_preserves_login_and_allows_another_choice() {
    for (destination, failure) in [
        (
            DestinationApp::Accounts,
            "installer-migrate-accounts-failed",
        ),
        (
            DestinationApp::IdentityBackup,
            "installer-migrate-backup-failed",
        ),
        (
            DestinationApp::WorkspaceBackups,
            "installer-review-workspace-backup-failed",
        ),
    ] {
        let mut sign_in = SignIn::default();
        sign_in.complete_login();
        let (sender, receiver) = std::sync::mpsc::channel();
        sign_in.opening = Some((destination, receiver));
        assert_eq!(
            sign_in.open(DestinationApp::Migrations),
            Err("installer-migrate-busy")
        );
        sender
            .send(tilo_process_services::portal::LaunchOutcome::Failed(
                "private service details".into(),
            ))
            .unwrap();
        assert!(sign_in.poll());
        assert!(sign_in.signed_in && !sign_in.busy());
        assert_eq!(sign_in.projection()["status"], t(failure));
    }
}
