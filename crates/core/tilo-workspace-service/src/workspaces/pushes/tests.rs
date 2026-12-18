//! What a record names, as the device that wrote it reads it.

use automerge::transaction::Transactable as _;
use automerge::{AutoCommit, ObjType, ROOT};

use super::*;

/// The saved document holding `fields`, each a string or bytes value.
fn record_of(fields: &[(&str, &str)]) -> Vec<u8> {
    let mut doc = AutoCommit::new();
    for (key, value) in fields {
        doc.put(ROOT, *key, *value).unwrap();
    }
    doc.save()
}

const PHOTOS: &str = "so.tilo.photos";

tilo_test_env::scenario! {
    fn a_record_names_the_content_its_references_name_and_nothing_else;

    phase a_bytes_value_names_the_address_its_reference_keeps;
    {
        let plain = "a1".repeat(32);
        let stored = format!("blake3:{plain}:12");
        let doc = record_of(&[("photo", stored.as_str())]);
        assert_eq!(content_of(PHOTOS, &doc).unwrap(), [plain]);
    }

    phase a_sealed_reference_names_its_ciphertext_address;
    {
        let plain = "d4".repeat(32);
        let address = "e5".repeat(32);
        let key = tilo_seal::SymmetricKey::generate().unwrap();
        let reference = tilo_content::ContentRef::sealed(&address, key).to_string();
        let stored = format!("blake3:{plain}:4096:{reference}");
        let doc = record_of(&[("photo", stored.as_str())]);
        assert_eq!(
            content_of(PHOTOS, &doc).unwrap(),
            [address],
            "the host keeps and serves the ciphertext, which is keyed by its address"
        );
    }

    phase an_actions_content_address_names_its_content;
    {
        let hash = "b2".repeat(32);
        let mut doc = AutoCommit::new();
        let images = doc.put_object(ROOT, "images", ObjType::List).unwrap();
        doc.insert(&images, 0, format!("tilo.content:{hash}")).unwrap();
        assert_eq!(content_of(PHOTOS, &doc.save()).unwrap(), [hash]);
    }

    phase a_files_blob_address_and_a_pictures_content_are_named;
    // A file a message carries is named by the `tilo-blob://` address a
    // `File` reads at, and a picture in rich text by the hash under its
    // paragraph's `blob` attribute: what a member posts in Chat, and what a
    // feedback report's window picture is.
    {
        let sent = "6a".repeat(32);
        let pictured = "7b".repeat(32);
        let mut doc = AutoCommit::new();
        let carried = doc.put_object(ROOT, "attachments", ObjType::List).unwrap();
        let attached = doc.insert_object(&carried, 0, ObjType::Map).unwrap();
        doc.put(&attached, "blob", format!("tilo-blob://{sent}"))
            .unwrap();
        let body = doc.put_object(ROOT, "body", ObjType::Map).unwrap();
        let blocks = doc.put_object(&body, "blocks", ObjType::Map).unwrap();
        let picture = doc.put_object(&blocks, "shot", ObjType::Map).unwrap();
        doc.put(&picture, "kind", "image").unwrap();
        let attrs = doc.put_object(&picture, "attrs", ObjType::Map).unwrap();
        doc.put(&attrs, tilo_automerge::rich_text::ATTR_BLOB, pictured.as_str())
            .unwrap();
        assert_eq!(
            content_of(tilo_app_id::apps::CHAT, &doc.save()).unwrap(),
            [sent, pictured]
        );
    }

    phase a_value_that_only_looks_like_an_address_names_nothing;
    // A device key, an id, a hash a record keeps for its own reasons:
    // nothing stands behind them for the host to keep, and asking the
    // workspace for them would leave it lacking content forever.
    {
        let key = "f6".repeat(32);
        let mut doc = AutoCommit::new();
        doc.put(ROOT, "device", key.as_str()).unwrap();
        doc.put(ROOT, "host", [7_u8; 32].to_vec()).unwrap();
        let entries = doc.put_object(ROOT, "servers", ObjType::Map).unwrap();
        doc.put_object(&entries, key.as_str(), ObjType::Map).unwrap();
        let note = doc.put_object(ROOT, "body", ObjType::Text).unwrap();
        doc.splice_text(&note, 0, 0, &format!("see {key} and blake3:{key}:9"))
            .unwrap();
        doc.put(ROOT, "label", format!("key {key}")).unwrap();
        assert!(content_of(PHOTOS, &doc.save()).unwrap().is_empty());
    }

    phase a_record_that_does_not_load_names_nothing;
    {
        assert!(content_of(PHOTOS, b"not a document").is_err());
    }
}

/// A Files tree record names each file's content not in the trash, never the
/// device that wrote it, and each version a branch kept.
#[cfg(feature = "files")]
#[test]
fn a_files_tree_names_its_files_and_the_versions_kept() {
    const FILES: &str = tilo_app_id::apps::FILE_EXPLORER;
    /// A Files tree record holding the node `id` under `parent` with content
    /// `hash`, written by the device `author`.
    fn files_node(doc: &mut AutoCommit, id: &str, parent: &str, hash: &str, author: &str) {
        use fs_protocol::tree::{AUTHOR_KEY, HASH_KEY, NODES_KEY, PARENT_KEY};
        let nodes = match doc.get(ROOT, NODES_KEY).unwrap() {
            Some((_, nodes)) => nodes,
            None => doc.put_object(ROOT, NODES_KEY, ObjType::Map).unwrap(),
        };
        let node = doc.put_object(&nodes, id, ObjType::Map).unwrap();
        doc.put(&node, PARENT_KEY, parent).unwrap();
        doc.put(&node, HASH_KEY, hash).unwrap();
        doc.put(&node, AUTHOR_KEY, author).unwrap();
    }
    {
        let hash = "39".repeat(32);
        let trashed = "28".repeat(32);
        let device = "4a".repeat(32);
        let mut doc = AutoCommit::new();
        files_node(
            &mut doc,
            "device/1",
            fs_protocol::tree::ROOT_ID,
            &hash,
            &device,
        );
        files_node(
            &mut doc,
            "device/2",
            fs_protocol::tree::TRASH_ID,
            &trashed,
            &device,
        );
        assert_eq!(
            content_of(FILES, &doc.save()).unwrap(),
            std::slice::from_ref(&hash),
            "a file in the trash is not the workspace's any more, and its author names no bytes"
        );
        assert!(
            content_of(PHOTOS, &doc.save()).unwrap().is_empty(),
            "a node's hash names content in the Files tree alone"
        );
    }

    {
        let kept = "5b".repeat(32);
        let mut doc = AutoCommit::new();
        let aliases = doc
            .put_object(
                ROOT,
                fs_protocol::tree::FILE_VERSION_ALIASES_KEY,
                ObjType::Map,
            )
            .unwrap();
        doc.put(&aliases, "6c".repeat(32), kept.as_str()).unwrap();
        assert_eq!(content_of(FILES, &doc.save()).unwrap(), [kept]);
    }
}

/// A record that reads as naming less than it named before does not stop a push: content still
/// going to the host was never kept there, so there is no hold to release, and taking it off
/// the pushes would leave the only copy here. Content the host keeps, and no record names any
/// more, is released; content another record still names, or that is still going, is not.
#[test]
fn a_push_still_going_is_not_released_by_a_record_that_names_it_no_more() {
    let workspace = "00000000-0000-4000-8000-000000000001";
    let going_hash = "a1".repeat(32);
    let kept_hash = "b2".repeat(32);
    let also_named = "c3".repeat(32);
    let key = (workspace.to_owned(), PHOTOS.to_owned(), "record".to_owned());
    // The write landed: this record names none of it now.
    let mut named = BTreeMap::from([(key, BTreeSet::new())]);
    let going = BTreeMap::from([(
        going_hash.clone(),
        Going {
            recovered: false,
            app: PHOTOS.to_owned(),
            host: [0; 32],
            pushed_ms: 0,
        },
    )]);
    let before = BTreeSet::from([going_hash.clone(), kept_hash.clone()]);
    let (held, released) =
        released_content(&named, Some(&going), workspace, &before, &BTreeSet::new());
    assert_eq!(
        released,
        vec![kept_hash.clone()],
        "a push still going is not released; what the host keeps and this record dropped is"
    );
    assert_eq!(
        held,
        BTreeSet::from([going_hash.clone()]),
        "the record keeps the still-going content named until it is kept and can be released"
    );
    // Another record of the same app still names it: neither is released.
    named.insert(
        (workspace.to_owned(), PHOTOS.to_owned(), "other".to_owned()),
        BTreeSet::from([kept_hash]),
    );
    let (held, released) =
        released_content(&named, Some(&going), workspace, &before, &BTreeSet::new());
    assert!(
        released.is_empty(),
        "content another record names is not released"
    );
    assert_eq!(
        held,
        BTreeSet::from([going_hash]),
        "the other record keeps it named"
    );
    // Nothing going: what the record dropped is released.
    let (held, released) = released_content(
        &named,
        None,
        workspace,
        &BTreeSet::from([also_named.clone()]),
        &BTreeSet::new(),
    );
    assert_eq!(
        released,
        vec![also_named],
        "with no push going, a record's dropped content is released"
    );
    assert!(held.is_empty(), "and its record names nothing");
}

/// A Files tree record is one part of a chunked tree: its read names the nodes that part holds
/// and not the tree's others, so a write of it cannot say what the tree names no more. Releasing
/// from it deletes content the tree still names; only a record read whole may release.
#[test]
fn only_a_record_read_whole_releases_its_content() {
    #[cfg(feature = "files")]
    assert!(
        !releases_content(tilo_app_id::apps::FILE_EXPLORER),
        "a part of the Files tree releases nothing"
    );
    assert!(
        releases_content(PHOTOS),
        "a resource record, read whole, releases what it names no more"
    );
}

/// A pushed piece carries exactly the bytes read for it, at every length a piece may take: the
/// host is handed the content as it was read, and each piece names where in the content it starts.
#[test]
fn a_pushed_piece_carries_the_bytes_read_for_it() {
    use neighbour_wire::NeighbourMsg;
    use neighbour_wire::content::Packer;

    /// Every piece `pack` makes of `bytes`, as the host receives them.
    fn packed(bytes: Vec<u8>) -> Vec<neighbour_wire::content::Piece> {
        let mut messages = Vec::new();
        let mut packer = Packer::new(1, 2, "workspace", |message| messages.push(message));
        pack(&mut packer, ("app", "hash"), bytes);
        packer.finish();
        messages
            .into_iter()
            .flat_map(|message| match message {
                NeighbourMsg::DocumentContentPieces { pieces, .. } => pieces,
                NeighbourMsg::DocumentContentLacks { .. } => Vec::new(),
                other => panic!("a push sent {other:?}"),
            })
            .collect()
    }

    for len in [0, 1, PIECE_BYTES, PIECE_BYTES + 1] {
        let bytes: Vec<u8> = (0..len).map(|at| u8::try_from(at % 251).unwrap()).collect();
        let pieces = packed(bytes.clone());
        let mut expected: Vec<u64> = (0..len).step_by(PIECE_BYTES).map(|at| at as u64).collect();
        if expected.is_empty() {
            expected.push(0);
        }
        let offsets: Vec<u64> = pieces.iter().map(|piece| piece.offset).collect();
        assert_eq!(
            offsets, expected,
            "{len} bytes are pushed from their first byte, a piece every {PIECE_BYTES}"
        );
        let carried: Vec<u8> = pieces
            .iter()
            .flat_map(|piece| piece.bytes.iter().copied())
            .collect();
        assert_eq!(carried, bytes, "the bytes pushed are the bytes read");
        for piece in &pieces {
            assert_eq!(
                piece.total, len as u64,
                "every piece names the whole length"
            );
            assert_eq!(piece.app_id, "app");
            assert_eq!(piece.hash, "hash");
            assert!(
                piece.bytes.len() <= PIECE_BYTES,
                "no piece outgrows a piece"
            );
        }
    }
}
