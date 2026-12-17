//! The people, devices and workspaces the engine's tests tell their stories
//! with: a test names who is in the workspace and what it holds, then walks
//! what happens to it.
#![allow(
    clippy::missing_panics_doc,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing,
    reason = "test fixtures: a failed step is the test failing"
)]

use crate::{SeedDocument, SeedState, StatePeer, TransportOrigin, seed_workspace};
use automerge::{AutoCommit, ROOT, transaction::Transactable as _};
use collab_types::CommitNamed as _;
use ed25519_dalek::SigningKey;
use neighbour_wire::NeighbourMsg;
use tilo_user_identity::{DeviceCapabilities, DeviceCert, RevocationList, sign_device_cert};
use web_time::{Duration, SystemTime};

/// The workspace every fixture holds.
pub const WORKSPACE: &str = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
/// The app its seeded records belong to.
pub const APP: &str = "test.app";
/// The record a fixture seeds.
pub const RECORD: &str = "tab:1";

/// The moment a fixture's story starts: certificates are issued before it and
/// expire, when they do, after it.
#[must_use]
pub fn at() -> SystemTime {
    SystemTime::UNIX_EPOCH + Duration::from_secs(2000)
}

/// `now` in nanoseconds since the epoch, as certificates and invitations count.
#[must_use]
pub fn ns(now: SystemTime) -> u64 {
    now.duration_since(SystemTime::UNIX_EPOCH)
        .unwrap()
        .as_nanos()
        .try_into()
        .unwrap()
}

/// The key made of the byte `n`.
#[must_use]
pub fn key(n: u8) -> SigningKey {
    SigningKey::from_bytes(&[n; 32])
}

/// A member device: key `n`, certified by the person whose root key is `root`.
#[must_use]
pub fn device(root: u8, n: u8) -> (SigningKey, DeviceCert) {
    certify(&key(root), n, DeviceCapabilities::member())
}

/// Device key `n` certified by `root` with `capabilities`.
#[must_use]
pub fn certify(
    root: &SigningKey,
    n: u8,
    capabilities: DeviceCapabilities,
) -> (SigningKey, DeviceCert) {
    let key = key(n);
    let cert = cert(root, &key, capabilities);
    (key, cert)
}

/// `key`'s device, certified by `root` with `capabilities` since the start of
/// time and without expiry.
#[must_use]
pub fn cert(root: &SigningKey, key: &SigningKey, capabilities: DeviceCapabilities) -> DeviceCert {
    labelled(
        root,
        key,
        &format!("device-{}", key.to_bytes()[0]),
        capabilities,
    )
}

/// [`cert`], labelled `label`.
#[must_use]
pub fn labelled(
    root: &SigningKey,
    key: &SigningKey,
    label: &str,
    capabilities: DeviceCapabilities,
) -> DeviceCert {
    labelled_with(root, key, label, capabilities, 1, None)
}

/// [`labelled`] with the window it lasts: issued at `issued_at_ns` and expiring
/// at `expires_at_ns`, or never.
#[must_use]
pub fn labelled_with(
    root: &SigningKey,
    key: &SigningKey,
    label: &str,
    capabilities: DeviceCapabilities,
    issued_at_ns: u64,
    expires_at_ns: Option<u64>,
) -> DeviceCert {
    let mut cert = DeviceCert {
        user_public_key: root.verifying_key().to_bytes(),
        device_public_key: key.verifying_key().to_bytes(),
        device_label: label.into(),
        capabilities,
        issued_at_ns,
        expires_at_ns,
        signature: [0; 64],
        issuer: None,
    };
    sign_device_cert(&mut cert, root).unwrap();
    cert
}

/// Frames `key`'s device relays to a peer.
#[must_use]
pub fn origin(key: &SigningKey) -> TransportOrigin {
    TransportOrigin::ServerDelta(key.verifying_key().to_bytes())
}

/// Commit the change `doc` holds, signed as `key`'s device.
pub fn sign_pending(doc: &mut AutoCommit, key: &dyn collab_types::signer::DeviceSigner) {
    crate::workspace::signature::commit(
        doc,
        key,
        &automerge::transaction::CommitOptions::default(),
    )
    .unwrap();
}

/// A record whose root `value` is `value`, saved.
#[must_use]
pub fn record(value: &str) -> Vec<u8> {
    let mut document = AutoCommit::new();
    document.put(ROOT, "value", value).unwrap();
    document.commit();
    document.save()
}

/// [`labelled`] with a member device's capabilities.
#[must_use]
pub fn member_cert(root: &SigningKey, key: &SigningKey, label: &str) -> DeviceCert {
    labelled(root, key, label, DeviceCapabilities::member())
}

/// [`labelled`] with a person's primary device capabilities.
#[must_use]
pub fn primary_cert(root: &SigningKey, key: &SigningKey, label: &str) -> DeviceCert {
    labelled(root, key, label, DeviceCapabilities::primary())
}

/// [`member_cert`] with the window it lasts.
#[must_use]
pub fn member_cert_with(
    root: &SigningKey,
    key: &SigningKey,
    label: &str,
    issued_at_ns: u64,
    expires_at_ns: Option<u64>,
) -> DeviceCert {
    labelled_with(
        root,
        key,
        label,
        DeviceCapabilities::member(),
        issued_at_ns,
        expires_at_ns,
    )
}

/// The frame `key`'s device publishes for `bytes` in `record` of `app` in
/// `workspace`: `bytes` sealed under `keys`, the group that reads the record,
/// and signed as the device's `seq`th write at `at`. Bytes that are a whole
/// record travel as a checkpoint holding no write before them.
#[must_use]
pub fn sealed(
    keys: &key_group::ContentKeys,
    (workspace, app, record): (&str, &str, &str),
    key: &SigningKey,
    bytes: &[u8],
    seq: u64,
    at: SystemTime,
) -> NeighbourMsg {
    let artifact = collab_types::document_artifact_id(app, workspace, record);
    let retention = collab_types::ContentRetention::of_frame(bytes);
    let (encryption, mut payload) = keys.seal_content(artifact, retention, bytes).unwrap();
    if retention == collab_types::ContentRetention::Checkpoint {
        payload = collab_types::SealedCheckpoint::new([], payload)
            .encode()
            .unwrap();
    }
    let author = collab_types::Ed25519PublicKey::from_bytes(key.verifying_key().to_bytes());
    let mut envelope = collab_types::SignedOp::new_unsigned_with_encryption(
        payload,
        artifact,
        author,
        collab_types::document_attestation_id(app, workspace, record),
        collab_types::OpKind::Change,
        at,
        seq,
        encryption,
    );
    collab_types::sign_op(&mut envelope, key).unwrap();
    NeighbourMsg::AppDocument {
        peer: crate::peer_handle(author.as_bytes()),
        app_id: app.into(),
        cluster_id: workspace.into(),
        document_id: record.into(),
        envelope: Box::new(envelope),
        readers: None,
    }
}

/// A workspace founded by one device, with the devices on its roster and the
/// records it is seeded with.
#[must_use]
pub struct Founding {
    workspace: String,
    authority: (SigningKey, DeviceCert),
    roster: Vec<DeviceCert>,
    documents: Vec<SeedDocument>,
    now: SystemTime,
}

impl Founding {
    /// [`WORKSPACE`], founded by `authority` alone at [`at`].
    pub fn by(authority: &(SigningKey, DeviceCert)) -> Self {
        Self {
            workspace: WORKSPACE.into(),
            authority: authority.clone(),
            roster: vec![authority.1.clone()],
            documents: Vec::new(),
            now: at(),
        }
    }

    /// The workspace is `workspace` instead.
    pub fn named(mut self, workspace: &str) -> Self {
        self.workspace = workspace.into();
        self
    }

    /// `devices` are on the roster too.
    pub fn with<'a>(mut self, devices: impl IntoIterator<Item = &'a DeviceCert>) -> Self {
        for device in devices {
            if !self.roster.contains(device) {
                self.roster.push(device.clone());
            }
        }
        self
    }

    /// The story starts at `now`.
    pub fn at(mut self, now: SystemTime) -> Self {
        self.now = now;
        self
    }

    /// [`APP`]'s `id` is seeded with `bytes`.
    pub fn seeding(self, id: &str, bytes: Vec<u8>) -> Self {
        self.seeding_in(APP, id, bytes)
    }

    /// `app`'s `id` is seeded with `bytes`.
    pub fn seeding_in(mut self, app: &str, id: &str, bytes: Vec<u8>) -> Self {
        self.documents.push(SeedDocument {
            app_id: app.into(),
            document_id: id.into(),
            kind: "test".into(),
            bytes,
        });
        self
    }

    /// The roster the workspace is founded with.
    #[must_use]
    pub fn roster(&self) -> &[DeviceCert] {
        &self.roster
    }

    /// A peer that knows the workspace's roster and holds nothing of it yet.
    #[must_use]
    pub fn empty(&self) -> StatePeer {
        StatePeer::new(
            &self.workspace,
            self.authority.1.clone(),
            self.roster.clone(),
            RevocationList::new(),
            self.now,
        )
        .unwrap()
    }

    /// What founding the workspace writes into it.
    #[must_use]
    pub fn seed(&self) -> SeedState {
        SeedState {
            workspace_changes: seed_workspace(
                &self.workspace,
                (&self.authority.1, &self.authority.0),
                &self.roster,
            )
            .unwrap(),
            documents: self.documents.clone(),
        }
    }

    /// The founding device's peer, holding the workspace and its records.
    #[must_use]
    pub fn peer(&self) -> StatePeer {
        let mut peer = self.empty();
        peer.install_seed(
            self.seed(),
            std::sync::Arc::new(self.authority.0.clone()),
            self.now,
        )
        .unwrap();
        peer
    }

    /// The founding device's peer, holding the workspace and its records
    /// exactly as their writers admitted them.
    #[must_use]
    pub fn exact(&self) -> StatePeer {
        let mut peer = self.empty();
        peer.select_exact_admissions().unwrap();
        peer.install_seed(
            self.seed(),
            std::sync::Arc::new(self.authority.0.clone()),
            self.now,
        )
        .unwrap();
        peer
    }
}

/// Put each of `certs` among `doc`'s device rows, as a founding writes them.
pub fn list_identities(doc: &mut AutoCommit, certs: &[&DeviceCert]) {
    use automerge::{ObjType, ReadDoc as _};
    let rows = match doc.get(ROOT, "peer_identities_v1").unwrap() {
        Some((_, rows)) => rows,
        None => doc
            .put_object(ROOT, "peer_identities_v1", ObjType::Map)
            .unwrap(),
    };
    for cert in certs {
        let row = crate::state::DeviceRow {
            device_cert: (*cert).clone(),
            revocations: Vec::new(),
            admission: None,
            admissions: Vec::new(),
            delegate: None,
            workspace_delegations: Vec::new(),
            removed: false,
            backup_runner: None,
            entry: None,
        };
        doc.put(
            &rows,
            hex::encode(cert.device_public_key),
            automerge::ScalarValue::Bytes(row.encode().unwrap()),
        )
        .unwrap();
    }
}

/// The key `root` made for an agent of theirs in `workspace`: an agent's device acts as the
/// agent, never as the person who made it.
pub fn owners_agent(root: &SigningKey, workspace: &str) -> (SigningKey, DeviceCert) {
    let key = SigningKey::from_bytes(&[0x5a; 32]);
    let workspace = *uuid::Uuid::parse_str(workspace).unwrap().as_bytes();
    let mut cert = DeviceCert {
        user_public_key: root.verifying_key().to_bytes(),
        device_public_key: key.verifying_key().to_bytes(),
        device_label: "Scribe".to_owned(),
        capabilities: DeviceCapabilities::agent_grant(tilo_user_identity::AgentScope::agent_in(
            workspace, "scribe",
        )),
        issued_at_ns: 2_000_000,
        expires_at_ns: Some(2_000_000_000_000_000),
        signature: [0; 64],
        issuer: None,
    };
    sign_device_cert(&mut cert, root).unwrap();
    (key, cert)
}

/// Now, in nanoseconds since the Unix epoch.
pub fn now_ns() -> u64 {
    ns(at())
}

/// Hands `frames` from `from`'s device to `to`, each taken in.
pub fn relay(to: &mut StatePeer, from: &SigningKey, frames: &[NeighbourMsg], now: SystemTime) {
    for frame in frames {
        to.receive_from(origin(from), frame.clone(), now).unwrap();
    }
}

/// A device the founding device brought up to date: the frames it sends a
/// newcomer, taken in.
#[must_use]
pub fn caught_up(native: &mut StatePeer, founding: &Founding) -> StatePeer {
    caught_up_as(native, founding, &founding.authority)
}

/// The device `device`, on the founding device's roster, brought up to
/// `native`'s history: the frames it sends a newcomer, taken in. What a second
/// device of the workspace holds after its own bootstrap.
#[must_use]
pub fn caught_up_as(
    native: &mut StatePeer,
    founding: &Founding,
    device: &(SigningKey, DeviceCert),
) -> StatePeer {
    let mut peer = StatePeer::joined(
        &founding.workspace,
        founding.authority.1.clone(),
        founding.roster.clone(),
        RevocationList::new(),
        founding.now,
    )
    .unwrap();
    peer.write_as_device(device.1.device_public_key);
    peer.select_exact_admissions().unwrap();
    let frames = native
        .publication_mut()
        .bootstrap_messages(&founding.authority.0, founding.now)
        .unwrap();
    relay(&mut peer, &founding.authority.0, &frames, founding.now);
    peer
}

/// The device certificate `key` holds in `peer`'s workspace.
#[must_use]
pub fn certificate_of(peer: &StatePeer, key: &SigningKey) -> DeviceCert {
    let device = key.verifying_key().to_bytes();
    peer.certificates()
        .into_iter()
        .find(|cert| cert.device_public_key == device)
        .expect("the workspace holds the device's certificate")
}

/// The person whose device `key` is in `peer`'s workspace.
#[must_use]
pub fn person(peer: &StatePeer, key: &SigningKey) -> [u8; 32] {
    certificate_of(peer, key).user_public_key
}

/// `peer` as it comes back from its durable bytes after a restart, its owner
/// device the first it holds.
pub fn restored(peer: &StatePeer, now: SystemTime) -> Result<StatePeer, String> {
    StatePeer::restore(
        &peer.durable()?,
        peer.workspace_id(),
        peer.owner_certificates()[0].clone(),
        vec![],
        RevocationList::new(),
        now,
    )
}

/// Take into `peer`, unjudged as an older build of Tilo took it in, a member write `writer` made
/// apart from its operation: the workspace named `name` in a change of its own, and in the change
/// after it an operation of `writer`'s that signs nothing of it.
pub fn written_apart(
    peer: &mut StatePeer,
    writer: &(SigningKey, DeviceCert),
    name: &str,
    at_ns: u64,
) {
    use crate::members::{MembershipOpCommand, SignedMembershipOp, op};
    let mut doc = peer.admitted_workspace().unwrap().clone();
    doc.put(ROOT, "name", name).unwrap();
    doc.commit();
    let workspace = peer.workspace_id().to_owned();
    let parents = crate::members::heads(&crate::members::ops(&doc, &workspace));
    let signed = SignedMembershipOp::signed_writing(
        &workspace,
        &writer.1,
        &writer.0,
        (parents, at_ns),
        MembershipOpCommand::Project {
            changes: Vec::new(),
        },
        Some(op::pending_writes(&doc).unwrap()),
    )
    .unwrap();
    op::put_op(&mut doc, &signed).unwrap();
    doc.commit();
    peer.keep_unjudged(doc);
}

/// An invitation into `peer`'s workspace that `issuer` signs at `now`: an
/// editor's, issued by the certificate `peer` holds for `issuer`, open to
/// anyone, valid for ten seconds, unless `grant` says otherwise.
pub fn invitation(
    peer: &StatePeer,
    issuer: &SigningKey,
    now: SystemTime,
    grant: impl FnOnce(&mut crate::join::InviteGrant),
) -> Vec<u8> {
    let mut invite = crate::join::InviteGrant {
        workspace_id: crate::join::WorkspaceId::parse(peer.workspace_id()).unwrap(),
        issuer: peer
            .certificates()
            .into_iter()
            .find(|cert| cert.device_public_key == issuer.verifying_key().to_bytes())
            .unwrap_or_else(|| peer.owner_certificates()[0].clone()),
        role: crate::join::Role::Editor,
        nonce: [1; 16],
        recipient_user_public_key: None,
        invitee_name: None,
        expires_at_ns: ns(now) + 10_000_000_000,
        transport: vec![],
    };
    grant(&mut invite);
    crate::join::issue_invitation(invite, issuer).unwrap()
}

/// `device` redeems `signed` at `now`: it answers the challenge numbered by
/// `seed` with a proof the workspace verifies.
pub fn try_redeem(
    signed: &[u8],
    (key, cert): (&SigningKey, &DeviceCert),
    seed: u8,
    now: SystemTime,
) -> Result<crate::join::VerifiedRedemption, String> {
    let now = ns(now);
    let revocations = RevocationList::new();
    let join = crate::join::decode_and_verify_invitation(
        signed,
        Some(cert.user_public_key),
        &revocations,
        now,
    )?;
    let challenge = crate::join::JoinChallenge::new(
        &join,
        cert,
        [seed; 32],
        [seed.wrapping_add(1); 32],
        now + 1_000_000_000,
        now,
    )?;
    let proof = crate::join::sign_join_proof(challenge.clone(), key)?;
    crate::join::verify_join_proof(&proof, &challenge, cert, &revocations, now)
}

/// [`try_redeem`] that succeeds.
#[must_use]
pub fn redeem(
    signed: &[u8],
    device: (&SigningKey, &DeviceCert),
    seed: u8,
    now: SystemTime,
) -> crate::join::VerifiedRedemption {
    try_redeem(signed, device, seed, now).unwrap()
}

/// `issuer` invites `device`'s person as an editor, and the device redeems the
/// invitation into `peer`: whether the workspace took it in.
pub fn join(
    peer: &mut StatePeer,
    issuer: &SigningKey,
    (key, cert): (&SigningKey, &DeviceCert),
    seed: u8,
    now: SystemTime,
) -> bool {
    let signed = invitation(peer, issuer, now, |grant| {
        grant.nonce = [seed; 16];
        grant.recipient_user_public_key = Some(cert.user_public_key);
    });
    let Ok(redemption) = try_redeem(&signed, (key, cert), seed, now) else {
        return false;
    };
    peer.governance_mut()
        .admit_invited_member(&redemption, key, now)
        .unwrap_or(false)
}

/// `app`'s record `id` of `kind`, saved as `bytes`, as a workspace is seeded with it.
#[must_use]
pub fn document(app: &str, id: &str, kind: &str, bytes: Vec<u8>) -> SeedDocument {
    SeedDocument {
        app_id: app.into(),
        document_id: id.into(),
        kind: kind.into(),
        bytes,
    }
}

/// `peer`'s workspace, founded by `authority`'s device `key` with `roster`
/// on it and seeded with `documents`.
pub fn found(
    peer: &mut StatePeer,
    (key, authority): (&SigningKey, &DeviceCert),
    roster: &[DeviceCert],
    documents: Vec<SeedDocument>,
    now: SystemTime,
) {
    let workspace = peer.workspace_id().to_owned();
    peer.install_seed(
        SeedState {
            workspace_changes: seed_workspace(&workspace, (authority, key), roster).unwrap(),
            documents,
        },
        std::sync::Arc::new((*key).clone()),
        now,
    )
    .unwrap();
}

/// Invite the person rooted at `root_seed`, with one device from
/// `device_seed`, into `peer` as an Editor, signed by `authority`: their
/// device key, certificate and person root.
pub fn add_member_with(
    peer: &mut StatePeer,
    authority: &SigningKey,
    now: SystemTime,
    root_seed: u8,
    device_seed: u8,
) -> (SigningKey, DeviceCert, [u8; 32]) {
    let (key, cert) = device(root_seed, device_seed);
    assert!(join(peer, authority, (&key, &cert), device_seed, now));
    let person = cert.user_public_key;
    (key, cert, person)
}

/// The owner's two devices, `a` hosting the workspace with one record seeded, `b` beside it.
pub fn seeded() -> (StatePeer, SigningKey, SigningKey, DeviceCert, SystemTime) {
    let (a, b) = (device(1, 2), device(1, 3));
    let mut document = AutoCommit::new();
    document.put(ROOT, "value", "native").unwrap();
    document.commit_edit("fixture", "value", &a.1.user_public_key);
    let peer = Founding::by(&a)
        .with([&b.1])
        .seeding(RECORD, document.save())
        .peer();
    (peer, a.0, b.0, b.1, at())
}
