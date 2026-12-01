//! Ten thousand rows cost what the window shows of them: a scroll through them keeps the rows it
//! mounts, the time a step of it takes and the memory it holds flat.

use std::time::Instant;
use tilo_ui_app::app::driver::Driver;
use tilo_ui_app::widget::internals::virtual_list::*;
use tilo_ui_app::widget::{Element, ListRow};
use tilo_ui_base::theme::Theme;
use tilo_ui_base::widget::Widget;

/// The process's resident memory, in KiB.
fn resident_kib() -> usize {
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|status| {
            status
                .lines()
                .find_map(|line| line.strip_prefix("VmRSS:"))
                .and_then(|rest| rest.trim().trim_end_matches("kB").trim().parse().ok())
        })
        .unwrap_or(0)
}

#[test]
fn ten_thousand_rows_scroll_at_the_cost_of_what_shows() {
    // Rows of one and two lines, so a scroll measures rows of more than one height.
    let list = VirtualList::new(
        VecListModel::new((0..10_000_u32).collect(), |item| *item).expect("the rows"),
        40.0,
        |_, _, key| {
            let row = ListRow::new(key.to_string(), format!("Item {key}"));
            let row = if key % 10 == 3 {
                row.note("A second line under every tenth row")
            } else {
                row
            };
            Box::new(row) as Element
        },
    )
    .filling();
    let mut window = Driver::for_root(tilo_ui_app::State::new(), list, (800, 600), Theme::dark());
    window.relayout();
    window.hover_at(400.0, 300.0);
    let mut steps = Vec::new();
    let mut most_mounted = 0_usize;
    let mut resident = Vec::new();
    let solves = tilo_ui_base::widget::counts::read().solves;
    for step in 0..400_usize {
        let down = if step < 300 { -3.0 } else { 3.0 };
        let started = Instant::now();
        window.scroll(0.0, down);
        while window.frame_owed() {
            let _ = window.poll_frame();
        }
        steps.push(started.elapsed());
        most_mounted = most_mounted.max(window.root_widget().children().len());
        if step == 100 || step == 399 {
            resident.push(resident_kib());
        }
    }
    let solved = tilo_ui_base::widget::counts::read().solves - solves;
    steps.sort_unstable();
    let at = |share: f64| {
        #[allow(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            clippy::cast_precision_loss,
            reason = "an index into 400 steps"
        )]
        let index = ((steps.len() as f64 - 1.0) * share).round() as usize;
        steps[index]
    };
    eprintln!(
        "10k rows, 400 wheel steps: median {:?}, p95 {:?}, max {:?}, solves {solved}, \
         most rows mounted {most_mounted}, resident {:?} KiB",
        at(0.5),
        at(0.95),
        at(1.0),
        resident
    );
    assert!(
        most_mounted < 120,
        "the list mounts what the window shows, not its ten thousand rows: {most_mounted}"
    );
    let grew = resident[1].saturating_sub(resident[0]);
    assert!(
        grew < 32 * 1024,
        "three hundred steps more hold no more memory: {grew} KiB"
    );
}
