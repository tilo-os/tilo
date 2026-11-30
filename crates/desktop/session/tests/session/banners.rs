//! A banner's × takes its card away and keeps the notice: it waits in the notification centre,
//! where the person reads it again.

use super::*;

use tilo_notifications_service::centre::Notification;

/// A notice no app sent: what a person is told without an application behind it.
fn notice() -> Notification {
    Notification::new("Backup finished", "12 GB safe").with_app_name("Settings")
}

#[test]
fn a_banners_dismiss_takes_the_card_away_and_keeps_the_notice() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let mut session = crate::common::headless(Options {
        collab: false,
        ..Options::default()
    });
    settle(&mut session, 8);
    let id = session.notices().post(notice());
    crate::common::until(&mut session, "the banner's ×", |session| {
        session.shell_control("Dismiss").is_some()
    });
    assert_eq!(
        session.notifications().log().active().len(),
        1,
        "the notice stands as one banner"
    );

    session
        .press_action("Dismiss", ui::window_targets::TargetAction::Activate)
        .expect("the banner's × is a control a person presses");
    crate::common::until(&mut session, "the card leaves", |session| {
        session.shell_text_bounds("Backup finished").is_none()
    });
    let log = session.notifications();
    let log = log.log();
    assert!(
        log.active().is_empty(),
        "the card is gone from the stack: {:?}",
        log.active()
    );
    let kept = log
        .history_entry(id)
        .unwrap_or_else(|| panic!("the notice waits in the centre: {:?}", log.history()));
    assert_eq!(kept.title, "Backup finished", "the same notice, kept");
}
