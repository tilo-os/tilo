//! Bringing a person's things over before installing. Someone new to Tilo makes their identity
//! here: this computer's daemon founds the person, and their own workspace with them, as
//! `tilo login --new-identity` has it do. Someone who already uses Tilo signs in with a ticket
//! from `tilo device add`. Either way the migration app then brings over what this computer
//! holds. Both are optional; installing works without them.

use std::process::Command;
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::Duration;
use zeroize::{Zeroize, Zeroizing};

use super::*;

/// The same destinations offered at the end of first boot. Neither link
/// carries credentials or permission to transfer anything.
#[derive(Clone, Copy)]
pub(super) enum DestinationApp {
    Migrations,
    Accounts,
}

impl DestinationApp {
    fn uri(self) -> &'static str {
        match self {
            Self::Migrations => "tilo://open#/me/so.tilo.migrate",
            Self::Accounts => "settings://accounts",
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

    /// The person says whether they used Tilo before (`new`, `returning`); false when `choice`
    /// is no answer to that.
    pub(super) fn choose(&mut self, choice: &str) -> bool {
        let Some(arrival) = Arrival::of(choice) else {
            return false;
        };
        if self.arrival != Some(arrival) {
            self.signed_in = false;
            self.status = None;
            self.ticket.zeroize();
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
    pub(super) fn start(&mut self) -> Result<(), &'static str> {
        if self.busy() {
            return Err("installer-migrate-busy");
        }
        let mut command = Command::new("tilo");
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
                (
                    "installer-migrate-signing-in",
                    Some(Zeroizing::new(ticket.to_owned())),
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
        assert!(self.choose("returning"));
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
    /// Whether the person used Tilo before, what that way in needs, the sign-in and the way to
    /// the migration app.
    pub(super) fn migrate_content(&self) -> ui::widget::Column {
        let busy = self.sign_in.busy();
        let mut content = if self.sign_in.signed_in {
            layout::related()
        } else {
            self.migration_login()
        };
        if let Some(status) = &self.sign_in.status {
            let mut text = Text::new(status)
                .with_id("installer.migrate.status")
                .with_live(if self.sign_in.status_is_error {
                    tilo_ui_base::a11y::Politeness::Assertive
                } else {
                    tilo_ui_base::a11y::Politeness::Polite
                });
            if !self.sign_in.status_is_error {
                text = text.with_role(if self.sign_in.signed_in {
                    TextRole::Title
                } else {
                    TextRole::Caption
                });
            }
            content = content.push(Box::new(text));
        }
        if self.sign_in.signed_in {
            for (icon, title, description, id, effect) in [
                (
                    Icon::Layers,
                    "installer-migrate-open",
                    "installer-migrate-review",
                    "installer.migrate.open",
                    InstallerPreviewEffect::OpenMigrations,
                ),
                (
                    Icon::Cloud,
                    "installer-migrate-accounts",
                    "installer-migrate-accounts-review",
                    "installer.migrate.accounts",
                    InstallerPreviewEffect::OpenAccounts,
                ),
            ] {
                let mut card = self.migration_card(icon, &t(title), &t(description));
                if self.live && !busy {
                    let commands = self.commands.clone();
                    card = card.on_activate(id, move || {
                        commands.borrow_mut().push(effect.clone());
                    });
                }
                content = content.push(Box::new(card));
            }
        }
        content
    }

    fn migration_login(&self) -> ui::widget::Column {
        let arrival = self.sign_in.arrival;
        let mut content = layout::related()
            .push(Box::new(
                Text::new(&t("installer-preview-identity-heading")).with_role(TextRole::Title),
            ))
            .push(Box::new(
                self.arrival_card(Arrival::New, arrival == Some(Arrival::New)),
            ))
            .push(Box::new(self.arrival_card(
                Arrival::Returning,
                arrival == Some(Arrival::Returning),
            )));
        let (field, sign_in) = match arrival {
            Some(Arrival::New) => (
                Some(self.field("name", &self.sign_in.name, TextInputKind::Name)),
                "installer-migrate-create",
            ),
            Some(Arrival::Returning) => (
                Some(self.field("ticket", &self.sign_in.ticket, TextInputKind::Code)),
                "installer-migrate-sign-in",
            ),
            None => (None, "installer-migrate-sign-in"),
        };
        if let Some(field) = field {
            content = content.push(Box::new(field));
        }
        if arrival.is_some() {
            content = content.push(Box::new(
                self.button(
                    "installer.migrate.sign-in",
                    sign_in,
                    InstallerPreviewEffect::SignInForMigration,
                )
                .with_enabled(self.live && !self.sign_in.busy() && self.sign_in.ready()),
            ));
        }
        content
    }

    /// The answer `arrival` to whether the person used Tilo before, as a card that chooses it.
    fn arrival_card(&self, arrival: Arrival, selected: bool) -> Card {
        let key = arrival.key();
        let title = t(&format!("installer-preview-{key}-title"));
        let description = t(&format!("installer-preview-{key}-body"));
        let icon = match arrival {
            Arrival::New => Icon::UserPlus,
            Arrival::Returning => Icon::MonitorSmartphone,
        };
        let commands = self.commands.clone();
        self.migration_card(icon, &title, &description)
            .selected(selected)
            .on_activate(format!("installer.choice.{key}"), move || {
                commands
                    .borrow_mut()
                    .push(InstallerPreviewEffect::ChoosePreview {
                        choice: key.to_owned(),
                    });
            })
    }

    fn migration_card(&self, icon: Icon, title: &str, description: &str) -> Card {
        let compact = self.rect.width() < self.profile_breakpoint;
        let title_role = if compact {
            TextRole::Heading
        } else {
            TextRole::Title
        };
        let copy = layout::related()
            .push(Box::new(Text::new(title).with_role(title_role)))
            .push(Box::new(Text::new(description)));
        let label = format!("{title}. {description}");
        if compact {
            return Card::new(Box::new(copy)).with_accessible_name(label);
        }
        let contents = Row::new()
            .with_rhythm(Rhythm::Group)
            .push(Box::new(
                IconWidget::new(icon)
                    .sized(ui::widget::IconSize::Large)
                    .accent(),
            ))
            .push(Box::new(
                Container::new()
                    .with_no_padding()
                    .with_flex_grow()
                    .with_child(Box::new(copy)),
            ));
        Card::new(Box::new(contents)).with_accessible_name(label)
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
fn declined_accounts_launch_preserves_login_and_allows_another_choice() {
    let mut sign_in = SignIn::default();
    sign_in.complete_login();
    let (sender, receiver) = std::sync::mpsc::channel();
    sign_in.opening = Some((DestinationApp::Accounts, receiver));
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
    assert_eq!(
        sign_in.projection()["status"],
        t("installer-migrate-accounts-failed")
    );
}
