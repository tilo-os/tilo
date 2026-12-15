//! Defaults accompany a verified first installation. They use the same signed,
//! revocable workspace grants as the permission sheet.
use ed25519_dalek::SigningKey;
use tilo_action_policy::Grantee;
use tilo_capabilities::{Access, CapOverride, NetHostPattern, Scope};
use tilo_peer_state::StatePeer;
use tilo_peer_state::workspace_membership::{
    AppRelease, SettingsChange, WorkspaceMembershipCommand,
};
use tilo_user_identity::DeviceCert;
use web_time::SystemTime;

#[derive(Default)]
pub(in crate::workspaces) struct InstallDefaults {
    pub(in crate::workspaces) settings: bool,
    pub(super) hosts: Vec<String>,
}

/// The default collection and a signature from a system app publisher must agree.
/// Broad network access, calls and development copies still ask.
pub(super) fn eligible(
    release: &AppRelease,
    manifest: &tilo_app_package::Manifest,
    publisher: &[u8; 32],
) -> bool {
    let net = &manifest.sandbox.net;
    !release.dev
        && !manifest.package.is_dev()
        && manifest.package.id == release.app
        && fleet_catalogue::default_apps().contains(&release.app.as_str())
        && net.mode == tilo_app_package::manifest::NetMode::Allowlist
        && !net.calls
        && !net.hosts.is_empty()
        && net
            .hosts
            .iter()
            .all(|host| NetHostPattern::parse(host).is_ok_and(|p| p.names_exactly(host)))
        && package_store::system_settings::release_app_publishers()
            .is_ok_and(|keys| keys.contains(publisher))
}

impl InstallDefaults {
    pub(super) fn apply_install(
        &self,
        peer: &mut StatePeer,
        device: &DeviceCert,
        app: &str,
        release: Option<&AppRelease>,
        key: &SigningKey,
        now: SystemTime,
    ) -> Result<bool, String> {
        let network_changed = self.apply_network(peer, device, app, key, now)?;
        let records_changed = match release {
            None => peer.uninstall_app_records(device, app, key, now),
            Some(r) if r.pending.is_some() => peer.revoke_app_records(device, app, key, now),
            Some(r) if r.dev => peer.grant_dev_build(device, app, self.settings, key, now),
            Some(_) => peer.grant_installed_app(device, app, self.settings, key, now),
        }?;
        Ok(records_changed || network_changed)
    }

    pub(in crate::workspaces) fn apply_network(
        &self,
        peer: &mut StatePeer,
        device: &DeviceCert,
        app: &str,
        key: &SigningKey,
        now: SystemTime,
    ) -> Result<bool, String> {
        if !fleet_catalogue::default_apps().contains(&app) {
            return Ok(false);
        }
        let existing = peer.governance().member_sandbox()?;
        let mut network = existing
            .iter()
            .filter(|cap| {
                cap.names_app(app) && matches!(cap.scope, Scope::NetHost(_) | Scope::NetCalls)
            })
            .peekable();
        let mut changed = false;
        let installed_before = peer.apps().ran(app).iter().any(|r| r.pending.is_none());
        let mut apply = |change| {
            peer.workspace_mut().apply_workspace_membership_command(
                device,
                &WorkspaceMembershipCommand::Settings(change),
                key,
                now,
            )
        };
        // A replacement may lose sites, but cannot inherit defaults for another
        // publisher. Leave every explicit grant and restriction alone.
        if network.peek().is_some() {
            for cap in network {
                if cap.effect == tilo_capabilities::Effect::Grant
                    && cap.id.starts_with("default-site:")
                    && matches!(&cap.scope, Scope::NetHost(host) if !self.hosts.contains(host))
                {
                    changed |= apply(SettingsChange::RevokeSandbox {
                        capability: cap.id.clone(),
                    })?;
                }
            }
            return Ok(changed);
        }
        if self.hosts.is_empty() || installed_before {
            return Ok(false);
        }
        let person = hex::encode(device.user_public_key);
        for host in &self.hosts {
            let capability = CapOverride::grant(
                Grantee::person(person.clone()),
                Scope::NetHost(host.clone()),
                Access::Read,
            )
            .through(app)
            .with_id(format!("default-site:{app}:{host}"));
            changed |= apply(SettingsChange::GrantSandbox { capability })?;
        }
        Ok(changed)
    }
}
