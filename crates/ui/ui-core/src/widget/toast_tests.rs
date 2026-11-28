use super::*;

#[test]
fn a_notice_without_an_action_leaves_on_its_own_and_wakes_its_widget() {
    use crate::time::testing::with_monotonic_time;
    use crate::window_toolbar::{ToolbarNotice, notice as bar_notice, notify};
    notify(None);
    let start = crate::time::now();
    let after = start + NOTICE_LIFETIME + Duration::from_millis(1);

    let mut notice = Notice::default();
    with_monotonic_time(start, || {
        notice.show("Couldn’t open x.epub", ToastKind::Error);
    });
    assert_eq!(
        notice.deadline(),
        Some(start + NOTICE_LIFETIME),
        "the widget asks to be woken when the notice is due to leave"
    );
    with_monotonic_time(start, || {
        assert!(!notice.expire());
        notice.publish();
    });
    assert_eq!(
        bar_notice(),
        Some(ToolbarNotice::new("Couldn’t open x.epub", ToastKind::Error)),
        "the window's bar shows it"
    );
    with_monotonic_time(after, || {
        assert!(!notice.is_shown(), "a notice past its time reads as gone");
        assert_eq!(
            notice.deadline(),
            Some(start + NOTICE_LIFETIME),
            "while the bar still shows it, its time stays due, so the frame that takes it down runs"
        );
        notice.publish();
        assert_eq!(
            notice.deadline(),
            None,
            "once the bar has let it go, nothing wakes for it again"
        );
        assert_eq!(bar_notice(), None, "and leaves the bar");
        assert!(notice.expire(), "waking at its deadline takes it down");
    });
    assert_eq!(notice.deadline(), None, "nothing left to wake for");

    let mut status = Transient::new();
    with_monotonic_time(start, || status.show(String::from("Saved")));
    with_monotonic_time(after, || {
        assert_eq!(status.as_deref(), None);
        status.show(String::from("Saved"));
        assert_eq!(status.as_deref(), Some("Saved"));
    });
}

#[test]
fn notices_replace_each_other_in_order_and_leave_with_their_owner() {
    use crate::window_toolbar::{ToolbarNotice, notice as bar_notice, notify};
    notify(None);
    let mut saved = Notice::default();
    let mut failed = Notice::default();
    saved.show("Saved", ToastKind::Success);
    saved.publish();
    failed.show("Couldn’t sync", ToastKind::Error);
    failed.publish();
    saved.publish();
    assert_eq!(
        bar_notice(),
        Some(ToolbarNotice::new("Couldn’t sync", ToastKind::Error)),
        "the newest replaces the older, which does not take the bar back"
    );
    assert!(saved.dismiss());
    saved.publish();
    assert_eq!(
        bar_notice().map(|notice| notice.text),
        Some("Couldn’t sync".to_owned()),
        "the older leaving takes nothing newer down"
    );
    saved.show("Saved again", ToastKind::Success);
    saved.publish();
    assert_eq!(
        bar_notice().map(|notice| notice.text),
        Some("Saved again".to_owned()),
        "news replaces what is up"
    );
    drop(saved);
    assert_eq!(bar_notice(), None, "a notice leaves with its owner");
    drop(failed);
}

#[test]
fn a_progress_notice_stays_while_its_work_runs() {
    use crate::time::testing::with_monotonic_time;
    let start = crate::time::now();
    let at = |seconds: u64| start + Duration::from_secs(seconds);
    let mut notice = Notice::default();
    with_monotonic_time(start, || notice.show_progress("Opening x.epub"));
    assert_eq!(notice.deadline(), Some(start + NOTICE_LIFETIME));
    for second in [3, 6, 9] {
        with_monotonic_time(at(second), || {
            assert!(notice.is_shown(), "still opening at {second}s");
            assert!(!notice.keep_while(true));
            assert!(!notice.expire());
        });
    }
    assert_eq!(
        notice.deadline(),
        Some(at(9) + NOTICE_LIFETIME),
        "renewed, it wakes the widget to be renewed again"
    );
    with_monotonic_time(at(10), || {
        assert!(notice.keep_while(false), "the work ended");
        assert!(!notice.is_shown());
    });
    assert_eq!(notice.deadline(), None);

    let mut stale = Transient::showing_progress(());
    let started = stale.since().expect("up");
    with_monotonic_time(started + NOTICE_LIFETIME + Duration::from_millis(1), || {
        assert!(!stale.is_shown());
        assert!(stale.expire());
    });

    let mut plain = Transient::new();
    with_monotonic_time(start, || plain.show("Saved"));
    with_monotonic_time(at(3), || assert!(!plain.keep_while(true)));
    with_monotonic_time(at(5), || assert_eq!(plain.get(), None));
}

/// The host's notice offers its Undo to assistive technology as a named button, and a press of
/// it there hands the host the action as a pointer press does.
#[test]
fn a_notices_button_is_named_and_pressed_by_assistive_technology() {
    use tilo_ui_base::widget::Widget as _;
    let notice = std::rc::Rc::new(std::cell::RefCell::new(Transient::new()));
    let pressed = std::rc::Rc::new(std::cell::RefCell::new(Vec::<String>::new()));
    let mut layer = NoticeLayer::new(std::rc::Rc::clone(&notice), {
        let pressed = std::rc::Rc::clone(&pressed);
        move |id: &str| pressed.borrow_mut().push(id.to_owned())
    });
    notice.borrow_mut().show_for(
        crate::window_toolbar::ToolbarNotice::new("Notes closed", ToastKind::Info).action(
            crate::window_toolbar::ToolbarAction::new("reopen", "undo-2", "Undo"),
        ),
        ACTION_NOTICE_LIFETIME,
    );
    let node = layer.accessibility().expect("the notice is announced");
    assert_eq!(node.value.as_deref(), Some("Notes closed"));
    let undo = &node.children[0];
    assert_eq!(undo.name.as_deref(), Some("Undo"));
    assert!(undo.action_target.is_some(), "a reader can press it");

    let mut doc = automerge::AutoCommit::new();
    let key = undo.key.expect("the button keeps its identity");
    assert!(layer.perform_action(
        &tilo_ui_base::a11y::Action::Activate,
        &[key],
        &mut tilo_ui_base::widget::Edits::lend(&mut doc),
        &automerge::ROOT,
    ));
    assert_eq!(*pressed.borrow(), ["reopen"]);
    let (since, gone) = notice.borrow().span().expect("it is up");
    assert_eq!(gone - since, ACTION_NOTICE_LIFETIME);
}
