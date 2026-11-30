use collab_types::content_keys::{ContentKeyError as Error, ContentKeys, SenderMediaKeys};
use collab_types::{ArtifactId, ContentRetention, WorkspaceId};
use ed25519_dalek::SigningKey;

use crate::{KeyGroup, MemberKey};

#[test]
fn endpoint_keys_round_trip_and_open_what_the_group_sealed() {
    let workspace = WorkspaceId::new();
    let group = KeyGroup::create(workspace, MemberKey::generate("owner").unwrap()).unwrap();
    let artifact = ArtifactId::new();
    let (metadata, sealed) = group
        .seal_content(artifact, ContentRetention::Delta, b"edit")
        .unwrap();
    let keys = group.content_keys().unwrap();
    let decoded = ContentKeys::from_bytes(&keys.to_bytes().unwrap()).unwrap();
    assert_eq!(decoded.epoch(), group.epoch());
    assert_eq!(
        decoded
            .open_content(artifact, &metadata, &sealed)
            .unwrap()
            .as_slice(),
        b"edit"
    );
    let (metadata, sealed) = decoded
        .seal_content(artifact, ContentRetention::Checkpoint, b"state")
        .unwrap();
    let mut group = group;
    assert_eq!(
        group
            .open_content(artifact, &metadata, &sealed)
            .unwrap()
            .as_slice(),
        b"state"
    );
    let mut bytes = keys.to_bytes().unwrap().to_vec();
    bytes.push(0);
    assert!(ContentKeys::from_bytes(&bytes).is_err());
    assert!(!format!("{decoded:?}").contains("key:"));
}

#[test]
fn a_reader_groups_keys_open_the_fields_they_sealed_and_no_other_groups_do() {
    let workspace = WorkspaceId::new();
    let keys = |readers: &str| {
        let group = collab_types::reader_group(workspace, readers).unwrap();
        KeyGroup::create(group, MemberKey::generate("reader").unwrap())
            .unwrap()
            .content_keys()
            .unwrap()
    };
    let ada = keys(&hex::encode([0xa0; 32]));
    let bob = keys(&hex::encode([0xb0; 32]));
    let everyone = keys(collab_types::EVERY_MEMBER);
    for sealer in [&ada, &everyone] {
        let sealed = sealer.seal_private_field("window/state", b"mode").unwrap();
        let held = ContentKeys::from_bytes(&sealer.to_bytes().unwrap()).unwrap();
        assert_eq!(
            held.open_private_field("window/state", &sealed)
                .unwrap()
                .as_slice(),
            b"mode"
        );
        assert!(held.open_private_field("window/other", &sealed).is_err());
        assert!(bob.open_private_field("window/state", &sealed).is_err());
    }
    let document = WorkspaceId::from_u128(0xe0_u128 << 56);
    let document_keys = KeyGroup::create(document, MemberKey::generate("owner").unwrap())
        .unwrap()
        .content_keys()
        .unwrap();
    let sealed = ada.seal_private_field("window/state", b"mode").unwrap();
    assert!(
        document_keys
            .open_private_field("window/state", &sealed)
            .is_err()
    );
}

#[test]
fn a_document_endpoint_reads_workspace_history_but_only_writes_with_its_document_key() {
    let workspace = WorkspaceId::new();
    let document = WorkspaceId::from_u128(0xe0_u128 << 56);
    let workspace_keys = KeyGroup::create(workspace, MemberKey::generate("owner").unwrap())
        .unwrap()
        .content_keys()
        .unwrap();
    let document_keys = KeyGroup::create(document, MemberKey::generate("owner").unwrap())
        .unwrap()
        .content_keys()
        .unwrap()
        .with_workspace_history(workspace_keys.clone());
    let decoded = ContentKeys::from_bytes(&document_keys.to_bytes().unwrap()).unwrap();
    let artifact = ArtifactId::new();
    let (old, history) = workspace_keys
        .seal_content(artifact, ContentRetention::Delta, b"before access changed")
        .unwrap();
    assert_eq!(
        decoded
            .open_content(artifact, &old, &history)
            .unwrap()
            .as_slice(),
        b"before access changed"
    );
    assert!(
        decoded
            .open_current_content(artifact, &old, &history)
            .is_err()
    );
    let (new, write) = decoded
        .seal_content(artifact, ContentRetention::Delta, b"restricted")
        .unwrap();
    assert!(!workspace_keys.holds_key_for(&new));
    assert!(workspace_keys.open_content(artifact, &new, &write).is_err());
    assert_eq!(
        decoded
            .open_content(artifact, &new, &write)
            .unwrap()
            .as_slice(),
        b"restricted"
    );
}

#[test]
fn record_content_secret_is_the_workspaces_and_moves_with_the_epoch() {
    let workspace = WorkspaceId::new();
    let mut group = KeyGroup::create(workspace, MemberKey::generate("owner").unwrap()).unwrap();
    let secret = group
        .content_keys()
        .unwrap()
        .document_content_secret()
        .unwrap();
    assert_ne!(
        secret,
        KeyGroup::create(WorkspaceId::new(), MemberKey::generate("other").unwrap())
            .unwrap()
            .content_keys()
            .unwrap()
            .document_content_secret()
            .unwrap(),
        "another workspace has its own"
    );
    let joiner = MemberKey::generate("joiner").unwrap();
    group
        .add_member(joiner.fresh_key_package().unwrap())
        .unwrap();
    assert_ne!(
        secret,
        group
            .content_keys()
            .unwrap()
            .document_content_secret()
            .unwrap(),
        "a new epoch has a new one"
    );
}

/// One device's media keys are the workspace's own for the streams it was
/// handed, and nothing else at all: another stream, another sender or
/// another epoch derives nothing, so what it publishes nobody else can
/// claim.
#[test]
fn sender_media_keys_are_the_workspaces_for_the_streams_handed_and_no_others() {
    let workspace = WorkspaceId::new();
    let group = KeyGroup::create(workspace, MemberKey::generate("owner").unwrap()).unwrap();
    let keys = group.content_keys().unwrap();
    let epoch = group.epoch();
    let sender = [7; 32];
    let handed = keys
        .sender_media_keys(epoch, sender, &[[0, 1], [2, 3]])
        .unwrap();
    assert_eq!(handed.workspace(), workspace);
    assert_eq!(handed.epoch(), epoch);
    assert_eq!(handed.sender(), sender);
    assert_eq!(handed.streams().collect::<Vec<_>>(), vec![[0, 1], [2, 3]]);
    for stream in [[0, 1], [2, 3]] {
        assert_eq!(
            handed.media_key(epoch, sender, stream).unwrap(),
            keys.media_key(epoch, sender, stream).unwrap(),
            "a member that holds the content key opens what these seal"
        );
    }
    assert!(handed.media_key(epoch, sender, [1, 0]).is_err());
    assert!(handed.media_key(epoch, [8; 32], [0, 1]).is_err());
    assert!(matches!(
        handed.media_key(epoch + 1, sender, [0, 1]),
        Err(Error::MissingContentKey(missing)) if missing == epoch + 1
    ));
    assert!(matches!(
        keys.sender_media_keys(epoch + 1, sender, &[[0, 1]]),
        Err(Error::MissingContentKey(missing)) if missing == epoch + 1
    ));
    assert!(keys.sender_media_keys(epoch, sender, &[]).is_err());
    assert!(!format!("{handed:?}").contains("key:"));
}

/// A device's keys travel sealed to its own identity key: another device's
/// key opens nothing, and a box that speaks for another sender, epoch or
/// workspace is refused however it was addressed.
#[test]
fn sender_media_keys_open_only_for_their_device_sender_and_epoch() {
    let workspace = WorkspaceId::new();
    let group = KeyGroup::create(workspace, MemberKey::generate("owner").unwrap()).unwrap();
    let keys = group.content_keys().unwrap();
    let epoch = group.epoch();
    let device = SigningKey::from_bytes(&[9; 32]);
    let sender = device.verifying_key().to_bytes();
    let other = SigningKey::from_bytes(&[10; 32]);
    let handed = keys
        .sender_media_keys(epoch, sender, &[[0, 1], [2, 3]])
        .unwrap();

    let sealed = handed.seal_to(sender).unwrap();
    let opened = SenderMediaKeys::open_with(&device, sender, &sealed).unwrap();
    assert_eq!(opened.to_bytes().unwrap(), handed.to_bytes().unwrap());
    assert_eq!(
        opened.media_key(epoch, sender, [2, 3]).unwrap(),
        keys.media_key(epoch, sender, [2, 3]).unwrap()
    );

    assert!(SenderMediaKeys::open_with(&other, sender, &sealed).is_err());
    assert!(
        SenderMediaKeys::open_with(&device, other.verifying_key().to_bytes(), &sealed).is_err(),
        "a box for one sender never opens as another's"
    );
    let theirs = keys
        .sender_media_keys(epoch, other.verifying_key().to_bytes(), &[[0, 1]])
        .unwrap();
    let theirs_sealed = theirs.seal_to(sender).unwrap();
    assert!(SenderMediaKeys::open_with(&device, sender, &theirs_sealed).is_err());
    assert!(
        SenderMediaKeys::open_with(&device, other.verifying_key().to_bytes(), &theirs_sealed)
            .is_ok()
    );

    let mut tampered = sealed.to_vec();
    if let Some(last) = tampered.last_mut() {
        *last ^= 1;
    }
    assert!(SenderMediaKeys::open_with(&device, sender, &tampered).is_err());
    assert!(SenderMediaKeys::open_with(&device, sender, &sealed[..sealed.len() - 1]).is_err());
}

#[test]
fn media_keys_follow_the_epoch_sender_and_stream_and_need_the_epoch_key() {
    let workspace = WorkspaceId::new();
    let group = KeyGroup::create(workspace, MemberKey::generate("owner").unwrap()).unwrap();
    let owner = group.content_keys().unwrap();
    // Another endpoint of the same workspace and epoch, keys and all.
    let elsewhere = ContentKeys::from_bytes(&owner.to_bytes().unwrap()).unwrap();
    let epoch = group.epoch();
    let key = owner.media_key(epoch, [1; 32], [0, 0]).unwrap();
    assert_eq!(key, elsewhere.media_key(epoch, [1; 32], [0, 0]).unwrap());
    assert_ne!(key, owner.media_key(epoch, [2; 32], [0, 0]).unwrap());
    assert_ne!(key, owner.media_key(epoch, [1; 32], [0, 1]).unwrap());
    assert_ne!(key, owner.media_key(epoch, [1; 32], [1, 0]).unwrap());
    assert!(matches!(
        owner.media_key(epoch + 1, [1; 32], [0, 0]),
        Err(Error::MissingContentKey(missing)) if missing == epoch + 1
    ));
}
