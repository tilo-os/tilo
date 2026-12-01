//! Seeding a workspace of a person who has used Tasks for years: what the fixture costs, counted
//! as the workspace grows, so a step that costs what stands already is found by the numbers.

use crate::tasks;

/// Seeding ten thousand tasks costs linear time: the second five thousand cost what the first
/// five thousand did, not twice as much. The bound is a ratio, so a machine's speed and the work
/// beside it never decide it; a seed whose step costs what the store holds already makes the
/// second half about three times the first.
#[test]
fn seeding_ten_thousand_tasks_takes_linear_time() {
    const HALF: usize = 5_000;
    let (ada, _root) = tasks::workspace();
    let at = "2026-06-30T09:00:00Z";
    let t = std::time::Instant::now();
    tilolang_tilo::seed::seed(&ada.host, tasks::APP, HALF, at).expect("the first half seeds");
    let first = t.elapsed();
    let t = std::time::Instant::now();
    tilolang_tilo::seed::seed_more(&ada.host, tasks::APP, HALF, HALF, at)
        .expect("the second half seeds");
    let second = t.elapsed();
    eprintln!("SEEDHALF first {first:?} second {second:?}");
    assert!(
        second <= first * 2,
        "the second {HALF} tasks took {second:?} where the first took {first:?}"
    );
}
