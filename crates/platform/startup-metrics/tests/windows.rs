//! Startup capture is process-wide, so exercise it in its own test process.

use tilo_startup_metrics::{events, first_present_summary, init_in_memory, mark};

#[test]
fn opening_another_window_does_not_restart_the_launch_clock() {
    init_in_memory();
    mark("primary-window-created");
    let first = first_present_summary("so.tilo.browser").expect("first window reports startup");
    assert!(first.contains("APP-STARTUP app=so.tilo.browser "));
    mark("primary-window-created");
    assert!(first_present_summary("so.tilo.browser").is_none());
    let frames = events()
        .into_iter()
        .filter(|(name, _)| name == "first-frame-presented")
        .count();
    assert_eq!(frames, 1);
}
