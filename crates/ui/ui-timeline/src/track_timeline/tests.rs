//! What each gesture on the timeline reports, where it lines up, and what a reader is told.
//!
//! Every gesture is driven through the widget's own event handling, over the places the
//! accessibility tree puts the playhead, the tracks and their spans, so a test presses, drags,
//! turns the wheel and types where a person would.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::float_cmp,
    reason = "in a test these are the assertion; the times compared are exact grid values"
)]

use winit::event::{DeviceId, ElementState, TouchPhase, WindowEvent};
use winit::keyboard::{Key, ModifiersState, NamedKey};

use super::*;
use tilo_ui_base::a11y::{AccessBounds, AccessNode, Role};
use tilo_ui_base::synthetic_input::{
    cursor_moved, key_event, keyboard_input, mouse_press, mouse_release, mouse_wheel,
};
use tilo_ui_base::theme::Theme;
use tilo_ui_base::widget::Widget;
use tilo_ui_base::{
    component::Described, component::Event, component::Fired, component::Intent, component::Value,
};
use tilo_ui_controls::testing::Dispatch;
use tilo_ui_drawing::Ink;
use vello::kurbo::{Point, Rect};

fn area() -> Rect {
    Rect::new(0.0, 0.0, 1132.0, 400.0)
}

fn on(queue: &tilo_ui_base::Intents<Fired>, key: &str, event: &str) -> Event {
    Event::View(Intent::new(queue, key, event))
}

fn span(
    queue: &tilo_ui_base::Intents<Fired>,
    key: &str,
    start: f64,
    length: f64,
) -> TimelineSpanProps {
    TimelineSpanProps {
        key: key.into(),
        label: Some(key.to_uppercase()),
        start,
        length,
        tone: Ink::Accent,
        pressed: on(queue, key, "pressed"),
        moved: on(queue, key, "moved"),
        trimmed: on(queue, key, "trimmed"),
        ..TimelineSpanProps::default()
    }
}

fn track(
    queue: &tilo_ui_base::Intents<Fired>,
    key: &str,
    spans: Vec<TimelineSpanProps>,
) -> TimelineTrackProps {
    TimelineTrackProps {
        key: key.into(),
        label: Some(key.into()),
        spans,
        toggled_mute: on(queue, key, "toggled_mute"),
        toggled_lock: on(queue, key, "toggled_lock"),
        ..TimelineTrackProps::default()
    }
}

/// A cut of 20 seconds across 1000 pixels (50 a second) at 30 frames a second: V1 holds `a`
/// from 2 s to 6 s and `b` from 10 s to 14 s, A1 holds `c` from 0 s to 4 s, and a marker at 8 s.
fn cut(queue: &tilo_ui_base::Intents<Fired>) -> TrackTimelineProps {
    TrackTimelineProps {
        label: Some("The cut".into()),
        span: 20.0,
        playhead: 1.0,
        length: 14.0,
        step: 1.0 / 30.0,
        tracks: vec![
            track(
                queue,
                "v1",
                vec![span(queue, "a", 2.0, 4.0), span(queue, "b", 10.0, 4.0)],
            ),
            track(queue, "a1", vec![span(queue, "c", 0.0, 4.0)]),
        ],
        markers: vec![TimelineMarkerProps {
            key: "m".into(),
            label: Some("Beat".into()),
            at: 8.0,
            moved: on(queue, "m", "moved"),
            pressed: on(queue, "m", "pressed"),
            ..TimelineMarkerProps::default()
        }],
        scrub: on(queue, "cut", "scrub"),
        seek: on(queue, "cut", "seek"),
        zoomed: on(queue, "cut", "zoomed"),
        scrolled: on(queue, "cut", "scrolled"),
        press: on(queue, "cut", "press"),
        ..TrackTimelineProps::default()
    }
}

fn laid(props: TrackTimelineProps) -> TrackTimeline {
    let mut timeline = TrackTimeline::from_props("cut", props);
    timeline.layout_for(area(), &Theme::dark());
    timeline
}

fn root(timeline: &TrackTimeline) -> AccessNode {
    timeline
        .accessibility()
        .expect("the timeline says what it is")
}

fn group<'a>(root: &'a AccessNode, name: &str) -> &'a AccessNode {
    root.children
        .iter()
        .find(|node| node.role == Role::Group && node.name.as_deref() == Some(name))
        .unwrap_or_else(|| panic!("no group named {name}"))
}

/// Where the ruler and the lane stand, over the ruler node's bounds: the lane shows `span`
/// seconds from left to right, so a time is a place on it.
#[derive(Clone, Copy)]
struct Lane {
    x0: f64,
    width: f64,
    span: f64,
}

impl Lane {
    fn of(timeline: &TrackTimeline, span: f64) -> Self {
        let root = root(timeline);
        let ruler = ruler(&root);
        Self {
            x0: ruler.x0,
            width: ruler.x1 - ruler.x0,
            span,
        }
    }

    fn x(self, t: f64) -> f64 {
        self.x0 + t / self.span * self.width
    }

    fn time_at(self, x: f64) -> f64 {
        (x - self.x0) / self.width * self.span
    }
}

fn ruler(root: &AccessNode) -> AccessBounds {
    root.children[0]
        .bounds
        .expect("the playhead's ruler stands")
}

fn row_center(timeline: &TrackTimeline, name: &str) -> f64 {
    let root = root(timeline);
    let bounds = group(&root, name).bounds.expect("a track stands");
    (bounds.y0 + bounds.y1) / 2.0
}

fn send(timeline: &mut TrackTimeline, event: WindowEvent) {
    Dispatch::new().send(timeline, &event);
}

fn send_with(timeline: &mut TrackTimeline, event: WindowEvent, modifiers: ModifiersState) {
    Dispatch::new().modifiers(modifiers).send(timeline, &event);
}

fn drag(timeline: &mut TrackTimeline, from: Point, to: Point) {
    send(timeline, cursor_moved(from.x, from.y));
    send(timeline, mouse_press());
    let mid = Point::new((from.x + to.x) / 2.0, (from.y + to.y) / 2.0);
    send(timeline, cursor_moved(mid.x, mid.y));
    send(timeline, cursor_moved(to.x, to.y));
    send(timeline, mouse_release());
}

fn press(timeline: &mut TrackTimeline, at: Point, modifiers: ModifiersState) {
    send(timeline, cursor_moved(at.x, at.y));
    send_with(timeline, mouse_press(), modifiers);
    // The keys held at the press are still held when the hand lets go.
    send_with(timeline, mouse_release(), modifiers);
}

fn key(timeline: &mut TrackTimeline, k: Key, modifiers: ModifiersState) {
    let text = match &k {
        Key::Character(c) => Some(c.clone()),
        _ => None,
    };
    let event = keyboard_input(key_event(k, text, ElementState::Pressed));
    send_with(timeline, event, modifiers);
}

fn floats(value: Option<&Value>) -> Vec<f64> {
    match value {
        Some(Value::List(parts)) => parts
            .iter()
            .filter_map(|v| match v {
                Value::Float(f) => Some(*f),
                _ => None,
            })
            .collect(),
        Some(Value::Float(f)) => vec![*f],
        other => panic!("not numbers: {other:?}"),
    }
}

tilo_test_env::scenario! {
    fn a_track_timeline_reports_each_gesture_as_the_change_it_names;

    phase the_lane_is_fifty_pixels_a_second_right_of_the_headers;
    {
        let queue = tilo_ui_base::Intents::default();
        let timeline = laid(cut(&queue));
        let lane = Lane::of(&timeline, 20.0);
        assert!((lane.width / 20.0 - 50.0).abs() < 1e-9, "{}", lane.width / 20.0);
        assert!(lane.x0 > area().x0, "the lane stands right of the headers");
        assert!((lane.time_at(lane.x(7.5)) - 7.5).abs() < 1e-9);
    }

    phase dragging_a_span_moves_it_and_lines_it_up_with_a_neighbour;
    {
        let queue = tilo_ui_base::Intents::default();
        let mut timeline = laid(cut(&queue));
        let lane = Lane::of(&timeline, 20.0);
        let y = row_center(&timeline, "v1");
        // Grab `a` at 4 s, two seconds in, and let go so its end lands 3 px short of `b`'s start
        // at 10 s: it lines up with `b`.
        let to = lane.x(8.0) - 3.0;
        let (from, to) = (Point::new(lane.x(4.0), y), Point::new(to, y));
        drag(&mut timeline, from, to);
        let fired = queue.take();
        assert_eq!(fired.len(), 1, "{fired:?}");
        assert_eq!((fired[0].key.as_str(), fired[0].event.as_str()), ("a", "moved"));
        assert_eq!(
            fired[0].value,
            Some(Value::List(vec![Value::Float(6.0), Value::Text("v1".into())])),
            "its end met b's start"
        );
    }

    phase a_free_drag_lands_on_the_frame_grid_and_another_track;
    {
        let queue = tilo_ui_base::Intents::default();
        let mut timeline = laid(cut(&queue));
        let lane = Lane::of(&timeline, 20.0);
        // `b` from 12 s dragged down to A1, to 16.01 s: nothing near, so the nearest frame.
        let from = Point::new(lane.x(12.0), row_center(&timeline, "v1"));
        let to = Point::new(lane.x(18.01), row_center(&timeline, "a1"));
        drag(&mut timeline, from, to);
        let fired = queue.take();
        assert_eq!(fired.len(), 1, "{fired:?}");
        assert_eq!(fired[0].event, "moved");
        let Some(Value::List(parts)) = &fired[0].value else {
            panic!("{fired:?}");
        };
        let Value::Float(start) = parts[0] else { panic!() };
        assert!(((start * 30.0) - (start * 30.0).round()).abs() < 1e-6, "on a frame: {start}");
        assert!((start - 16.0).abs() < 0.05, "{start}");
        assert_eq!(parts[1], Value::Text("a1".into()), "it moved onto A1");
    }

    phase dragging_an_edge_trims_the_span;
    {
        let queue = tilo_ui_base::Intents::default();
        let mut timeline = laid(cut(&queue));
        let lane = Lane::of(&timeline, 20.0);
        let y = row_center(&timeline, "v1");
        // `a`'s trailing edge, at 6 s, dragged to the marker at 8 s.
        let (from, to) = (Point::new(lane.x(6.0) - 2.0, y), Point::new(lane.x(8.0) + 4.0, y));
        drag(&mut timeline, from, to);
        let fired = queue.take();
        assert_eq!(fired.len(), 1, "{fired:?}");
        assert_eq!((fired[0].key.as_str(), fired[0].event.as_str()), ("a", "trimmed"));
        let got = floats(fired[0].value.as_ref());
        assert!((got[0] - 2.0).abs() < 1e-9 && (got[1] - 6.0).abs() < 0.04, "{got:?}");
        // Its leading edge, at 2 s, dragged to the playhead at 1 s.
        let (from, to) = (Point::new(lane.x(2.0) + 2.0, y), Point::new(lane.x(1.0) + 3.0, y));
        drag(&mut timeline, from, to);
        let fired = queue.take();
        assert_eq!(fired[0].event, "trimmed");
        let got = floats(fired[0].value.as_ref());
        assert_eq!(got, vec![1.0, 5.0], "it starts at the playhead, its end where it was");
    }

    phase a_press_on_a_span_carries_its_place_on_the_track;
    {
        let queue = tilo_ui_base::Intents::default();
        let mut timeline = laid(cut(&queue));
        let lane = Lane::of(&timeline, 20.0);
        let at = Point::new(lane.x(11.0), row_center(&timeline, "v1"));
        press(&mut timeline, at, ModifiersState::SHIFT);
        let fired = queue.take();
        assert_eq!(fired.len(), 1, "{fired:?}");
        assert_eq!((fired[0].key.as_str(), fired[0].event.as_str()), ("b", "pressed"));
        assert_eq!(fired[0].value, Some(Value::Int(1)), "b is the second span on V1");
    }

    phase the_ruler_seeks_and_a_drag_along_it_scrubs;
    {
        let queue = tilo_ui_base::Intents::default();
        let mut timeline = laid(cut(&queue));
        let lane = Lane::of(&timeline, 20.0);
        let ruler = ruler(&root(&timeline));
        let y = ruler.y1 - 2.0;
        let (from, to) = (Point::new(lane.x(3.0), y), Point::new(lane.x(5.0), y));
        drag(&mut timeline, from, to);
        let fired = queue.take();
        assert!(fired.iter().any(|f| f.event == "scrub"), "{fired:?}");
        let last = fired.last().unwrap();
        assert_eq!(last.event, "seek");
        assert_eq!(floats(last.value.as_ref()), vec![5.0]);
    }

    phase the_touch_ruler_seeks_right_up_to_the_audio_track;
    {
        use tilo_ui_base::interaction::InteractionEnvironment;
        let touch = InteractionEnvironment::TOUCH;
        for theme in [Theme::light(), Theme::dark()] {
            for scale in [1.0, 1.5] {
                let queue = tilo_ui_base::Intents::default();
                let mut props = cut(&queue);
                props.tracks.remove(0);
                let mut timeline = laid(props);
                timeline.layout_for(area(), &theme.clone().with_text_scale(scale).for_pointer(touch));
                let tree = root(&timeline);
                let bounds = ruler(&tree);
                assert!(bounds.y1 - bounds.y0 >= f64::from(touch.minimum_target()));
                assert!(bounds.y1 <= group(&tree, "a1").bounds.unwrap().y0);
                let marker = tree.children.iter().find(|node| node.name.as_deref() == Some("Beat"))
                    .and_then(|node| node.bounds).unwrap();
                assert!(marker.x1 - marker.x0 >= f64::from(touch.minimum_target()));
                assert!(marker.y1 - marker.y0 >= f64::from(touch.minimum_target()));
                let corner = Point::new(marker.x0 + 0.5, marker.y1 - 0.5);
                press(&mut timeline, corner, ModifiersState::empty());
                let fired = queue.take();
                assert_eq!(fired.len(), 1, "{fired:?}");
                assert_eq!((fired[0].key.as_str(), fired[0].event.as_str()), ("m", "pressed"));
                let lane = Lane::of(&timeline, 20.0);
                let to = Point::new(corner.x + lane.x(12.0) - lane.x(8.0), corner.y);
                drag(&mut timeline, corner, to);
                let fired = queue.take();
                assert_eq!(fired.len(), 1, "{fired:?}");
                assert_eq!((fired[0].key.as_str(), fired[0].event.as_str()), ("m", "moved"));
                assert!((floats(fired[0].value.as_ref())[0] - 12.0).abs() < 0.04);
                let x = Lane::of(&timeline, 20.0).x(2.0);
                press(&mut timeline, Point::new(x, bounds.y1 - 0.5), ModifiersState::empty());
                assert_eq!(queue.take().last().unwrap().event, "seek");
                let y = row_center(&timeline, "a1");
                // The playhead now owns the two-second position, even on the track.
                let inside_clip = Lane::of(&timeline, 20.0).x(3.0);
                press(&mut timeline, Point::new(inside_clip, y), ModifiersState::empty());
                let fired = queue.take();
                assert_eq!(fired.len(), 1, "{fired:?}");
                assert_eq!((fired[0].key.as_str(), fired[0].event.as_str()), ("c", "pressed"));
            }
        }
    }

    phase a_marker_drags_along_the_ruler;
    {
        let queue = tilo_ui_base::Intents::default();
        let mut timeline = laid(cut(&queue));
        let lane = Lane::of(&timeline, 20.0);
        let root = root(&timeline);
        let marker = root
            .children
            .iter()
            .find(|node| node.name.as_deref() == Some("Beat"))
            .and_then(|node| node.bounds)
            .expect("the marker stands");
        let from = Point::new(lane.x(8.0) + 1.0, (marker.y0 + marker.y1) / 2.0);
        let (from, to) = (from, Point::new(lane.x(12.5) + 1.0, from.y));
        drag(&mut timeline, from, to);
        let fired = queue.take();
        assert_eq!(fired.len(), 1, "{fired:?}");
        assert_eq!((fired[0].key.as_str(), fired[0].event.as_str()), ("m", "moved"));
        assert!((floats(fired[0].value.as_ref())[0] - 12.5).abs() < 0.04);
    }

    phase a_locked_track_holds_its_spans_still;
    {
        let queue = tilo_ui_base::Intents::default();
        let mut props = cut(&queue);
        props.tracks[0].locked = true;
        let mut timeline = laid(props);
        let lane = Lane::of(&timeline, 20.0);
        let y = row_center(&timeline, "v1");
        let (from, to) = (Point::new(lane.x(4.0), y), Point::new(lane.x(7.0), y));
        drag(&mut timeline, from, to);
        let fired = queue.take();
        assert!(
            fired.iter().all(|f| f.event == "pressed"),
            "a locked span is only pressed: {fired:?}"
        );
    }

    phase the_header_toggles_report_their_new_state;
    {
        let queue = tilo_ui_base::Intents::default();
        let mut timeline = laid(cut(&queue));
        let root = root(&timeline);
        let mute = group(&root, "a1")
            .children
            .iter()
            .find(|node| node.role == Role::ToggleButton)
            .and_then(|node| node.bounds)
            .expect("a1 offers its mute and lock toggles");
        let at = Point::new((mute.x0 + mute.x1) / 2.0, (mute.y0 + mute.y1) / 2.0);
        press(&mut timeline, at, ModifiersState::empty());
        assert_eq!(
            queue.take(),
            [tilo_ui::component_testing::fired("a1", "toggled_mute", Some(Value::Bool(true)))]
        );
    }

    phase keys_move_the_focus_nudge_a_span_and_step_the_playhead;
    {
        let queue = tilo_ui_base::Intents::default();
        let mut timeline = laid(cut(&queue));
        // Focus starts at the playhead; down reaches V1's span nearest it, `a`.
        timeline.set_focus(true);
        key(&mut timeline, Key::Named(NamedKey::ArrowDown), ModifiersState::empty());
        key(&mut timeline, Key::Named(NamedKey::ArrowRight), ModifiersState::ALT);
        let fired = queue.take();
        assert_eq!(fired.len(), 1, "{fired:?}");
        assert_eq!((fired[0].key.as_str(), fired[0].event.as_str()), ("a", "moved"));
        let got = floats(fired[0].value.as_ref());
        assert!((got[0] - (2.0 + 1.0 / 30.0)).abs() < 1e-9, "one frame later: {got:?}");
        key(&mut timeline, Key::Character(".".into()), ModifiersState::empty());
        let fired = queue.take();
        assert_eq!(fired.last().unwrap().event, "seek");
        assert!((floats(fired.last().unwrap().value.as_ref())[0] - (1.0 + 1.0 / 30.0)).abs() < 1e-9);
    }

    phase zooming_keeps_the_moment_under_the_pointer;
    {
        let queue = tilo_ui_base::Intents::default();
        let mut timeline = laid(cut(&queue));
        let lane = Lane::of(&timeline, 20.0);
        let pointer = lane.x(10.0);
        let ruler = ruler(&root(&timeline));
        send(&mut timeline, cursor_moved(pointer, (ruler.y0 + ruler.y1) / 2.0));
        send_with(&mut timeline, mouse_wheel(0.0, 1.0), ModifiersState::CONTROL);
        let fired = queue.take();
        let zoom = fired.iter().find(|f| f.event == "zoomed").expect("zoomed");
        assert_eq!(floats(zoom.value.as_ref()), vec![16.0]);
        assert!(fired.iter().any(|f| f.event == "scrolled"));
    }

    phase a_pinch_scales_the_lane_about_the_pointer;
    {
        let queue = tilo_ui_base::Intents::default();
        let mut timeline = laid(cut(&queue));
        let lane = Lane::of(&timeline, 20.0);
        let pointer = lane.x(10.0);
        let ruler = ruler(&root(&timeline));
        send(&mut timeline, cursor_moved(pointer, (ruler.y0 + ruler.y1) / 2.0));
        // Fingers apart: a delta of one halves what the lane shows.
        send(
            &mut timeline,
            WindowEvent::PinchGesture {
                device_id: DeviceId::dummy(),
                delta: 1.0,
                phase: TouchPhase::Moved,
            },
        );
        let fired = queue.take();
        let zoom = fired.iter().find(|f| f.event == "zoomed").expect("zoomed");
        assert_eq!(floats(zoom.value.as_ref()), vec![10.0], "twice as close");
    }

    phase the_wheel_scrolls_the_lane;
    {
        let queue = tilo_ui_base::Intents::default();
        let mut timeline = laid(cut(&queue));
        let lane = Lane::of(&timeline, 20.0);
        let ruler = ruler(&root(&timeline));
        send(&mut timeline, cursor_moved(lane.x(10.0), (ruler.y0 + ruler.y1) / 2.0));
        // A wheel turn toward the start shows later time, and the lane says where it stands.
        send(&mut timeline, mouse_wheel(-1.0, 0.0));
        let fired = queue.take();
        let scrolled = fired.iter().find(|f| f.event == "scrolled").expect("the lane scrolled");
        assert!(floats(scrolled.value.as_ref())[0] > 0.0);
        // And a second turn goes on from there.
        send(&mut timeline, mouse_wheel(-1.0, 0.0));
        let more = queue.take();
        let again = more.iter().find(|f| f.event == "scrolled").expect("a second scroll");
        assert!(floats(again.value.as_ref())[0] > floats(scrolled.value.as_ref())[0]);
    }

    phase shift_on_an_empty_stretch_keeps_the_selection;
    {
        let queue = tilo_ui_base::Intents::default();
        let mut timeline = laid(cut(&queue));
        let lane = Lane::of(&timeline, 20.0);
        // V1 after `b` (which ends at 14 s) is empty.
        let empty = Point::new(lane.x(16.0), row_center(&timeline, "v1"));
        press(&mut timeline, empty, ModifiersState::SHIFT);
        assert!(queue.take().is_empty(), "Shift adds nothing and clears nothing");
        let at = Point::new(lane.x(16.0), row_center(&timeline, "v1"));
        press(&mut timeline, at, ModifiersState::empty());
        let fired = queue.take();
        assert_eq!(fired.len(), 1, "{fired:?}");
        assert_eq!((fired[0].key.as_str(), fired[0].event.as_str()), ("cut", "press"));
    }

    phase a_reader_hears_the_playhead_the_tracks_and_their_spans;
    {
        let queue = tilo_ui_base::Intents::default();
        let timeline = laid(cut(&queue));
        let root = root(&timeline);
        assert_eq!(root.name.as_deref(), Some("The cut"));
        let playhead = &root.children[0];
        assert_eq!(playhead.role, Role::Slider);
        assert_eq!(playhead.value.as_deref(), Some("0:01.0"));
        let v1 = group(&root, "v1");
        let spans: Vec<_> = v1
            .children
            .iter()
            .filter(|node| node.role == Role::Button)
            .map(|node| (node.name.clone().unwrap_or_default(), node.value.clone().unwrap_or_default()))
            .collect();
        assert_eq!(spans.len(), 2, "{spans:?}");
        assert_eq!(spans[0].0, "A");
        assert!(spans[0].1.contains("0:02.0") && spans[0].1.contains("0:06.0"), "{spans:?}");
        assert!(
            v1.children.iter().any(|node| node.role == Role::ToggleButton),
            "its mute and lock toggles"
        );
    }

    phase ten_thousand_spans_name_only_the_ones_in_view;
    {
        let queue = tilo_ui_base::Intents::default();
        let mut props = cut(&queue);
        props.tracks[0].spans = (0..10_000)
            .map(|i| span(&queue, &format!("s{i}"), f64::from(i) * 2.0, 1.5))
            .collect();
        let timeline = laid(props);
        let root = root(&timeline);
        let v1 = group(&root, "v1");
        let named = v1.children.iter().filter(|node| node.role == Role::Button).count();
        assert!((10..=12).contains(&named), "{named}");
    }
}

#[test]
fn the_ruler_keeps_its_labels_apart_at_every_zoom() {
    for px_per_second in [0.01, 0.5, 3.0, 50.0, 400.0, 2000.0] {
        let (major, minor) = tick_steps(px_per_second);
        assert!(
            major * px_per_second >= 72.0 || major == 7200.0,
            "{px_per_second}: {major}"
        );
        assert!(minor < major && minor > 0.0);
    }
    assert_eq!(timecode(65.5, true), "1:05.5");
    assert_eq!(timecode(3661.0, false), "1:01:01");
    assert_eq!(on_grid(1.016, 1.0 / 30.0), 1.0);
    assert_eq!(snap_target(5.1, &[0.0, 5.0, 6.0], 0.2), Some(5.0));
    assert_eq!(snap_target(5.5, &[0.0, 5.0, 6.0], 0.2), None);
}
