//! A list's rows on their way: their slots and placeholders.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use automerge::AutoCommit;

use super::test_support::{PagedList, ProbeRow, lay_out};
use super::*;
use tilo_ui_base::widget::SkeletonShape;

struct RemoteRows {
    ready: Rc<Cell<bool>>,
    retried: Rc<Cell<Option<usize>>>,
}

impl ListModel for RemoteRows {
    type Key = u64;

    fn len(&self) -> usize {
        2
    }

    fn key_at(&self, index: usize) -> Option<Self::Key> {
        (index < 2).then(|| u64::try_from(index).ok()).flatten()
    }

    fn index_of(&self, key: &Self::Key) -> Option<usize> {
        usize::try_from(*key).ok().filter(|index| *index < 2)
    }

    fn row_state(&self, index: usize) -> Arrival<(), &str> {
        match index {
            0 if self.ready.get() => Arrival::Ready(()),
            0 => Arrival::Pending {
                from: tilo_ui_base::arriving::Source::Remote,
            },
            _ => Arrival::Failed("offline"),
        }
    }

    fn can_retry(&self, index: usize) -> bool {
        index == 1
    }

    fn retry(&mut self, index: usize) {
        self.retried.set(Some(index));
    }
}

tilo_test_env::scenario! {
    fn rows_on_their_way_keep_their_place_and_their_name;

    phase a_pending_row_keeps_its_slot_and_the_list_paints_its_placeholder;
    {
        use tilo_ui_base::{arriving::GRACE, arriving::MIN_SHOWN, arriving::Step};
        use tilo_process_services::time::testing::with_monotonic_time;
        let t0 = tilo_process_services::time::now();
        let ready = Rc::new(Cell::new(false));
        let retried = Rc::new(Cell::new(None));
        let builds = Rc::new(Cell::new(0_usize));
        let counted = Rc::clone(&builds);
        let model = RemoteRows {
            ready: Rc::clone(&ready),
            retried: Rc::clone(&retried),
        };
        let mut list = with_monotonic_time(t0, || {
            let mut list = VirtualList::new(model, 30.0, move |_, _, key| {
                counted.set(counted.get().saturating_add(1));
                Box::new(ProbeRow::new(
                    format!("row {key}"),
                    30.0,
                    false,
                    Rc::default(),
                ))
            })
            .with_viewport_height(120.0);
            let _ = lay_out(&mut list, 300.0);
            list
        });
        assert_eq!(builds.get(), 0, "the builder sees only rows that are there");
        assert_eq!(list.mounted[0].state, MountedRowState::Pending);
        assert!(
            (list.mounted[0].widget.get_rect().height() - 30.0).abs() < 0.5,
            "the slot is the row's height"
        );
        let below = list.mounted[1].widget.get_rect().y0;
        with_monotonic_time(t0, || {
            assert_eq!(
                Widget::next_wake_deadline(&list),
                Some(t0 + GRACE),
                "a pending row waits for its next step, with no frames between"
            );
            assert!(!Widget::needs_animation_frame(&list));
        });
        let skeleton = t0 + GRACE;
        assert_eq!(
            list.arrivals
                .face(
                    &ListKey::new(0u64),
                    SkeletonShape::Row(tilo_ui_base::widget::RowShape::TITLE),
                    skeleton
                )
                .map(|face| face.step()),
            Some(Step::Skeleton)
        );

        assert!(matches!(
            &list.mounted[1].state,
            MountedRowState::Failed(message, true) if message == "offline"
        ));
        let mut names = Vec::new();
        list.mounted[1]
            .widget
            .for_each_child(&mut |child| names.push(child.name().to_owned()));
        assert!(names.iter().any(|name| name == "Button"), "{names:?}");
        list.retry_asked.set(Some(1));
        let doc = AutoCommit::new();
        with_monotonic_time(skeleton, || {
            assert!(Widget::update(&mut list, &doc, &automerge::ROOT));
        });
        assert_eq!(retried.get(), Some(1));

        ready.set(true);
        let landed = skeleton + tilo_process_services::time::Duration::from_millis(10);
        with_monotonic_time(landed, || {
            list.sync(&doc, &automerge::ROOT);
            let _ = lay_out(&mut list, 300.0);
        });
        assert_eq!(list.mounted[0].state, MountedRowState::Pending);
        let shows = skeleton + MIN_SHOWN;
        with_monotonic_time(landed, || {
            assert_eq!(Widget::next_wake_deadline(&list), Some(shows));
        });
        with_monotonic_time(shows, || {
            list.sync(&doc, &automerge::ROOT);
            let _ = lay_out(&mut list, 300.0);
            assert_eq!(list.mounted[0].state, MountedRowState::Ready);
            assert_eq!(builds.get(), 1);
            assert!(list.arrivals.fade(&ListKey::new(0u64), shows).is_some(), "it fades in");
            assert!(Widget::needs_animation_frame(&list));
        });
        assert!(
            (list.mounted[1].widget.get_rect().y0 - below).abs() < 0.5,
            "the row below stays where it was"
        );
    }

    phase a_paged_list_requests_its_window_and_keeps_each_row_while_it_arrives;
    {
        tilo_process_services::time::testing::with_monotonic_time(tilo_process_services::time::now(), || {
            let states = Rc::new(RefCell::new(HashMap::new()));
            let requests = Rc::new(RefCell::new(Vec::new()));
            let changed = Rc::new(Cell::new(false));
            let pending = Rc::new(Cell::new(true));
            let builds = Rc::new(RefCell::new(Vec::new()));
            let captured_builds = Rc::clone(&builds);
            let model = PagedList {
                count: 100_000_000,
                states: Rc::clone(&states),
                requests: Rc::clone(&requests),
                changed: Rc::clone(&changed),
                pending: Rc::clone(&pending),
            };
            let mut list = VirtualList::new(model, 20.0, move |_, _, key| {
                let label = format!("ready {key}");
                captured_builds.borrow_mut().push(label.clone());
                Box::new(ProbeRow::new(label, 20.0, false, Rc::new(Cell::new(0))))
            })
            .with_viewport_height(40.0)
            .with_semantic_key(u64::to_string);

            let _ = lay_out(&mut list, 300.0);
            assert!(list.mounted_len() <= 6);
            assert!(
                requests.borrow().iter().all(|range| range.len() <= 6),
                "fetch requests stay bounded to the sparse viewport"
            );
            assert_eq!(requests.borrow().len(), 1, "one request per window");
            let _ = lay_out(&mut list, 300.0);
            assert_eq!(
                requests.borrow().len(),
                1,
                "repeat layout does not enqueue the same window again"
            );
            let semantics = Widget::accessibility(&list).unwrap();
            assert!(semantics.children[0].state.busy);
            assert!(!Widget::perform_semantic_action(
                &mut list,
                "key:0",
                &tilo_ui_base::a11y::Action::Activate,
                &mut tilo_ui_base::widget::Edits::lend(&mut AutoCommit::new()),
                &automerge::ROOT,
            ));
            assert!(Widget::needs_animation_frame(&list));

            states.borrow_mut().insert(0, 1);
            pending.set(false);
            changed.set(true);
            assert!(Widget::update(
                &mut list,
                &AutoCommit::new(),
                &automerge::ROOT
            ));
            let _ = lay_out(&mut list, 300.0);
            assert_eq!(
                requests.borrow().len(),
                2,
                "a model wakeup may refill the same window once"
            );
            let semantics = Widget::accessibility(&list).unwrap();
            assert!(!semantics.children[0].state.busy);
            assert!(!semantics.children[0].state.invalid);
            assert!(builds.borrow().iter().any(|label| label == "ready 0"));
            assert!(Widget::perform_semantic_action(
                &mut list,
                "key:0",
                &tilo_ui_base::a11y::Action::Activate,
                &mut tilo_ui_base::widget::Edits::lend(&mut AutoCommit::new()),
                &automerge::ROOT,
            ));

            states.borrow_mut().insert(1, 2);
            changed.set(true);
            assert!(Widget::update(
                &mut list,
                &AutoCommit::new(),
                &automerge::ROOT
            ));
            let _ = lay_out(&mut list, 300.0);
            let semantics = Widget::accessibility(&list).unwrap();
            assert!(semantics.children[1].state.invalid);
            assert_eq!(
                semantics.children[1].description.as_deref(),
                Some("Fetch failed")
            );
            assert!(!Widget::needs_animation_frame(&list));
        });
    }

    phase a_row_on_its_way_is_named_for_what_it_is;
    {
        let model = RemoteRows {
            ready: Rc::default(),
            retried: Rc::default(),
        };
        let mut list = VirtualList::new(model, 30.0, |_, _, key| {
            Box::new(ProbeRow::new(
                format!("row {key}"),
                30.0,
                false,
                Rc::default(),
            ))
        })
        .with_viewport_height(120.0);
        let _ = lay_out(&mut list, 300.0);

        let semantics = Widget::accessibility(&list).expect("list semantics");
        let loading = tilo_ui_base::i18n::widget_text("arriving-loading");
        assert!(
            semantics.children[0].state.busy,
            "the first row is still on its way"
        );
        assert_eq!(
            semantics.children[0].name.as_deref(),
            Some(loading.as_str()),
            "a row on its way is named as loading"
        );
        assert_eq!(
            semantics.children[1].name.as_deref(),
            Some("offline"),
            "a row that could not be read is named by its reason"
        );
    }
}

/// Ten thousand rows of which the host has sent only the ones the list asked for: a row's key is
/// known once its page arrives, as a window's rows from an app are.
struct SentRows {
    sent: Rc<RefCell<Vec<Range<usize>>>>,
    asked: Rc<RefCell<Vec<Range<usize>>>>,
}

impl SentRows {
    fn holds(&self, index: usize) -> bool {
        self.sent
            .borrow()
            .iter()
            .any(|range| range.contains(&index))
    }
}

impl ListModel for SentRows {
    type Key = u64;

    fn len(&self) -> usize {
        10_000
    }

    fn key_at(&self, index: usize) -> Option<Self::Key> {
        self.holds(index)
            .then(|| u64::try_from(index).ok())
            .flatten()
    }

    fn index_of(&self, key: &Self::Key) -> Option<usize> {
        usize::try_from(*key)
            .ok()
            .filter(|index| self.holds(*index))
    }

    fn row_state(&self, index: usize) -> Arrival<(), &str> {
        if self.holds(index) {
            Arrival::Ready(())
        } else {
            Arrival::Pending {
                from: tilo_ui_base::arriving::Source::Remote,
            }
        }
    }

    fn request_range(&mut self, range: Range<usize>, _open: Option<&Self::Key>) {
        self.asked.borrow_mut().push(range);
    }
}

/// End takes the keyboard to the last row though the host has not sent it: the list goes there,
/// asks for it, and the keyboard lands on it as it arrives. A page down does the same for a page
/// that is still on its way.
#[test]
fn the_keyboard_reaches_a_row_the_host_sends_after_it_was_asked_for() {
    use winit::keyboard::{Key, NamedKey};
    let sent = Rc::new(RefCell::new(std::iter::once(0..20).collect::<Vec<_>>()));
    let asked = Rc::new(RefCell::new(Vec::new()));
    let model = SentRows {
        sent: Rc::clone(&sent),
        asked: Rc::clone(&asked),
    };
    let mut list = VirtualList::new(model, 30.0, |_, _, key| {
        Box::new(ProbeRow::new(
            format!("row {key}"),
            30.0,
            false,
            Rc::default(),
        ))
    })
    .with_viewport_height(120.0);
    let _ = lay_out(&mut list, 300.0);

    assert!(
        list.on_key(&Key::Named(NamedKey::End), false, false, None, None),
        "End is the list's to take"
    );
    let _ = lay_out(&mut list, 300.0);
    assert!(
        asked.borrow().iter().any(|range| range.contains(&9_999)),
        "the list asked for the last row: {:?}",
        asked.borrow()
    );
    assert_eq!(
        list.focused_key(),
        None,
        "no row holds the keyboard before it is there"
    );

    sent.borrow_mut().push(9_980..10_000);
    let _ = lay_out(&mut list, 300.0);
    assert_eq!(
        list.focused_key(),
        Some(&9_999),
        "the keyboard is on the last row once it arrives"
    );

    assert!(list.on_key(&Key::Named(NamedKey::Home), false, false, None, None));
    assert_eq!(
        list.focused_key(),
        Some(&0),
        "Home the first, which is there"
    );

    // The host forgot every row but the first screenful: a page down reaches rows still to come.
    *sent.borrow_mut() = std::iter::once(0..4).collect();
    let _ = lay_out(&mut list, 300.0);
    // The first page down goes to the foot of the screenful, which is there; the next one past it.
    assert!(list.on_key(&Key::Named(NamedKey::PageDown), false, false, None, None));
    let _ = lay_out(&mut list, 300.0);
    let foot = list.focused_key().copied();
    assert!(foot.is_some_and(|key| key > 0 && key < 4), "{foot:?}");
    assert!(list.on_key(&Key::Named(NamedKey::PageDown), false, false, None, None));
    let _ = lay_out(&mut list, 300.0);
    assert!(
        list.focused_key().copied() == foot,
        "the keyboard waits for the page: {:?}",
        list.focused_key()
    );
    // The host sends every row the list asked for.
    let asked_for = asked.borrow().clone();
    sent.borrow_mut().extend(asked_for);
    let _ = lay_out(&mut list, 300.0);
    assert!(
        list.focused_key().is_some_and(|key| *key >= 4),
        "a page down lands on the page it reached: {:?}",
        list.focused_key()
    );
}
