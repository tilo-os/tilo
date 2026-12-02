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
        .press_action(
            "Dismiss",
            ui::window_targets::TargetAction::Activate,
            tilo_session_core::surfaces::PressBy::Caller,
        )
        .expect("the banner's × is a control a person presses");
    crate::common::until(&mut session, "the card leaves", |session| {
        session.shell_text_bounds("Backup finished").is_none()
    });
    // The card leaves the screen at once; the session takes the press on its next turn, and the
    // centre is where the card goes: off the stack, kept.
    let kept = crate::common::wait_for(&mut session, "the centre to keep the notice", |session| {
        let notifications = session.notifications();
        let log = notifications.log();
        if !log.active().is_empty() {
            return None;
        }
        log.history_entry(id).map(|kept| kept.title.clone())
    });
    assert_eq!(kept, "Backup finished", "the same notice, kept");
}
