//! Every call of a program a device started for the person who holds an app's connection is
//! taken as that person through the app only while what the device attests about it holds: the
//! delegation still live, the device the holder's, the package the workspace's installed release,
//! the entry a file inside it, the interpreter one the system accepts, and the call on the open
//! line the device handed that launch ([`tilo_server_protocol::launch::verify_launch`]). Checked
//! on each call, so taking the delegation back, uninstalling the app or ending the program's line
//! cuts it off at its next one.

use std::sync::Arc;

use tilo_actions::remote::launch_attestation::{Lines, ShippedRuntime};
use tilo_actions::remote::{ActionCallError, Caller, ResourceReads};

use super::AppBrokerState;

/// What the device that hosts the broker knows of what its programs run: the workspace's
/// installed releases, the installed packages' files, the interpreters it accepts and the lines
/// it handed its launches.
pub trait LaunchSources: Send + Sync {
    /// The content hash of the release `workspace` installed for `app`; `None` where it installed
    /// none.
    fn installed_package(&self, workspace: &str, app: &str) -> Option<[u8; 32]>;
    /// Whether this device's installed copy of `app` with content hash `package` holds a file at
    /// `entry`, or — where the statement names one — the interpreter `runtime` it accepts does: a
    /// program an entrypoint's runtime runs is that bundle's own file, never the package's.
    fn holds(
        &self,
        app: &str,
        package: &[u8; 32],
        entry: &str,
        runtime: Option<&ShippedRuntime>,
    ) -> bool;
    /// The interpreters a connection program may run under here.
    fn runtimes(&self) -> Vec<ShippedRuntime>;
    /// The lines this device handed the programs it started.
    fn lines(&self) -> &Lines;
}

impl AppBrokerState {
    /// Check each call of a connection program against `sources` from now on.
    pub(crate) fn check_launches_with(&self, sources: Arc<dyn LaunchSources>) {
        if let Ok(mut current) = self.launch_sources.write() {
            *current = Some(sources);
        }
    }

    /// Whether `caller`'s call may go on: any caller but a program this device started for a
    /// connection's holder goes on, and that one only while what its device attests holds.
    ///
    /// # Errors
    /// [`ActionCallError::Refused`], saying why, for a program whose attestation does not hold.
    pub(crate) fn held_launch(&self, caller: &Caller) -> Result<(), ActionCallError> {
        self.held_launch_by(caller).map(drop)
    }

    /// [`Self::held_launch`], with the certificate of the device that attests the program: `None`
    /// for any caller but a program this device started for a connection's holder.
    ///
    /// # Errors
    /// [`ActionCallError::Refused`], saying why, for a program whose attestation does not hold.
    pub(crate) fn held_launch_by(
        &self,
        caller: &Caller,
    ) -> Result<Option<tilo_user_identity::DeviceCert>, ActionCallError> {
        let refused = |reason: String| ActionCallError::Refused { reason };
        // A package's native part is the daemon's own launch of the app, not a connection a
        // person holds: its link names the launch it belongs to, and what it may do is decided
        // by the app's and the person's grants, never by a holder's attestation.
        if caller.is_native_part() {
            return Ok(None);
        }
        let Some(app) = caller.launched_app() else {
            return Ok(None);
        };
        let Some(holder) = caller.acting().person_id() else {
            // The app by itself: decided with the grants that name it alone.
            return Ok(None);
        };
        let Some((launch, line)) = caller.launch_attestation() else {
            return Err(refused(
                tilo_server_protocol::launch::LaunchError::Unattested.to_string(),
            ));
        };
        let workspace = caller
            .workspace()
            .ok_or_else(|| refused("the program acts in no workspace".to_owned()))?;
        let sources = self
            .launch_sources
            .read()
            .ok()
            .and_then(|sources| sources.clone())
            .ok_or_else(|| {
                refused("this computer cannot check what its programs run yet".to_owned())
            })?;
        let membership = self
            .membership
            .as_ref()
            .ok_or_else(|| refused("workspace authority unavailable".to_owned()))?;
        let connection = tilo_action_policy::roles::connection_id(app.as_str());
        let delegated = membership
            .decide_in_workspace(workspace, |workspace| {
                workspace.is_some_and(|workspace| {
                    workspace
                        .policy
                        .delegation(holder, app.as_str(), &connection)
                        .is_some()
                })
            })
            .map_err(refused)?;
        let revocations = membership
            .workspace_revocations(workspace)
            .ok_or_else(|| refused("this computer holds no revocations of the workspace".into()))?;
        let package = sources.installed_package(workspace, app.as_str());
        let lines = sources.lines();
        let runtimes = sources.runtimes();
        tilo_server_protocol::launch::verify_launch(
            launch,
            &tilo_server_protocol::launch::Installed {
                workspace,
                app: app.as_str(),
                package,
                holds: &|entry, runtime| {
                    package.is_some_and(|package| {
                        sources.holds(app.as_str(), &package, entry, runtime)
                    })
                },
                runtimes: &runtimes,
                delegation: delegated.then_some((holder, connection.as_str())),
                line: lines.is_open(line).then(|| line.nonce()),
            },
            &revocations,
            tilo_clock::unix_now_ns(),
        )
        .map(Some)
        .map_err(|why| refused(why.to_string()))
    }
}

/// The device's record reader, as a connection program reads through it: each read goes on only
/// while what its device attests holds ([`AppBrokerState::held_launch`]).
pub(crate) struct HeldReads {
    pub(crate) state: Arc<AppBrokerState>,
    pub(crate) reads: Arc<dyn ResourceReads>,
}

impl ResourceReads for HeldReads {
    fn read<'a>(
        &'a self,
        caller: &'a Caller,
        address: &'a tilo_actions::remote::ResourceAddress,
    ) -> tilo_actions::remote::ReadsAnswer<'a, tilo_actions::remote::ResourceCopy> {
        match self.state.held_launch(caller) {
            Ok(()) => self.reads.read(caller, address),
            Err(why) => Box::pin(std::future::ready(Err(why))),
        }
    }

    fn may_read<'a>(
        &'a self,
        caller: &'a Caller,
        address: &'a tilo_actions::remote::ResourceAddress,
    ) -> tilo_actions::remote::ReadsAnswer<'a, ()> {
        match self.state.held_launch(caller) {
            Ok(()) => self.reads.may_read(caller, address),
            Err(why) => Box::pin(std::future::ready(Err(why))),
        }
    }

    fn may_write<'a>(
        &'a self,
        caller: &'a Caller,
        address: &'a tilo_actions::remote::ResourceAddress,
    ) -> tilo_actions::remote::ReadsAnswer<'a, ()> {
        match self.state.held_launch(caller) {
            Ok(()) => self.reads.may_write(caller, address),
            Err(why) => Box::pin(std::future::ready(Err(why))),
        }
    }

    fn answer_read(
        self: Arc<Self>,
        caller: &Caller,
        correlation: u64,
        read: tilo_actions::remote::ResourceReadRequest,
    ) -> tilo_actions::remote::ReadingAnswer
    where
        Self: 'static,
    {
        match self.state.held_launch(caller) {
            Ok(()) => Arc::clone(&self.reads).answer_read(caller, correlation, read),
            Err(why) => Box::pin(std::future::ready(
                tilo_actions::remote::RemoteActionMessage::ResourceReading {
                    correlation,
                    result: Err(why),
                },
            )),
        }
    }

    fn watch<'a>(
        &'a self,
        caller: &'a Caller,
        address: &'a tilo_actions::remote::ResourceAddress,
        wake: &'a tilo_actions::remote::ResourceWake,
    ) -> tilo_actions::remote::ReadsAnswer<'a, ()> {
        match self.state.held_launch(caller) {
            Ok(()) => self.reads.watch(caller, address, wake),
            Err(why) => Box::pin(std::future::ready(Err(why))),
        }
    }

    fn list<'a>(
        &'a self,
        caller: &'a Caller,
        workspace: &'a str,
        app: &'a str,
    ) -> tilo_actions::remote::ReadsAnswer<'a, Vec<tilo_actions::remote::ListedResource>> {
        match self.state.held_launch(caller) {
            Ok(()) => self.reads.list(caller, workspace, app),
            Err(why) => Box::pin(std::future::ready(Err(why))),
        }
    }
}

#[cfg(test)]
#[path = "held_launch_tests.rs"]
mod tests;
