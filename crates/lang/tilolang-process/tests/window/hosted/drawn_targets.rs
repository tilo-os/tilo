//! What a glide over ten thousand tasks costs each frame: the UI thread's CPU of every frame a
//! wheel notch's motion draws, measured on the window a person actually works in — alone, and
//! on a shell connection, where the pass between frames tells the shell what the window shows.

use std::io::Read as _;
use std::rc::Rc;

use collaboration::RouteSpec;

/// How many wheel notches the glide is measured over: far enough for the list to have built
/// hundreds of rows, so a cost that grows with the rows passed over shows.
const NOTCHES: usize = 24;

/// The quantile `q` of `samples`: 0.5 the median, 0.95 the near-worst.
fn quantile(samples: &mut [f64], q: f64) -> f64 {
    samples.sort_by(f64::total_cmp);
    let Some(last) = samples.len().checked_sub(1) else {
        return 0.0;
    };
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "an index into the samples"
    )]
    let index = ((last as f64) * q).round() as usize;
    samples[index]
}

/// This thread's CPU time so far, as the kernel keeps it for this thread.
fn cpu_now() -> Option<tilo_process_services::time::Duration> {
    ui::rt::thread_cpu_time()
}

/// The CPU one frame of the glide took, in microseconds: the window's own frame, run at `at` on
/// the clock its display moves, and on a shell connection the pass the runner makes before it.
fn glide_frame(
    session: &mut super::Session,
    at: tilo_process_services::time::Instant,
    connected: bool,
) -> Option<u64> {
    // The motion reads at the frame's instant, as a display's frames do: a held clock only these
    // frames move, so a glide draws the same frames whatever each costs. The host's turn is not
    // the frame's work: it is taken between the steps, as a person's typing and the app's answers
    // reach the window between frames.
    let _pin = ui::motion::pin_frame_at(at);
    let harness = session.window.harness();
    let before = cpu_now()?;
    if connected {
        let _ = harness.app_mut().test_pump_floating_service();
    }
    if harness.frame_owed() {
        let _ = harness.poll_frame();
    }
    cpu_now().map(|after| u64::try_from(after.saturating_sub(before).as_micros()).unwrap_or(0))
}

#[test]
#[ignore = "timed: the rows-glide check runs it on a node of its own"]
fn ten_thousand_tasks_glide_at_the_cost_of_the_frame_they_draw() {
    glide("glide", false);
}

/// The same glide in a window a shell shows, as every app window in a session is: the window
/// tells the shell what each frame shows, and what assistive technology reads of it.
#[test]
#[ignore = "timed: the rows-glide check runs it on a node of its own"]
fn ten_thousand_tasks_glide_on_a_shell_connection_at_the_cost_of_the_frame_they_draw() {
    glide("connected glide", true);
}

/// Wheel a Tasks window of ten thousand tasks through [`NOTCHES`] notches, timing every frame
/// of each notch's glide, on a shell connection when `connected`; print what it cost as `what`.
fn glide(what: &str, connected: bool) {
    let bus: Rc<tilolang_process::testing::Bus> = super::cost::seeded_tasks(super::cost::SEEDED);
    let route = RouteSpec::app(super::TASKS, uuid::Uuid::new_v4());
    let mut session = super::cost::opened_at_rest_in(&bus, &route);
    if connected {
        let (app_side, mut shell_side) =
            std::os::unix::net::UnixStream::pair().expect("a socket pair");
        let client = ui::floating_surface::FloatingSurfaceServiceClient::from_stream(app_side)
            .expect("a shell-ui connection");
        session
            .window
            .harness()
            .app_mut()
            .test_floating_service_connection(client);
        // The shell reads all the window tells it, as fast as it comes.
        std::thread::spawn(move || {
            let mut read = vec![0_u8; 1 << 16];
            while shell_side.read(&mut read).is_ok_and(|got| got > 0) {}
        });
    }
    session.settle();
    // The pointer rests over the list, where a wheel turns it.
    let (x, y) = (400.0, 300.0);
    session.window.move_to(x, y);
    session.settle();

    let mut frames: Vec<f64> = Vec::new();
    let mut per_notch: Vec<(usize, f64, f64, f64)> = Vec::new();
    let mut top = top_row(&mut session);
    for notch in 0..NOTCHES {
        session.window.scroll(0.0, -6.0);
        let mut notch_frames: Vec<f64> = Vec::new();
        let mut at = tilo_process_services::time::Instant::now();
        // A display's glide is a second of frames at most.
        for _ in 0..60 {
            let owed = session.window.harness().frame_owed()
                || session
                    .window
                    .harness()
                    .frame_schedule()
                    .needs_animation_frame;
            if !owed {
                break;
            }
            let Some(spent) = glide_frame(&mut session, at, connected) else {
                panic!("a thread's CPU clock reads");
            };
            notch_frames.push(spent as f64 / 1000.0);
            at += tilo_process_services::time::Duration::from_millis(16);
        }
        let drawn = notch_frames.len();
        let med = quantile(&mut notch_frames, 0.5);
        let worst = notch_frames.iter().copied().fold(0.0, f64::max);
        frames.extend(notch_frames);
        per_notch.push((notch, drawn as f64, med, worst));
        session.settle();
        let now = top_row(&mut session);
        assert_ne!(now, top, "notch {notch} scrolled the list");
        top = now;
    }
    assert!(
        frames.len() >= 20,
        "the glide ran {} frames, too few to measure",
        frames.len()
    );
    let p50 = quantile(&mut frames, 0.5);
    let p95 = quantile(&mut frames, 0.95);
    for (notch, drawn, med, worst) in &per_notch {
        eprintln!(
            "{what} notch {notch}: {drawn:.0} frames | frame p50 {med:.3} ms | worst {worst:.3} ms"
        );
    }
    eprintln!(
        "{what} of 10000 tasks: frame p50 {p50:.3} ms | p95 {p95:.3} ms over {} frames",
        frames.len()
    );
}

/// The title of the list row at the top of what the window shows.
fn top_row(session: &mut super::Session) -> String {
    super::accessible(session)
        .into_iter()
        .filter(|node| node.role == ui::a11y::Role::ListItem)
        .find(|node| node.bounds.is_some_and(|bounds| bounds.y0 >= 0.0))
        .and_then(|node| node.shown_name().map(str::to_owned))
        .expect("the window shows a row")
}
