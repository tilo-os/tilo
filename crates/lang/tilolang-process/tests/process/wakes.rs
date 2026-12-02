//! The host's loop: what ends a wait, and what leaves an idle host asleep.

use super::*;

/// How many of `rounds` waits of the host's loop would end at once, nothing written to its wake:
/// each a wait that asks whether anything has something for the host, without waiting.
fn wakeups(host: &TilolangProcess, rounds: usize) -> usize {
    let wake = tilolang_process::wait::Wake::new().unwrap();
    (0..rounds)
        .filter(|_| {
            tilolang_process::wait::wait(None, &wake, None, host, 0)
                .unwrap()
                .any()
        })
        .count()
}

/// How long a host with nothing to do is watched: past the longest timer that used to wake it, so
/// a poll cannot hide just past the window's end.
const REST: std::time::Duration = std::time::Duration::from_millis(2500);

/// Whether the host's wake was written since this was last asked: work off the frame has
/// something for its loop.
fn woken() -> bool {
    WOKEN.swap(false, std::sync::atomic::Ordering::SeqCst)
}

/// Run the host's loop with nothing done to it for [`REST`]: wait as long as it says it may, and
/// count what woke it — the work off the frame writing its wake, a descriptor with something for
/// it, or a timer it asked for coming due. At rest every one of those is a wake nobody asked for.
fn wakes_at_rest(host: &mut TilolangProcess, window: &mut Window) -> usize {
    let wake = tilolang_process::wait::Wake::new().unwrap();
    let began = std::time::Instant::now();
    let mut wakes: usize = 0;
    loop {
        // Work off the frame may have been ready before the loop waited again.
        if woken() {
            wakes = wakes.saturating_add(1);
            host.turn();
            window.take();
            continue;
        }
        let Some(left) = REST.checked_sub(began.elapsed()) else {
            return wakes;
        };
        let timeout = host.wakes_in().map_or(left, |wait| wait.min(left));
        let millis = i32::try_from(timeout.as_millis()).unwrap_or(i32::MAX);
        let ready = tilolang_process::wait::wait(None, &wake, None, host, millis).unwrap();
        let due = host.wakes_in().is_some_and(|wait| wait.is_zero());
        if !ready.any() && !due && !woken() {
            continue;
        }
        wakes = wakes.saturating_add(1);
        if ready.wake {
            wake.consume().unwrap();
        }
        host.turn();
        window.take();
    }
}

tilo_test_env::scenario! {
    fn the_hosts_loop_wakes_once_per_writing_and_sleeps_while_idle;

    phase the_hosts_wake_ends_one_wait_per_writing_once_consumed;
    {
        let (mut host, mut window, _sent, _inbox, _route) = running("ada");
        settle(&mut host, &mut window);
        let wake = tilolang_process::wait::Wake::new().unwrap();
        let waker = wake.waker();
        let woken = |wake: &tilolang_process::wait::Wake| {
            (0..100)
                .filter(|_| {
                    tilolang_process::wait::wait(None, wake, None, &host, 0)
                        .unwrap()
                        .wake
                })
                .count()
        };
        assert_eq!(woken(&wake), 0, "an unwritten wake ended a wait");
        for _ in 0..1000 {
            waker();
        }
        assert!(woken(&wake) > 0, "a written wake did not end the wait");
        wake.consume().unwrap();
        assert_eq!(woken(&wake), 0, "the consumed wake still ended waits");
    }

    phase an_idle_hosts_loop_does_not_wake_until_a_window_has_something;
    {
        let (mut host, mut window, _sent, _inbox, _route) = running("ada");
        settle(&mut host, &mut window);
        assert_eq!(
            wakes_at_rest(&mut host, &mut window),
            0,
            "an idle running instance woke its host over a window"
        );

        // A second instance whose workspace has not answered its join, its window sending before
        // the instance runs: what it sent waits for the instance, and the loop sleeps meanwhile.
        let answer = Rc::new(std::cell::Cell::new(false));
        let route = RouteSpec::app(APP, uuid::Uuid::new_v4());
        let mut manager =
            CollaborationManager::with_peer_transport(SlowBroker::new(route.clone(), Rc::clone(&answer)));
        assert!(manager.send(CollabRequest::Hello {
            app_id: route.app_id.clone(),
            cluster_id: route.cluster_id,
            record: None,
            resource_type: None,
            handle: Some("grace".to_owned()),
        }));
        let (ours, theirs) = Channel::pair().unwrap();
        host.open(
            Spec::new(APP, route.cluster_id.to_string(), 2, "grace"),
            Arc::new(counter()),
            manager,
            ours,
        );
        let mut second = Window::over(ChannelTransport::new(theirs).unwrap());
        second.send(&[ToApp::Fire {
            level: Level::Root,
            key: "early".to_owned(),
            event: "pressed before it opened".to_owned(),
            value: None,
            gesture: None,
        }]);
        host.turn();
        assert_eq!(host.opening(), 1);
        assert_eq!(
            wakeups(&host, 100),
            0,
            "what an opening instance's window sent woke its host before the instance could read it"
        );

        // What a running window sends wakes the loop, and its frame takes it.
        let (key, event) = window.increment();
        window.send(&[ToApp::Fire {
            level: Level::Root,
            key,
            event,
            value: None,
            gesture: None,
        }]);
        assert_eq!(
            wakeups(&host, 1),
            1,
            "a press in a running window did not wake its host"
        );
        host.turn();
        window.take();
        assert_eq!(
            wakes_at_rest(&mut host, &mut window),
            0,
            "the frame left the press unread, and nothing else woke the host over a window"
        );

        // An opening instance's window closing wakes the loop, which ends that opening.
        drop(second);
        assert_eq!(
            wakeups(&host, 1),
            1,
            "an opening window's closing did not wake its host"
        );
        host.turn();
        assert_eq!(host.opening(), 0);
        assert_eq!(host.take_ended(), vec![2]);
        assert_eq!(wakeups(&host, 100), 0);
    }

    phase an_idle_host_takes_no_round_over_a_moment;
    {
        // The host's loop as it runs: a frame, then the wait it rests in. A host with nothing to
        // do owes no frame, and the wait ends only when something arrives.
        let (mut host, mut window, _sent, _inbox, _route) = running("ada");
        settle(&mut host, &mut window);
        let wake = tilolang_process::wait::Wake::new().unwrap();
        let window_time = std::time::Duration::from_millis(250);
        let step = 50;
        let began = std::time::Instant::now();
        let mut rounds: Vec<String> = Vec::new();
        while began.elapsed() < window_time {
            if host.turn() {
                rounds.push(format!("a frame, owing {:?}", host.owed()));
            }
            let ready = tilolang_process::wait::wait(None, &wake, None, &host, step)
                .expect("the wait runs");
            if ready.any() {
                rounds.push(format!("a wait that ended: {ready:?}"));
            }
        }
        assert_eq!(
            rounds,
            Vec::<String>::new(),
            "an idle host took rounds over {window_time:?}, and nothing reached it"
        );
    }
}
