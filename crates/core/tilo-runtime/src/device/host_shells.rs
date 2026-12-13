//! Where the shells an app's connection carries come from on this device
//! ([`tilo_action_line_serve::shells`]): Linux's shell runtime, which runs the workspace's
//! environments and this computer's own shell alike; elsewhere this computer's own login shell
//! on a pty (`ConPTY` on Windows), the one target a computer without that runtime has.

use std::sync::Arc;

use tilo_action_line_serve::shells::ShellSource;

/// This device's shells: a shell on the workspace's own target runs in the workspaces' shells
/// `daemon` runs, where it runs any, and no environment is built for it.
#[cfg(target_os = "linux")]
pub(crate) fn source(daemon: &super::services::Daemon) -> Arc<dyn ShellSource> {
    let runtime: Arc<dyn ShellSource> = Arc::new(ush::app_shells::Runtime(super::ush_line::here()));
    let rest: Arc<dyn ShellSource> = match daemon.own_shells() {
        Some(own) => Arc::new(ush::app_shells::WithOwn { own, rest: runtime }),
        None => runtime,
    };
    let (grants, asks) = (daemon.apps().device_grants().clone(), daemon.key_asks());
    Arc::new(own::Allowed { rest, grants, asks })
}

/// This computer's own shell, opened once the person whose computer it is allows it. The shell
/// runtime is handed their answer before each open; one it refuses for want of an answer asks
/// them, on the card they answer every question on. Always is kept for this computer, once opens
/// that one shell, and don't allow is kept too: from then on it is refused as a shell nobody
/// allowed is, without asking.
#[cfg(target_os = "linux")]
mod own {
    use std::sync::Arc;

    use serde_json::{Value, json};
    use tilo_action_line_serve::shells::{OpenedShell, ShellSource};
    use tilo_action_policy::Answer;
    use tilo_action_types::Lifetime;
    use tilo_actions::api::ActionAddress;
    use tilo_actions::remote::asked::{AskedBy, AskedFacts};
    use tilo_actions::remote::shell::ShellOpen;
    use tilo_actions::remote::{ActionCallError, RemoteActionTarget};
    use tilo_capabilities::DeviceCap;
    use tilo_capabilities::device_answers::DeviceGrants;
    use tilo_workspace_service::workspaces::person_workspace::device_answers::DEVICE_ANSWERS;

    use crate::device::key_asks::{KeyAsks, kept};
    use crate::i18n::t;

    const TERMINAL: &str = tilo_app_id::apps::TERMINAL;

    pub(super) struct Allowed {
        pub(super) rest: Arc<dyn ShellSource>,
        pub(super) grants: DeviceGrants,
        pub(super) asks: Option<Arc<KeyAsks>>,
    }

    impl ShellSource for Allowed {
        fn open(&self, workspace: &str, open: &ShellOpen) -> Result<OpenedShell, ActionCallError> {
            if open.target.get("kind").and_then(Value::as_str) != Some("host") {
                return self.rest.open(workspace, open);
            }
            let given = self.grants.given(TERMINAL, DeviceCap::HostShell);
            hand(
                given
                    .filter(|(answer, _)| *answer == Answer::Allow)
                    .map(|(_, lasts)| lasts),
            )?;
            match self.rest.open(workspace, open) {
                Err(ActionCallError::ConfirmationRequired(_)) if given.is_none() => {
                    hand(Some(self.ask()?))?;
                    self.rest.open(workspace, open).map_err(refused)
                }
                opened => opened.map_err(refused),
            }
        }
    }

    impl Allowed {
        /// Ask the person whether Terminal opens their own shell, and keep what they answer.
        fn ask(&self) -> Result<Lifetime, ActionCallError> {
            let asks = self.asks.as_ref().ok_or_else(not_allowed)?;
            let (app, resource) = DEVICE_ANSWERS;
            let address = ActionAddress::new(resource, "answer");
            let target = RemoteActionTarget {
                provider: app.to_owned(),
                address,
            };
            let by = AskedBy::App {
                app: TERMINAL.to_owned(),
                title: TERMINAL.to_owned(),
                author: None,
            };
            let facts = AskedFacts {
                words: t("asked-host-shell"),
                choices: vec![t("asked-host-shell-always"), t("asked-program-once")],
                decline: Some(t("asked-program-decline")),
                ..AskedFacts::by(by)
            };
            let (_, answered) = asks
                .ask(&kept(target), &facts)
                .map_err(|reason| ActionCallError::Refused { reason })?;
            let (answer, lasts) = match answered.wait().ok_or_else(not_allowed)? {
                Ok(Some(0)) => (Answer::Allow, Lifetime::UntilRevoked),
                Ok(Some(_)) => return Ok(Lifetime::Once),
                Ok(None) => (Answer::Deny, Lifetime::UntilRevoked),
                Err(reason) => return Err(ActionCallError::Refused { reason }),
            };
            self.grants
                .answer(TERMINAL, DeviceCap::HostShell, answer, lasts);
            (answer == Answer::Allow)
                .then_some(lasts)
                .ok_or_else(not_allowed)
        }
    }

    /// Hand the shell runtime how long the person allows their own shell; `None`: not at all.
    fn hand(lasts: Option<Lifetime>) -> Result<(), ActionCallError> {
        let allow = json!({ "op": "allow-host", "expiry": lasts });
        super::super::ush_line::here()
            .ask_value("", &allow)
            .map(drop)
            .map_err(|error| ActionCallError::Unavailable {
                reason: error.to_string(),
            })
    }

    /// An open the person did not allow, refused alike whether they were never asked or said no.
    fn refused(error: ActionCallError) -> ActionCallError {
        match error {
            ActionCallError::ConfirmationRequired(_) => not_allowed(),
            other => other,
        }
    }

    fn not_allowed() -> ActionCallError {
        ActionCallError::Refused {
            reason: t("host-shell-not-allowed"),
        }
    }
}

/// This device's shells.
#[cfg(not(target_os = "linux"))]
pub(crate) fn source(_daemon: &super::services::Daemon) -> Arc<dyn ShellSource> {
    Arc::new(platform::OwnShell)
}

#[cfg(not(target_os = "linux"))]
mod platform {
    use serde_json::Value;
    use tilo_action_line_serve::shells::{OpenedShell, ShellSource};
    use tilo_actions::remote::ActionCallError;
    use tilo_actions::remote::shell::ShellOpen;

    /// This computer's own login shell, for the person whose computer it is: the lane opens it
    /// for nobody else ([`tilo_action_line_serve::shells::Asker`]).
    pub(super) struct OwnShell;

    impl ShellSource for OwnShell {
        fn open(&self, _workspace: &str, open: &ShellOpen) -> Result<OpenedShell, ActionCallError> {
            if open.target.get("kind").and_then(Value::as_str) != Some("host") {
                return Err(ActionCallError::Refused {
                    reason: "Environments run on Linux, which this computer is not: open this \
                             computer's own shell, or an environment on a Linux device of the \
                             workspace"
                        .into(),
                });
            }
            pty(open)
        }
    }

    /// The login shell, or the command `open` names, on a pty of `open`'s size.
    #[cfg(any(target_os = "macos", windows))]
    fn pty(open: &ShellOpen) -> Result<OpenedShell, ActionCallError> {
        use portable_pty::{CommandBuilder, PtySize, native_pty_system};

        let failed = |error: &dyn std::fmt::Display| ActionCallError::Unavailable {
            reason: format!("this computer's shell did not start: {error}"),
        };
        let size = |cols: u16, rows: u16| PtySize {
            rows: rows.max(1),
            cols: cols.max(1),
            pixel_width: 0,
            pixel_height: 0,
        };
        let pair = native_pty_system()
            .openpty(size(open.cols, open.rows))
            .map_err(|error| failed(&error))?;
        let mut command = match open.command.split_first() {
            Some((program, args)) => {
                let mut command = CommandBuilder::new(program);
                command.args(args);
                command
            }
            // The account's own shell, as a login shell (`$SHELL`; `%ComSpec%` on Windows).
            None => CommandBuilder::new_default_prog(),
        };
        // The terminal reads the SGR and DEC sequences an xterm takes.
        command.env("TERM", "xterm-256color");
        if let Some(home) = tilo_paths::home() {
            command.cwd(home);
        }
        let child = pair
            .slave
            .spawn_command(command)
            .map_err(|error| failed(&error))?;
        drop(pair.slave);
        let output = pair
            .master
            .try_clone_reader()
            .map_err(|error| failed(&error))?;
        let input = pair.master.take_writer().map_err(|error| failed(&error))?;
        let master = std::sync::Arc::new(std::sync::Mutex::new(pair.master));
        let window = std::sync::Arc::clone(&master);
        Ok(OpenedShell {
            input,
            output,
            resize: Box::new(move |cols, rows| {
                let master = window
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                let _ = master.resize(size(cols, rows));
            }),
            report: Box::new(String::new),
            // Letting the pty go hangs the shell up; the child is ended with it.
            keep: Box::new(Kept {
                _master: master,
                child,
            }),
            name: "host".into(),
            relay_session: None,
            commands: false,
        })
    }

    /// A device that is neither Linux, macOS nor Windows opens no shell of its own.
    #[cfg(not(any(target_os = "macos", windows)))]
    fn pty(_open: &ShellOpen) -> Result<OpenedShell, ActionCallError> {
        Err(ActionCallError::Refused {
            reason: "This device opens no shells".into(),
        })
    }

    /// An open shell's pty and process: the process is ended as the shell is let go.
    #[cfg(any(target_os = "macos", windows))]
    struct Kept {
        _master: std::sync::Arc<std::sync::Mutex<Box<dyn portable_pty::MasterPty + Send>>>,
        child: Box<dyn portable_pty::Child + Send + Sync>,
    }

    #[cfg(any(target_os = "macos", windows))]
    impl Drop for Kept {
        fn drop(&mut self) {
            let _ = self.child.kill();
        }
    }
}

#[cfg(all(test, target_os = "linux"))]
#[path = "host_shells_tests.rs"]
mod tests;
