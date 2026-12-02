//! Content a record names, between two of one person's devices: what one keeps reaches the
//! other when it asks for what the record names.

#![allow(
    clippy::expect_used,
    reason = "test fixtures: a failed step is the assertion"
)]

use std::time::Duration;

use collab_types::store::wire::Command;
use collab_types::store::{Cell, Resource, Value};
use neighbour_wire::NeighbourMsg;
use neighbour_wire::content::Wanted;
use tilo_broker_core::route::CrdtRoute;
use tilo_server_protocol::servers::person_workspace_id;
use tilo_workspace_service::content::{ContentScope, ContentShelf};
use tilo_workspace_service::workspaces::{Asked, fixtures};

use crate::device::two_devices_tests::{TwoDevices, founding_and_desk};

/// An app of the person's whose records keep pictures.
const APP: &str = "so.tilo.records.kept";

/// A put of `kind`'s record `id`, read by `readers`, whose `blob` field holds `stored`: a picture
/// kept in the form a record's bytes are stored in.
fn keeping(kind: &str, id: &str, stored: &str, readers: &str) -> Command {
    let mut fields = std::collections::BTreeMap::new();
    fields.insert("blob".to_owned(), Cell::One(Value::from(stored.to_owned())));
    Command::Put {
        kind: kind.to_owned(),
        id: id.to_owned(),
        resource: Resource {
            readers: readers.to_owned(),
            parent: None,
            order: None,
            fields,
            read: None,
        },
        stamp: tilo_resource_store::Stamp {
            verb: "keep".to_owned(),
            invoker: readers.to_owned(),
            invocation: format!("keep-{id}"),
            moment: tilo_clock::unix_now_ns(),
            ..tilo_resource_store::Stamp::default()
        },
    }
}

/// A picture the laptop keeps, and a record of it in the person's workspace.
struct Kept {
    own: String,
    scope: ContentScope,
    hash: String,
    picture: Vec<u8>,
}

/// The laptop keeps a picture, larger than one answer carries, and a record of it read by
/// `readers`, naming it in the form a record's bytes are stored in.
async fn kept_on_the_laptop(devices: &TwoDevices, readers: &str) -> Kept {
    let own = person_workspace_id(&devices.person);
    let picture: Vec<u8> = (0..300 * 1024_usize)
        .map(|at| u8::try_from(at % 251).expect("below 251"))
        .collect();
    let hash = blake3::hash(&picture).to_hex().to_string();
    let scope = ContentScope {
        workspace: own.clone(),
        app: APP.to_owned(),
    };
    devices
        .first_content
        .shelf
        .keep(&scope, &hash, &picture)
        .expect("the laptop keeps the picture");
    let stored = format!("blake3:{hash}:{}", picture.len());
    let kind = fixtures::declare_naming_kind(devices.first.copies(), APP);
    fixtures::write_store(
        devices.first.copies(),
        &own,
        APP,
        keeping(&kind, "picture", &stored, readers),
    )
    .await
    .expect("the laptop keeps the record");
    Kept {
        own,
        scope,
        hash,
        picture,
    }
}

/// What the laptop answers the desk asking for `kept`'s picture, frame by frame.
fn answered_to_the_desk(devices: &TwoDevices, kept: &Kept) -> Vec<&'static str> {
    let desk = devices.second_cert.device_public_key;
    let asked = NeighbourMsg::DocumentContentWants {
        requester: tilo_peer_state::peer_handle(&desk),
        cluster_id: kept.own.clone(),
        wants: vec![Wanted {
            app_id: APP.to_owned(),
            hash: kept.hash.clone(),
            have: Vec::new(),
        }],
    };
    devices
        .first
        .copies()
        .content_answer(
            &kept.own,
            &desk,
            &postcard::to_stdvec(&asked).expect("an ask encodes"),
        )
        .iter()
        .map(|frame| match NeighbourMsg::decode(frame) {
            Ok(NeighbourMsg::DocumentContentPieces { .. }) => "pieces",
            Ok(NeighbourMsg::DocumentContentLacks { .. }) => "lacks",
            Ok(NeighbourMsg::DocumentContentRefused { .. }) => "refused",
            _ => "something else",
        })
        .collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn bytes_a_record_names_reach_the_persons_other_device_that_asks() {
    let _home = tilo_test_env::TestHome::new().expect("a home");
    let devices = founding_and_desk().await;
    let kept = kept_on_the_laptop(&devices, &hex::encode(devices.person)).await;

    let answered = answered_to_the_desk(&devices, &kept);
    assert!(
        answered.first() == Some(&"pieces"),
        "the laptop answers the desk's ask with the picture, not {answered:?}"
    );

    // The desk asks for what the record names until it is kept there.
    let route = CrdtRoute::app(APP, &kept.own);
    let desk = &devices.second_content;
    let arrived = tilo_test_env::within("the picture reaches the desk", async {
        loop {
            desk.route.want(&route, &kept.hash);
            if let Some(arrived) = desk.shelf.read(&kept.scope, &kept.hash) {
                return arrived;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await;
    assert!(
        arrived == kept.picture,
        "the desk keeps the picture the laptop kept"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn bytes_named_only_by_a_record_kept_on_the_laptop_alone_are_lacking_to_the_desk() {
    let _home = tilo_test_env::TestHome::new().expect("a home");
    let devices = founding_and_desk().await;
    // The person reads the record on the laptop alone: the desk, their other device, does not.
    let person = hex::encode(devices.person);
    let readers = format!("{}{person}", collab_types::DEVICE_READERS);
    let kept = kept_on_the_laptop(&devices, &readers).await;
    let named = |asked| {
        devices
            .first
            .copies()
            .store_naming_content(&kept.own, &person, &kept.hash, asked)
    };
    assert!(
        !named(Asked::Here).await.is_empty(),
        "on the laptop, the record names the picture"
    );
    assert!(
        named(Asked::FromAnotherDevice).await.is_empty(),
        "to a call from another device, an app's read by the picture's address, it names nothing"
    );

    assert_eq!(
        answered_to_the_desk(&devices, &kept),
        ["lacks"],
        "the desk does not read the record, so the laptop keeps none of the picture for it"
    );
}
