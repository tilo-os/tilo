//! Workspace agent roster discovery, primary assistant resolution, and wake multiplexers.

use std::collections::BTreeMap;
use std::time::Duration;

use tilo_workspace_agent::{Agent, WorkspaceAgents};
use tilo_workspace_service::workspaces::Workspaces;

use super::AGENTS_OWNER;

/// Idle wake interval when no document write or settings change wakes the loop.
pub const IDLE: Duration = Duration::from_secs(60);

/// Why a background workspace loop woke up.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Woke<T> {
    Write(T),
    Settings,
    DeviceContext,
    Whole,
    Closed,
}

/// Next idle whole-workspace sweep deadline.
#[must_use]
pub fn next_whole() -> std::time::Instant {
    let now = tilo_clock::now();
    now.checked_add(IDLE).unwrap_or(now)
}

/// Wait for a document write, a person-settings change, a device-context sync, or the idle deadline.
pub async fn woke_or_settings<T: Clone + Send>(
    writes: &mut tokio::sync::broadcast::Receiver<T>,
    settings: &mut tokio::sync::watch::Receiver<u64>,
    device_context: &mut tokio::sync::watch::Receiver<u64>,
    whole_at: std::time::Instant,
) -> Woke<T> {
    if tilo_clock::now() >= whole_at {
        return Woke::Whole;
    }
    tokio::select! {
        biased;
        changed = settings.changed() => match changed {
            Ok(()) => Woke::Settings,
            Err(error) => {
                tracing::warn!(%error, "settings watch closed; falling back to write/idle wait");
                woke(writes, whole_at).await
            }
        },
        synced = device_context.changed() => match synced {
            Ok(()) => Woke::DeviceContext,
            Err(error) => {
                tracing::warn!(%error, "device-context watch closed; falling back to write/idle wait");
                woke(writes, whole_at).await
            }
        },
        woken = woke(writes, whole_at) => woken,
    }
}

/// Wait for a document write or the idle deadline.
pub async fn woke<T: Clone + Send>(
    writes: &mut tokio::sync::broadcast::Receiver<T>,
    whole_at: std::time::Instant,
) -> Woke<T> {
    let remaining = whole_at.saturating_duration_since(tilo_clock::now());
    if remaining.is_zero() {
        return Woke::Whole;
    }
    match tokio::time::timeout(remaining, writes.recv()).await {
        Ok(Ok(w)) => Woke::Write(w),
        Ok(Err(tokio::sync::broadcast::error::RecvError::Lagged(skipped))) => {
            tracing::warn!(
                skipped,
                "discovery write receiver lagged; triggering full sweep"
            );
            Woke::Whole
        }
        Ok(Err(tokio::sync::broadcast::error::RecvError::Closed)) => Woke::Closed,
        Err(elapsed) => {
            let _ = elapsed;
            Woke::Whole
        }
    }
}

/// Read all active non-MCP agents in `workspace` keyed by agent id.
pub async fn active_agents(
    workspaces: &Workspaces,
    workspace: &str,
) -> Result<BTreeMap<String, Agent>, String> {
    let record = collab_types::workspace_document_id(tilo_workspace_agent::KIND);
    let Some(roster) = workspaces
        .read_resource::<WorkspaceAgents>(workspace, (AGENTS_OWNER, record.as_str()))
        .await?
    else {
        return Ok(BTreeMap::new());
    };
    Ok(roster
        .agents
        .into_iter()
        .filter(|a| a.is_active() && a.mcp_client.is_none())
        .map(|a| (a.id.0.clone(), a))
        .collect())
}

/// Pick the primary (earliest-created, non-sub-agent) active assistant for each keeper in `agents`.
#[must_use]
pub fn primary_assistants(agents: &BTreeMap<String, Agent>) -> BTreeMap<[u8; 32], Agent> {
    let mut best: BTreeMap<[u8; 32], Agent> = BTreeMap::new();
    for agent in agents.values() {
        if !agent.is_active() || agent.sub.is_some() || agent.mcp_client.is_some() {
            continue;
        }
        let Some(person) = tilo_failure::ignored!(
            "an agent with a malformed acts_for person id is skipped",
            tilo_member_types::PersonId::parse(&agent.acts_for).ok()
        )
        .and_then(|p| p.root()) else {
            continue;
        };
        let replace = best.get(&person).is_none_or(|cur| {
            agent.created_at < cur.created_at
                || (agent.created_at == cur.created_at && agent.id.0 < cur.id.0)
        });
        if replace {
            best.insert(person, agent.clone());
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use tilo_workspace_agent::{AgentState, Sub};

    use super::*;

    fn agent(id: &str, person_hex: &str, created_at: i64, is_sub: bool) -> Agent {
        Agent {
            id: tilo_resource::Atom(id.to_owned()),
            name: id.to_owned(),
            acts_for: person_hex.to_owned(),
            created_at,
            state: AgentState::Active,
            sub: is_sub.then(Sub::default),
            ..Agent::default()
        }
    }

    #[test]
    fn primary_assistants_selects_earliest_non_sub_per_person() {
        let ada = hex::encode([0x11_u8; 32]);
        let bo = hex::encode([0x22_u8; 32]);
        let mut map = BTreeMap::new();
        map.insert("a2".into(), agent("a2", &ada, 200, false));
        map.insert("a1".into(), agent("a1", &ada, 100, false));
        map.insert("sub".into(), agent("sub", &ada, 50, true));
        map.insert("b1".into(), agent("b1", &bo, 300, false));
        let primaries = primary_assistants(&map);
        assert_eq!(primaries.len(), 2);
        assert_eq!(primaries[&[0x11; 32]].id.0, "a1");
        assert_eq!(primaries[&[0x22; 32]].id.0, "b1");
    }

    #[tokio::test]
    async fn woke_or_settings_prioritizes_settings_and_device_context() {
        let (_tx, mut writes) = tokio::sync::broadcast::channel::<String>(4);
        let (settings_tx, mut settings_rx) = tokio::sync::watch::channel(0_u64);
        let (dev_tx, mut dev_rx) = tokio::sync::watch::channel(0_u64);
        let later = next_whole();

        settings_tx.send(1).ok();
        assert_eq!(
            woke_or_settings(&mut writes, &mut settings_rx, &mut dev_rx, later).await,
            Woke::Settings
        );
        dev_tx.send(1).ok();
        assert_eq!(
            woke_or_settings(&mut writes, &mut settings_rx, &mut dev_rx, later).await,
            Woke::DeviceContext
        );
    }
}
