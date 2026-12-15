//! The grant an agent gets on its person's own device, as the device makes it a key.
//!
//! The services a device keeps for its person (its settings, its session's layout and windows,
//! its terminals) reach an agent only by a grant naming it on that device
//! ([`tilo_action_policy::roles::reaches_device`]). When a person's own device makes one of their
//! agents its key, under the session they are signed in with there (`tilo mcp`, a program they
//! handed their agent, a turn they started), that is their act on their own device: the device
//! writes the grant then, from them, so Access lists it beside every other grant and history
//! shows it. A device that is not theirs (a server running turns for a workspace's members, a
//! shared machine) writes none: they grant it there themselves.
//!
//! The grant is written once. An answer the person gave since, denying the agent the device,
//! stands: admitting the agent again never overrides it.

use tilo_action_policy::roles::{agent_device_grant, agent_device_of};
use tilo_action_policy::{Answer, Change};
use tilo_peer_state::workspace_membership::WorkspaceMembershipCommand;
use tilo_workspace_service::workspaces::Workspaces;

/// Let the agent `caller` acts as look at this device in `workspace`, where this device is one of
/// its person's own and the workspace holds no answer for the agent here yet: the person's own act
/// on their device, made as it makes the agent its key. The agent reads what the device keeps for
/// them and asks them before it changes any of it, until they let it use the device in Access.
/// Whether the grant was written now.
///
/// # Errors
/// The workspace is not held here, or did not take the grant.
pub async fn grant_device_once(
    workspaces: &Workspaces,
    workspace: &str,
    caller: &tilo_actions::remote::Caller,
) -> Result<bool, String> {
    let Some(tilo_member_types::MemberId::Agent { id: agent, person }) =
        caller.acting().member_id()
    else {
        return Ok(false);
    };
    let cert = workspaces.device_cert();
    if person.root() != Some(cert.user_public_key) {
        return Ok(false);
    }
    let (person, device) = (person.as_str(), cert.device_public_key);
    let policy = workspaces
        .policy_of(workspace)
        .await
        .ok_or_else(|| format!("this device holds no workspace {workspace}"))?;
    let held = |grant: &tilo_action_policy::Grant| {
        agent_device_of(grant.id.as_str()) == Some((agent.as_str(), person, device))
    };
    if policy.grants.iter().any(held) {
        return Ok(false);
    }
    let grant = tilo_action_policy::Grant {
        kinds: tilo_action_types::KindSet::READ,
        ..agent_device_grant(workspace, (agent, person), &device, Answer::Allow, person)
    };
    workspaces
        .commit_own_change(
            workspace,
            WorkspaceMembershipCommand::Member {
                change: Change::Grant(grant),
            },
            None,
        )
        .await?;
    Ok(true)
}
