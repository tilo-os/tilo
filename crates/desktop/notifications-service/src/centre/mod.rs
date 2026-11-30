//! The notifications as the person's notification centre keeps them: each one as it is shown,
//! the live banners and the retained history, and how the history is kept between sessions. The
//! session publishes them to the shell, which draws the banners and the centre.

mod desktop;
mod history;
mod log;
mod model;
mod persistence;

/// The centre's words, in the person's language.
mod words {
    tilo_ui_base::embedded_catalog!(pub(crate) fn, ["en-US", "de-DE"]);
}

pub use desktop::{
    DesktopNotifications, NoticeState, NotificationHost, NotificationOutcome, OutcomeTap,
};
pub use history::{
    HistoryActivation, HistoryRow, RowIdentity, accessible_description, group_key, group_label,
    history_rows, relative_time,
};
pub use log::{CLEAR_UNDO_WINDOW, NotificationLog, RELEASE_GRACE, present_banners};
pub use model::ScheduledNotificationTarget;
pub use model::{
    ContinuityNotificationId, DEFAULT_DISMISS_AFTER, HOST_PREFIX, MAX_HISTORY, MAX_NOTIFICATIONS,
    NOT_NOW_ACTION, Notification, NotificationIconKind, NotificationPerson, NotificationSeverity,
    PERSISTENT_DISMISS, RemoteNotificationRoute, host_action_key, host_choice, is_host_offer,
    lock_suppressed_label, offers,
};
pub use persistence::{decode_history, encode_history};

/// Why fresh banners are being held: what the bar's silenced bell and the notification centre's
/// header say.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum QuietReason {
    /// The person turned Do Not Disturb on.
    DoNotDisturb,
    /// The person is presenting: their screen is on a projector.
    Presenting,
    /// Their screen, or an app of theirs, is shared with others.
    Sharing,
    /// Their focus schedule holds until this local time, as `H:MM` .
    FocusUntil(String),
}

/// [`QuietReason`] in the desktop's language.
pub fn quiet_label(reason: &QuietReason) -> String {
    match reason {
        QuietReason::DoNotDisturb => words::t("notification-quiet-do-not-disturb"),
        QuietReason::Presenting => words::t("notification-quiet-presenting"),
        QuietReason::Sharing => words::t("notification-quiet-sharing"),
        QuietReason::FocusUntil(time) => words::t_args(
            "notification-quiet-focus-until",
            &[("time", time.clone().into())],
        ),
    }
}

/// What a sender calls itself, as it may be shown: one short line with no control characters.
/// `None` when it names nothing, and a file it runs from is no name: a program that calls itself
/// `/usr/bin/notes` names nothing.
pub fn sender_words(app_name: &str) -> Option<String> {
    let words = app_name
        .chars()
        .filter(|character| !character.is_control())
        .take(64)
        .collect::<String>();
    let words = words.trim();
    (!words.is_empty() && !words.contains('/')).then(|| words.to_owned())
}

/// What a sender that nobody vouched for says it is, shown as its claim: one short line, never as
/// an app's verified name. `None` when it claims nothing.
pub fn sender_claim(app_name: &str) -> Option<String> {
    sender_words(app_name)
        .map(|name| words::t_args("notification-sender-claims", &[("name", name.into())]))
}

/// What a notification's default action is labelled, in the desktop's language.
pub fn open_action_label() -> String {
    words::t("notification-open")
}

/// Host calendar-alarm actions, in the desktop's language.
pub fn alarm_action_labels() -> Vec<(String, String)> {
    vec![
        ("dismiss".into(), words::t("notification-alarm-dismiss")),
        ("snooze".into(), words::t("notification-alarm-snooze")),
    ]
}
