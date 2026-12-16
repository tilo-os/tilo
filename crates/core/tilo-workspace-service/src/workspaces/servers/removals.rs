//! The servers the person is taking out of their workspaces that are still handing what they keep
//! on: a record of their own workspace beside the servers ([`super::SERVERS`]), so a removal
//! outlives a restart of the device running it, which takes it up again as it starts, and every
//! device of theirs shows it waiting.

use tilo_resource::{Collection, Id, Model, Refusal, resource};

use super::super::person_workspace;

/// The admin workspace's resource of the removals waiting.
pub const REMOVALS: (&str, &str) = ("so.tilo.servers", "removals");

/// The removals of servers from workspaces still waiting, by [`removal_id`]: one per device
/// running it, so each device's ends its own.
#[derive(Model, Default, Debug, Clone, PartialEq)]
pub struct Removals {
    pub removing: Collection<Removal>,
}

/// One server being taken out of one workspace once it handed what it keeps on.
#[derive(Model, Default, Debug, Clone, PartialEq)]
pub struct Removal {
    /// The workspace, by its id.
    pub workspace: String,
    /// The server, by its device key (hex).
    pub server: String,
    /// The device running the removal, by its device key (hex): the one that takes it up again.
    pub by: String,
}

/// The id of the removal of `server` (hex) from `workspace` the device `by` (hex) runs.
#[must_use]
pub fn removal_id(workspace: &str, server: &str, by: &str) -> Id {
    Id::from_raw(format!("{workspace}-{server}-{by}"))
}

#[resource(kind = "tilo.servers.removals", read_content = tilo_resource::read::fields)]
impl Removals {
    /// Take the server `server` (device key, hex) out of `workspace` once it handed what it keeps
    /// on, run by the device `by` (device key, hex).
    #[action]
    pub fn begin_removal(
        &mut self,
        workspace: String,
        server: String,
        by: String,
    ) -> Result<(), Refusal> {
        let id = removal_id(&workspace, &server, &by);
        let removal = Removal {
            workspace,
            server,
            by,
        };
        match self.removing.get_mut(&id) {
            Some(held) => *held = removal,
            None => drop(self.removing.push(id, removal)),
        }
        Ok(())
    }

    /// The removal of `server` from `workspace` the device `by` ran ended: taken out, refused,
    /// or the server added again.
    #[action]
    pub fn end_removal(
        &mut self,
        workspace: String,
        server: String,
        by: String,
    ) -> Result<(), Refusal> {
        self.removing.remove(&removal_id(&workspace, &server, &by));
        Ok(())
    }
}

impl super::super::Workspaces {
    /// Record in the person's own workspace that this device runs the removal of `server` from
    /// `workspace`, or, with `running` false, that it ended: every device of theirs shows it
    /// waiting, and this one takes it up again as it starts ([`Self::resume_removals`]). A device
    /// holding none of their workspace runs a removal it does not record.
    pub(in crate::workspaces) async fn note_removal(
        &self,
        workspace: &str,
        server: &[u8; 32],
        running: bool,
    ) {
        if !person_workspace::holds_person_workspace(self).await {
            return;
        }
        let by = hex::encode(self.device_cert().device_public_key);
        self.note_removal_by(workspace, &hex::encode(server), (by, running))
            .await;
    }

    /// [`Self::note_removal`] of the removal the device `by` runs.
    async fn note_removal_by(&self, workspace: &str, server: &str, (by, running): (String, bool)) {
        let (workspace, server) = (workspace.to_owned(), server.to_owned());
        let action = if running {
            Removals::BEGIN_REMOVAL.with((workspace.clone(), server.clone(), by))
        } else {
            Removals::END_REMOVAL.with((workspace.clone(), server.clone(), by))
        };
        let noted = person_workspace::apply::<Removals>(self, REMOVALS, action).await;
        if let Err(error) = noted {
            tracing::warn!(%workspace, %server, %error, "a removal of a server was not recorded");
        }
    }

    /// End every removal of `server` from `workspace` the person's devices run: it was added
    /// again, which no removal left over from before takes back.
    pub(in crate::workspaces) async fn removals_over(&self, workspace: &str, server: &[u8; 32]) {
        if !person_workspace::holds_person_workspace(self).await {
            return;
        }
        let server = hex::encode(server);
        let removals = person_workspace::read::<Removals>(self, REMOVALS).await;
        let removals = removals.unwrap_or_default();
        let running = (removals.removing.values())
            .filter(|removal| removal.workspace == workspace && removal.server == server);
        for removal in running {
            self.note_removal_by(workspace, &server, (removal.by.clone(), false))
                .await;
        }
    }

    /// The servers, by device key (hex), whose removal from `workspace` a device of the person
    /// runs, as their own workspace records it ([`Self::note_removal`]).
    pub(in crate::workspaces) async fn removals_of(&self, workspace: &str) -> Vec<String> {
        let removals = person_workspace::read::<Removals>(self, REMOVALS).await;
        let removals = removals.unwrap_or_default();
        (removals.removing.values())
            .filter(|removal| removal.workspace == workspace)
            .map(|removal| removal.server.clone())
            .collect()
    }

    /// Take up again each removal this device ran when it stopped, as the person's own workspace
    /// recorded it: a server still handing what it keeps on is waited for, and one already out
    /// ends its removal.
    pub(in crate::workspaces) fn resume_removals(&self) {
        let Ok(runtime) = tokio::runtime::Handle::try_current() else {
            return;
        };
        let this = self.clone();
        runtime.spawn(async move {
            if !person_workspace::holds_person_workspace(&this).await {
                return;
            }
            let removals = person_workspace::read::<Removals>(&this, REMOVALS).await;
            let removals = removals.unwrap_or_default();
            let here = hex::encode(this.device_cert().device_public_key);
            for removal in removals
                .removing
                .values()
                .filter(|removal| removal.by == here)
            {
                let mut server = [0; 32];
                if hex::decode_to_slice(&removal.server, &mut server).is_err() {
                    continue;
                }
                // Out already, as the removal ended before it was recorded so, it is over.
                if this.names_server(&removal.workspace, server).await {
                    drop(this.removing(&removal.workspace, server, false));
                } else {
                    this.note_removal(&removal.workspace, &server, false).await;
                }
            }
        });
    }
}
