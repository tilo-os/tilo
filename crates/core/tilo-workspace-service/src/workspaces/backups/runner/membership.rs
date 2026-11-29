//! The governance a run kept, brought into the workspace a whole restore made: its own roles, its
//! members in the places they held, the parts of it shared, and the grants given in it.

use std::collections::BTreeMap;

use tilo_action_policy::{Change, Grant, GrantId, Grantee, Role, WorkspacePolicy, scoped};
use tilo_peer_state::workspace_membership::WorkspaceMembershipCommand;

use super::{Failure, Runner};
use crate::workspaces::{AddMemberRequest, MemberPlace};

impl Runner {
    /// `kept`, the policy of the workspace a run kept, brought into `workspace`, made from that
    /// run: each member back in their place under the name `names` gives them, and each grant
    /// given there given again by this device's person, whose workspace it now is. The kept
    /// workspace's owner, when that is someone else, comes back as an administrator.
    pub(super) async fn bring_membership(
        &self,
        workspace: &str,
        kept: &WorkspacePolicy,
        names: &BTreeMap<String, String>,
    ) -> Result<(), Failure> {
        let me = hex::encode(self.workspaces.device_cert().user_public_key);
        let from = kept.workspace.as_str();
        for (id, name) in &kept.custom_roles {
            self.govern(
                workspace,
                Change::DefineRole {
                    id: id.clone(),
                    name: name.clone(),
                },
            )
            .await?;
        }
        let people = kept
            .owner
            .iter()
            .chain(kept.members.keys())
            .filter(|person| **person != me);
        for person in people {
            let place = if kept.is_owner(person) || kept.is_administrator(person) {
                Some(MemberPlace::Administrator)
            } else {
                kept.whole_role_of(person).map(MemberPlace::Role)
            };
            if let Some(place) = place {
                self.place(workspace, person, place, names.get(person).cloned())
                    .await?;
            }
            for entry in kept
                .members
                .get(person)
                .into_iter()
                .flat_map(|held| &held.scopes)
            {
                if !scoped::is_whole(&entry.scope, from) {
                    self.govern(
                        workspace,
                        Change::SetScopedRole {
                            grantee: Grantee::person(person.clone()),
                            scope: entry.scope.with_workspace(from, workspace),
                            role: Some(entry.role),
                        },
                    )
                    .await?;
                }
            }
        }
        for entry in &kept.everyone {
            self.govern(
                workspace,
                Change::SetScopedRole {
                    grantee: Grantee::role(Role::Viewer),
                    scope: entry.scope.with_workspace(from, workspace),
                    role: Some(entry.role),
                },
            )
            .await?;
        }
        for (person, roles) in &kept.assigned_roles {
            for role in roles {
                self.govern(
                    workspace,
                    Change::SetMemberCustomRole {
                        person: person.clone(),
                        role: role.clone(),
                        assigned: true,
                    },
                )
                .await?;
            }
        }
        self.bring_grants(workspace, kept, &me).await
    }

    /// Each grant `kept` holds that `workspace` does not hold yet, given there by `me`: what its
    /// roles, members and shares already derive is there, a grant that has run out or names a
    /// device or a program of the kept workspace is not, nor one for someone no longer in it or
    /// for another person's agent, whose person answers for it again.
    async fn bring_grants(
        &self,
        workspace: &str,
        kept: &WorkspacePolicy,
        me: &str,
    ) -> Result<(), Failure> {
        let policy =
            self.workspaces.policy_of(workspace).await.ok_or_else(|| {
                Failure::Failed("the restored workspace has no policy".to_owned())
            })?;
        let now = tilo_clock::unix_now_ms();
        let mut held = policy.grants.clone();
        for grant in &kept.grants {
            let names_someone_gone = match (&grant.grantee, grant.grantee.as_agent()) {
                (Grantee::Device(_) | Grantee::Program { .. } | Grantee::AnyKey, _) => true,
                (_, Some((_, person))) => person.as_str() != me,
                (grantee, None) => grantee
                    .person_id()
                    .is_some_and(|person| policy.role_of(person).is_none()),
            };
            if names_someone_gone
                || scoped::is_scoped_grant(grant)
                || !grant.lifetime.is_live_at(Some(now))
            {
                continue;
            }
            let node = grant.node.with_workspace(&kept.workspace, workspace);
            if held.iter().any(|there| {
                there.grantee == grant.grantee
                    && there.node == node
                    && there.kinds == grant.kinds
                    && there.answer == grant.answer
            }) {
                continue;
            }
            let id = if held.iter().any(|there| there.id == grant.id) {
                GrantId::new(uuid::Uuid::new_v4().to_string())
            } else {
                grant.id.clone()
            };
            let given = Grant {
                id,
                node,
                granted_by: Grantee::person(me.to_owned()),
                ..grant.clone()
            };
            self.govern(workspace, Change::Grant(given.clone())).await?;
            held.push(given);
        }
        Ok(())
    }

    /// `person` made a member of `workspace` at `place`, named `name`.
    async fn place(
        &self,
        workspace: &str,
        person: &str,
        place: MemberPlace,
        name: Option<String>,
    ) -> Result<(), Failure> {
        let user_public_key = hex::decode(person)
            .ok()
            .and_then(|key| <[u8; 32]>::try_from(key).ok())
            .ok_or_else(|| Failure::Failed(format!("the kept member {person} has no key")))?;
        self.workspaces
            .add_member(
                workspace,
                self.workspaces.device_cert(),
                AddMemberRequest {
                    request_id: rand::random(),
                    user_public_key,
                    place,
                    name,
                },
            )
            .await
            .map(drop)
            .map_err(|error| Failure::Failed(format!("the member {person}: {error}")))
    }

    /// `change` made to `workspace`'s governance by this device's person.
    async fn govern(&self, workspace: &str, change: Change) -> Result<(), Failure> {
        self.workspaces
            .commit_own_change(
                workspace,
                WorkspaceMembershipCommand::Member { change },
                None,
            )
            .await
            .map_err(|why| Failure::Failed(format!("the restored workspace's governance: {why}")))
    }
}
