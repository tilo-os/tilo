//! Record content between two hosts joined by an in-process route.

use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};

use super::fixtures::*;
use super::*;
use neighbour_wire::NeighbourMsg;
use neighbour_wire::peer_handle;

/// A device serving a workspace, as a member reaches it, as the runtime
/// does: it answers the member's asks with the shared
/// [`neighbour_wire::content::answer`], one window of what the device lacks
/// at a time, from a store that may fill after a first ask.
struct ServingPeers {
    /// What the serving device keeps.
    shelf: Arc<Shelf>,
    /// The serving device, which answers.
    serving: [u8; 32],
    /// The device that asks, as its own requests name it.
    asker: [u8; 32],
    /// The device a misaddressed ask names instead, for a test of the
    /// refusal; the asker itself when `None`.
    named: Option<[u8; 32]>,
    /// The device's content service, where the answers go.
    content: Mutex<Option<std::sync::Weak<RouteContent>>>,
    /// How many asks this device was sent: a transfer of more than one answer is asked on for
    /// its next window.
    asks: std::sync::atomic::AtomicUsize,
}

impl ContentPeers for ServingPeers {
    fn want(&self, route: &CrdtRoute, hash: &str, have: &[Span]) {
        self.asks.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let request = postcard::to_allocvec(&NeighbourMsg::DocumentContentWants {
            requester: peer_handle(&self.named.unwrap_or(self.asker)),
            cluster_id: route.cluster_id.clone(),
            wants: vec![neighbour_wire::content::Wanted {
                app_id: route.app_id.clone(),
                hash: hash.to_owned(),
                have: have.to_vec(),
            }],
        })
        .unwrap();
        let scope = ContentScope::of(route);
        let frames =
            neighbour_wire::content::answer(&self.serving, &self.asker, &request, |_, _, hash| {
                self.shelf.read(&scope, hash)
            });
        let Some(content) = self
            .content
            .lock()
            .unwrap()
            .as_ref()
            .and_then(std::sync::Weak::upgrade)
        else {
            return;
        };
        for frame in frames {
            match postcard::from_bytes::<NeighbourMsg>(&frame) {
                Ok(NeighbourMsg::DocumentContentPieces { pieces, .. }) => {
                    for piece in pieces {
                        content.peer_piece(
                            &CrdtRoute::app(piece.app_id, route.cluster_id.clone()),
                            &ContentPiece {
                                hash: piece.hash,
                                total: piece.total,
                                offset: piece.offset,
                                bytes: piece.bytes.into(),
                            },
                        );
                    }
                }
                Ok(NeighbourMsg::DocumentContentLacks { hash, .. }) => {
                    content.peer_lacks(route, peer_handle(&self.serving), &hash);
                }
                Ok(NeighbourMsg::DocumentContentRefused { hash, .. }) => {
                    content.peer_refused(route, peer_handle(&self.serving), &hash);
                }
                _ => {}
            }
        }
    }

    fn answer(&self, _route: &CrdtRoute, _peer: ContentPeer, _piece: ContentPiece) {}

    fn lacks(&self, _route: &CrdtRoute, _peer: ContentPeer, _hash: &str) {}

    fn sources(&self, _route: &CrdtRoute) -> ContentSources {
        ContentSources {
            peers: BTreeSet::new(),
            hosts: [peer_handle(&self.serving)].into_iter().collect(),
        }
    }
}

/// A device whose content the workspace's serving device answers, and that
/// device's store: the bytes reach it when content is kept there, as a
/// member's content reaches the device serving the workspace.
fn served() -> (Arc<RouteContent>, Arc<ServingPeers>) {
    served_naming(None)
}

/// [`served`] whose asks name `named` instead of the device that sends them.
fn served_naming(named: Option<[u8; 32]>) -> (Arc<RouteContent>, Arc<ServingPeers>) {
    let peers = Arc::new(ServingPeers {
        shelf: Arc::new(Shelf::default()),
        serving: [9; 32],
        asker: [8; 32],
        named,
        content: Mutex::default(),
        asks: std::sync::atomic::AtomicUsize::new(0),
    });
    let answering: Arc<dyn ContentPeers> = peers.clone();
    let content = RouteContent::new(Arc::new(Shelf::default()), answering);
    *peers.content.lock().unwrap() = Some(Arc::downgrade(&content));
    (content, peers)
}

/// The next content that arrived on `news`, past where wants stand.
fn arrival(news: &mut mpsc::UnboundedReceiver<ContentNews>) -> Option<ContentNews> {
    while let Ok(next) = news.try_recv() {
        if next.state == ContentState::Resolved {
            return Some(next);
        }
    }
    None
}

/// Where wants stood, as `news` told, in order.
fn states(news: &mut mpsc::UnboundedReceiver<ContentNews>) -> Vec<ContentState> {
    std::iter::from_fn(|| news.try_recv().ok())
        .map(|news| news.state)
        .collect()
}

fn route() -> CrdtRoute {
    CrdtRoute::record("so.tilo.slides", "workspace-1", "deck-1")
}

fn picture(len: usize) -> Vec<u8> {
    (0..len)
        .map(|index| u8::try_from(index % 251).unwrap())
        .collect()
}

tilo_test_env::scenario! {
    fn content_reaches_only_a_host_that_may_read_its_record_in_verified_pieces;

    phase content_one_host_was_offered_reaches_the_other_in_verified_pieces;
    {
        let (a, b, wire_b) = pair(true);
        let bytes = picture(PIECE_BYTES * 2 + 17);
        let hash = hash_bytes(&bytes);
        a.offer(&route(), &hash, &bytes).unwrap();

        let mut arrivals = b.subscribe(&route());
        b.want(&route(), &hash);
        let arrived = arrival(&mut arrivals).expect("the content arrived");
        assert_eq!(arrived.hash, hash);
        assert_eq!(arrived.bytes, bytes);
        assert_eq!(
            b.shelf.read(&ContentScope::of(&route()), &hash),
            Some(bytes),
            "and is kept under the record's scope"
        );
        assert_eq!(
            wire_b.sent.lock().unwrap().as_slice(),
            [format!("want {hash}")]
        );

        // Kept now: asking again answers from this device.
        b.want(&route(), &hash);
        assert!(arrival(&mut arrivals).is_some());
        assert_eq!(
            wire_b.sent.lock().unwrap().len(),
            1,
            "nothing more was asked"
        );
    }

    phase a_device_that_may_not_read_the_record_gets_nothing;
    {
        let (a, b, _) = pair(false);
        let bytes = picture(100);
        let hash = hash_bytes(&bytes);
        a.offer(&route(), &hash, &bytes).unwrap();
        let mut arrivals = b.subscribe(&route());
        b.want(&route(), &hash);
        assert!(arrival(&mut arrivals).is_none());
    }

    phase content_of_another_record_scope_is_not_served;
    {
        let (a, b, _) = pair(true);
        let bytes = picture(100);
        let hash = hash_bytes(&bytes);
        a.offer(
            &CrdtRoute::record("so.tilo.slides", "another-workspace", "deck-1"),
            &hash,
            &bytes,
        )
        .unwrap();
        let mut arrivals = b.subscribe(&route());
        b.want(&route(), &hash);
        assert_eq!(
            states(&mut arrivals),
            [ContentState::Pending, ContentState::Unavailable],
            "holding the hash elsewhere does not make it this record's"
        );
    }

    phase bytes_that_are_not_the_content_are_refused;
    {
        let (a, b, _) = pair(true);
        let bytes = picture(100);
        let hash = hash_bytes(&bytes);
        assert!(a.offer(&route(), &hash, b"other bytes").is_err());
        let mut arrivals = b.subscribe(&route());
        b.want(&route(), &hash);
        // A forged answer for content asked for is dropped.
        b.peer_piece(
            &route(),
            &ContentPiece {
                hash: hash.clone(),
                total: 3,
                offset: 0,
                bytes: b"bad".to_vec().into(),
            },
        );
        assert!(arrival(&mut arrivals).is_none());
        assert_eq!(b.shelf.read(&ContentScope::of(&route()), &hash), None);
    }

    phase pieces_nobody_asked_for_are_dropped;
    {
        let (_, b, _) = pair(true);
        let bytes = picture(10);
        let hash = hash_bytes(&bytes);
        let mut arrivals = b.subscribe(&route());
        b.peer_piece(
            &route(),
            &ContentPiece {
                hash: hash.clone(),
                total: 10,
                offset: 0,
                bytes: bytes.into(),
            },
        );
        assert!(arrival(&mut arrivals).is_none());
        assert_eq!(b.shelf.read(&ContentScope::of(&route()), &hash), None);
    }

    phase a_person_record_s_content_lives_in_the_person_s_workspace;
    // A person record's content follows the record into the person's workspace,
    // whichever workspace the window that stored it shows: a record of the window's
    // workspace does not reach it.
    {
        let (a, b, _) = pair(true);
        let person = CrdtRoute::record("so.tilo.tube", "personal-cluster", "history");
        let window = CrdtRoute::record("so.tilo.tube", "workspace-1", "");
        let poster = picture(PIECE_BYTES + 3);
        let hash = hash_bytes(&poster);
        a.offer(&person, &hash, &poster).unwrap();

        let mut in_window = b.subscribe(&window);
        b.want(&window, &hash);
        assert!(
            arrival(&mut in_window).is_none(),
            "the window's workspace keeps none of it"
        );

        let mut in_person = b.subscribe(&person);
        b.want(&person, &hash);
        assert_eq!(arrival(&mut in_person).unwrap().bytes, poster);
    }
}

tilo_test_env::scenario! {
    fn a_want_follows_the_devices_that_could_answer_it;

    phase a_want_waits_for_its_holder_and_is_fetched_when_it_connects;
    // A want follows the devices that could answer it, never a timer: it
    // waits while none is connected, is fetched the moment one connects, and
    // is unavailable once every connected one said it keeps none.
    {
        let pair = hosts(false, true);
        let bytes = picture(PIECE_BYTES + 9);
        let hash = hash_bytes(&bytes);
        pair.a.offer(&route(), &hash, &bytes).unwrap();
        let mut news = pair.b.subscribe(&route());

        pair.b.want(&route(), &hash);
        assert_eq!(
            states(&mut news),
            [ContentState::Waiting],
            "its holder is offline"
        );

        pair.connect(true);
        let told: Vec<ContentNews> = std::iter::from_fn(|| news.try_recv().ok()).collect();
        assert_eq!(
            told.iter().map(|news| news.state).collect::<Vec<_>>(),
            [ContentState::Pending, ContentState::Resolved],
            "fetched from the holder as it connects, then here"
        );
        assert_eq!(told[1].bytes, bytes);
    }

    phase a_want_nobody_connected_keeps_is_unavailable_until_one_that_might_connects;
    {
        let pair = hosts(true, true);
        let hash = hash_bytes(b"kept nowhere");
        let mut news = pair.b.subscribe(&route());

        pair.b.want(&route(), &hash);
        assert_eq!(
            states(&mut news),
            [ContentState::Pending, ContentState::Unavailable],
            "the one connected device said it keeps none"
        );

        pair.connect(false);
        assert_eq!(
            states(&mut news),
            [ContentState::Waiting],
            "what a device that left said no longer counts"
        );

        // The device came back with the content: asked again, it hands it over.
        pair.a.offer(&route(), &hash, b"kept nowhere").unwrap();
        pair.connect(true);
        assert_eq!(
            states(&mut news),
            [ContentState::Pending, ContentState::Resolved]
        );
    }

    phase content_a_device_lacked_when_asked_follows_once_it_keeps_it;
    // A record names content before the device that wrote it keeps the bytes
    // where peers are served from. A peer that asked in between hears that the
    // device lacks it, and asks no more while no device connects: the device
    // hands the content over once it keeps it.
    {
        let (a, b, _) = pair(true);
        let bytes = picture(PIECE_BYTES + 5);
        let hash = hash_bytes(&bytes);
        let mut arrivals = b.subscribe(&route());
        b.want(&route(), &hash);
        assert_eq!(
            states(&mut arrivals),
            [ContentState::Pending, ContentState::Unavailable]
        );

        a.offer(&route(), &hash, &bytes).unwrap();
        let arrived = arrival(&mut arrivals).expect("the content followed");
        assert_eq!(arrived.bytes, bytes);
        assert_eq!(
            b.shelf.read(&ContentScope::of(&route()), &hash),
            Some(bytes)
        );
    }

    phase content_is_not_owed_to_a_device_that_may_not_read;
    // What a device lacked is owed only to peers that may read the record.
    {
        let (a, b, _) = pair(false);
        let bytes = picture(100);
        let hash = hash_bytes(&bytes);
        let mut arrivals = b.subscribe(&route());
        b.want(&route(), &hash);
        a.offer(&route(), &hash, &bytes).unwrap();
        assert!(arrival(&mut arrivals).is_none());
    }

    phase content_a_peer_may_no_longer_read_is_not_handed_over;
    // A peer that asked while the device kept none of the content, and lost
    // the record in the meantime, is not handed the bytes: the peer that may
    // still read it is.
    {
        let fan = fan();
        let bytes = picture(PIECE_BYTES + 5);
        let hash = hash_bytes(&bytes);
        let mut to_b = fan.b.subscribe(&route());
        let mut to_c = fan.c.subscribe(&route());
        fan.b.want(&route(), &hash);
        fan.c.want(&route(), &hash);
        assert_eq!(
            states(&mut to_b),
            [ContentState::Pending, ContentState::Unavailable],
            "the device that keeps none of it said so"
        );
        assert_eq!(
            states(&mut to_c),
            [ContentState::Pending, ContentState::Unavailable]
        );
        fan.wire_a.sent.lock().unwrap().clear();

        // B loses the record while it waits; C keeps it.
        fan.a_serves_b.store(false, Ordering::Release);
        fan.a.offer(&route(), &hash, &bytes).unwrap();

        assert!(
            arrival(&mut to_b).is_none(),
            "the device that may no longer read the record gets nothing"
        );
        assert_eq!(
            fan.b.shelf.read(&ContentScope::of(&route()), &hash),
            None,
            "and keeps none of it"
        );
        assert_eq!(
            arrival(&mut to_c)
                .expect("the device that may still read it gets it")
                .bytes,
            bytes
        );
        assert!(
            fan.wire_a
                .sent
                .lock()
                .unwrap()
                .iter()
                .all(|sent| sent.ends_with("to 3")),
            "the bytes went to the device that may still read them"
        );
    }
}

/// A route with a device that could answer and has not: a want on it stays fetching, and a
/// device moving asks it again only if it is not being answered.
#[derive(Default)]
struct Unanswered(Mutex<Vec<String>>);

impl ContentPeers for Unanswered {
    fn want(&self, _route: &CrdtRoute, hash: &str, _have: &[Span]) {
        self.0.lock().unwrap().push(hash.to_owned());
    }

    fn answer(&self, _route: &CrdtRoute, _peer: ContentPeer, _piece: ContentPiece) {}

    fn lacks(&self, _route: &CrdtRoute, _peer: ContentPeer, _hash: &str) {}

    fn sources(&self, _route: &CrdtRoute) -> ContentSources {
        ContentSources {
            peers: BTreeSet::new(),
            hosts: [peer_handle(&[9; 32])].into_iter().collect(),
        }
    }
}

tilo_test_env::scenario! {
    fn a_want_still_being_answered_is_left_alone;

    phase a_device_moving_does_not_ask_again_for_content_on_its_way;
    // A want whose answer is still on its way — a device that could hand it over has not said
    // it keeps none — is not asked again when a device moves: a second ask would bring a second
    // copy of what the first carries.
    {
        let peers = Arc::new(Unanswered::default());
        let content = RouteContent::new(Arc::new(Shelf::default()), peers.clone());
        let hash = hash_bytes(&picture(PIECE_BYTES + 3));
        content.want(&route(), &hash);
        assert_eq!(peers.0.lock().unwrap().len(), 1, "the want is asked once");
        let scope = ContentScope::of(&route());
        assert_eq!(
            content
                .wants
                .lock()
                .unwrap()
                .open
                .get(&(scope, hash))
                .map(|want| want.state),
            Some(ContentState::Pending),
            "the device that could hand it over has not said it keeps none"
        );
        content.ask_unheld(&route());
        assert_eq!(
            peers.0.lock().unwrap().len(),
            1,
            "a want on its way is not asked again"
        );
    }

    phase a_read_that_ends_forgets_only_the_want_it_made;
    // A read that ends forgets the want it made: one made since another read asked — the one
    // before was let go — is another's, and stays.
    {
        let (content, _serving) = served();
        let hash = hash_bytes(&picture(PIECE_BYTES + 5));
        let order = content.want(&route(), &hash).expect("a want is made");
        assert!(content.waits_for_holder(&route()));
        content.forget(&route(), &hash, order - 1);
        assert!(
            content.waits_for_holder(&route()),
            "a word about another want leaves this one waiting"
        );
        content.forget(&route(), &hash, order);
        assert!(
            !content.waits_for_holder(&route()),
            "the want its reader made goes with the read"
        );
    }
}

tilo_test_env::scenario! {
    fn the_word_that_files_wait_for_someone_follows_the_content;

    phase the_word_that_files_wait_is_withdrawn_as_soon_as_they_land;
    // A folder says a file waits for a device that holds it, and stops saying it the moment
    // the content lands: the wake is the change of that word, both ways, so a folder never
    // keeps saying a file waits after it is here.
    {
        let (content, serving) = served();
        let bytes = picture(PIECE_BYTES + 3);
        let hash = hash_bytes(&bytes);
        let scope = ContentScope::of(&route());
        let mut waiting = content.waiting.subscribe();
        let _ = waiting.borrow_and_update();
        content.want(&route(), &hash);
        assert_eq!(
            waiting.has_changed().ok(),
            Some(true),
            "the folder is told a file waits for a device that holds it"
        );
        assert!(
            waiting.borrow_and_update().contains(&scope),
            "the scope is named"
        );
        assert!(content.waits_for_holder(&route()));

        serving
            .shelf
            .keep(&scope, &hash, &bytes)
            .unwrap();
        content.ask_unheld(&route());
        assert_eq!(
            waiting.has_changed().ok(),
            Some(true),
            "the folder is told it stopped waiting when the content landed"
        );
        assert!(
            !waiting.borrow_and_update().contains(&scope),
            "the scope is gone once the file is here"
        );
        assert!(!content.waits_for_holder(&route()));
    }

}

tilo_test_env::scenario! {
    fn a_want_answered_with_nothing_is_asked_again_until_the_content_arrives;

    phase a_holder_that_keeps_the_bytes_after_saying_it_lacks_is_asked_again;
    // The device serving a workspace answered once that it kept none of the
    // content — the writer had published its document and not yet the bytes.
    // Content that reaches that device later is the asker's when the holder's
    // move asks again, with nothing on a clock deciding it.
    {
        let (content, serving) = served();
        let bytes = picture(PIECE_BYTES + 17);
        let hash = hash_bytes(&bytes);
        let mut news = content.subscribe(&route());
        content.want(&route(), &hash);
        assert_eq!(
            states(&mut news),
            [ContentState::Pending, ContentState::Waiting],
            "the serving device keeps none of it yet"
        );

        // The bytes reach the serving device after the first ask: a holder moved, and the
        // folder asks again on that word.
        serving.shelf
            .keep(&ContentScope::of(&route()), &hash, &bytes)
            .unwrap();
        content.ask_unheld(&route());
        let arrived = arrival(&mut news).expect("the device asked again and got it");
        assert_eq!(arrived.bytes, bytes);
        assert_eq!(
            content.shelf.read(&ContentScope::of(&route()), &hash),
            Some(bytes),
            "and keeps it under the document's scope"
        );
    }

    phase content_larger_than_one_answer_arrives_whole_in_windows;
    // An answer carries at most a window of the pieces an asker lacks; the
    // window that arrives is what asks for the next, so a large content is
    // whole with no clock of its own deciding a piece was lost.
    {
        let (content, serving) = served();
        let bytes = picture(PIECE_BYTES * (PIECES_PER_ANSWER + 3));
        let hash = hash_bytes(&bytes);
        serving
            .shelf
            .keep(&ContentScope::of(&route()), &hash, &bytes)
            .unwrap();
        let mut news = content.subscribe(&route());
        content.want(&route(), &hash);
        let arrived = arrival(&mut news).expect("the window that arrived asked for the next");
        assert_eq!(arrived.bytes, bytes, "every piece arrived once");
        assert!(
            serving.asks.load(std::sync::atomic::Ordering::SeqCst) > 1,
            "the content crossed in windows, each answer asking for the next"
        );
    }

    phase a_misaddressed_ask_is_refused_to_the_device_that_asked;
    // An ask that names another device than the one that sent it can never
    // be answered as addressed: the serving device refuses it to the sender,
    // which counts that device out instead of waiting on an answer for ever.
    {
        let (content, serving) = served_naming(Some([7; 32]));
        let bytes = picture(PIECE_BYTES + 5);
        let hash = hash_bytes(&bytes);
        serving
            .shelf
            .keep(&ContentScope::of(&route()), &hash, &bytes)
            .unwrap();

        // What the serving device answers such an ask, word for word.
        let request = postcard::to_allocvec(&NeighbourMsg::DocumentContentWants {
            requester: peer_handle(&[7; 32]),
            cluster_id: route().cluster_id,
            wants: vec![neighbour_wire::content::Wanted {
                app_id: route().app_id,
                hash: hash.clone(),
                have: Vec::new(),
            }],
        })
        .unwrap();
        let frames = neighbour_wire::content::answer(&serving.serving, &serving.asker, &request, |_, _, _| {
            Some(bytes.clone())
        });
        let [frame] = frames.as_slice() else {
            panic!("one refusal answers a misaddressed ask");
        };
        let NeighbourMsg::DocumentContentRefused {
            responder,
            requester,
            hash: refused,
            ..
        } = postcard::from_bytes(frame).unwrap()
        else {
            panic!("the answer is a refusal, not content or silence");
        };
        assert_eq!(
            (responder, requester),
            (peer_handle(&serving.serving), peer_handle(&serving.asker)),
            "the refusal is addressed to the device that sent the ask"
        );
        assert_eq!(refused, hash);

        let mut news = content.subscribe(&route());
        content.want(&route(), &hash);
        assert_eq!(
            states(&mut news),
            [ContentState::Pending, ContentState::Waiting],
            "the device acted on the refusal instead of waiting on the serving device"
        );
    }
}
