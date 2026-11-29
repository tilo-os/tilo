//! A device's migrations, run in the person's own session: the sources read and write their home
//! (their browsers, Thunderbird, their folders), so the step that reads them runs as them here,
//! never in a device daemon that runs as another account. What a step lands goes into a workspace
//! through the agent session the device keeps for it ([`ShellCall::Agent`]), so each run is the
//! migration's agent's and each History entry is one run, exactly as it was when the device ran
//! the whole engine itself.
//!
//! The provider is served on the device's dispatch under the id the Migrations app calls it by
//! ([`PROVIDER`]), a provider the shell serves for the person
//! ([`runtime_collab::wire::shell::PERSON_PROVIDERS`]): where the
//! device's daemon acts as the person it answers the steps itself, and this registration is
//! refused; where it is the computer's own daemon, the device's answer until a session is signed
//! in is replaced by this one, and answers again when the session ends.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

use anyhow::{Result, anyhow};
use runtime_collab::ShellClient;
use runtime_collab::wire::shell::{AgentMcp, ShellCall, ShellReply};
use serde_json::Value;
use tilo_actions::remote::{ActionProvider, Caller, CataloguePage, CatalogueQuery};
use tilo_migrate::engine::mcp::{Mcp, Rpc};
use tilo_migrate::engine::state::Place;
use tilo_migrate::engine::writer::Workspace;
use tilo_migrate::provider::{Host, PROVIDER, resource};
use tilo_session_client::daemon_documents::DaemonShell;
use tilo_session_client::workspace_view::WorkspaceView;

/// The agent a device runs its migrations as, which this session's steps land under.
pub(crate) const AGENT: &str = "migrate";

/// Serve the device's migrations on `shell`, the daemon's link, for as long as it lasts: the
/// steps run here, in the person's session, or are refused saying why.
pub(crate) fn serve(shell: &ShellClient, view: Option<&WorkspaceView>) {
    let Some(view) = view else {
        // No workspace of the person's stands on this computer: their device's daemon answers
        // whatever a caller asks of the migrations, and says what it cannot.
        return;
    };
    let Some(home) = tilo_paths::home() else {
        tracing::warn!("this session knows no home, so it serves no migrations");
        return;
    };
    let Ok(runtime) = tilo_rt::try_app() else {
        return;
    };
    let shell_asks = DaemonShell::new(Ok(shell.clone()), runtime.handle().clone());
    let host = Arc::new(HostHere {
        asks: shell_asks,
        workspace: tilo_migrate_workspace(view),
        home,
    });
    let migrations = Arc::new(tilo_migrate::provider::Migrations::new(
        resource(&view.device()),
        Arc::clone(&host) as Arc<dyn Host>,
    ));
    let catalogue = CataloguePage::published(
        PROVIDER,
        &migrations.published(),
        &CatalogueQuery::default(),
    );
    let shell = shell.clone();
    runtime.spawn(async move {
        // Where the device's daemon acts as the person it answers the migrations itself, and this
        // session's answer is not wanted: the device's is the one that reads the same home.
        let _serving = tilo_failure::ignored!(
            "the device answers its migrations itself",
            shell
                .provide(
                    PROVIDER,
                    &catalogue,
                    migrations as Arc<dyn ActionProvider + Send + Sync>,
                    tilo_action_calls::serve,
                )
                .await
        );
    });
}

/// The workspace a step lands in when it names none: the person's own, made from their key.
fn tilo_migrate_workspace(view: &WorkspaceView) -> String {
    collab_types::person_workspace(&view.person()).to_string()
}

/// What this session gives the steps it runs: the person's home they read, and the device's agent
/// session they land through.
struct HostHere {
    /// The daemon's link, which carries the agent's requests.
    asks: DaemonShell,
    workspace: String,
    home: PathBuf,
}

impl HostHere {
    /// Where this session keeps a migration's journals and what it stages: its own state
    /// directory, the person's, and never the device's.
    fn state(&self, workspace: &str) -> PathBuf {
        let state = tilo_paths::xdg::state_home().unwrap_or_else(|| self.home.join(".local/state"));
        state.join("tilo").join("migrate").join(workspace)
    }

    /// The workspace's folders on this computer, as the device publishes them, by workspace: what
    /// a home review leaves out, and where a run's files are copied to.
    fn mounted_folders(&self) -> BTreeMap<String, PathBuf> {
        let mut folders = BTreeMap::new();
        if let Ok(mut session) = self.session(&self.workspace) {
            let Ok(reading) = session.read("record:tilo.folders:") else {
                return folders;
            };
            let Ok(list) =
                serde_json::from_value::<tilo_workspace_service::files::FolderList>(reading)
            else {
                return folders;
            };
            for folder in list.folders {
                if !folder.path.is_empty() {
                    folders.insert(folder.workspace, PathBuf::from(folder.path));
                }
            }
        }
        folders
    }

    /// One session with `workspace` as the migration's agent: what a step does with the workspace
    /// goes through the device, which keeps the key.
    fn session(&self, workspace: &str) -> Result<Mcp> {
        Mcp::open(
            Box::new(AtDevice {
                asks: self.asks.clone(),
                workspace: workspace.to_owned(),
            }),
            Box::new(|| Err(anyhow!("the person's own session did not open"))),
        )
    }
}

impl Host for HostHere {
    fn workspace(&self) -> String {
        self.workspace.clone()
    }

    fn ready(&self) -> Result<(), String> {
        if self.home.as_os_str().is_empty() {
            return Err("this session knows no home to read your files from".to_owned());
        }
        Ok(())
    }

    fn member(&self, workspace: &str) -> bool {
        match self.asks.ask_blocking(ShellCall::Workspaces) {
            Ok(ShellReply::Workspaces(list)) => list.iter().any(|held| held == workspace),
            _ => false,
        }
    }

    fn place(&self, workspace: &str) -> Place {
        Place::at(&self.state(workspace))
    }

    fn home(&self) -> PathBuf {
        self.home.clone()
    }

    fn folders(&self) -> BTreeMap<String, PathBuf> {
        self.mounted_folders()
    }

    fn scratch(&self, workspace: &str) -> PathBuf {
        self.state(workspace).join("scratch")
    }

    fn open(&self, _: &Caller, workspace: &str) -> Result<Box<dyn Workspace>> {
        Ok(Box::new(self.session(workspace)?))
    }
}

/// One session with a workspace, as the migration's agent: each request the engine makes is the
/// device's ([`ShellCall::Agent`]), which keeps the agent's key and the workspace's admission.
/// The person this session is the seat of is the one the agent acts for.
struct AtDevice {
    asks: DaemonShell,
    workspace: String,
}

impl Rpc for AtDevice {
    fn exchange(&mut self, request: Value) -> Result<Option<Value>> {
        let asked = ShellCall::Agent(AgentMcp {
            workspace: self.workspace.clone(),
            agent: AGENT.to_owned(),
            request: request.to_string(),
        });
        let answer = self
            .asks
            .ask_blocking(asked)
            .map_err(|error| anyhow!("the device could not be asked: {error}"))?;
        match answer {
            ShellReply::Agent(Ok(Some(answer))) => {
                Ok(Some(serde_json::from_str(&answer).map_err(|error| {
                    anyhow!("the device's answer does not read: {error}")
                })?))
            }
            // What the engine asked needed no answer (a notification).
            ShellReply::Agent(Ok(None)) => Ok(None),
            ShellReply::Agent(Err(why)) => Err(anyhow!("{why}")),
            other => Err(anyhow!(
                "the device answered the agent's session with {other:?}"
            )),
        }
    }
}

#[cfg(all(test, feature = "test-support"))]
mod tests {
    use super::*;

    /// The session's migrations read the person's home, and never a device daemon's directory: the
    /// browser profile here is in `$HOME`, and the review the session's host runs lists it.
    #[test]
    fn the_sessions_migrations_read_the_persons_home() {
        let home = tempfile::tempdir().expect("a home");
        let profile = home.path().join(".config/google-chrome/Default");
        std::fs::create_dir_all(&profile).expect("the profile's directory");
        std::fs::write(
            profile.join("Bookmarks"),
            br#"{"roots":{"bookmark_bar":{"children":[{"type":"url","name":"Tilo",
                 "url":"https://tilo.so/"}]}}}"#,
        )
        .expect("a bookmark");

        let mut environment = tilo_test_env::ScopedEnv::new();
        environment
            .set("HOME", home.path())
            .remove("XDG_CONFIG_HOME");

        let host = HostHere {
            asks: DaemonShell::new(
                Err("this test reaches no daemon".to_owned()),
                tilo_rt::app().handle().clone(),
            ),
            workspace: "ws".to_owned(),
            home: tilo_paths::home().expect("the session's home"),
        };
        assert_eq!(
            host.home(),
            home.path(),
            "the home a step reads is this session's, the person's"
        );
        let review =
            tilo_migrate::engine::browsers::review(&host.home(), &home.path().join(".config"));
        assert!(
            review.items.iter().any(|item| {
                item.kind == "browser-profile" && item.title == "Google Chrome · Default"
            }),
            "the person's own browser profile is listed, read from their home: {review:?}"
        );
    }
}
