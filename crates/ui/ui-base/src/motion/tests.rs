//! The library's promises: interruption keeps position and velocity, frame rate does not change the
//! curve, a settled motion costs nothing, reduced motion and shortcuts land, and each named motion's
//! shape holds.

use super::*;
use crate::time::{Duration, Instant};
use crate::tokens::{EffectiveMotion, Motion, MotionSource};
use vello::kurbo::{Point, Rect};

fn on() -> EffectiveMotion {
    EffectiveMotion::new(Motion::default(), false)
}

fn reduced() -> EffectiveMotion {
    EffectiveMotion::new(Motion::default(), true)
}

fn ms(start: Instant, ms: u64) -> Instant {
    start + Duration::from_millis(ms)
}

fn base_timing() -> Timing {
    Appear::SPEC.timing(Direction::Enter, on(), MotionSource::Pointer)
}

fn routine_specs() -> [MotionSpec; 13] {
    [
        ControlChange::MOVE,
        ControlChange::SHOW,
        Appear::SPEC,
        Drill::SPEC,
        Drill::WORKSPACE,
        Disclose::SPEC,
        PanelSlide::SPEC,
        CROSS_FADE,
        ListChange::MOVE,
        ListChange::FADE,
        Zoom::SPEC,
        Zoom::OVERVIEW,
        WindowMotion::MOVE,
    ]
}

tilo_test_env::scenario! {
    fn an_appearing_surface_comes_and_goes_by_the_input_that_asked;

    phase an_appearing_surface_follows_the_input_that_asked;
    {
        use crate::time::testing::with_monotonic_time;
        let start = crate::time::now();
        let mut clicked = Appearing::closed();
        with_monotonic_time(start, || {
            note_source(MotionSource::Pointer);
            clicked.follow(true, on());
            assert!(clicked.is_open(), "the intent changes at once");
            assert!(clicked.is_moving(), "a click brings it in");
            assert!(clicked.progress() < 0.01);
        });
        let entered = Appear::SPEC.settle_time(Direction::Enter, on(), MotionSource::Pointer);
        // Settle times are whole milliseconds; a millisecond past is at rest.
        with_monotonic_time(start + entered + Duration::from_millis(1), || {
            assert!(!clicked.is_moving(), "it arrives after `base`");
            assert!(
                clicked
                    .pose(Rect::new(0.0, 0.0, 100.0, 100.0), Point::ZERO)
                    .is_rest()
            );
        });

        let mut typed = Appearing::closed();
        with_monotonic_time(start, || {
            note_source(MotionSource::Keyboard);
            typed.follow(true, on());
            assert!(!typed.is_moving(), "a key lands it at once");
            assert!(typed.progress() >= 1.0);
            typed.follow(false, on());
            assert!(!typed.is_drawn(), "and closes it at once");
        });
    }

    phase a_cursor_merely_moving_asks_for_nothing;
    {
        note_source(MotionSource::Keyboard);
        note_input(&crate::synthetic_input::cursor_moved(10.0, 10.0));
        assert_eq!(input_source(), MotionSource::Keyboard);
    }

    phase an_appearing_surface_leans_from_its_nearest_edge_toward_its_control;
    {
        use crate::time::testing::with_monotonic_time;
        let start = crate::time::now();
        let surface = Rect::new(100.0, 60.0, 300.0, 260.0);
        let button = Point::new(140.0, 40.0);
        let mut menu = Appearing::closed();
        with_monotonic_time(start, || {
            note_source(MotionSource::Pointer);
            menu.follow(true, on());
        });
        with_monotonic_time(ms(start, 20), || {
            let pose = menu.pose(surface, button);
            let near = Point::new(140.0, 60.0);
            let drawn = pose.to_drawn(near);
            assert!(
                (drawn - button).hypot() < (near - button).hypot(),
                "the edge under the control comes toward it"
            );
            assert!(
                (drawn - near).hypot() <= Appear::REACH + 1e-9,
                "by no more than the reach: {:?}",
                drawn
            );
            let far = Point::new(300.0, 260.0);
            assert!(
                (pose.to_drawn(far) - far).hypot() > 0.5,
                "the far corner grows out of it"
            );
            assert!(pose.opacity > 0.0 && pose.opacity < 1.0);
        });
    }

    phase a_leaving_surface_is_drawn_until_it_has_gone_and_exits_are_shorter;
    {
        use crate::time::testing::with_monotonic_time;
        let start = crate::time::now();
        let mut popover = Appearing::opened();
        with_monotonic_time(start, || {
            note_source(MotionSource::Pointer);
            popover.follow(false, on());
            assert!(!popover.is_open());
            assert!(popover.is_drawn(), "it is still drawn as it leaves");
        });
        let exit = Appear::SPEC.settle_time(Direction::Exit, on(), MotionSource::Pointer);
        let enter = Appear::SPEC.settle_time(Direction::Enter, on(), MotionSource::Pointer);
        assert!(exit < enter, "exits are shorter: {exit:?} vs {enter:?}");
        with_monotonic_time(start + exit + Duration::from_millis(1), || {
            assert!(!popover.is_drawn(), "gone once the exit settles");
        });
    }

    phase reduced_motion_appears_by_fading_in_place;
    {
        use crate::time::testing::with_monotonic_time;
        let start = crate::time::now();
        let mut sheet = Appearing::closed();
        with_monotonic_time(start, || {
            note_source(MotionSource::Pointer);
            sheet.follow(true, reduced());
        });
        with_monotonic_time(ms(start, 40), || {
            let pose = sheet.pose(Rect::new(0.0, 0.0, 200.0, 100.0), Point::new(100.0, 50.0));
            assert_eq!(
                pose.transform,
                vello::kurbo::Affine::IDENTITY,
                "nothing scales"
            );
            assert!(pose.opacity > 0.0 && pose.opacity < 1.0, "it fades");
        });
        let fast = Appear::SPEC.settle_time(Direction::Enter, reduced(), MotionSource::Pointer);
        with_monotonic_time(start + fast + Duration::from_millis(1), || {
            assert!(!sheet.is_moving(), "at `fast`");
        });
    }
}

#[test]
fn a_started_motion_asks_for_frames_until_it_settles_and_no_longer() {
    use crate::time::testing::with_monotonic_time;
    let start = crate::time::now();
    let mut menu = Appearing::closed();
    with_monotonic_time(start, || {
        note_source(MotionSource::Pointer);
        menu.follow(true, on());
    });
    assert!(frames_wanted(start), "the arrival asks for frames");
    let until = frames_until().expect("a motion is moving");
    assert!(frames_wanted(until - Duration::from_millis(1)));
    frame_drawn(until);
    assert!(!frames_wanted(until), "a settled motion asks for nothing");
    assert!(frames_until().is_none(), "and holds nothing");
}

/// The last frame of a motion is the one showing it at rest.
#[test]
fn the_frame_at_rest_is_owed_until_one_is_drawn_after_the_motion_ends() {
    let start = crate::time::now();
    let mut v = MotionValue::new(0.0_f64);
    v.set(100.0, base_timing(), start);
    let until = v.settles_at().expect("it moves");
    let just_before = until - Duration::from_millis(1);
    frame_drawn(just_before);
    let after = until + Duration::from_millis(5);
    assert!(
        frames_wanted(after),
        "the last frame drawn showed it short of rest: one more is owed"
    );
    frame_drawn(after);
    assert!(
        !frames_wanted(after + Duration::from_millis(1)),
        "drawn at rest, nothing more is asked"
    );
}

/// Every motion asks for its frames, whoever started it and whoever draws it: a host only has to read
/// the clock to paint every motion it shows.
#[test]
fn any_motion_value_started_asks_the_clock_for_its_frames() {
    let start = crate::time::now();
    let mut v = MotionValue::new(Point::ZERO);
    assert!(!frames_wanted(start), "nothing moving, nothing asked");
    v.set(Point::new(40.0, 0.0), base_timing(), start);
    assert_eq!(frames_until(), v.settles_at(), "asks until it settles");
    assert!(frames_wanted(start));
    let mut idle = MotionValue::new(1.0_f64);
    idle.set(1.0, base_timing(), start);
    assert_eq!(
        frames_until(),
        v.settles_at(),
        "a value already where it is going asks nothing more"
    );
}

/// A motion started for one surface asks frames of that surface alone: another surface drawing on the
/// same thread (a banner over the overview coming up) has nothing to draw for it.
#[test]
fn a_motion_asks_frames_of_its_own_surface_only() {
    let start = crate::time::now();
    let (moving, still) = (super::MotionSurface::new(), super::MotionSurface::new());
    let mut v = MotionValue::new(0.0_f64);
    super::on_surface(moving, || {
        v.set(40.0, base_timing(), start);
        assert!(frames_wanted(start), "its own surface draws it");
    });
    super::on_surface(still, || {
        assert!(
            !frames_wanted(start),
            "the other surface draws nothing for it"
        );
    });
}

/// A motion jumped to its end mid-way (a shortcut landing what it changed, an owner letting it go)
/// takes back its wish: the clock asks for no frame it would never draw, while another motion still
/// moving keeps its own.
#[test]
fn a_motion_landed_mid_way_asks_for_no_more_frames() {
    let start = crate::time::now();
    let mut landed = MotionValue::new(0.0_f64);
    let mut moving = MotionValue::new(0.0_f64);
    landed.set(100.0, base_timing(), start);
    moving.set(10.0, base_timing(), start);
    assert!(frames_wanted(start));
    landed.snap(100.0);
    assert_eq!(
        frames_until(),
        moving.settles_at(),
        "only the motion still moving asks"
    );
    moving.snap(10.0);
    assert!(
        !frames_wanted(start),
        "both landed: no frame, not even one at rest, is owed by the clock"
    );
    // A retarget replaces the motion's wish rather than adding one.
    let mut retargeted = MotionValue::new(0.0_f64);
    retargeted.set(100.0, base_timing(), start);
    retargeted.set(1.0, base_timing(), start);
    assert_eq!(frames_until(), retargeted.settles_at());
}

/// A motion that asks the clock for frames is named while it moves: the place that started it, so a
/// frame nobody can see in the widget tree (a menu an owner draws in its own pass) is still attributed.
#[test]
fn a_motion_asking_for_frames_is_named_while_it_moves() {
    use crate::time::testing::with_monotonic_time;
    let start = crate::time::now();
    let mut menu = Appearing::closed();
    let line = line!() + 3;
    with_monotonic_time(start, || {
        note_source(MotionSource::Pointer);
        menu.follow(true, on());
    });
    let owners = frames_wanted_by(start);
    assert!(
        owners
            .iter()
            .any(|owner| owner.ends_with(&format!("tests.rs:{line}"))),
        "the menu's opening names where it started: {owners:?}"
    );
    let until = frames_until().expect("a motion is moving");
    frame_drawn(until);
    assert!(
        frames_wanted_by(until).is_empty(),
        "a settled motion drawn at rest is named by nobody"
    );
    assert!(!frames_wanted(until));
}

tilo_test_env::scenario! {
    fn each_named_motion_keeps_its_shape;

    phase presence_intent_changes_at_once_while_the_drawing_follows;
    {
        let now = crate::time::now();
        let mut p = Presence::closed();
        p.show(true, Appear::SPEC, on(), MotionSource::Pointer, now);
        assert!(p.is_open(), "input acts on the open state immediately");
        assert!(p.is_visible(now));
        let opened = ms(now, 80);
        let drawn = p.progress(opened);
        p.show(false, Appear::SPEC, on(), MotionSource::Pointer, opened);
        assert!(!p.is_open());
        assert!(
            p.is_visible(opened),
            "a closing surface still draws its exit"
        );
        assert!((p.progress(opened) - drawn).abs() < 1e-9);
        let gone = p.settles_at().expect("closing");
        assert!(!p.is_visible(gone));
        assert!(!p.is_moving(gone));
    }

    phase appear_comes_from_its_anchor_and_goes_back_to_it;
    {
        let surface = Rect::new(100.0, 40.0, 500.0, 600.0);
        let anchor = Point::new(480.0, 12.0);
        let origin = Appear::origin(surface, anchor);
        assert_eq!(origin, Point::new(480.0, 40.0));

        // Arriving: from nothing, 92 % of its size, 8 px toward the anchor.
        let first = Appear::coming(0.0, Direction::Enter, surface, anchor, on());
        assert_eq!(first.opacity, 0.0, "it starts invisible");
        assert!((first.scale - 0.92).abs() < 1e-9, "{}", first.scale);
        assert!(
            (first.offset.hypot() - Appear::REACH).abs() < 1e-9,
            "8 px toward it: {:?}",
            first.offset
        );
        assert!(
            first.offset.x > 0.0 && first.offset.y < 0.0,
            "up and to the right, the way the anchor is: {:?}",
            first.offset
        );
        let half = Appear::coming(0.5, Direction::Enter, surface, anchor, on());
        let share = 0.5 / 0.65;
        assert!(
            (f64::from(half.opacity) - share).abs() < 1e-6,
            "its surface comes ahead of its scale: {}",
            half.opacity
        );
        assert!(
            (half.scale - (0.92 + 0.08 * share * share)).abs() < 1e-9,
            "the scale eases on the square of the opaque share: {}",
            half.scale
        );
        assert!(
            (half.offset.hypot() - Appear::REACH * (1.0 - share * share)).abs() < 1e-9,
            "{:?}",
            half.offset
        );
        let early = Appear::coming(0.3, Direction::Enter, surface, anchor, on());
        assert!(early.opacity <= 0.5, "{}", early.opacity);
        assert!(early.scale < 0.941, "about 6 % smaller: {}", early.scale);
        // Its surface is opaque and at rest within 60 ms of a 210 ms arrival: from then on only
        // what it holds moves. What it holds only starts once nothing shows through it, so its
        // words never read over what lies behind it, and has arrived well before the spring ends.
        let base = Duration::from_millis(210);
        let spring = SpringSpec::settling_within(base);
        let at = |ms: u64| 1.0 - spring.state(1.0, 0.0, Duration::from_millis(ms).as_secs_f64()).0;
        let opaque = Appear::coming(at(60), Direction::Enter, surface, anchor, on());
        assert_eq!(opaque.opacity, 1.0, "opaque at {}", at(60));
        assert!(
            Appear::pose(at(60), Direction::Enter, surface, anchor, on()).is_rest(),
            "at rest at 60 ms: {opaque:?}"
        );
        for step in 0..=100 {
            let p = f64::from(step) / 100.0;
            let held = Appear::contents(p, Direction::Enter, on());
            if held.opacity > 0.0 {
                assert_eq!(
                    Appear::coming(p, Direction::Enter, surface, anchor, on()).opacity,
                    1.0,
                    "what it holds shows at {p} only over an opaque surface"
                );
            }
        }
        let rising = Appear::contents(at(70), Direction::Enter, on());
        assert!(
            rising.opacity > 0.0 && rising.opacity < 1.0,
            "its rows are coming in at 70 ms: {}",
            rising.opacity
        );
        assert!(
            rising.transform.translation().y > 0.0,
            "rising into place: {:?}",
            rising.transform
        );
        assert!(Appear::contents(at(120), Direction::Enter, on()).is_rest());
        assert!(Appear::contents(0.3, Direction::Exit, on()).is_rest());
        assert!(Appear::pose(1.0, Direction::Enter, surface, anchor, on()).is_rest());

        // The rest closes in on the origin, which itself leans the same way.
        let pose = Appear::pose(0.5, Direction::Enter, surface, anchor, on());
        let leant = Point::new(origin.x + half.offset.x, origin.y + half.offset.y);
        assert!(
            (pose.to_drawn(origin) - leant).hypot() < 1e-9,
            "the point it scales about travels with the lean: {:?}",
            pose.to_drawn(origin)
        );
        let corner = Point::new(100.0, 400.0);
        let drawn = pose.to_drawn(corner);
        assert!(
            drawn.x > corner.x && drawn.y < corner.y,
            "the rest closes in on the origin"
        );
        assert!(
            (pose.to_local(drawn) - corner).hypot() < 1e-9,
            "hit testing inverts it"
        );

        // Leaving: to nothing and 97 % of its size, the same 8 px back, and its
        // opacity given up at a steady rate so the way out is seen.
        let leaving = Appear::coming(0.0, Direction::Exit, surface, anchor, on());
        assert_eq!(leaving.opacity, 0.0);
        assert!((leaving.scale - 0.97).abs() < 1e-9, "{}", leaving.scale);
        assert!((leaving.offset.hypot() - Appear::REACH).abs() < 1e-9);
        let half_way_out = Appear::coming(0.5, Direction::Exit, surface, anchor, on());
        assert!(
            (half_way_out.opacity - 0.5).abs() < 1e-6,
            "half of the way out, half of it still shows: {}",
            half_way_out.opacity
        );
        assert!(
            !Appear::pose(0.0, Direction::Enter, surface, anchor, on()).is_visible(),
            "the first frame of its arrival shows nothing"
        );
    }

    phase drill_pages_share_one_axis_and_back_is_the_same_curve_reversed;
    {
        let width = 360.0;
        // At depth 0.5 between root and level 1, both pages are mostly faded
        // and offset in opposite directions.
        let root = Drill::pose(0.0 - 0.5, width, on());
        let page = Drill::pose(1.0 - 0.5, width, on());
        assert!(root.opacity < 0.3 && page.opacity < 0.3);
        assert!(root.to_drawn(Point::ZERO).x < 0.0 && page.to_drawn(Point::ZERO).x > 0.0);
        // The outgoing page is gone by 60 % of the way.
        assert!(!Drill::pose(-0.65, width, on()).is_visible());
        assert!(Drill::pose(0.0, width, on()).is_rest());
        assert!(Drill::pose(1.0, 100.0, on()).to_drawn(Point::ZERO).x <= 10.0 + 1e-9);

        let now = crate::time::now();
        let mut depth = DrillDepth::at(0);
        depth.go(1, on(), MotionSource::Pointer, now);
        let mid = ms(now, 50);
        let drawn = depth.get(mid);
        depth.go(0, on(), MotionSource::Pointer, mid);
        assert!(
            (depth.get(mid) - drawn).abs() < 1e-9,
            "back mid-way continues"
        );
        depth.go(2, on(), MotionSource::Keyboard, mid);
        assert_eq!(depth.get(mid), 2.0, "a shortcut lands");
    }

    phase cross_fade_hands_over_without_a_pop;
    {
        let now = crate::time::now();
        let mut fade = CrossFade::new("clock");
        fade.show("timer", on(), MotionSource::Pointer, now);
        assert_eq!(*fade.shown(), "timer");
        let (old, o) = fade.outgoing(now).expect("the clock is still drawn");
        assert_eq!(*old, "clock");
        assert!((o - 1.0).abs() < 1e-6);
        let mid = ms(now, 40);
        let drawn_timer = fade.incoming(mid);
        fade.show("call", on(), MotionSource::Pointer, mid);
        let (old, o) = fade.outgoing(mid).expect("the timer fades out");
        assert_eq!(*old, "timer");
        assert!((o - drawn_timer).abs() < 1e-6, "from where it was drawn");
        let done = fade.settles_at().expect("moving");
        assert!(fade.outgoing(done).is_none());
        assert_eq!(fade.incoming(done), 1.0);
        let mut keys = CrossFade::new(1);
        keys.show(2, on(), MotionSource::Keyboard, now);
        assert!(keys.outgoing(now).is_none(), "Ctrl+Tab swaps at once");
    }

    phase arriving_data_fades_in_at_fast_even_under_reduced_motion;
    {
        let now = crate::time::now();
        for motion in [on(), reduced()] {
            let mut fade = CrossFade::new("skeleton");
            fade.arrive("album", motion, now);
            assert_eq!(*fade.shown(), "album");
            assert!(fade.outgoing(now).is_some(), "the skeleton is still drawn");
            let done = fade.settles_at().expect("it fades");
            assert!(done <= now + Motion::default().durations.fast() + Duration::from_millis(1));
            assert_eq!(fade.incoming(done), 1.0);
        }
    }

    phase feedback_comes_at_once_and_goes_over_fast;
    {
        let now = crate::time::now();
        let mut f = Feedback::default();
        f.set(true, on(), now);
        assert_eq!(f.level(now), 1.0);
        assert!(!f.is_moving(now));
        f.set(false, on(), now);
        assert!(f.level(ms(now, 30)) > 0.0);
        let gone = f.settles_at().expect("fading");
        assert!(gone <= now + Motion::default().durations.fast() + Duration::from_millis(1));
    }

    phase attention_swings_and_rests_or_flashes_under_reduced_motion;
    {
        let now = crate::time::now();
        let mut a = Attention::default();
        a.refuse(on(), now);
        let peak = (0..120)
            .map(|t| a.offset(ms(now, t)).x)
            .fold(0.0_f64, f64::max);
        assert!((peak - 8.0).abs() < 0.5, "shakes 8 px: {peak}");
        let rest = a.settles_at().expect("moving");
        assert!(rest <= ms(now, 900));
        assert_eq!(a.offset(rest).x, 0.0);

        let mut b = Attention::default();
        b.refuse(reduced(), now);
        assert_eq!(b.offset(ms(now, 20)).x, 0.0, "no movement");
        assert!(b.tint(ms(now, 20)) > 0.5, "a flash instead");

        let mut c = Attention::default();
        c.pulse(on(), now);
        let top = (0..200)
            .map(|t| c.scale(ms(now, t)))
            .fold(1.0_f64, f64::max);
        assert!((top - 1.06).abs() < 0.005, "pulses 6 %: {top}");
        let rest = c.settles_at().expect("the pulse settles");
        assert!(c.scale(rest - Duration::from_millis(1)) < 1.001,
            "the final frame must not drop several pixels at once");
        assert_eq!(c.scale(rest), 1.0);
        let mut rapid = Attention::default();
        for t in (0..240).step_by(20) {
            rapid.pulse(on(), ms(now, t));
            assert!(rapid.scale(ms(now, t + 10)) <= 1.061);
        }
    }

    phase extents_follow_without_growing_on_first_paint;
    {
        let now = crate::time::now();
        let mut e = Extent::default();
        e.follow(300.0, on(), MotionSource::Pointer, now);
        assert_eq!(e.get(now), 300.0, "first paint is at rest");
        e.follow(180.0, on(), MotionSource::Pointer, now);
        assert!(e.is_moving(now));
        assert_eq!(e.get(e.settles_at().expect("moving")), 180.0);
    }

    phase zoom_fits_one_rect_into_another;
    {
        let rest = Rect::new(0.0, 0.0, 800.0, 600.0);
        let card = Rect::new(100.0, 50.0, 300.0, 200.0);
        let fit = Zoom::fit(rest, card);
        assert_eq!(fit * Point::new(0.0, 0.0), Point::new(100.0, 50.0));
        assert_eq!(fit * Point::new(800.0, 600.0), Point::new(300.0, 200.0));
        assert_eq!(Zoom::contents(0.0), (1.0, 0.0));
        assert_eq!(Zoom::contents(1.0), (0.0, 1.0));
    }

    phase the_overview_zoom_stays_spatial_context_when_a_key_opens_it;
    {
        let fast = Motion::default().durations.fast();
        let slow = Motion::default().durations.slow();
        let enter = |motion, source| Zoom::OVERVIEW.settle_time(Direction::Enter, motion, source);
        // Super+Tab: the windows still fly to their places, at `fast` at most.
        let keyed = enter(on(), MotionSource::Keyboard);
        assert!(keyed > Duration::ZERO, "a key still shows where they went");
        assert!(keyed <= fast + Duration::from_millis(1), "{keyed:?}");
        assert!(enter(on(), MotionSource::Pointer) <= slow + Duration::from_millis(1));
        assert!(enter(on(), MotionSource::Pointer) > keyed);
        assert_eq!(enter(reduced(), MotionSource::Keyboard), Duration::ZERO);
        assert!(enter(reduced(), MotionSource::Pointer) <= fast + Duration::from_millis(1));
        assert_eq!(
            Zoom::SPEC.settle_time(Direction::Enter, on(), MotionSource::Keyboard),
            Duration::ZERO
        );
        assert_eq!(Zoom::radius_at(14.0, 8.0, 0.0), 14.0);
        assert_eq!(Zoom::radius_at(14.0, 8.0, 1.0), 8.0);
    }

    phase panel_content_reflows_once_at_the_wide_end;
    {
        assert_eq!(PanelSlide::content_width(700.0, 940.0, true), 940.0);
        assert_eq!(PanelSlide::content_width(700.0, 940.0, false), 700.0);
        assert_eq!(PanelSlide::shown(0.5, 240.0), 120.0);
    }

    phase snap_projects_the_fling_to_the_nearest_detent;
    {
        let rest = Snap::rest_for(100.0, 1000.0, on());
        assert!(rest > 100.0);
        assert_eq!(Snap::nearest([0.0, 200.0, 400.0], rest), Some(200.0));
    }

    phase ambient_chrome_leaves_at_once_and_arrives_gently_unless_asked;
    {
        let now = crate::time::now();
        let mut unasked = Presence::closed();
        unasked.show(true, Ambient::spec(false), on(), MotionSource::Pointer, now);
        let mut asked = Presence::closed();
        asked.show(true, Ambient::spec(true), on(), MotionSource::Pointer, now);
        let probe = ms(now, 60);
        assert!(
            asked.progress(probe) > unasked.progress(probe),
            "asked is quicker"
        );
        assert!(unasked.settles_at() > asked.settles_at());
        asked.show(
            false,
            Ambient::spec(true),
            on(),
            MotionSource::Pointer,
            probe,
        );
        assert!(!asked.is_visible(probe), "leaving is instant");
    }

    phase a_transient_arrives_holds_and_is_gone_exactly_when_it_expires;
    {
        let shown = crate::time::now();
        let span = (shown, ms(shown, 1500));
        let readout = Transient::READOUT;
        assert_eq!(Transient::opacity(readout, span, shown, on()), 0.0);
        assert!(Transient::is_moving(readout, span, shown, on()));
        let holding = ms(shown, 700);
        assert_eq!(Transient::opacity(readout, span, holding, on()), 1.0);
        assert!(
            !Transient::is_moving(readout, span, holding, on()),
            "the hold costs nothing"
        );
        let fading = ms(shown, 1450);
        let o = Transient::opacity(readout, span, fading, on());
        assert!(o > 0.0 && o < 1.0, "{o}");
        assert_eq!(Transient::opacity(readout, span, span.1, on()), 0.0);
        assert_eq!(
            Transient::opacity(Transient::CONFIRMATION, span, shown, on()),
            1.0
        );
        // Reduced motion: whole until it goes.
        assert_eq!(Transient::opacity(readout, span, shown, reduced()), 1.0);
        assert_eq!(Transient::opacity(readout, span, fading, reduced()), 1.0);
        assert!(!Transient::is_moving(readout, span, fading, reduced()));
    }

    phase a_speaking_ring_comes_with_the_voice_and_eases_out_in_the_pause;
    {
        let now = crate::time::now();
        let mut ring = Speaking::default();
        ring.set(true, on(), now);
        assert_eq!(ring.level(now), 1.0, "there the moment they are heard");
        ring.set(false, on(), now);
        let rest = ring.settles_at().expect("eases out");
        assert!(
            ring.level(ms(now, 20)) > 0.0,
            "a pause fades, it does not cut"
        );
        assert_eq!(ring.level(rest), 0.0);
        assert!(!ring.is_moving(rest), "a quiet face costs nothing");
        assert!(
            rest <= now + Motion::default().durations.fast() + Duration::from_millis(10),
            "it eases out within fast"
        );

        let mut ring = Speaking::default();
        ring.set(true, reduced(), now);
        ring.set(false, reduced(), now);
        assert_eq!(ring.level(now), 0.0, "reduced motion: gone at once");
        assert!(!ring.is_moving(now));
    }
}

/// Every layout pass of one frame reads a motion at the same instant, so a widget sized by a motion (a
/// disclosure opening) measures the same in each pass and the frame's composition settles.
#[test]
fn a_frame_reads_its_motions_at_one_instant_across_its_layout_passes() {
    let start = crate::time::now();
    let mut seen = Vec::new();
    let mut passes = 0;
    let settled = crate::widget::layout::settle_widget_composition(true, |_| {
        passes += 1;
        let at = frame_now();
        seen.push(at);
        let grown = at.saturating_duration_since(start).as_secs_f32();
        std::thread::sleep(std::time::Duration::from_millis(2));
        Ok((
            Some(vec![(
                0,
                taffy::Point { x: 0.0, y: 0.0 },
                taffy::Size {
                    width: 1.0,
                    height: grown,
                },
            )]),
            passes == 1,
        ))
    });
    assert!(settled.is_ok(), "{settled:?}");
    assert!(seen.windows(2).all(|pair| pair[0] == pair[1]), "{seen:?}");
    assert!(
        frame_now() >= seen[0],
        "outside the frame the clock runs on"
    );
}

fn testing_clean_frames() {
    super::clock::forget_frames_for_tests();
}

tilo_test_env::scenario! {
    fn a_controls_thumb_and_mark_move_land_and_settle;

    phase a_controls_thumb_retargets_mid_flight_from_where_it_is_drawn;
    {
        let now = crate::time::now();
        let mut thumb = Thumb::at(0.0);
        thumb.go(1.0, on(), MotionSource::Pointer, now);
        let mid = ms(now, 40);
        let drawn = thumb.get(mid);
        assert!(drawn > 0.0 && drawn < 1.0, "on its way: {drawn}");
        thumb.go(0.0, on(), MotionSource::Pointer, mid);
        assert!((thumb.get(mid) - drawn).abs() < 1e-9, "the reversal jumped");
        assert_eq!(thumb.target(), 0.0);
        let rest = thumb.settles_at().expect("moving");
        assert_eq!(thumb.get(rest), 0.0, "it lands exactly");
        assert!(!thumb.is_moving(rest));
    }

    phase a_key_or_an_action_lands_a_control_at_once;
    {
        let now = crate::time::now();
        for source in [MotionSource::Keyboard, MotionSource::Action] {
            let mut thumb = Thumb::at(0.0);
            thumb.go(1.0, on(), source, now);
            assert_eq!(thumb.get(now), 1.0, "{source:?}");
            assert!(!thumb.is_moving(now), "{source:?}");
            let mut mark = Mark::at(false);
            mark.set(true, on(), source, now);
            assert_eq!(mark.level(now), 1.0, "{source:?}");
            assert!(!mark.is_moving(now), "{source:?}");
        }
    }

    phase reduced_motion_lands_a_controls_position_and_fades_what_it_shows;
    {
        let now = crate::time::now();
        let mut thumb = Thumb::at(0.0);
        thumb.go(1.0, reduced(), MotionSource::Pointer, now);
        assert_eq!(thumb.get(now), 1.0, "the knob lands");
        assert!(!thumb.is_moving(now));
        let mut mark = Mark::at(false);
        mark.set(true, reduced(), MotionSource::Pointer, now);
        let fast = Motion::default().durations.fast();
        let level = mark.level(ms(now, 40));
        assert!(level > 0.0 && level < 1.0, "the tint fades: {level}");
        let rest = mark.settles_at().expect("fading");
        assert!(rest <= now + fast + Duration::from_millis(1));
    }

    phase a_settled_control_wants_no_frames;
    {
        testing_clean_frames();
        let now = crate::time::now();
        let mut thumb = Thumb::at(1.0);
        let mut mark = Mark::at(true);
        thumb.go(1.0, on(), MotionSource::Pointer, now);
        mark.set(true, on(), MotionSource::Pointer, now);
        assert!(thumb.settles_at().is_none() && mark.settles_at().is_none());
        assert!(!frames_wanted(now), "a settled control asks for nothing");
        // A click asks for frames until it settles, and not one after.
        thumb.go(0.0, on(), MotionSource::Pointer, now);
        mark.set(false, on(), MotionSource::Pointer, now);
        let rest = thumb
            .settles_at()
            .into_iter()
            .chain(mark.settles_at())
            .max()
            .expect("moving");
        assert!(frames_wanted(ms(now, 10)));
        assert!(frames_wanted(rest), "the frame showing it at rest is owed");
        frame_drawn(rest);
        assert!(!frames_wanted(rest), "and once drawn, not one after");
        assert!(!thumb.is_moving(rest) && !mark.is_moving(rest));
    }

    phase a_held_thumb_is_where_the_hand_is_and_settles_with_its_velocity;
    {
        let now = crate::time::now();
        let mut thumb = Thumb::at(0.0);
        thumb.go(1.0, on(), MotionSource::Pointer, now);
        for (i, hand) in [0.3, 0.42, 0.55, 0.61].into_iter().enumerate() {
            thumb.track(hand);
            let at = ms(now, 20 + 8 * u64::try_from(i).unwrap());
            assert_eq!(thumb.get(at), hand, "1:1 with the hand");
            assert!(!thumb.is_moving(at), "nothing runs while it is held");
        }
        let released = ms(now, 60);
        thumb.release(1.0, 4.0, on(), released);
        let just_after = thumb.get(released + Duration::from_millis(8));
        assert!(
            just_after > 0.61,
            "the release velocity carries: {just_after}"
        );
        let rest = thumb.settles_at().expect("settling");
        assert_eq!(thumb.get(rest), 1.0);
        // Never drawn past the end of its travel, even thrown hard.
        let mut thrown = Thumb::at(0.9);
        thrown.release(1.0, 40.0, on(), now);
        assert!((0..200).all(|t| thrown.get(ms(now, t)) <= 1.0));
        let mut calm = Thumb::at(0.4);
        calm.release(1.0, 4.0, reduced(), now);
        assert_eq!(calm.get(now), 1.0);
    }

    phase a_controls_mark_goes_quicker_than_it_comes;
    {
        let now = crate::time::now();
        let mut mark = Mark::at(false);
        mark.set(true, on(), MotionSource::Pointer, now);
        let came = mark.settles_at().expect("coming") - now;
        let mut leaving = Mark::at(true);
        leaving.set(false, on(), MotionSource::Pointer, now);
        let went = leaving.settles_at().expect("going") - now;
        assert!(went < came, "out {went:?} vs in {came:?}");
        let mid = ms(now, 40);
        let drawn = mark.level(mid);
        mark.set(false, on(), MotionSource::Pointer, mid);
        assert!((mark.level(mid) - drawn).abs() < 1e-6);
        assert!(!mark.is_on());
    }
}

fn down(y: f64) -> vello::kurbo::Vec2 {
    vello::kurbo::Vec2::new(0.0, y)
}

/// A view 600 px tall.
const VIEW: vello::kurbo::Vec2 = vello::kurbo::Vec2::new(800.0, 600.0);

tilo_test_env::scenario! {
    fn a_scroll_jump_glides_fades_or_lands;

    phase a_short_jump_glides_at_fast_and_then_asks_for_no_frames;
    {
        let start = crate::time::now();
        let mut to = ScrollTo::new();
        let jump = to.go_from(
            down(0.0),
            down(900.0),
            VIEW,
            on(),
            MotionSource::Pointer,
            start,
        );
        assert_eq!(jump, ScrollJump::Glide);
        assert_eq!(
            to.offset(start),
            Some(down(0.0)),
            "it starts where it is drawn"
        );
        let mid = to.offset(ms(start, 40)).expect("gliding");
        assert!(mid.y > 100.0 && mid.y < 900.0, "on its way: {mid:?}");
        assert_eq!(to.opacity(ms(start, 40)), 1.0, "a glide does not fade");
        let fast = ScrollTo::SPEC.settle_time(Direction::Enter, on(), MotionSource::Pointer);
        assert_eq!(fast, Motion::default().durations.fast());
        let rest = to.settles_at().expect("moving");
        assert!(rest >= start + fast.mul_f64(0.9), "not sooner than fast");
        assert!(
            rest <= start + fast.mul_f64(1.5),
            "about fast: {:?}",
            rest - start
        );
        assert!(!to.is_moving(rest), "arrived");
        assert_eq!(to.arrived(rest), Some(down(900.0)));
        assert_eq!(
            to.offset(rest),
            None,
            "at rest the scroller's offset is the target"
        );
        assert!(!to.is_moving(ms(start, 1000)));
        assert_eq!(to.settles_at(), None, "a settled jump holds no deadline");
    }

    phase a_glide_steps_in_whole_device_pixels_and_lands_exactly;
    {
        let start = crate::time::now();
        let mut to = ScrollTo::new();
        to.go_from(
            down(3.0),
            down(410.5),
            VIEW,
            on(),
            MotionSource::Pointer,
            start,
        );
        for frame in 1..20 {
            let at = start + Duration::from_nanos(frame * 8_333_333);
            let drawn = to.offset_in_device_pixels(at, 2.0).expect("gliding");
            assert_eq!((drawn.y * 2.0).fract(), 0.0, "frame {frame}: {drawn:?}");
        }
        let rest = to.settles_at().expect("moving");
        assert_eq!(to.offset_in_device_pixels(rest, 2.0), Some(down(410.5)));
    }

    phase a_second_jump_retargets_from_the_drawn_offset_and_speed;
    {
        let start = crate::time::now();
        let mut to = ScrollTo::new();
        to.go_from(
            down(0.0),
            down(600.0),
            VIEW,
            on(),
            MotionSource::Keyboard,
            start,
        );
        let next = ms(start, 30);
        let drawn = to.offset(next).expect("gliding");
        let jump = to.go_from(
            down(0.0),
            down(1200.0),
            VIEW,
            on(),
            MotionSource::Keyboard,
            next,
        );
        assert_eq!(jump, ScrollJump::Glide, "measured from where it is drawn");
        let after = to.offset(next).expect("gliding");
        assert!((after - drawn).hypot() < 1e-6, "no jump at the retarget");
        assert!(
            to.offset(ms(start, 40)).expect("gliding").y > drawn.y,
            "it keeps going"
        );
        assert_eq!(to.target(), Some(down(1200.0)));
    }

    phase the_hand_takes_over_from_where_the_content_is_drawn;
    {
        let start = crate::time::now();
        let mut to = ScrollTo::new();
        to.go_from(
            down(0.0),
            down(800.0),
            VIEW,
            on(),
            MotionSource::Pointer,
            start,
        );
        let wheel = ms(start, 35);
        let drawn = to.offset(wheel).expect("gliding");
        assert_eq!(to.take_over(wheel), Some(drawn));
        assert!(!to.is_moving(wheel), "the wheel stops it at once");
        assert_eq!(
            to.offset(ms(start, 60)),
            None,
            "and it never moves the content again"
        );
        assert_eq!(to.settles_at(), None);
        assert_eq!(to.take_over(wheel), None, "nothing to take over at rest");
    }

    phase a_long_jump_fades_in_at_the_target_instead_of_scrolling_through;
    {
        let start = crate::time::now();
        let mut to = ScrollTo::new();
        let far = down(VIEW.y * ScrollTo::GLIDE_VIEWPORTS + 1.0);
        let jump = to.go_from(down(0.0), far, VIEW, on(), MotionSource::Pointer, start);
        assert_eq!(jump, ScrollJump::FadeIn);
        assert_eq!(
            to.offset(start),
            None,
            "the content is at the target at once"
        );
        assert!(to.opacity(start) < 0.05, "and fades in there");
        assert!(to.is_moving(ms(start, 40)));
        let rest = to.settles_at().expect("fading");
        assert_eq!(to.opacity(rest), 1.0);
        assert!(!to.is_moving(rest));
        let mut near = ScrollTo::new();
        let three = down(VIEW.y * ScrollTo::GLIDE_VIEWPORTS);
        assert_eq!(
            near.go_from(down(0.0), three, VIEW, on(), MotionSource::Pointer, start),
            ScrollJump::Glide
        );
    }

    phase reduced_motion_lands_and_a_long_jump_still_fades;
    {
        let start = crate::time::now();
        let mut to = ScrollTo::new();
        let jump = to.go_from(
            down(0.0),
            down(500.0),
            VIEW,
            reduced(),
            MotionSource::Pointer,
            start,
        );
        assert_eq!(jump, ScrollJump::Land);
        assert_eq!(to.offset(start), None);
        assert!(!to.is_moving(start));
        let jump = to.go_from(
            down(500.0),
            down(9000.0),
            VIEW,
            reduced(),
            MotionSource::Pointer,
            start,
        );
        assert_eq!(jump, ScrollJump::FadeIn, "what is shown changed: it fades");
        assert!(to.opacity(start) < 0.05);
    }

    phase focus_walking_by_key_and_a_reveal_nobody_asked_for_land;
    {
        let start = crate::time::now();
        let mut to = ScrollTo::new();
        to.land(down(300.0));
        assert!(!to.is_moving(start));
        assert_eq!(to.offset(start), None);
        crate::time::testing::with_monotonic_time(start, || {
            note_source(MotionSource::Action);
            assert_eq!(
                to.go(down(0.0), down(300.0), VIEW, on(), start),
                ScrollJump::Land
            );
        });
        crate::time::testing::with_monotonic_time(start, || note_source(MotionSource::Pointer));
        let later = ms(start, 2_000);
        crate::time::testing::with_monotonic_time(later, || {
            assert_eq!(
                to.go(down(0.0), down(300.0), VIEW, on(), later),
                ScrollJump::Land
            );
        });
        crate::time::testing::with_monotonic_time(later, || {
            note_source(MotionSource::Pointer);
            assert_eq!(
                to.go(down(0.0), down(300.0), VIEW, on(), later),
                ScrollJump::Glide
            );
        });
    }

    phase the_settled_clock_shows_a_scroll_jump_arrived;
    {
        let start = crate::time::now();
        let mut to = ScrollTo::new();
        to.go_from(
            down(0.0),
            down(400.0),
            VIEW,
            on(),
            MotionSource::Pointer,
            start,
        );
        let _settled = testing::settled();
        assert!(!to.is_moving(start));
        assert_eq!(to.offset(start), Some(down(400.0)));
    }
}

tilo_test_env::scenario! {
    fn motion_specs_time_every_standard_motion_by_direction_source_and_reduction;

    phase reduced_motion_lands_movement_and_keeps_fades;
    {
        let now = crate::time::now();
        for spec in [
            PanelSlide::SPEC,
            Disclose::SPEC,
            WindowMotion::MOVE,
            Snap::SPEC,
        ] {
            assert!(
                spec.timing(Direction::Enter, reduced(), MotionSource::Pointer)
                    .is_instant(),
                "{spec:?}"
            );
        }
        let mut p = Presence::closed();
        p.show(true, Appear::SPEC, reduced(), MotionSource::Pointer, now);
        let fast = Motion::default().durations.fast();
        let settles = p.settles_at().expect("a popover still fades in");
        assert!(settles <= now + fast + Duration::from_millis(1));
        let mid = p.progress(ms(now, 40));
        let pose = Appear::pose(
            mid,
            Direction::Enter,
            Rect::new(0.0, 0.0, 40.0, 20.0),
            Point::new(10.0, 0.0),
            reduced(),
        );
        assert_eq!(pose.transform, vello::kurbo::Affine::IDENTITY, "no scale");
        assert!(pose.opacity > 0.0 && pose.opacity < 1.0, "but a fade");
        let drill = Drill::pose(0.4, 360.0, reduced());
        assert_eq!(drill.transform, vello::kurbo::Affine::IDENTITY);
    }

    phase a_shortcut_lands_and_context_moves_at_most_fast;
    {
        for source in [MotionSource::Keyboard, MotionSource::Action] {
            for spec in [Appear::SPEC, Drill::SPEC, PanelSlide::SPEC, Disclose::SPEC] {
                assert!(spec.timing(Direction::Enter, on(), source).is_instant());
            }
            let Timing::Spring(spring) = Snap::SPEC.timing(Direction::Enter, on(), source) else {
                panic!("a scroll into view is context and still moves");
            };
            let fast = SpringSpec::settling_within(Motion::default().durations.fast());
            assert!(spring.response <= fast.response + 1e-9);
        }
    }

    phase exits_are_quicker_than_entries_and_long_travel_takes_longer;
    {
        let spring = |t: Timing| match t {
            Timing::Spring(s) => s.response,
            Timing::Instant => 0.0,
        };
        let enter = spring(Appear::SPEC.timing(Direction::Enter, on(), MotionSource::Pointer));
        let exit = spring(Appear::SPEC.timing(Direction::Exit, on(), MotionSource::Pointer));
        assert!(exit < enter);
        let short = spring(Disclose::timing(0.0, 120.0, on(), MotionSource::Pointer));
        let tall = spring(Disclose::timing(0.0, 960.0, on(), MotionSource::Pointer));
        let slow = SpringSpec::settling_within(Motion::default().durations.slow()).response;
        assert!(tall > short && tall <= slow + 1e-9, "{short} {tall} {slow}");
    }

    phase the_standard_motions_are_one_library_every_surface_composes_from;
    {
        let now = crate::time::now();
        // One engine: every standard motion moves a value that a reversal
        // continues from where it is drawn, and that comes to rest exactly.
        for spec in routine_specs() {
            let mut p = Presence::closed();
            p.show(true, spec, on(), MotionSource::Pointer, now);
            let mid = ms(now, 40);
            let drawn = p.progress(mid);
            p.show(false, spec, on(), MotionSource::Pointer, mid);
            assert!((p.progress(mid) - drawn).abs() < 1e-9, "{spec:?} jumped");
            let rest = p.settles_at().expect("moving");
            assert_eq!(p.progress(rest), 0.0, "{spec:?} lands exactly");
            assert!(!p.is_moving(rest), "{spec:?} then costs nothing");
        }
    }

    phase standard_motion_never_makes_tilo_annoying;
    {
        let now = crate::time::now();
        let slow = Motion::default().durations.slow();
        for spec in routine_specs() {
            // Never bouncy: routine motion does not overshoot.
            let mut v = MotionValue::new(0.0_f64);
            v.set(
                1.0,
                spec.timing(Direction::Enter, on(), MotionSource::Pointer),
                now,
            );
            assert!(
                (0..800).all(|t| v.get(ms(now, t)) <= 1.0 + 1e-9),
                "{spec:?} bounces"
            );
            let enter = spec.settle_time(Direction::Enter, on(), MotionSource::Pointer);
            assert!(
                enter <= slow + Duration::from_millis(1),
                "{spec:?} takes {enter:?}"
            );
            // A key is never slower than a click.
            let keyed = spec.settle_time(Direction::Enter, on(), MotionSource::Keyboard);
            assert!(
                keyed <= enter,
                "{spec:?}: keyboard {keyed:?} vs pointer {enter:?}"
            );
            // Leaving is never slower than arriving.
            let exit = spec.settle_time(Direction::Exit, on(), MotionSource::Pointer);
            assert!(exit <= enter, "{spec:?}: exit {exit:?} vs enter {enter:?}");
            let reduced = spec.settle_time(Direction::Enter, self::reduced(), MotionSource::Pointer);
            assert!(reduced <= enter, "{spec:?}: reduced {reduced:?}");
        }
        let mut p = Presence::closed();
        for i in 0..10_u64 {
            p.show(
                i % 2 == 0,
                Appear::SPEC,
                on(),
                MotionSource::Pointer,
                ms(now, i * 5),
            );
        }
        assert!(!p.is_open());
        let settled = p.settles_at().expect("still moving");
        assert!(
            settled <= ms(now, 45) + slow,
            "ten toggles are not ten animations"
        );
    }

    phase a_token_motion_run_once_takes_exactly_its_token;
    {
        let d = Motion::default().durations;
        let spec = MotionSpec {
            enter: Pace::Fast,
            exit: Pace::Base,
            reduced: Reduced::Lands,
            shortcut: Shortcut::Lands,
        };
        assert_eq!(
            spec.settle_time(Direction::Enter, on(), MotionSource::Pointer),
            d.fast()
        );
        assert_eq!(
            spec.settle_time(Direction::Exit, on(), MotionSource::Pointer),
            d.base()
        );
        let before = spec.progress_after(
            Direction::Enter,
            on(),
            MotionSource::Pointer,
            d.fast() - Duration::from_millis(1),
        );
        assert!(before > 0.99 && before < 1.0, "{before}");
        assert_eq!(
            spec.progress_after(Direction::Enter, on(), MotionSource::Pointer, d.fast()),
            1.0
        );
    }

    phase a_workspace_switch_by_pointer_is_whole_view_motion_and_a_shortcut_lands;
    {
        let response = |t: Timing| match t {
            Timing::Spring(s) => s.response,
            Timing::Instant => 0.0,
        };
        let slow = SpringSpec::settling_within(Motion::default().durations.slow()).response;
        let pointer = response(Drill::WORKSPACE.timing(Direction::Enter, on(), MotionSource::Pointer));
        assert!(
            (pointer - slow).abs() < 1e-9,
            "toward a later workspace: slow"
        );
        let back = response(Drill::WORKSPACE.timing(Direction::Exit, on(), MotionSource::Pointer));
        assert!(back > 0.0 && back < pointer, "back is quicker");
        for source in [MotionSource::Keyboard, MotionSource::Action] {
            assert!(
                Drill::WORKSPACE
                    .timing(Direction::Enter, on(), source)
                    .is_instant()
            );
        }
        let fast = SpringSpec::settling_within(Motion::default().durations.fast()).response;
        let reduced_fade =
            response(Drill::WORKSPACE.timing(Direction::Enter, reduced(), MotionSource::Pointer));
        assert!(
            (reduced_fade - fast).abs() < 1e-9,
            "reduced: a fast cross-fade"
        );
    }
}

#[test]
fn a_hover_retargets_between_partial_sizes_without_a_wrong_way_frame() {
    let timing = ControlChange::magnify(on());
    for hz in [60, 120] {
        let start = crate::time::now();
        let tick = Duration::from_secs_f64(1.0 / f64::from(hz));
        for (rest, peak) in [(0.1, 0.7), (0.7, 0.1)] {
            let mut size = MotionValue::new(rest);
            size.follow_hover(rest, peak, timing, start);
            let painted = size.get(start + tick * 2);
            let turn = start + tick * 3;
            // Reverse partway, then try stopping just ahead of the moving tile.
            let ahead = size.get(turn);
            for goal in [(painted + rest) / 2.0, ahead + (peak - ahead) * 0.05] {
                let mut hover = size;
                hover.follow_hover(painted, goal, timing, turn);
                if (goal - ahead) * (peak - rest) > 0.0 {
                    assert!(hover.velocity(turn) * (peak - rest) > 0.0);
                }
                let mut last = painted;
                for frame in 0..=30 {
                    let next = hover.get(turn + tick * frame);
                    assert!(
                        (last.min(goal) - 1e-12..=last.max(goal) + 1e-12).contains(&next),
                        "{hz} Hz frame {frame}: {last} moved to {next} on the way to {goal}"
                    );
                    last = next;
                }
                assert!((last - goal).abs() < 1e-6);
            }
        }
    }
}

tilo_test_env::scenario! {
    fn a_motion_value_keeps_its_curve_through_reversal_deferral_shift_and_capture;

    phase a_reversal_continues_from_the_drawn_position_and_velocity;
    {
        let start = crate::time::now();
        let mut v = MotionValue::new(0.0_f64);
        v.set(100.0, base_timing(), start);
        let flip = ms(start, 60);
        let before = v.get(flip);
        let speed_before = v.velocity(flip);
        assert!(before > 5.0 && before < 95.0, "mid-flight: {before}");
        assert!(speed_before > 0.0);
        v.set(0.0, base_timing(), flip);
        assert!(
            (v.get(flip) - before).abs() < 1e-9,
            "no jump at the reversal"
        );
        assert!(
            (v.velocity(flip) - speed_before).abs() < 1e-6,
            "the velocity carries across the reversal"
        );
        let next = start + Duration::from_micros(60_000 + 8_333);
        assert!(v.get(next) > before);
        assert!(v.velocity(next) < speed_before);
    }

    phase repeated_requests_collapse_into_one_motion;
    {
        let start = crate::time::now();
        let mut v = MotionValue::new(0.0_f64);
        v.set(1.0, base_timing(), start);
        let settles = v.settles_at();
        for step in 1..10 {
            v.set(1.0, base_timing(), ms(start, step * 5));
        }
        assert_eq!(
            v.settles_at(),
            settles,
            "the same target never restarts the curve"
        );
    }

    phase the_curve_is_the_same_at_any_frame_rate;
    {
        let start = crate::time::now();
        let mut a = MotionValue::new(Rect::new(0.0, 0.0, 10.0, 10.0));
        a.set(Rect::new(300.0, 40.0, 700.0, 500.0), base_timing(), start);
        // Sampled at 30, 60 and 144 Hz, or once after a stall: what a frame at a
        // given instant shows does not depend on the frames before it.
        let probe = ms(start, 100);
        let direct = a.get(probe);
        for hz in [30_u32, 60, 144] {
            let b = a;
            let frame = Duration::from_secs(1) / hz;
            let mut t = start;
            while t < probe {
                let _ = b.get(t);
                t += frame;
            }
            assert_eq!(b.get(probe), direct, "{hz} Hz");
        }
    }

    phase a_settled_motion_is_exactly_at_rest_and_asks_for_nothing;
    {
        let start = crate::time::now();
        let mut v = MotionValue::new(Point::new(0.0, 0.0));
        v.set(Point::new(400.0, -120.0), base_timing(), start);
        let settles = v.settles_at().expect("moving");
        assert!(v.is_moving(start));
        assert!(
            settles <= ms(start, 400),
            "a base motion is done well within slow"
        );
        assert!(!v.is_moving(settles));
        assert_eq!(v.get(settles), Point::new(400.0, -120.0), "lands exactly");
        assert_eq!(v.velocity(settles), Point::new(0.0, 0.0));
        let mut rest = MotionValue::new(3.0_f64);
        rest.set(3.0, base_timing(), start);
        assert_eq!(rest.settles_at(), None, "nothing to do costs nothing");
    }

    phase a_deferred_motion_resumes_where_it_stood;
    {
        let now = crate::time::now();
        let mut v = MotionValue::new(0.0_f64);
        v.set(1.0, base_timing(), now);
        let at = ms(now, 40);
        let drawn = v.get(at);
        v.defer(Duration::from_millis(100));
        assert!(
            (v.get(ms(now, 140)) - drawn).abs() < 1e-9,
            "the wait was not progress"
        );
    }

    phase the_settled_clock_reads_every_motion_at_its_end;
    {
        let start = crate::time::now();
        let mut v = MotionValue::new(0.0_f64);
        v.set(100.0, base_timing(), start);
        assert!(v.is_moving(ms(start, 10)));
        {
            let _settled = testing::settled();
            assert!(testing::is_settled());
            assert!(
                !v.is_moving(ms(start, 10)),
                "moving motions read as arrived"
            );
            assert!((v.get(ms(start, 10)) - 100.0).abs() < f64::EPSILON);
            assert!(!frames_wanted(start), "and ask for no frames");
        }
        assert!(
            !testing::is_settled(),
            "dropping the guard restores the clock"
        );
        assert!(v.is_moving(ms(start, 10)));
    }

    phase a_coast_keeps_the_release_speed_and_stops_where_the_fling_projects;
    {
        let start = crate::time::now();
        let (from, velocity) = (100.0, 2400.0);
        let rest = Snap::rest_for(from, velocity, on());
        let timing = Snap::COAST.timing(Direction::Enter, on(), MotionSource::Gesture);
        let mut v = MotionValue::new(from).with_tolerance(0.25);
        v.release(rest, velocity, timing, start);
        assert!(
            (v.velocity(start) - velocity).abs() < 1e-6,
            "it leaves at the fingers' speed"
        );
        // The speed decays exponentially at the coast's rate: after one coast
        // time it is down to 1/e, and it never turns back.
        let coast = Duration::from_millis(u64::from(Motion::default().gesture.fling_projection_ms));
        let after = v.velocity(start + coast);
        assert!(
            (after - velocity / std::f64::consts::E).abs() < 1.0,
            "{after} after one coast time"
        );
        let mut last = from;
        let settles = v.settles_at().expect("a throw coasts");
        let mut t = start;
        while t < settles {
            let x = v.get(t);
            assert!(
                x >= last && x <= rest + 1e-9,
                "no overshoot, no turning back"
            );
            last = x;
            t += Duration::from_millis(4);
        }
        assert_eq!(v.get(settles), rest, "it comes to rest on the projection");
        for source in [MotionSource::Keyboard, MotionSource::Action] {
            assert!(
                Snap::COAST
                    .timing(Direction::Enter, on(), source)
                    .is_instant()
            );
        }
        assert!(
            Snap::COAST
                .timing(Direction::Enter, reduced(), MotionSource::Gesture)
                .is_instant(),
            "reduced motion: a fling stops where the fingers left it"
        );
    }

    phase a_motion_shifted_with_its_frame_keeps_its_path_on_screen;
    {
        let start = crate::time::now();
        let mut v = MotionValue::new(0.0_f64).with_tolerance(0.25);
        v.set(300.0, base_timing(), start);
        let mid = ms(start, 50);
        let (was, speed) = (v.get(mid), v.velocity(mid));
        let settles = v.settles_at();
        v.shift_by(-120.0);
        assert!((v.get(mid) - (was - 120.0)).abs() < 1e-9);
        assert!((v.velocity(mid) - speed).abs() < 1e-9);
        assert_eq!(v.target(), 180.0);
        assert_eq!(v.settles_at(), settles, "the same motion, not a new one");
    }

    phase a_capture_samples_a_motion_at_a_chosen_point_of_its_run;
    {
        let start = crate::time::now();
        let mut v = MotionValue::new(0.0_f64).with_tolerance(0.25);
        v.set(300.0, base_timing(), start);
        let at = Duration::from_millis(70);
        let (x, dx) = v.sampled_after(at);
        assert!((x - v.get(start + at)).abs() < 1e-9);
        assert!((dx - v.velocity(start + at)).abs() < 1e-9);
        {
            let _settled = testing::settled();
            assert_eq!(v.get(start + at), 300.0);
            assert_eq!(v.sampled_after(at).0, x);
        }
        v.snap(40.0);
        assert_eq!(
            v.sampled_after(at),
            (40.0, 0.0),
            "at rest it is where it rests"
        );
    }
}

tilo_test_env::scenario! {
    fn a_window_comes_out_of_the_control_that_asked_for_it_and_goes_back_into_it;

    phase a_window_starts_as_a_mark_at_the_control_and_grows_into_its_frame;
    {
        let frame = Rect::new(400.0, 100.0, 1000.0, 500.0);
        let control = Point::new(40.0, 900.0);
        let start = WindowMotion::flying_pose(0.0, frame, control, on());
        let mark = start.drawn_rect(frame);
        assert!(start.opacity < 0.05, "it starts faint: {start:?}");
        assert!(mark.width() < frame.width() / 3.0, "as small as an icon: {mark:?}");
        assert!(
            (mark.center() - control).hypot() < 1.0,
            "out of the control the person pressed: {mark:?}"
        );
        for large in [Rect::new(0., 0., 3840., 2160.), Rect::new(0., 0., 100., 900.)] {
            let icon = WindowMotion::flying_pose(0., large, control, on()).drawn_rect(large);
            assert!(icon.width().max(icon.height()) <= 57.0);
            assert!((icon.width() / icon.height() - large.width() / large.height()).abs() < 0.001);
        }
        let half = WindowMotion::flying_pose(0.5, frame, control, on()).drawn_rect(frame);
        assert!(half.width() > mark.width() && half.width() < frame.width(), "{half:?}");
        assert!(
            half.center().x > mark.center().x && half.center().y < mark.center().y,
            "it travels from the dock to its frame: {half:?}"
        );
        assert!(
            WindowMotion::flying_pose(1.0, frame, control, on()).is_rest(),
            "and it rests exactly where it is laid out"
        );
    }

    phase leaving_is_the_same_flight_back_into_the_control;
    {
        let frame = Rect::new(400.0, 100.0, 1000.0, 500.0);
        let control = Point::new(40.0, 900.0);
        let leaving = WindowMotion::flying_pose(0.2, frame, control, on());
        assert!(leaving.opacity < 0.7, "it fades on the way: {leaving:?}");
        let mark = leaving.drawn_rect(frame);
        assert!(mark.center().x < frame.center().x && mark.center().y > frame.center().y);
    }

    phase reduced_motion_fades_it_where_it_stands;
    {
        let frame = Rect::new(400.0, 100.0, 1000.0, 500.0);
        let half = WindowMotion::flying_pose(0.5, frame, Point::new(40.0, 900.0), reduced());
        assert_eq!(half.transform, vello::kurbo::Affine::IDENTITY, "it does not travel");
        assert!(half.opacity > 0.0 && half.opacity < 1.0, "but it fades");
    }
}
