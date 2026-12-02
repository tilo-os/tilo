//! The notice a device whose frames this build does not take in raises for the person.
//!
//! Two devices sync when their peer protocol versions are at most one apart. One outside that
//! window is refused by the workspace state, and so are changes to a workspace's members that no
//! operation of their writer's signed, from whichever device sends them. The person is told from
//! here, once for each device and reason: the notice says which side updates, or what was not
//! taken in, and names the device when the record of their devices holds it. It is kept in that
//! same record's notices, the path the daemon already carries the person's notices on, so every
//! device of theirs shows it.

use std::sync::Arc;
use std::sync::Mutex;

use tilo_lock::MutexRecover as _;
use tilo_peer_state::direct::PeerNotice;
use tilo_server_protocol::WorkspaceId;
use tilo_server_protocol::servers::person_workspace_id;
use tilo_workspace_service::workspaces::Workspaces;
use tilo_workspace_service::workspaces::person_workspace;
use tilo_workspace_service::workspaces::person_workspace::devices::{
    DEVICES, Devices, MAX_NOTICE_SHOWN_MS, SharedNotice,
};

use super::workspaces::ServiceWorkspaces;

/// Who and what a notice names, where this device can name them: the device the frames came
/// from, as the person's record of their devices names it, and for member changes it refused,
/// the workspace they would have changed and its owner, as its member list names them.
#[doc(hidden)]
#[derive(Clone, Copy, Debug, Default)]
pub struct Named<'a> {
    pub device: Option<&'a str>,
    pub workspace: Option<&'a str>,
    pub owner: Option<&'a str>,
}

/// What the notice says: its title and its body, naming what `named` holds.
#[doc(hidden)]
#[must_use]
pub fn text(notice: PeerNotice, named: Named<'_>) -> (String, String) {
    let device = named.device;
    let theirs = match notice {
        PeerNotice::Protocol(theirs) => theirs,
        PeerNotice::Unsigned(_) => {
            let workspace = named.workspace.map_or_else(
                || crate::i18n::t("unsigned-members-some-workspace"),
                str::to_owned,
            );
            let title = match device {
                Some(device) => crate::i18n::t_args(
                    "unsigned-members-title",
                    &[("device", device.into()), ("workspace", workspace.into())],
                ),
                None => crate::i18n::t_args(
                    "unsigned-members-unknown-title",
                    &[("workspace", workspace.into())],
                ),
            };
            let body = match named.owner {
                Some(owner) => {
                    crate::i18n::t_args("unsigned-members-body", &[("owner", owner.into())])
                }
                None => crate::i18n::t("unsigned-members-unknown-owner-body"),
            };
            return (title, body);
        }
    };
    let behind = tilo_server_protocol::auth::this_device_is_behind(theirs);
    match (behind, device) {
        (true, Some(device)) => (
            crate::i18n::t_args(
                "version-mismatch-updating-title",
                &[("device", device.into())],
            ),
            crate::i18n::t("version-mismatch-updating-body"),
        ),
        (false, Some(device)) => (
            crate::i18n::t_args(
                "version-mismatch-needs-update-title",
                &[("device", device.into())],
            ),
            crate::i18n::t("version-mismatch-needs-update-body"),
        ),
        (true, None) => (
            crate::i18n::t("version-mismatch-unknown-updating-title"),
            crate::i18n::t("version-mismatch-unknown-updating-body"),
        ),
        (false, None) => (
            crate::i18n::t("version-mismatch-unknown-needs-update-title"),
            crate::i18n::t("version-mismatch-unknown-needs-update-body"),
        ),
    }
}

/// The devices and reasons the person was told about already, each once.
#[derive(Default)]
pub(crate) struct Reported(Mutex<std::collections::BTreeSet<([u8; 32], PeerNotice)>>);

impl Reported {
    /// Whether this is the first refusal of `device` for `notice`: a refusal said again says
    /// nothing new.
    pub(crate) fn first(&self, device: [u8; 32], notice: PeerNotice) -> bool {
        self.0.lock_recover().insert((device, notice))
    }
}

/// The notice's id in the record of the person's devices: one for each device and reason, so
/// saying the same thing again replaces it rather than stacking another.
fn id_of(device: [u8; 32], notice: PeerNotice) -> String {
    let mut hasher = blake3::Hasher::new();
    match notice {
        PeerNotice::Protocol(theirs) => {
            hasher.update(b"tilo-peer-version-notice-v1\0");
            hasher.update(&device);
            hasher.update(&theirs.to_le_bytes());
        }
        PeerNotice::Unsigned(workspace) => {
            hasher.update(b"tilo-unsigned-members-notice-v1\0");
            hasher.update(&device);
            hasher.update(workspace.as_uuid().as_bytes());
        }
    }
    hasher.finalize().to_hex().to_string()
}

/// `workspace`'s name and its owner's, as this device's copy of it names them: the owner by the
/// name the workspace's member list gives them, as every other notice naming a member does.
async fn named_in(copies: &Workspaces, workspace: WorkspaceId) -> (Option<String>, Option<String>) {
    let copy = match copies.member_copy(workspace).await {
        Some(copy) => Some(copy),
        None => copies.hosted_copy(workspace).await,
    };
    let Some((name, peer)) = copy else {
        return (None, None);
    };
    let owner = hex::encode(peer.owner());
    let owner = peer
        .governance()
        .member_list(tilo_clock::wall())
        .ok()
        .and_then(|list| {
            list.members
                .into_iter()
                .find(|member| !member.removed && member.id.person_id() == Some(owner.as_str()))
        })
        .map(|member| member.name.trim().to_owned());
    let name = name.trim().to_owned();
    (
        (!name.is_empty()).then_some(name),
        owner.filter(|owner| !owner.is_empty()),
    )
}

/// Tell `person` why their workspace does not take in what `device` sends, as a notice in the
/// record of their devices kept under `own`.
async fn post(
    copies: &Workspaces,
    own: [u8; 32],
    person: [u8; 32],
    device: [u8; 32],
    told: PeerNotice,
) {
    let record = person_workspace::devices::of(copies, &person).await;
    let key = hex::encode(device);
    let name = record
        .listed(&person)
        .into_iter()
        .find(|listed| listed.key == key)
        .map(|listed| listed.device.called(&listed.cert));
    let (workspace, owner) = match told {
        PeerNotice::Unsigned(workspace) => named_in(copies, workspace).await,
        PeerNotice::Protocol(_) => (None, None),
    };
    let named = Named {
        device: name.as_deref(),
        workspace: workspace.as_deref(),
        owner: owner.as_deref(),
    };
    let (title, body) = text(told, named);
    let now = i64::try_from(tilo_clock::unix_now_ms()).unwrap_or(i64::MAX);
    let notice = SharedNotice {
        from: hex::encode(own),
        app_id: tilo_app_id::apps::SHELL.to_owned(),
        app_name: crate::i18n::t("system-update-app-name"),
        title,
        body,
        redacted: false,
        actions: Vec::new(),
        urgency: 1,
        shown_ms: now,
        until_ms: now.saturating_add(MAX_NOTICE_SHOWN_MS),
        ..SharedNotice::default()
    };
    let id = id_of(device, told);
    let workspace = person_workspace_id(&person);
    if let Err(error) = person_workspace::apply_on(
        copies,
        &workspace,
        DEVICES,
        Devices::showing_notice(&id, &notice),
    )
    .await
    {
        tracing::warn!(%error, device = %key, "the peer notice did not reach the person's record");
    }
}

/// Tell the person, once for each device and reason, why the daemon refused what a device sends:
/// it speaks another peer protocol version, and the person reads which side updates, or it sent
/// member changes no operation signed.
pub(crate) fn watch(workspaces: &Arc<ServiceWorkspaces>) {
    let reported = Arc::new(Reported::default());
    // The hook is kept by the workspaces it watches: it reaches them back only while they run.
    let told = Arc::downgrade(workspaces);
    let hook: Arc<tilo_peer_state::direct::Versions> = Arc::new(move |device, notice| {
        if !reported.first(device, notice) {
            return;
        }
        let Some(told) = told.upgrade() else {
            return;
        };
        let cert = told.device_cert();
        let copies = told.copies().clone();
        tilo_rt::part().spawn(async move {
            post(
                &copies,
                cert.device_public_key,
                cert.user_public_key,
                device,
                notice,
            )
            .await;
        });
    });
    workspaces.observing_versions(hook);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One device at another version is reported once: a refusal said again says nothing new, and
    /// a device moving to another version is news again.
    #[test]
    fn another_versions_peer_is_reported_once() {
        let reported = Reported::default();
        let device = [0x11; 32];
        let ours = neighbour_wire::PEER_PROTOCOL_VERSION;
        assert!(
            reported.first(device, PeerNotice::Protocol(ours.wrapping_add(2))),
            "the first refusal is news"
        );
        assert!(
            !reported.first(device, PeerNotice::Protocol(ours.wrapping_add(2))),
            "the same device at the same version is not told twice"
        );
        assert!(
            reported.first(device, PeerNotice::Protocol(ours.wrapping_sub(3))),
            "the same device at another version is news again"
        );
        assert!(
            reported.first([0x22; 32], PeerNotice::Protocol(ours.wrapping_add(2))),
            "another device at the same version is news"
        );
    }

    /// The notice names the device and tells the person which side updates, and one the record
    /// does not hold is said plainly rather than spelled out.
    #[test]
    fn a_device_on_another_version_is_named_and_told_what_to_do() {
        let ours = neighbour_wire::PEER_PROTOCOL_VERSION;
        let newer = ours.wrapping_add(2);
        let older = ours.wrapping_sub(2);
        let (title, body) = text(PeerNotice::Protocol(newer), device("Framework 16"));
        assert!(
            title.contains("Framework 16") && title.contains("newer Tilo"),
            "the device names the title: {title}"
        );
        assert!(
            body.contains("restarts"),
            "the body says what happens here: {body}"
        );
        let (title, body) = text(PeerNotice::Protocol(older), device("Framework 16"));
        assert!(
            title.contains("Framework 16") && title.contains("must update"),
            "the one behind is the one that updates: {title}"
        );
        assert!(
            body.contains("Update Tilo there"),
            "the body says what to do: {body}"
        );
        for theirs in [newer, older] {
            let (title, body) = text(PeerNotice::Protocol(theirs), Named::default());
            assert!(
                title.to_lowercase().contains("another device"),
                "a device the record cannot name is still named plainly: {title}"
            );
            assert!(
                !title.contains(&hex::encode([0x11; 32]))
                    && !body.contains(&hex::encode([0x11; 32])),
                "an endpoint key is not the person's language"
            );
        }
    }

    fn device(name: &str) -> Named<'_> {
        Named {
            device: Some(name),
            ..Named::default()
        }
    }

    /// Member changes no operation signed are told once for each device and workspace, apart
    /// from its version, and the notice says what was not taken in, why, what happens next and
    /// whose device it waits for, naming the owner where the member list does.
    #[test]
    fn member_changes_no_operation_signed_are_told_plainly() {
        let reported = Reported::default();
        let device = [0x33; 32];
        let workspace = WorkspaceId::new();
        let unsigned = PeerNotice::Unsigned(workspace);
        assert!(reported.first(device, unsigned));
        assert!(!reported.first(device, unsigned));
        assert!(reported.first(device, PeerNotice::Unsigned(WorkspaceId::new())));
        assert_ne!(
            id_of(device, unsigned),
            id_of(
                device,
                PeerNotice::Protocol(neighbour_wire::PEER_PROTOCOL_VERSION)
            )
        );
        let named = Named {
            device: Some("Framework 16"),
            workspace: Some("Design Studio"),
            owner: Some("Ada"),
        };
        assert_eq!(
            text(unsigned, named),
            (
                "This device did not take changes from Framework 16 to who is in Design Studio"
                    .to_owned(),
                "They were made by an older version of Tilo or changed on the way. This sorts \
                 itself out the next time Ada's device starts; until then this device keeps the \
                 members it had."
                    .to_owned()
            )
        );
        assert_eq!(
            text(
                unsigned,
                Named {
                    device: None,
                    owner: None,
                    ..named
                }
            ),
            (
                "This device did not take changes from another device to who is in Design Studio"
                    .to_owned(),
                "They were made by an older version of Tilo or changed on the way. This sorts \
                 itself out the next time the workspace owner's device starts; until then this \
                 device keeps the members it had."
                    .to_owned()
            )
        );
    }
}
