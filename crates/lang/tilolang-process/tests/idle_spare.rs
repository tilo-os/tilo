//! An idle host, started the way the device starts a spare, settles its frames and then sleeps in
//! its wait: it does not run a frame every few milliseconds forever.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

/// How long the spare is left alone before its frames are counted.
const WINDOW: Duration = Duration::from_millis(500);

#[test]
fn an_idle_host_started_as_a_spare_settles_its_frames_and_then_sleeps() {
    // The device starts a spare on its process link with a storage directory of its own
    // (`spawn_host`, `start_spare`): no app, no instance, nothing for it to do.
    let storage = std::env::temp_dir().join(format!(
        "tilo-idle-spare-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&storage).unwrap();
    let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_tilolang-process"));
    command
        // The device's debug logging, as the report saw the loop turn.
        .env("RUST_LOG", "tilolang_process=debug")
        .env(runtime_portal::process_link::STORAGE_ENV, &storage)
        .env("NO_COLOR", "1")
        .stderr(std::process::Stdio::piped());
    let (link, mut child) = runtime_portal::process_link::spawn(command).unwrap();
    let stderr = child.stderr.take().unwrap();

    // Each frame the host settles is one line; an idle host settles one and then blocks in its
    // wait, so no more come while nothing reaches it.
    let frames = Arc::new(AtomicUsize::new(0));
    let seen = Arc::clone(&frames);
    let reader = std::thread::spawn(move || {
        use std::io::BufRead as _;
        let lines = std::io::BufReader::new(stderr).lines();
        for line in lines.map_while(Result::ok) {
            if line.contains("the host's frames settled") {
                seen.fetch_add(1, Ordering::SeqCst);
            }
        }
    });

    // The process is left alone: nothing reaches it, so nothing should wake it.
    std::thread::sleep(WINDOW);
    let taken = frames.load(Ordering::SeqCst);
    // Still running: it settled its frames and is asleep in its wait, not spinning and not gone.
    let running = child.try_wait().unwrap().is_none();

    let _ = child.kill();
    let _ = child.wait();
    drop(link);
    let _ = reader.join();
    let _ = std::fs::remove_dir_all(&storage);

    assert!(
        running,
        "the idle host ended instead of sleeping in its wait"
    );
    assert_eq!(
        taken, 1,
        "an idle spare settled {taken} frames in {WINDOW:?} and then slept: it should settle one \
         frame and wait, not run a frame every few milliseconds"
    );
}
