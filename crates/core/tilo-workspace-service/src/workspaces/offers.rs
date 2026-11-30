//! The keys of the devices a person left their workspaces' compute to: certified where their
//! root is kept.
//!
//! A device that offers its person's workspaces compute ([`super::servers`]) answers their
//! agents' turns while none of the person's own devices is awake. It keeps none of their root, so
//! it makes a key of its own for each agent and asks the person's root to certify it, on its own
//! entry among their servers ([`Servers::request_agent_key`]). A device of the person's that keeps
//! their root answers, certifying the key for that agent in that workspace and keeping the
//! certificate on the entry, which the device then runs the agent under: the same certificate
//! redeeming a ticket leaves. Only an entry that offers compute is answered: the person placed
//! that work there, and one they did not offers nothing.

use tilo_server_protocol::WorkspaceId;
use tilo_server_protocol::servers::person_workspace_id;

use super::Workspaces;
use super::at_root::RootKept;
use super::servers::{self, Servers};

impl Workspaces {
    /// Certify every key an offering server's entry asks for, for the agent it names in the
    /// workspace it names, where this device keeps its person's root.
    ///
    /// Only devices whose entry among the person's servers offers compute are answered, and only
    /// their own person's root signs: another person's agents are theirs to approve.
    pub(crate) async fn certify_offered_agents(&self, kept: &dyn RootKept) {
        let person = self.device_cert().user_public_key;
        let Ok(servers) = servers::read_on(self, &person_workspace_id(&person)).await else {
            return;
        };
        for (device, server) in servers.servers.iter() {
            if !server.compute || server.retired {
                continue;
            }
            for ask in &server.agent_keys {
                if ask.certificate.is_some() || WorkspaceId::parse(&ask.workspace).is_none() {
                    continue;
                }
                let Some(key) = key_of(&ask.key) else {
                    continue;
                };
                match kept
                    .certify_agent(person, key, &ask.workspace, &ask.agent, &ask.agent)
                    .await
                {
                    Ok(Some(cert)) => {
                        let certificate = match postcard::to_stdvec(&cert) {
                            Ok(bytes) => hex::encode(bytes),
                            Err(error) => {
                                tracing::warn!(%error, agent = %ask.agent, "an agent's certificate did not encode");
                                continue;
                            }
                        };
                        if let Err(error) = servers::apply(
                            self,
                            Servers::CERTIFY_AGENT_KEY.with((
                                device.clone(),
                                ask.workspace.clone(),
                                ask.agent.clone(),
                                ask.key.clone(),
                                certificate,
                            )),
                        )
                        .await
                        {
                            tracing::warn!(agent = %ask.agent, %error, "an offering device's certificate for an agent was not kept");
                        }
                    }
                    Ok(None) => {}
                    Err(error) => tracing::warn!(
                        agent = %ask.agent,
                        %error,
                        "an offering device's key for an agent was not certified"
                    ),
                }
            }
        }
    }
}

/// The 32 bytes `text` spells in hex, where it is a key.
fn key_of(text: &str) -> Option<[u8; 32]> {
    let bytes = tilo_failure::ignored!(
        "a key a device shows is written in hex; text that is not names no key to certify",
        hex::decode(text.trim())
    )
    .ok()?;
    bytes.try_into().ok()
}

#[cfg(test)]
mod tests {
    #![allow(
        clippy::unwrap_used,
        clippy::expect_used,
        reason = "in a test these are the assertion"
    )]

    use tilo_resource::Id;

    use crate::workspaces::fixtures::{self, RootIn};
    use crate::workspaces::person_workspace;
    use crate::workspaces::servers::{self, Servers};

    const SCOUT: &str = "scout";

    /// The certificate the entry of `device` keeps for `agent` of `workspace`.
    async fn certified_for(
        workspaces: &crate::workspaces::Workspaces,
        workspace: &str,
        agent: &str,
        device: [u8; 32],
    ) -> Option<tilo_user_identity::DeviceCert> {
        let servers = servers::read(workspaces).await.unwrap();
        let entry = servers.servers.get(&Id::from_raw(hex::encode(device)))?;
        let ask = entry
            .agent_keys
            .iter()
            .find(|ask| ask.workspace == workspace && ask.agent == agent)?;
        ask.certificate.as_deref().map(|text| {
            let bytes = hex::decode(text).unwrap();
            postcard::from_bytes::<tilo_user_identity::DeviceCert>(&bytes).unwrap()
        })
    }

    /// The person's root certifies the key a device they left their workspaces' compute to asks
    /// for, for that agent in that workspace alone; a device whose entry offers them no compute
    /// is certified nothing.
    #[tokio::test]
    async fn the_root_certifies_an_offering_servers_key_for_the_persons_agent() {
        let state = tempfile::tempdir().unwrap();
        let (key, cert) = fixtures::hosting_device();
        let host = fixtures::test_host(state.path(), &key, &cert).await;
        let workspaces = host.workspaces();
        let person = cert.user_public_key;
        let workspace = workspaces.create("Work").await.unwrap().workspace;
        person_workspace::found_named_by_the_fixture(workspaces)
            .await
            .unwrap();
        let (server, agent_key) = ([0x5e; 32], [0x44; 32]);
        let (other, other_key) = ([0x6f; 32], [0x77; 32]);
        for (device, compute) in [(server, true), (other, false)] {
            let id = Id::from_raw(hex::encode(device));
            servers::apply(
                workspaces,
                Servers::ENROLL_SERVER.with((
                    hex::encode(device),
                    "tilo.sh".to_owned(),
                    serde_json::to_string(&host.node_addr()).unwrap(),
                )),
            )
            .await
            .unwrap();
            servers::apply(
                workspaces,
                Servers::SET_APPETITE.with((id.clone(), 0, compute, 0)),
            )
            .await
            .unwrap();
        }
        for (device, agent) in [(server, agent_key), (other, other_key)] {
            servers::apply(
                workspaces,
                Servers::REQUEST_AGENT_KEY.with((
                    Id::from_raw(hex::encode(device)),
                    workspace.clone(),
                    SCOUT.to_owned(),
                    hex::encode(agent),
                    false,
                )),
            )
            .await
            .unwrap();
        }

        workspaces
            .certify_offered_agents(&RootIn(fixtures::persons_root()))
            .await;

        let granted = certified_for(workspaces, &workspace, SCOUT, server)
            .await
            .expect("the person's root certified the offering device's key");
        let workspace_id = tilo_server_protocol::WorkspaceId::parse(&workspace).unwrap();
        assert_eq!(
            granted.capabilities,
            tilo_user_identity::DeviceCapabilities::agent_grant(
                tilo_user_identity::AgentScope::agent_in(*workspace_id.as_uuid().as_bytes(), SCOUT)
            ),
            "for that agent in that workspace alone"
        );
        assert_eq!(granted.device_public_key, agent_key, "the key it asked for");
        assert_eq!(
            granted.user_public_key, person,
            "its person's root signed it"
        );
        assert!(
            tilo_user_identity::verify_device_cert_at(&granted, tilo_clock::unix_now_ns()).is_ok(),
            "it holds"
        );
        assert!(
            certified_for(workspaces, &workspace, SCOUT, other)
                .await
                .is_none(),
            "a device whose entry offers no compute is certified nothing"
        );
    }
}
