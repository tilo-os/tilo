use super::*;
use crate::wake::WakeScope;

tilo_test_env::scenario! {
    fn closed_owners_and_dropped_tickets_settle_once_and_publish_nothing;

    phase native_close_during_fetch_cannot_publish_decoded_output;
    {
        let pumped = crate::background::Pumped::new();
        let scope = Arc::new(Mutex::new(WakeScope::new()));
        let closing = scope.clone();
        let fetch: Fetcher = Arc::new(move |_| {
            closing.lock().unwrap().close();
            Some(crate::png::encode_rgba8(2, 2, &[1, 2, 3, 255].repeat(4)).unwrap())
        });
        let store = {
            let _owner = scope.lock().unwrap().enter();
            let _executor = pumped.background().enter();
            ImageStore::new(&fetch)
        };
        store.get("closed-native");
        assert_eq!(store.pending(), 1);
        assert_eq!(pumped.run_pending(), 1);
        assert_eq!(store.pending(), 0);
        assert!(
            store.get("closed-native").is_none(),
            "closed owner received pixels"
        );
        assert!(
            !store.is_known("closed-native"),
            "closed owner received cache publication"
        );
    }

    phase dropped_ticket_settles_failure_before_retry;
    {
        let (store, mut host) = ImageStore::host_driven();
        let ticket = requested(&store, &mut host, "dropped");
        std::thread::spawn(move || drop(ticket)).join().unwrap();
        assert_eq!(store.pending(), 0);
        assert!(host.retry("dropped"));
        assert!(host.complete(
            "dropped",
            Some(&crate::png::encode_rgba8(1, 1, &[1, 2, 3, 255]).unwrap())
        ));
        assert!(store.get("dropped").is_some());
    }

    phase loader_and_ticket_drop_in_either_order_settle_queued_and_reserved_once;
    {
        for ticket_first in [true, false] {
            let (store, mut host) = ImageStore::host_driven();
            let ticket = requested(&store, &mut host, "reserved");
            store.get("queued");
            store.get("handed-out");
            assert_eq!(host.next_request().as_deref(), Some("queued"));
            assert_eq!(store.pending(), 3);
            if ticket_first {
                drop(ticket);
                drop(host);
            } else {
                drop(host);
                assert_eq!(store.pending(), 0);
                drop(ticket);
            }
            assert_eq!(store.pending(), 0);
            for url in ["reserved", "queued", "handed-out"] {
                assert!(store.is_known(url));
                assert!(store.get(url).is_none());
            }
            store.get("disconnected");
            assert_eq!(store.pending(), 0);
        }
    }

    phase owner_close_rejects_completion_and_drop_publication_but_releases_pending;
    {
        for finish in [0, 1, 2, 3] {
            let mut scope = WakeScope::new();
            let (store, mut host) = {
                let _owner = scope.enter();
                ImageStore::host_driven()
            };
            let ticket = requested(&store, &mut host, "closed");
            scope.close();
            match finish {
                0 => {
                    assert!(!host.complete_decoded(&ticket, Some(pixels(1, 1))));
                }
                1 => {
                    assert!(!host.cancel(&ticket));
                }
                2 => {
                    drop(host);
                }
                _ => {
                    drop(ticket);
                }
            }
            assert_eq!(store.pending(), 0);
            assert!(!store.is_known("closed"));
            assert!(store.get("closed").is_none());
            assert_eq!(store.pending(), 0);
        }
    }

    phase dropping_old_ticket_after_cache_eviction_cannot_settle_same_url_again;
    {
        let (store, mut host) = ImageStore::host_driven();
        let old = requested(&store, &mut host, "evicted");
        assert!(host.complete_decoded(&old, Some(pixels(1, 1))));
        for index in 0..IMAGE_CACHE_ENTRY_LIMIT {
            let url = format!("other-{index}");
            let ticket = requested(&store, &mut host, &url);
            assert!(host.complete_decoded(&ticket, None));
        }
        assert!(!store.is_known("evicted"));
        let new = requested(&store, &mut host, "evicted");
        assert!(!host.complete_decoded(&old, Some(pixels(2, 1))));
        drop(old);
        assert_eq!(store.pending(), 1);
        assert!(host.complete_decoded(&new, Some(pixels(3, 1))));
        assert_eq!(store.get("evicted").unwrap().width, 3);
    }
}

fn pixels(width: u32, height: u32) -> tilo_image_codec::DecodedImage {
    tilo_image_codec::DecodedImage {
        rgba: [12, 23, 34, 255].repeat(width.saturating_mul(height) as usize),
        width,
        height,
    }
}

fn requested(store: &ImageStore, host: &mut HostImageLoader, url: &str) -> ImageCompletionTicket {
    assert!(store.get(url).is_none());
    assert_eq!(host.next_request().as_deref(), Some(url));
    host.reserve(url).expect("admitted request can be reserved")
}

tilo_test_env::scenario! {
    fn decoded_completions_publish_once_to_the_request_that_asked;

    phase decoded_completion_publishes_exact_pixels_once_and_excludes_sync_completion;
    {
        let (store, mut host) = ImageStore::host_driven_with_max_dimension(2048);
        assert!(host.reserve("unknown").is_none());
        let ticket = requested(&store, &mut host, "image");
        assert_eq!(ticket.max_dimension(), 2048);
        assert!(host.reserve("image").is_none());
        assert!(!host.complete("image", None));
        assert_eq!(store.pending(), 1);
        assert!(host.complete_decoded(&ticket, Some(pixels(3, 2))));
        let image = store.get("image").unwrap();
        assert_eq!((image.width, image.height), (3, 2));
        assert_eq!(image.data.data(), &[12, 23, 34, 255].repeat(6));
        assert!(!host.complete_decoded(&ticket, Some(pixels(1, 1))));
        assert!(!host.cancel(&ticket));
        drop(ticket);
        assert_eq!(store.pending(), 0);
        assert_eq!(store.get("image").unwrap().width, 3);
    }

    phase malformed_decoded_pixels_fail_and_allow_retry;
    {
        let (store, mut host) = ImageStore::host_driven_with_max_dimension(2048);
        for decoded in [
            tilo_image_codec::DecodedImage {
                rgba: vec![0; 3],
                width: 1,
                height: 1,
            },
            tilo_image_codec::DecodedImage {
                rgba: vec![0; 5],
                width: 1,
                height: 1,
            },
            tilo_image_codec::DecodedImage {
                rgba: vec![],
                width: 0,
                height: 1,
            },
            tilo_image_codec::DecodedImage {
                rgba: vec![],
                width: 1,
                height: 0,
            },
            pixels(2049, 1),
            tilo_image_codec::DecodedImage {
                rgba: vec![],
                width: u32::MAX,
                height: u32::MAX,
            },
        ] {
            let ticket = if store.is_known("image") {
                assert!(host.retry("image"));
                host.reserve("image").unwrap()
            } else {
                requested(&store, &mut host, "image")
            };
            assert!(host.complete_decoded(&ticket, Some(decoded)));
            assert_eq!(store.pending(), 0);
            assert!(!host.loaded("image"));
            assert!(store.get("image").is_none());
        }
    }

    phase foreign_completion_and_cancel_leave_both_requests_untouched;
    {
        let (first, mut a) = ImageStore::host_driven();
        let (second, mut b) = ImageStore::host_driven();
        let ticket_a = requested(&first, &mut a, "same-url");
        let ticket_b = requested(&second, &mut b, "same-url");
        assert!(!b.complete_decoded(&ticket_a, Some(pixels(1, 1))));
        assert!(!b.cancel(&ticket_a));
        assert_eq!(first.pending(), 1);
        assert_eq!(second.pending(), 1);
        assert!(a.complete_decoded(&ticket_a, Some(pixels(2, 1))));
        assert!(b.complete_decoded(&ticket_b, Some(pixels(3, 1))));
        assert_eq!(first.get("same-url").unwrap().width, 2);
        assert_eq!(second.get("same-url").unwrap().width, 3);
    }

    phase canceled_generation_cannot_settle_a_retry_or_cancel_its_pending_ownership;
    {
        let (store, mut host) = ImageStore::host_driven();
        let old = requested(&store, &mut host, "retry");
        assert!(host.cancel(&old));
        assert!(!host.cancel(&old));
        assert_eq!(store.pending(), 0);
        assert!(host.retry("retry"));
        let new = host.reserve("retry").unwrap();
        assert!(!host.complete_decoded(&old, Some(pixels(1, 1))));
        assert!(!host.cancel(&old));
        drop(old);
        assert_eq!(store.pending(), 1);
        assert!(host.complete_decoded(&new, Some(pixels(4, 1))));
        assert_eq!(store.get("retry").unwrap().width, 4);
        assert_eq!(store.pending(), 0);
    }
}

/// A window's host serves every image store the window builds while its scope is entered, also one it
/// builds long after it was constructed (a view part built once its workspace arrived): that store's
/// pictures load through the host, and show.
#[test]
fn a_store_a_served_window_builds_later_loads_through_its_host() {
    let mut window = WakeScope::new();
    let loaders: std::rc::Rc<std::cell::RefCell<Vec<HostImageLoader>>> = std::rc::Rc::default();
    let destination = std::rc::Rc::clone(&loaders);
    ImageStore::serve_window(
        &window.handle(),
        std::rc::Rc::new(move |max_dimension, _: &ServedWindow| {
            let (store, loader) = ImageStore::host_driven_with_max_dimension(max_dimension);
            destination.borrow_mut().push(loader);
            store
        }),
    );
    let unused: Fetcher = Arc::new(|_| panic!("a served window's store never fetches itself"));
    let store = {
        let _entry = window.enter();
        ImageStore::new(&unused)
    };
    assert_eq!(loaders.borrow().len(), 1, "the host serves the later store");
    let red = tilo_image_codec::DecodedImage {
        rgba: [220, 60, 60, 255].repeat(64),
        width: 8,
        height: 8,
    };
    let url = "tilo-blob://dot";
    let ticket = {
        let mut loaders = loaders.borrow_mut();
        let host = loaders.first_mut().expect("served");
        let ticket = requested(&store, host, url);
        assert!(host.complete_decoded(&ticket, Some(red)));
        ticket
    };
    drop(ticket);
    let picture = store.get(url).expect("the picture shows");
    assert_eq!((picture.width, picture.height), (8, 8));

    let pumped = crate::background::Pumped::new();
    {
        let _executor = pumped.background().enter();
        drop(ImageStore::new(&unused));
    }
    assert_eq!(loaders.borrow().len(), 1);

    window.close();
    let other = WakeScope::new();
    {
        let _entry = other.enter();
        let _executor = pumped.background().enter();
        drop(ImageStore::new(&unused));
    }
    assert_eq!(loaders.borrow().len(), 1);
    assert!(
        HOST_FACTORIES.with_borrow(Vec::is_empty),
        "closed windows are let go"
    );
}

#[test]
fn native_windows_share_capacity_but_never_answers() {
    fn window(scope: &WakeScope, loader: &Arc<NativeLoader>, red: u8) -> ImageStore {
        let bytes = crate::png::encode_rgba8(2, 2, &[red, 0, 0, 255].repeat(4)).unwrap();
        let fetch: Fetcher = Arc::new(move |url| (url != "missing").then(|| bytes.clone()));
        let _entered = scope.enter();
        ImageStore::native(&fetch, IMAGE_MAX_DIMENSION, Arc::clone(loader))
    }

    let pumped = crate::background::Pumped::new();
    let _executor = pumped.background().enter();
    // Two 2x2 RGBA images fit together. A third has to displace the oldest
    // picture, even when it belongs to a different window.
    let pool = NativeLoader::new(1, 32);
    let mut first = WakeScope::new();
    let second = WakeScope::new();
    let a = window(&first, &pool, 20);
    pool.slots.lock().unwrap().next_owner = u64::MAX;
    let b = window(&second, &pool, 90);
    assert!(a.get("page").is_none());
    assert_eq!(pumped.run_pending(), 1);
    assert!(first.is_pending());
    assert!(!second.is_pending());
    // Wrapping the owner counter must neither lend nor evict the first page.
    {
        let third = WakeScope::new();
        let c = window(&third, &pool, 50);
        assert!(c.loaded("page").is_none());
    }
    assert!(a.loaded("page").is_some());
    assert!(b.loaded("page").is_none());
    assert!(b.get("page").is_none());
    assert_eq!(pumped.run_pending(), 1);
    assert_eq!(b.get("page").unwrap().data.data().first(), Some(&90));
    assert_eq!(a.get("page").unwrap().data.data().first(), Some(&20));
    assert_eq!(cache_bytes(&pool.slots.lock().unwrap()), 32);
    assert!(a.get("other").is_none());
    assert_eq!(pumped.run_pending(), 1);
    assert!(b.loaded("page").is_none());
    assert!(a.loaded("page").is_some() && a.loaded("other").is_some());
    assert_eq!(cache_bytes(&pool.slots.lock().unwrap()), 32);
    assert!(b.get("missing").is_none());
    assert_eq!(pumped.run_pending(), 1);
    assert!(b.failed("missing") && !a.failed("missing"));
    assert!(!a.forget_failed());
    assert!(b.failed("missing"));

    first.close();
    assert!(a.loaded("page").is_none());
    drop(a);
    assert_eq!(cache_bytes(&pool.slots.lock().unwrap()), 0);
    assert!(b.failed("missing"));
    drop(b);
    assert!(pool.slots.lock().unwrap().stores.is_empty());
}

#[test]
fn closed_picture_loads_make_room_for_another_window() {
    let pumped = crate::background::Pumped::new();
    let _executor = pumped.background().enter();
    let mut closing = WakeScope::new();
    let remaining = WakeScope::new();
    let fetches = Arc::new(AtomicUsize::new(0));
    let count = fetches.clone();
    let fetch: Fetcher = Arc::new(move |_| {
        count.fetch_add(1, Ordering::SeqCst);
        None
    });
    let old = {
        let _scope = closing.enter();
        ImageStore::window_pictures(&fetch, IMAGE_MAX_DIMENSION)
    };
    let other = {
        let _scope = remaining.enter();
        ImageStore::window_pictures(&fetch, IMAGE_MAX_DIMENSION)
    };
    assert!(Arc::ptr_eq(&old.shared.slots, &other.shared.slots));
    let admitted = DEFAULT_IMAGE_WORKERS + IMAGE_JOB_QUEUE_LIMIT;
    for index in 0..admitted {
        assert!(old.get(&index.to_string()).is_none());
    }
    {
        let _scope = remaining.enter();
        assert!(other.get("0").is_none());
        assert!(!other.is_known("0"));
    }
    assert_eq!(old.pending(), admitted);
    assert!(other.is_idle());
    assert!(!remaining.is_pending());
    closing.close();
    pumped.run_pending();
    assert!(old.is_idle() && !old.is_known("0"));
    assert_eq!(fetches.load(Ordering::SeqCst), 0);
    assert!(remaining.is_pending());
    drop(old);
    // A new window can request the very same address. Cache failures count
    // against the same entry budget as images in its still-open neighbour.
    let next = WakeScope::new();
    let fresh = {
        let _scope = next.enter();
        ImageStore::window_pictures(&fetch, IMAGE_MAX_DIMENSION)
    };
    for index in 0..=IMAGE_CACHE_ENTRY_LIMIT {
        let window = if index % 2 == 0 { &other } else { &fresh };
        assert!(window.get(&index.to_string()).is_none());
        assert_eq!(pumped.run_pending(), 1);
    }
    assert_eq!(fetches.load(Ordering::SeqCst), IMAGE_CACHE_ENTRY_LIMIT + 1);
    assert_eq!(
        other.shared.slots.lock().unwrap().len(),
        IMAGE_CACHE_ENTRY_LIMIT
    );
    assert!(!other.is_known("0"));
    assert!(fresh.failed("1") && !other.is_known("1"));
    assert!(other.is_idle() && fresh.is_idle());
    assert_eq!(pumped.run_pending(), 0);
}
