use super::*;
use tilo_ui_base::interaction::TouchPointerEmulator;
use tilo_ui_base::synthetic_input::{cursor_moved, mouse_press, mouse_release};
use vello::kurbo::Point;
use winit::event::{DeviceId, Touch, TouchPhase};

fn finger(reader: &mut Reading, emulator: &mut TouchPointerEmulator, phase: TouchPhase, at: Point) {
    let touch = Touch {
        device_id: DeviceId::dummy(),
        phase,
        location: winit::dpi::PhysicalPosition::new(at.x, at.y),
        force: None,
        id: 1,
    };
    for event in emulator.events_claimed(&touch, |p| reader.touch_claim(Point::new(p.x, p.y))) {
        dispatch(reader, &event.window_event(touch.device_id));
    }
}

#[test]
fn a_swipe_follows_the_finger_and_only_lifting_commits_a_spread() {
    use TouchPhase::{Ended, Moved, Started};
    for mode in [ReadingMode::Paged, ReadingMode::TwoUp] {
        let (mut book, queue) = reader(&long_text(), None);
        book.mode = mode;
        lay_out(&mut book, 800.0, 360.0).unwrap();
        let _ = queue.take();
        let mut hand = TouchPointerEmulator::default();
        finger(&mut book, &mut hand, Started, Point::new(610.0, 140.0));
        finger(&mut book, &mut hand, Moved, Point::new(410.0, 144.0));
        assert_eq!(book.slide_offset(0.0), Some(0.25));
        lay_out(&mut book, 800.0, 360.0).unwrap();
        assert_eq!(book.page, 0);
        assert!(queue.take().is_empty());
        finger(&mut book, &mut hand, Ended, Point::new(410.0, 144.0));
        assert_eq!(book.page, 1);
        assert_eq!(book.slide_offset(0.0), Some(-0.75));
        assert_eq!(queue.take().len(), 1);
        finger(&mut book, &mut hand, Started, Point::new(80.0, 150.0));
        finger(&mut book, &mut hand, Moved, Point::new(380.0, 152.0));
        finger(&mut book, &mut hand, Ended, Point::new(380.0, 152.0));
        assert_eq!(book.page, 0);
        assert_eq!(queue.take().len(), 1);
    }
}

#[test]
fn short_flicks_turn_but_holds_and_pulling_back_keep_the_passage() {
    use TouchPhase::{Cancelled, Ended, Moved, Started};
    use std::time::Duration;
    use tilo_ui_base::motion::{frame_now, pin_frame_at};
    let (mut book, queue) = reader(&long_text(), None);
    lay_out(&mut book, 480.0, 360.0).unwrap();
    let _ = queue.take();
    let mut hand = TouchPointerEmulator::default();
    let start = frame_now();
    let mut touch = |ms, phase, x| {
        let _frame = pin_frame_at(start + Duration::from_millis(ms));
        finger(&mut book, &mut hand, phase, Point::new(x, 120.0));
    };
    for (begin, second, end, phase) in [
        (0, 24, 200, Ended),    // hold
        (300, 460, 466, Ended), // isolated move after a pause
        (500, 524, 528, Cancelled),
    ] {
        touch(begin, Started, 320.0);
        touch(begin + 12, Moved, 300.0);
        touch(second, Moved, 275.0);
        touch(end, phase, 275.0);
        assert!(queue.take().is_empty());
    }
    // Still beyond the distance threshold, but moving decisively back.
    touch(600, Started, 320.0);
    touch(620, Moved, 135.0);
    touch(636, Moved, 165.0);
    touch(652, Moved, 198.0);
    touch(656, Ended, 198.0);
    assert!(queue.take().is_empty());
    for (begin, sign) in [(700, -1.0), (800, 1.0)] {
        touch(begin, Started, 320.0);
        touch(begin + 12, Moved, 320.0 + sign * 20.0);
        touch(begin + 24, Moved, 320.0 + sign * 45.0);
        touch(begin + 28, Ended, 320.0 + sign * 45.0);
        assert_eq!(queue.take().len(), 1);
    }
    assert_eq!(book.page, 0);
}

#[test]
fn reversing_or_cancelling_a_swipe_keeps_the_same_passage() {
    use TouchPhase::{Cancelled, Ended, Moved, Started};
    let (mut book, queue) = reader(&long_text(), None);
    lay_out(&mut book, 480.0, 360.0).unwrap();
    let _ = queue.take();
    let mut hand = TouchPointerEmulator::default();
    for phase in [Cancelled, Ended] {
        finger(&mut book, &mut hand, Started, Point::new(320.0, 120.0));
        finger(&mut book, &mut hand, Moved, Point::new(110.0, 130.0));
        // Even a large vertical drift after the turn begins cannot switch axes.
        let x = if phase == Ended { 311.0 } else { 110.0 };
        finger(&mut book, &mut hand, Moved, Point::new(x, 290.0));
        finger(&mut book, &mut hand, phase, Point::new(x, 290.0));
        assert_eq!(book.page, 0);
        assert!(queue.take().is_empty());
    }
}

#[test]
fn a_swipe_at_the_edge_asks_once_for_the_next_chapter_even_without_animation() {
    use TouchPhase::{Ended, Moved, Started};
    let (mut book, queue) = reader("Title", None);
    book.animate_turns = false;
    book.boundary = Event::View(Intent::new(&queue, "r", "boundary"));
    lay_out(&mut book, 390.0, 480.0).unwrap();
    let _ = queue.take();
    let mut hand = TouchPointerEmulator::default();
    finger(&mut book, &mut hand, Started, Point::new(300.0, 120.0));
    finger(&mut book, &mut hand, Moved, Point::new(100.0, 120.0));
    assert!(book.slide_offset(0.0).is_none());
    assert!(queue.take().is_empty());
    finger(&mut book, &mut hand, Ended, Point::new(100.0, 120.0));
    let events = queue.take();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].event, "boundary");
    assert_eq!(events[0].value, Some(Value::Int(1)));
    assert!(!book.needs_animation_frame());
}

#[test]
fn a_reduced_motion_swipe_lands_without_sliding() {
    use TouchPhase::{Ended, Moved, Started};
    let (mut book, _) = reader(&long_text(), None);
    lay_out(&mut book, 480.0, 320.0).unwrap();
    let mut hand = TouchPointerEmulator::default();
    finger(&mut book, &mut hand, Started, Point::new(350.0, 120.0));
    finger(&mut book, &mut hand, Moved, Point::new(100.0, 120.0));
    finger(&mut book, &mut hand, Ended, Point::new(100.0, 120.0));
    book.paint(
        &mut vello::Scene::new(),
        Affine::IDENTITY,
        &mut TextRenderer::new(),
        &tilo_ui_base::theme::Theme::dark().with_reduce_motion(true),
    );
    assert_eq!(book.page, 1);
    assert!(!book.needs_animation_frame());
}

#[test]
fn holding_a_word_and_dragging_selects_without_turning() {
    let (mut book, queue) = reader(&long_text(), None);
    book.selected = Event::View(Intent::new(&queue, "r", "selected"));
    lay_out(&mut book, 480.0, 320.0).unwrap();
    let _ = queue.take();
    let mut hand = TouchPointerEmulator::default();
    let rect = book.content_rect();
    let start = (0..100)
        .map(|y| Point::new(rect.x0 + 5.0, rect.y0 + f64::from(y)))
        .find(|at| book.word_at(*at).is_some())
        .unwrap();
    finger(&mut book, &mut hand, TouchPhase::Started, start);
    let deadline = hand.long_press_deadline().unwrap();
    let (device, events) = hand.poll(deadline).unwrap();
    for event in events {
        dispatch(&mut book, &event.window_event(device));
    }
    let end = Point::new(start.x + 180.0, start.y);
    finger(&mut book, &mut hand, TouchPhase::Moved, end);
    finger(&mut book, &mut hand, TouchPhase::Ended, end);
    let events = queue.take();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].event, "selected");
    assert!(matches!(&events[0].value, Some(Value::List(range))
        if matches!(range.get(2), Some(Value::Int(end)) if *end > 1)));
    assert_eq!(book.page, 0);
    assert!(book.drawn.is_empty());
}

#[test]
fn a_release_from_outside_and_a_lost_press_do_not_turn_pages() {
    let (mut book, queue) = reader(&long_text(), None);
    book.paper = Some(Color::WHITE);
    lay_out(&mut book, 480.0, 320.0).unwrap();
    let _ = queue.take();
    dispatch(&mut book, &cursor_moved(478.0, 5.0));
    dispatch(&mut book, &mouse_release());
    dispatch(&mut book, &mouse_press());
    dispatch(&mut book, &WindowEvent::Focused(false));
    dispatch(&mut book, &mouse_release());
    assert!(queue.take().is_empty());
    dispatch(&mut book, &mouse_press());
    dispatch(&mut book, &mouse_release());
    assert_eq!(book.page, 1);
}

#[test]
fn the_same_word_can_be_tapped_held_or_dragged() {
    use TouchPhase::{Cancelled, Ended, Started};
    use tilo_ui_base::widget::capability::ReadingSurface;

    let (mut book, queue) = reader(&long_text(), None);
    book.selected = Event::View(Intent::new(&queue, "r", "selected"));
    book.immersive = true;
    book.paper = Some(Color::WHITE);
    lay_out(&mut book, 390.0, 600.0).unwrap();
    let _ = queue.take();
    let word = |book: &Reading, fraction: f64| {
        let laid = book.laid.as_ref().unwrap();
        let window = book.windows(laid).next().unwrap();
        let x = book.rect.x0 + book.rect.width() * fraction;
        window
            .runs(&laid.layout.blocks[0])
            .map(|(_, rect)| rect.center())
            .find(|at| (at.x - x).abs() < 24.0)
            .expect("a word in the chosen part of the page")
    };
    let mut hand = TouchPointerEmulator::default();
    let middle = word(&book, 0.5);
    finger(&mut book, &mut hand, Started, middle);
    finger(&mut book, &mut hand, Ended, middle);
    assert!(book.take_reading_toggle());
    assert!(!book.take_reading_toggle());
    assert!(queue.take().is_empty());

    for phase in [Cancelled, Ended] {
        finger(&mut book, &mut hand, Started, middle);
        let (device, events) = hand.poll(hand.long_press_deadline().unwrap()).unwrap();
        for event in events {
            dispatch(&mut book, &event.window_event(device));
        }
        assert_eq!(book.drawn.len(), 1);
        assert!(queue.take().is_empty());
        finger(&mut book, &mut hand, phase, middle);
        assert!(book.drawn.is_empty());
        assert!(!book.take_reading_toggle());
        let events = queue.take();
        if phase == Cancelled {
            assert!(events.is_empty());
        } else {
            assert_eq!(events.len(), 1);
            assert_eq!(events[0].event, "selected");
        }
    }

    let right = word(&book, 0.8);
    dispatch(&mut book, &cursor_moved(middle.x, middle.y));
    dispatch(&mut book, &mouse_press());
    assert!(book.drawn.is_empty());
    dispatch(&mut book, &cursor_moved(right.x, right.y));
    dispatch(&mut book, &mouse_release());
    assert_eq!(queue.take()[0].event, "selected");
    assert!(!book.take_reading_toggle());
    finger(&mut book, &mut hand, Started, right);
    finger(&mut book, &mut hand, Ended, right);
    assert_eq!(book.page, 1);
    assert_eq!(queue.take()[0].event, "turned");
}

/// A release changes the reading position before it changes the pixels. The
/// preview and the first frame of the animation must agree on both sheets.
#[test]
fn the_sheet_stays_under_the_finger_on_release_in_either_direction() {
    use TouchPhase::{Ended, Moved, Started};
    let (mut book, queue) = reader(&long_text(), None);
    lay_out(&mut book, 480.0, 360.0).unwrap();
    let mut hand = TouchPointerEmulator::default();
    let mut render = page_renderer();
    let first = render(&mut book);
    for (from, to, destination) in [(390.0, 150.0, 1), (80.0, 320.0, 0)] {
        let _frame = tilo_ui_base::motion::pin_frame();
        finger(&mut book, &mut hand, Started, Point::new(from, 120.0));
        finger(&mut book, &mut hand, Moved, Point::new(to, 120.0));
        let dragged = render(&mut book);
        assert!(first != dragged, "a held page shows the turn");
        let _ = queue.take();
        finger(&mut book, &mut hand, Ended, Point::new(to, 120.0));
        assert_eq!(book.page, destination);
        assert_eq!(queue.take().len(), 1);
        assert!(
            dragged == render(&mut book),
            "no jump when the finger lifts"
        );
    }
}

fn page_renderer() -> impl FnMut(&mut Reading) -> Vec<u8> {
    let mut renderer = tilo_ui_base::offscreen::OffscreenRenderer::new(480, 360);
    let mut text = TextRenderer::new();
    let theme = tilo_ui_base::theme::Theme::light();
    move |book| {
        let mut scene = vello::Scene::new();
        book.paint(&mut scene, Affine::IDENTITY, &mut text, &theme);
        renderer.render(&scene, Color::WHITE)
    }
}

#[test]
fn live_chapter_swipes_keep_their_ink_and_momentum_until_the_host_replies() {
    use TouchPhase::{Ended, Moved, Started};
    let mut render = page_renderer();
    let queue = tilo_ui_base::Intents::default();
    let previous = sample_text(None, long_text());
    let following = sample_text(None, "The lighthouse stood above the harbour.".into());
    let gold = vec!["0:0:6400:#f5d76e".to_owned()];
    let blue = vec!["0:0:14:#44ccff".to_owned()];
    for mode in ["paged", "two_up"] {
        let props = |section| ReadingProps {
            mode: Some(mode.into()),
            section: Some(section),
            section_count: Some(2),
            boundary: Event::View(Intent::new(&queue, "r", "boundary")),
            paper: Some("#f5ead6".into()),
            ..if section == 0 {
                ReadingProps {
                    value: Some(previous.clone()),
                    page: Some(-1),
                    highlights: gold.clone(),
                    section_after: Some(following.clone()),
                    highlights_after: blue.clone(),
                    ..Default::default()
                }
            } else {
                ReadingProps {
                    value: Some(following.clone()),
                    highlights: blue.clone(),
                    section_before: Some(previous.clone()),
                    highlights_before: gold.clone(),
                    ..Default::default()
                }
            }
        };
        let mut book = Reading::from_props("r", props(0));
        let mut hand = TouchPointerEmulator::default();
        lay_out(&mut book, 480., 360.).unwrap();
        assert!(book.page > 0);
        for (start, end, destination) in [(380., 140., 1), (100., 340., 0)] {
            let _frame = tilo_ui_base::motion::pin_frame();
            let at = Point::new(end, 120.);
            finger(&mut book, &mut hand, Started, Point::new(start, 120.));
            finger(&mut book, &mut hand, Moved, at);
            assert_eq!(book.slide_offset(0.), Some((start - end) / 480.));
            let dragged = render(&mut book);
            assert!(
                queue.take().is_empty(),
                "a drag changes no reading position"
            );
            finger(&mut book, &mut hand, Ended, at);
            assert_eq!(queue.take().len(), 1);
            assert!(dragged == render(&mut book));
            let later = tilo_ui_base::motion::frame_now() + std::time::Duration::from_millis(32);
            let _next = tilo_ui_base::motion::pin_frame_at(later);
            let moving = render(&mut book);
            assert!(moving != dragged, "the swipe keeps moving after release");
            book.set_props(props(destination));
            lay_out(&mut book, 480., 360.).unwrap();
            assert!(
                moving == render(&mut book),
                "no jump or misplaced marks in {mode} entering {destination}"
            );
            assert_eq!(book.page, if destination == 0 { book.bound() } else { 0 });
        }
    }
}

#[test]
fn a_title_page_keeps_its_ink_and_touch_targets_when_switching_to_two_pages() {
    let mut render = page_renderer();
    let title = |mode: &str| ReadingProps {
        mode: Some(mode.to_owned()),
        value: Some(sample_text(
            Some("The Winter Sea".into()),
            "Sofia Ahn".into(),
        )),
        highlights: vec!["0:4:10:#44ccff".into()],
        ..ReadingProps::default()
    };
    let mut book = Reading::from_props("title", title("paged"));
    lay_out(&mut book, 480.0, 360.0).unwrap();
    let single = render(&mut book);
    book.set_props(title("two_up"));
    lay_out(&mut book, 480.0, 360.0).unwrap();
    assert!(
        single == render(&mut book),
        "no gutter or empty facing page"
    );
    assert_eq!(book.accessibility().unwrap().children.len(), 2);
    let bounds = book.synthetic_accessibility_rect(&[0]).unwrap();
    assert!((bounds.center().x - 240.0).abs() < 2.0);
    for x in [bounds.x0 + 4.0, bounds.x1 - 4.0] {
        assert!(book.word_at((x, bounds.center().y).into()).is_some());
    }
}

#[test]
fn a_chapter_keeps_its_own_marks_until_it_leaves_the_screen() {
    let (mut book, _) = reader("The first chapter has a passage marked in gold.", None);
    book.section = Some(1);
    book.highlights = vec!["0:0:14:#f5d76e".to_owned()];
    book.active_match = Some((0, 22, 29));
    lay_out(&mut book, 480.0, 360.0).unwrap();
    let mut render = page_renderer();
    let before = render(&mut book);
    let (next, _) = reader("Another chapter, another passage.", None);
    let _frame = tilo_ui_base::motion::pin_frame();
    book.set_props(ReadingProps {
        section: Some(2),
        value: next.text,
        highlights: vec!["0:16:23:#44ccff".to_owned()],
        ..ReadingProps::default()
    });
    lay_out(&mut book, 480.0, 360.0).unwrap();
    assert!(
        before == render(&mut book),
        "the old words keep their marks"
    );
    let later = tilo_ui_base::motion::frame_now() + std::time::Duration::from_secs(1);
    let _settled = tilo_ui_base::motion::pin_frame_at(later);
    assert!(before != render(&mut book), "the new chapter arrives");
    assert!(!book.needs_animation_frame());
}

#[test]
fn dragging_past_both_ends_of_a_short_line_selects_every_word_in_either_direction() {
    let (mut book, queue) = reader("Café by the sea", None);
    book.paper = Some(Color::WHITE);
    book.selected = Event::View(Intent::new(&queue, "r", "selected"));
    lay_out(&mut book, 480.0, 320.0).unwrap();
    let _ = queue.take();
    let line = book.synthetic_accessibility_rect(&[0]).unwrap();
    let y = line.center().y;
    for (start, end) in [
        (line.x0 - 4.0, line.x1 + 40.0),
        (line.x1 + 4.0, line.x0 - 14.0),
    ] {
        assert!(book.word_at(Point::new(start, y)).is_none());
        dispatch(&mut book, &cursor_moved(start, y));
        dispatch(&mut book, &mouse_press());
        dispatch(&mut book, &cursor_moved(end, y));
        dispatch(&mut book, &mouse_release());
        let events = queue.take();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].event, "selected");
        assert_eq!(
            events[0].value,
            Some(Value::List(vec![
                Value::Int(0),
                Value::Int(0),
                Value::Int(15)
            ]))
        );
    }
}

#[test]
fn a_drag_keeps_its_anchor_when_the_reader_resizes_between_paragraphs() {
    let (mut book, queue) = reader("The Tide", None);
    book.text.as_mut().unwrap().blocks.push(WireBlock {
        kind: "paragraph".to_owned(),
        text: "The tide came in".to_owned(),
        ..WireBlock::default()
    });
    book.paper = Some(Color::WHITE);
    book.selected = Event::View(Intent::new(&queue, "r", "selected"));
    lay_out(&mut book, 480.0, 320.0).unwrap();
    let first = book.synthetic_accessibility_rect(&[0]).unwrap();
    dispatch(&mut book, &cursor_moved(first.x0 + 4.0, first.center().y));
    dispatch(&mut book, &mouse_press());
    lay_out(&mut book, 390.0, 360.0).unwrap();
    let last = book.synthetic_accessibility_rect(&[1]).unwrap();
    let _ = queue.take();
    dispatch(&mut book, &cursor_moved(last.x1 - 4.0, last.center().y));
    dispatch(&mut book, &mouse_release());
    let events = queue.take();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].event, "selected");
    assert_eq!(
        events[0].value,
        Some(Value::List(
            [0, 0, 8, 1, 0, 16].into_iter().map(Value::Int).collect()
        ))
    );
}

#[test]
fn preview_swipes_browse_sections_without_leaking_into_the_live_reader() {
    use TouchPhase::{Cancelled, Ended, Moved, Started};
    use tilo_ui_base::synthetic_input::mouse_wheel;
    let queue = tilo_ui_base::Intents::default();
    let preview = |section| ReadingProps {
        sample: Some(long_text()),
        sample_heading: Some(format!("Chapter {section}")),
        sample_after: vec![format!("Chapter {}", section + 1), long_text()],
        sample_before: vec![format!("Chapter {}", section - 1), long_text()],
        section: Some(section),
        section_count: Some(4),
        boundary: Event::View(Intent::new(&queue, "r", "boundary")),
        showing: Event::View(Intent::new(&queue, "r", "showing")),
        ..ReadingProps::default()
    };
    let mut book = Reading::from_props("excerpt", preview(2));
    lay_out(&mut book, 320.0, 171.0).unwrap();
    let mut hand = TouchPointerEmulator::default();
    for phase in [Cancelled, Ended] {
        finger(&mut book, &mut hand, Started, Point::new(240.0, 70.0));
        finger(&mut book, &mut hand, Moved, Point::new(100.0, 75.0));
        lay_out(&mut book, 320.0, 171.0).unwrap();
        assert_eq!(book.slide_offset(0.0), Some(140.0 / 320.0));
        let spoken = book.accessibility().unwrap().name.unwrap();
        assert!(spoken.contains("Chapter 2") && !spoken.contains("Chapter 3"));
        assert!(queue.take().is_empty());
        finger(&mut book, &mut hand, phase, Point::new(100.0, 75.0));
    }
    let events = queue.take();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].event, "boundary");
    assert_eq!(events[0].value, Some(Value::Int(1)));
    book.set_props(preview(3));
    assert!(book.needs_animation_frame());
    lay_out(&mut book, 320.0, 171.0).unwrap();
    assert!(
        book.accessibility()
            .unwrap()
            .name
            .unwrap()
            .contains("Chapter 3")
    );
    // No fourth index. The page resists and releasing cannot request it.
    finger(&mut book, &mut hand, Started, Point::new(240.0, 70.0));
    finger(&mut book, &mut hand, Moved, Point::new(100.0, 70.0));
    assert!(book.slide_offset(0.0).unwrap().abs() < 0.06);
    finger(&mut book, &mut hand, Ended, Point::new(100.0, 70.0));
    assert!(queue.take().is_empty());
    dispatch(&mut book, &cursor_moved(40.0, 70.0));
    assert!(!dispatch(&mut book, &mouse_wheel(0.0, -1.0)));
    dispatch(&mut book, &mouse_press());
    dispatch(&mut book, &cursor_moved(190.0, 70.0));
    dispatch(&mut book, &cursor_moved(40.0, 70.0));
    dispatch(&mut book, &mouse_release());
    assert!(queue.take().is_empty());
    dispatch(&mut book, &mouse_press());
    dispatch(&mut book, &cursor_moved(190.0, 70.0));
    dispatch(&mut book, &mouse_release());
    assert_eq!(queue.take()[0].value, Some(Value::Int(-1)));
}

#[test]
fn scrolling_the_sheet_does_not_turn_into_a_chapter_swipe() {
    use winit::event::MouseScrollDelta;
    let queue = tilo_ui_base::Intents::default();
    let mut book = Reading::from_props(
        "excerpt",
        ReadingProps {
            sample: Some("the current page".into()),
            boundary: Event::View(Intent::new(&queue, "r", "boundary")),
            ..ReadingProps::default()
        },
    );
    lay_out(&mut book, 320.0, 171.0).unwrap();
    dispatch(&mut book, &cursor_moved(160.0, 80.0));
    for (phase, dx, dy) in [
        (TouchPhase::Started, 0.0, -18.0),
        (TouchPhase::Moved, -120.0, -5.0),
        (TouchPhase::Ended, 0.0, 0.0),
    ] {
        let delta = MouseScrollDelta::PixelDelta(winit::dpi::PhysicalPosition::new(dx, dy));
        let event = WindowEvent::MouseWheel {
            device_id: DeviceId::dummy(),
            delta,
            phase,
        };
        assert!(!dispatch(&mut book, &event));
    }
    assert!(queue.take().is_empty());
    assert!(!book.needs_animation_frame());
}

#[test]
fn the_two_chapter_samples_match_across_the_release_frame() {
    use TouchPhase::{Ended, Moved, Started};
    let queue = tilo_ui_base::Intents::default();
    let first = vec![
        "The pier".to_owned(),
        "The ferry arrived before dawn.".to_owned(),
    ];
    let last = vec![
        "Snow".to_owned(),
        "Snow fell on the quiet water.".to_owned(),
    ];
    let sample = |section| {
        let words = if section == 0 { &first } else { &last };
        ReadingProps {
            sample: Some(words[1].clone()),
            sample_heading: Some(words[0].clone()),
            sample_before: first.clone(),
            sample_after: last.clone(),
            section: Some(section),
            section_count: Some(2),
            paper: Some("#f5ead6".into()),
            boundary: Event::View(Intent::new(&queue, "r", "boundary")),
            ..ReadingProps::default()
        }
    };
    let mut book = Reading::from_props("excerpt", sample(0));
    let mut hand = TouchPointerEmulator::default();
    let mut render = page_renderer();
    lay_out(&mut book, 480.0, 171.0).unwrap();
    for (from, to, destination) in [(380.0, 140.0, 1), (100.0, 340.0, 0)] {
        let _frame = tilo_ui_base::motion::pin_frame();
        finger(&mut book, &mut hand, Started, Point::new(from, 80.0));
        finger(&mut book, &mut hand, Moved, Point::new(to, 80.0));
        let dragged = render(&mut book);
        assert!(queue.take().is_empty());
        finger(&mut book, &mut hand, Ended, Point::new(to, 80.0));
        assert_eq!(queue.take().len(), 1);
        book.set_props(sample(destination));
        lay_out(&mut book, 480.0, 171.0).unwrap();
        assert!(
            dragged == render(&mut book),
            "no jump into section {destination}"
        );
    }
}

#[test]
fn scrubbing_keeps_the_heading_still_and_shows_only_the_latest_passage() {
    use tilo_ui_base::motion::{frame_now, pin_frame_at};
    let queue = tilo_ui_base::Intents::default();
    let heading = "An account of the north Atlantic islands and the passage to the far shore";
    let sample = |words: &str, animate| ReadingProps {
        sample: Some(words.to_owned()),
        sample_heading: Some(heading.to_owned()),
        scale: Some(0.85),
        section: Some(1),
        paper: Some("#f5ead6".into()),
        animate_turns: Some(animate),
        boundary: Event::View(Intent::new(&queue, "r", "boundary")),
        ..ReadingProps::default()
    };
    let mut render = page_renderer();
    let mut book = Reading::from_props("excerpt", sample("Snow.", true));
    lay_out(&mut book, 272.0, 171.0).unwrap();
    let title = book.synthetic_accessibility_rect(&[0]).unwrap();
    let before = render(&mut book);
    let at = frame_now();
    let _frame = pin_frame_at(at);
    book.set_props(sample(
        &"The ferry sailed into the harbour. ".repeat(9),
        true,
    ));
    lay_out(&mut book, 272.0, 171.0).unwrap();
    let doc = book.accessibility().unwrap();
    assert_eq!(doc.children[0].name.as_deref(), Some(heading));
    let body = doc.children[1].name.as_deref().unwrap();
    assert!(body.starts_with("The ferry") && body.ends_with('…'));
    assert_eq!(book.synthetic_accessibility_rect(&[0]), Some(title));
    let arriving = render(&mut book);
    assert!(book.needs_animation_frame());
    book.set_props(sample("Across the bay.", true));
    lay_out(&mut book, 272.0, 171.0).unwrap();
    assert!(
        book.accessibility()
            .unwrap()
            .name
            .unwrap()
            .ends_with("Across the bay.")
    );
    let latest = render(&mut book);
    let _later = pin_frame_at(at + std::time::Duration::from_secs(1));
    let settled = render(&mut book);
    assert!(latest != settled && arriving != latest);
    assert!(!book.needs_animation_frame());
    for (name, image) in [("arriving", &arriving), ("settled", &settled)] {
        let changed = before
            .chunks_exact(4)
            .zip(image.chunks_exact(4))
            .position(|(a, b)| a != b)
            .expect("the excerpt changed");
        let row = u32::try_from(changed / 480).unwrap();
        assert!(
            f64::from(row) >= title.y1,
            "{name} first changed row {row}, heading {title:?}"
        );
    }
    book.set_props(sample("Snow.", false));
    lay_out(&mut book, 272.0, 171.0).unwrap();
    assert!(before == render(&mut book));
    assert!(!book.needs_animation_frame());
    book.set_props(sample("Across the bay.", true));
    lay_out(&mut book, 272.0, 171.0).unwrap();
    book.paint(
        &mut vello::Scene::new(),
        Affine::IDENTITY,
        &mut TextRenderer::new(),
        &tilo_ui_base::theme::Theme::light().with_reduce_motion(true),
    );
    assert!(!book.needs_animation_frame());
    assert!(settled == render(&mut book));
    assert!(queue.take().is_empty());
}

fn continuous() -> (Reading, tilo_ui_base::Intents<Fired>) {
    continuous_with_text(&long_text())
}

fn continuous_with_text(text: &str) -> (Reading, tilo_ui_base::Intents<Fired>) {
    let (mut book, queue) = reader(text, None);
    book.mode = ReadingMode::Continuous;
    book.immersive = true;
    book.paper = Some(Color::WHITE);
    book.moved = Event::View(Intent::new(&queue, "r", "moved"));
    book.showing = Event::View(Intent::new(&queue, "r", "showing"));
    book.boundary = Event::View(Intent::new(&queue, "r", "boundary"));
    lay_out(&mut book, 390., 480.).unwrap();
    let _ = queue.take();
    (book, queue)
}

#[test]
fn a_flick_coasts_then_saves_the_landing_word_once() {
    use TouchPhase::{Ended, Moved, Started};
    use tilo_process_services::time::testing::with_monotonic_time;
    use tilo_ui_base::motion::{frame_now, pin_frame_at};
    let (mut book, queue) = continuous();
    let mut hand = TouchPointerEmulator::default();
    let start = frame_now();
    let _frame = pin_frame_at(start);
    with_monotonic_time(start, || {
        for (phase, y) in [(Started, 300.), (Moved, 240.), (Moved, 160.), (Ended, 160.)] {
            finger(&mut book, &mut hand, phase, Point::new(192., y));
        }
    });
    let released = book.column_place();
    assert!(released > 0. && book.needs_animation_frame());
    let mut last = released;
    for ms in [16, 48, 96] {
        let _later = pin_frame_at(start + std::time::Duration::from_millis(ms));
        lay_out(&mut book, 390., 480.).unwrap();
        assert!(book.column_place() > last);
        assert!(queue.take().is_empty(), "a frame is not a progress edit");
        last = book.column_place();
    }
    let _later = pin_frame_at(start + std::time::Duration::from_secs(2));
    lay_out(&mut book, 390., 480.).unwrap();
    assert!(!book.needs_animation_frame());
    assert!(book.place > last);
    let events = queue.take();
    assert_eq!(
        events
            .iter()
            .map(|event| event.event.as_str())
            .collect::<Vec<_>>(),
        ["moved", "showing"]
    );
    assert_eq!(events[0].value, Some(Value::Float(book.place)));
    let (block, character) = book.location_of(0).unwrap();
    assert_eq!(book.anchor, Some((block, character)));
    assert!(character > 0);
}

#[test]
fn a_finger_catches_the_column_without_toggling_the_controls() {
    use tilo_ui_base::motion::{frame_now, pin_frame_at};
    let (mut book, queue) = continuous();
    let start = frame_now();
    let _frame = pin_frame_at(start);
    dispatch(&mut book, &cursor_moved(195., 240.));
    dispatch(
        &mut book,
        &tilo_ui_base::synthetic_input::mouse_wheel(0., -1.),
    );
    let _later = pin_frame_at(start + std::time::Duration::from_millis(32));
    lay_out(&mut book, 390., 480.).unwrap();
    let caught = book.column_place();
    assert!(book.needs_animation_frame());
    let mut hand = TouchPointerEmulator::default();
    for phase in [TouchPhase::Started, TouchPhase::Ended] {
        let touch = Touch {
            device_id: DeviceId::dummy(),
            phase,
            location: winit::dpi::PhysicalPosition::new(195., 240.),
            force: None,
            id: 1,
        };
        for event in hand.events_claimed(&touch, |p| book.touch_claim(Point::new(p.x, p.y))) {
            dispatch(&mut book, &event.window_event(touch.device_id));
        }
        dispatch(&mut book, &WindowEvent::Touch(touch));
    }
    assert!(!book.toggle_controls.get());
    let _later = pin_frame_at(start + std::time::Duration::from_secs(1));
    lay_out(&mut book, 390., 480.).unwrap();
    assert!(!book.needs_animation_frame());
    assert!((book.place - caught).abs() < 1e-6);
    assert_eq!(
        queue.take().iter().filter(|e| e.event == "moved").count(),
        1
    );
}

#[test]
fn reaching_the_chapter_end_needs_a_fresh_deliberate_pull_to_cross() {
    use TouchPhase::{Cancelled, Ended, Moved, Started};
    use tilo_ui_base::motion::{frame_now, pin_frame_at};
    let (mut book, queue) = continuous();
    book.scroll_to(0.999);
    let _ = queue.take();
    let mut hand = TouchPointerEmulator::default();
    let mut now = frame_now();
    for (finish, y, turns) in [
        (Ended, 90., 0),
        (Cancelled, 90., 0),
        (Ended, 285., 0),
        (Ended, 90., 1),
    ] {
        let _frame = pin_frame_at(now);
        finger(&mut book, &mut hand, Started, Point::new(195., 300.));
        finger(&mut book, &mut hand, Moved, Point::new(195., 200.));
        finger(&mut book, &mut hand, Moved, Point::new(195., y));
        assert!(book.column_give() > 0.);
        assert!(!queue.take().iter().any(|e| e.event == "boundary"));
        finger(&mut book, &mut hand, finish, Point::new(195., y));
        now += std::time::Duration::from_secs(1);
        let _later = pin_frame_at(now);
        lay_out(&mut book, 390., 480.).unwrap();
        assert_eq!(
            queue
                .take()
                .iter()
                .filter(|e| e.event == "boundary")
                .count(),
            turns
        );
        assert!(book.column_give().abs() < 0.5);
    }
}

#[test]
fn reduced_motion_tracks_device_pixels_without_coasting_or_stretching() {
    use winit::event::MouseScrollDelta;
    let (mut book, _) = continuous();
    book.step_column(
        tilo_ui_base::theme::Theme::dark()
            .with_reduce_motion(true)
            .motion(),
    );
    let pixels = |y| MouseScrollDelta::PixelDelta(winit::dpi::PhysicalPosition::new(0., y));
    book.wheel(&pixels(120.), TouchPhase::Started, 2.);
    assert!(book.column_give().abs() < 0.5);
    book.wheel(&pixels(-160.), TouchPhase::Moved, 2.);
    book.wheel(&pixels(0.), TouchPhase::Ended, 2.);
    assert!(!book.needs_animation_frame());
    assert!((book.offset(book.laid.as_ref().unwrap()) - 80.).abs() < 0.5);
}

#[test]
fn the_column_keeps_its_stretch_when_the_next_chapter_arrives() {
    use TouchPhase::{Ended, Moved, Started};
    let (mut book, queue) = continuous();
    book.section = Some(0);
    book.scroll_to(1.);
    lay_out(&mut book, 480., 360.).unwrap();
    // End the column after resizing to the renderer's width.
    book.scroll_to(1.);
    let mut render = page_renderer();
    let mut hand = TouchPointerEmulator::default();
    let _frame = tilo_ui_base::motion::pin_frame();
    let _ = queue.take();
    for (phase, y) in [(Started, 260.), (Moved, 150.), (Ended, 150.)] {
        finger(&mut book, &mut hand, phase, Point::new(220., y));
    }
    assert!(queue.take().iter().any(|e| e.event == "boundary"));
    assert!(book.column_give() > 0.);
    let released = render(&mut book);
    book.set_props(ReadingProps {
        value: Some(sample_text(None, "The next morning.".into())),
        section: Some(1),
        mode: Some("continuous".into()),
        paper: Some("#ffffff".into()),
        ..ReadingProps::default()
    });
    lay_out(&mut book, 480., 360.).unwrap();
    let arriving = render(&mut book);
    // Compare the body away from the top and bottom edge fades.
    let row = 480 * 4;
    assert!(released[24 * row..336 * row] == arriving[24 * row..336 * row]);
}

#[test]
fn reflow_during_a_glide_reopens_at_the_displayed_passage() {
    use tilo_ui_base::motion::{frame_now, pin_frame_at};
    let chapter =
        "The ferry made its way to the pier as the harbour emerged from the morning mist. "
            .repeat(24);
    for change in ["height", "width", "continuous", "paged", "jump"] {
        let (mut book, queue) = continuous_with_text(&chapter);
        let start = frame_now();
        let _frame = pin_frame_at(start);
        dispatch(&mut book, &cursor_moved(195., 240.));
        dispatch(
            &mut book,
            &tilo_ui_base::synthetic_input::mouse_wheel(0., -8.),
        );
        let _later = pin_frame_at(start + std::time::Duration::from_millis(60));
        lay_out(&mut book, 390., 480.).unwrap();
        assert!(book.needs_animation_frame());
        let word = book
            .location_at(book.laid.as_ref().unwrap(), 0, book.column_place())
            .unwrap();
        assert!(word.1 > 0);
        assert!(queue.take().is_empty());

        let (w, h) = match change {
            "height" => (390., 800.),
            "width" => (600., 480.),
            _ => {
                book.set_props(ReadingProps {
                    value: book.text.clone(),
                    mode: Some(
                        if change == "paged" {
                            "paged"
                        } else {
                            "continuous"
                        }
                        .into(),
                    ),
                    scale: Some(1.7),
                    place: (change == "jump").then_some(0.75),
                    showing: Event::View(Intent::new(&queue, "r", "showing")),
                    moved: Event::View(Intent::new(&queue, "r", "moved")),
                    ..ReadingProps::default()
                });
                (320., 568.)
            }
        };
        tilo_ui_controls::testing::lay_out(&mut book, w, h).unwrap();
        assert!(
            queue.take().is_empty(),
            "layout published an intermediate position"
        );
        lay_out(&mut book, w, h).unwrap();
        assert!(!book.needs_animation_frame());
        if change == "jump" {
            assert_eq!(book.place, 0.75);
            assert_ne!(book.anchor, Some(word));
            continue;
        }
        let events = queue.take();
        let mut reports = events.iter().filter(|e| e.event == "showing");
        let Some(Value::List(position)) = &reports.next().unwrap().value else {
            panic!("missing passage")
        };
        assert!(reports.next().is_none());
        let [Value::Int(block), Value::Int(character), ..] = position.as_slice() else {
            panic!("missing character")
        };
        assert_eq!(
            (
                usize::try_from(*block).unwrap(),
                usize::try_from(*character).unwrap()
            ),
            word,
            "{change}"
        );
        if change != "paged" {
            assert!(book.place > 0.);
            assert!(book.location_of(0).unwrap() <= word, "{change}");
            continue;
        }
        let mut reopened = Reading::from_props(
            "r",
            ReadingProps {
                value: book.text.clone(),
                resume: vec![*block, *character],
                mode: Some("two_up".into()),
                ..ReadingProps::default()
            },
        );
        lay_out(&mut reopened, 960., 540.).unwrap();
        for view in [&book, &reopened] {
            let first = view.first_page();
            assert!(view.location_of(first).unwrap() <= word, "{change}");
            if view.page < view.bound() {
                let pages = if view.mode == ReadingMode::TwoUp {
                    2
                } else {
                    1
                };
                assert!(view.location_of(first + pages).unwrap() > word, "{change}");
            }
        }
    }
}
