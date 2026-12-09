use crate::banners::Banners as _;
use std::sync::{Arc, Mutex};

use settings_store::notification_policy::AppNotificationRule;
use settings_store::system_sounds::{SystemSoundEvent, SystemSoundPrefs, should_play};
use tilo_notifications_service::centre::{
    DEFAULT_DISMISS_AFTER, NotificationSeverity, PERSISTENT_DISMISS,
};
use tilo_notifications_service::{Caller, ImageData, Occurrence, Taken};
use tilo_power_mgmt::inhibit::INHIBIT_IDLE;
use tilo_session_power::PowerLink;

use super::*;
use crate::platform::notice::OPEN_ACTION;
use tilo_workspace_service::workspaces::person_workspace::devices::{
    DEVICES, Devices, NoticeAction, SharedNotice,
};

use tilo_peer_state::fixture::member_cert_with;
/// What an app with a launcher-verified identity sent.
fn from_app(
    mut notification: tilo_notifications_service::Notification,
    app_id: &str,
) -> tilo_notifications_service::Notification {
    notification.caller = Some(Caller {
        app_id: app_id.into(),
        workspace: None,
    });
    notification
}

/// The person's call through the app `app`, as the app wire carries it.
fn through(app: &str) -> tilo_actions::ActionInvoker {
    tilo_actions::ActionInvoker::admitted(&tilo_actions::Acting::person("ada").in_app(app))
}

fn sent(id: u32) -> tilo_notifications_service::Notification {
    let mut notification = tilo_notifications_service::Notification::new(id);
    notification.app_name = "Mail".into();
    notification.summary = "New mail".into();
    notification.body = "From Ada".into();
    notification.expire_timeout = -1;
    notification.urgency = 1;
    notification
}

fn pixels() -> ImageData {
    ImageData {
        width: 2,
        height: 1,
        rgba: vec![255, 0, 0, 255, 0, 0, 255, 255],
    }
}

/// What the app hears back: its actions and replies, and its closes.
#[derive(Default)]
struct Heard {
    taken: Mutex<Vec<(u32, String)>>,
    tokens: Mutex<Vec<Option<String>>>,
    closed: Mutex<Vec<(u32, CloseReason)>>,
}

struct Rig {
    daemon: Notifications,
    desktop: DesktopNotifications,
    bridge: Rc<RefCell<SessionNotifications>>,
    policy: Arc<Mutex<NotificationPolicy>>,
    power: PowerLink,
    heard: Arc<Heard>,
}

fn rig() -> Rig {
    rig_at(None)
}

/// A rig whose centre is kept at `history` , so a next session can open it.
fn rig_at(history: Option<super::KeptCentre>) -> Rig {
    let daemon = Notifications::new();
    let heard = Arc::new(Heard::default());
    let tap = Arc::clone(&heard);
    daemon.on_taken(move |id, taken| {
        let said = match taken {
            Taken::Action {
                key,
                activation_token,
            } => {
                tap.tokens
                    .lock()
                    .unwrap()
                    .push(activation_token.map(str::to_owned));
                format!("action {key}")
            }
            Taken::Reply { text } => {
                tap.tokens.lock().unwrap().push(None);
                format!("reply {text}")
            }
        };
        tap.taken.lock().unwrap().push((id, said));
    });
    let gone = Arc::clone(&heard);
    daemon.on_closed(move |id, reason| {
        gone.closed.lock().unwrap().push((id, reason));
    });
    let desktop = DesktopNotifications::with_ids(daemon.ids());
    desktop.show_banners_elsewhere();
    let policy = Arc::new(Mutex::new(NotificationPolicy::default()));
    let power = PowerLink::default();
    let bridge = Rc::new(RefCell::new(SessionNotifications::new(
        daemon.clone(),
        desktop.clone(),
        Arc::clone(&policy),
        Some(power.clone()),
        history,
    )));
    Rig {
        daemon,
        desktop,
        bridge,
        policy,
        power,
        heard,
    }
}

impl Rig {
    /// A pass of the notifications, with no compositor to mint tokens.
    fn step(&self) {
        self.bridge.borrow_mut().step(&mut || None);
    }

    /// A pass of the notifications, minting tokens as the compositor would.
    fn step_minting(&self, mut mint: impl FnMut() -> Option<String>) {
        self.bridge.borrow_mut().step(&mut mint);
    }

    /// What the person did on a banner the shell shows, as the session hears it.
    fn ask(&self, ask: Ask) {
        self.bridge.borrow().ask(ask);
    }

    /// The banners the shell reads now: the desktop's live banners.
    fn feed(&self) -> crate::banners::BannerFeed {
        self.desktop.feed()
    }

    fn heard(&self) -> Vec<(u32, String)> {
        std::mem::take(&mut *self.heard.taken.lock().unwrap())
    }

    /// The activation tokens the apps were handed, in their order.
    fn tokens(&self) -> Vec<Option<String>> {
        std::mem::take(&mut *self.heard.tokens.lock().unwrap())
    }

    /// The closes the apps were told, by notification id and why, in their order.
    fn closed(&self) -> Vec<(u32, CloseReason)> {
        std::mem::take(&mut *self.heard.closed.lock().unwrap())
    }

    fn live(&self, id: u32) -> bool {
        self.daemon.notification(id).is_some()
    }

    fn banner(&self) -> Notification {
        self.desktop.log().active()[0].clone()
    }

    /// The live banner saying `title` .
    fn banner_titled(&self, title: &str) -> Notification {
        self.desktop
            .log()
            .active()
            .iter()
            .find(|notification| notification.title == title)
            .cloned()
            .expect("it is up")
    }

    fn history(&self) -> Vec<String> {
        self.desktop
            .log()
            .history()
            .iter()
            .map(|notification| notification.title.clone())
            .collect()
    }
}

tilo_test_env::scenario! {
    fn a_banner_names_its_sender_and_shows_what_it_sent;

    phase urgency_and_timeout_set_how_long_a_banner_stays;
    {
        let critical = {
            let mut critical = sent(1);
            critical.urgency = 2;
            critical.expire_timeout = 1000;
            shown(critical, 0, None)
        };
        assert_eq!(critical.severity, NotificationSeverity::Error);
        assert_eq!(critical.dismiss_after, PERSISTENT_DISMISS);
        for (timeout, stays) in [
            (-1, DEFAULT_DISMISS_AFTER),
            (0, PERSISTENT_DISMISS),
            (2500, Duration::from_millis(2500)),
        ] {
            let mut normal = sent(1);
            normal.expire_timeout = timeout;
            let normal = shown(normal, 0, None);
            assert_eq!(normal.severity, NotificationSeverity::Info);
            assert_eq!(normal.dismiss_after, stays, "timeout {timeout}");
        }
    }

    phase the_desktops_own_notice_is_the_systems_never_a_claim;
    // The desktop's own notice is the system speaking, not a sender: it keeps the name it carries and
    // leads with the system's mark. A program nobody attributed is still shown as making a claim,
    // never as who it is.
    {
        let mut notice = sent(8);
        notice.app_name = "Updates".into();
        notice.system = true;
        let banner = shown(notice, 0, None);
        assert_eq!(banner.app_id, None, "no app is behind it");
        assert_eq!(
            banner.app_name.as_deref(),
            Some("Updates"),
            "the system raises it in its own name"
        );
        assert_eq!(
            shown(sent(9), 0, None).app_name,
            tilo_notifications_service::centre::sender_claim("Mail"),
            "a program nobody attributed still says what it claims"
        );
    }

    phase only_an_attributed_app_is_named_and_a_person_needs_a_name;
    {
        let unattributed = shown(sent(3), 0, None);
        assert_eq!(
            (unattributed.id, unattributed.answers_sender),
            (3, true),
            "it is the daemon's notification 3, answered under that id"
        );
        assert_eq!(unattributed.app_id, None);
        let claim = unattributed.app_name.expect("the sender's claim");
        assert!(
            claim.contains("Mail") && claim != "Mail",
            "shown as a claim: {claim}"
        );

        let mut message = sent(4);
        message.caller = Some(Caller {
            app_id: "so.tilo.chat".into(),
            workspace: None,
        });
        message.contact_endpoint = Some("mailto:ada@example.org".into());
        message.incoming_call = true;
        let handle_only = shown(message.clone(), 0, None);
        assert_eq!(
            handle_only.app_name.as_deref(),
            Some("Chat"),
            "an attributed app is named by what the device calls it, never its id"
        );
        assert_eq!(handle_only.app_id.as_deref(), Some("so.tilo.chat"));
        assert_eq!(handle_only.from, None, "a handle alone names no one");
        assert!(!handle_only.rings, "a call needs its caller");

        message.sender_name = Some("Ada".into());
        let named = shown(message, 0, None);
        assert_eq!(
            named.from,
            Some(NotificationPerson {
                name: "Ada".into(),
                identity: "mailto:ada@example.org".into(),
                agent: false,
            })
        );
        assert!(named.rings, "a call rings");
    }

    phase a_program_is_named_by_itself_never_by_its_path;
    // A program the session proved with no installed app behind it is named by the name it gives
    // itself, and by its file's words when it gives none: a banner and the centre never show the path
    // it runs from.
    {
        let mut program = sent(6);
        program.app_name = "/usr/bin/notify-send".into();
        let named = shown(from_app(program.clone(), "/usr/bin/notify-send"), 0, None);
        assert_eq!(
            named.app_name.as_deref(),
            Some("Notify Send"),
            "a program that names itself by its path is named by its file"
        );

        program.app_name = "Notes".into();
        let says = shown(from_app(program.clone(), "/usr/bin/notify-send"), 0, None);
        assert_eq!(
            says.app_name.as_deref(),
            Some("Notes"),
            "the program's own name is what the person reads"
        );

        // A command line program names itself by its file: the person reads where it came from, with
        // the terminal's mark, never the program's file name beside a generic window.
        program.app_name = "notify-send".into();
        let command = shown(from_app(program, "/usr/bin/notify-send"), 0, None);
        assert_eq!(
            command.app_name.as_deref(),
            Some("Terminal"),
            "a command line sender is the terminal"
        );
    }

    phase the_senders_pixels_are_the_banners_artwork;
    {
        let mut with_image = sent(5);
        with_image.image_data = Some(pixels());
        let image = shown(with_image, 7, None).app_image.expect("artwork");
        assert_eq!(image.key(), "notification:5:7");
        let painted = image.pixels(64).expect("pixels");
        assert_eq!((painted.width, painted.height), (2, 1));
        assert_eq!(painted.data.data(), pixels().rgba.as_slice());
        assert!(shown(sent(5), 7, None).app_image.is_none());
    }

    phase actions_are_labelled_by_the_desktop_where_it_owns_the_words;
    {
        let mut alarm = sent(6);
        alarm.actions = vec![
            ("default".into(), "Go".into()),
            ("snooze".into(), "zzz".into()),
            ("archive".into(), "Archive".into()),
        ];
        let plain = shown(alarm.clone(), 0, None);
        assert_eq!(plain.actions[0].1, tilo_notifications_service::centre::open_action_label());
        assert_eq!(plain.actions[1].1, "zzz", "only an alarm's are relabelled");
        alarm.scheduled = Some(Occurrence {
            workspace: "local".into(),
            token: "t1".into(),
            occurrence_ms: 1_000,
            calendar_alarm: true,
            uri: "tilo://clock".into(),
        });
        let ringing = shown(alarm, 0, None);
        let snooze = tilo_notifications_service::centre::alarm_action_labels()
            .into_iter()
            .find(|(key, _)| key == "snooze")
            .unwrap()
            .1;
        assert_eq!(ringing.actions[1].1, snooze);
        assert_eq!(ringing.actions[2].1, "Archive");
        let target = ringing.scheduled_target.expect("its deadline");
        assert_eq!((target.token.as_str(), target.occurrence_ms), ("t1", 1_000));
        assert!(target.calendar_alarm);
    }

    phase a_notice_is_told_as_its_producer_wrote_it_wherever_it_came_from;
    // A role's notice and the machine's own news are told the same way: the producer's words, urgency,
    // choices and timing are what the banner shows, and choosing a notice that opens something hands
    // its place to the role that told it.
    {
        let rig = rig();
        let role = RoleNotices::over(Rc::clone(&rig.bridge));
        let place = Place {
            app: "so.tilo.notes".into(),
            record: "tab:00000000000000a1".into(),
            resource: "notes.notebook".into(),
            anchor: "notes.notebook/pages/p1".into(),
        };
        role.show(
            &Notice::opens(
                "Notes",
                "Ada mentioned you",
                "Ask about the date",
                place.clone(),
            )
            .tagged(place.tag(&tilo_ui_base::MemberId::person("u-bea")))
            .choosing(vec![(OPEN_ACTION.to_owned(), "Open".to_owned())])
            .staying(Some(Duration::from_secs(8))),
        );
        rig.step();
        let banner = rig.banner();
        assert_eq!(banner.title, "Ada mentioned you");
        assert_eq!(banner.app_name.as_deref(), Some("Notes"));
        assert_eq!(
            banner.actions,
            [(OPEN_ACTION.to_owned(), "Open".to_owned())]
        );
        assert_eq!(banner.dismiss_after, Duration::from_secs(8));

        // The person chooses what it names: the place reaches the role, and the banner goes.
        rig.desktop.invoke_action(banner.id, OPEN_ACTION);
        rig.step();
        assert_eq!(
            role.take_chosen(),
            vec![place.clone()],
            "the place the notice named"
        );
        assert_eq!(
            role.take_chosen_actions(),
            [(place.tag(&tilo_ui_base::MemberId::person("u-bea")), OPEN_ACTION.to_owned())],
            "the action it offered, by the notice's tag"
        );
        assert!(rig.feed().banners.is_empty(), "a chosen notice leaves");

        // The machine's own news keeps its own name and mark, and its own urgency decides the banner.
        role.show(&crate::notices::battery_notice(4, true, true));
        rig.step();
        let news = rig.banner();
        assert_eq!(news.app_name.as_deref(), Some("Power"));
        assert_eq!(news.severity, NotificationSeverity::Error);
        assert!(news.machine_wide, "the whole machine's news");

        // A notice says what it is about, and the shell leads with that glyph.
        role.show(
            &Notice::new("", 1, "You joined Book club", "").about(NotificationIconKind::Workspace),
        );
        rig.step();

        // An ask offers its answer and "Not now", under the part of the desktop that asks, and the
        // answer comes back by the notice's tag: how a window's move is answered.
        let action = tilo_session_core::desktop::state::HostAction {
            id: "keep-identity".into(),
            title: "Keep with passkey".into(),
            label: None,
            subtitle: None,
            icon: None,
            destructive: false,
            unasked: false,
            source: Some(tilo_session_core::desktop::state::HostActionSource::Devices),
        };
        let ask = action.ask("Pair “Phone”?", "").tagged("ask");
        role.show(&ask);
        rig.step();
        let banner = rig.banner_titled("Pair “Phone”?");
        assert_eq!(banner.icon_kind, NotificationIconKind::Permission);
        assert_eq!(
            banner.dismiss_after, PERSISTENT_DISMISS,
            "until the person answers"
        );
        rig.desktop.invoke_action(banner.id, "not-now");
        rig.step();
        assert!(
            role.take_chosen_actions().is_empty(),
            "put off, not answered"
        );

        role.show(&action.ask("Pair “Phone”?", "").tagged("pairing"));
        rig.step();
        let key = tilo_notifications_service::centre::host_action_key("keep-identity");
        rig.desktop
            .invoke_action(rig.banner_titled("Pair “Phone”?").id, &key);
        rig.step();
        assert_eq!(
            role.take_chosen_actions(),
            [("pairing".to_owned(), key)],
            "the answer names the notice that asked"
        );
    }
}

tilo_test_env::scenario! {
    fn a_banner_arrives_is_answered_and_goes;

    phase an_arrival_with_pixels_reaches_the_banners_and_the_centre;
    {
        let rig = rig();
        let id = rig.daemon.alloc_id();
        let mut notification = sent(id);
        notification.image_data = Some(pixels());
        rig.daemon.push(notification);
        rig.step();

        let feed = rig.feed();
        assert_eq!(feed.banners.len(), 1);
        let banner = &feed.banners[0].notification;
        assert_eq!(banner.title, "New mail");
        assert!(banner.app_image.is_some(), "its pixels are on the banner");

        // Closed by the person, it stays in the centre with its artwork.
        rig.ask(Ask::Banner(BannerAsk::Dismiss(banner.id)));
        rig.step();
        assert!(rig.feed().banners.is_empty());
        assert_eq!(rig.history(), ["New mail"]);
        assert!(rig.desktop.log().history()[0].app_image.is_some());
        assert!(!rig.live(id), "the app is told it was dismissed");
        assert_eq!(
            rig.closed(),
            [(id, CloseReason::Dismissed)],
            "the person closed it, so the app hears dismissed, not that it ran out"
        );
    }

    phase a_banner_nobody_touched_only_ran_out;
    // The same notification left alone: no action and no dismissal, so its app hears that its time
    // ran out, which is how it tells the person's choice from the banner aging on its own.
    {
        let rig = rig();
        let id = rig.daemon.alloc_id();
        rig.daemon.push(sent(id));
        rig.step();
        let banner = rig.banner();
        // Lay it on screen at one instant and look again once its time is up: the pass sees the
        // banner leave the stack with nobody having touched it.
        let shown_at = tilo_process_services::time::now();
        rig.desktop.present(shown_at, &[banner.id], false);
        let ran_out = shown_at
            .checked_add(banner.dismiss_after + Duration::from_millis(1))
            .expect("an instant after the banner's time");
        rig.desktop.expire(ran_out);
        rig.step();
        assert!(rig.feed().banners.is_empty());
        assert!(!rig.live(id));
        assert_eq!(
            rig.closed(),
            [(id, CloseReason::Expired)],
            "nobody touched it, so the app hears that it ran out"
        );
    }

    phase a_banners_action_and_reply_reach_the_app;
    {
        let rig = rig();
        let id = rig.daemon.alloc_id();
        let mut notification = sent(id);
        notification.actions = vec![
            ("archive".into(), "Archive".into()),
            (
                tilo_notifications_service::INLINE_REPLY.into(),
                "Reply".into(),
            ),
        ];
        rig.daemon.push(notification.clone());
        rig.step();
        let banner = rig.banner().id;
        rig.ask(Ask::Banner(BannerAsk::Invoke(banner, "archive".into())));
        rig.step();
        assert_eq!(
            rig.heard(),
            [(id, "action archive".into())],
            "the app hears the choice before its notification ends"
        );
        assert_eq!(
            rig.closed(),
            [(id, CloseReason::Dismissed)],
            "a chosen banner ends as one the person dealt with, not one that ran out"
        );
        assert!(!rig.live(id), "a chosen banner is closed");

        let id = rig.daemon.alloc_id();
        notification.id = id;
        rig.daemon.push(notification);
        rig.step();
        let banner = rig.banner().id;
        rig.ask(Ask::Reply {
            id: banner,
            text: "on my way".into(),
        });
        rig.step();
        assert_eq!(rig.heard(), [(id, "reply on my way".into())]);
        assert!(!rig.live(id));
    }

    phase a_call_is_answered_by_the_callers_own_choice;
    {
        let rig = rig();
        let id = rig.daemon.alloc_id();
        let mut call = sent(id);
        call.actions = vec![
            ("default".into(), "Open".into()),
            ("decline".into(), "Decline".into()),
        ];
        rig.daemon.push(call);
        rig.step();
        rig.ask(Ask::DeclineCall(rig.banner().id));
        rig.step();
        assert_eq!(rig.heard(), [(id, "action decline".into())]);
    }

    phase a_replacement_takes_the_banners_place_and_a_withdrawal_takes_it_away;
    {
        let rig = rig();
        let id = rig.daemon.alloc_id();
        rig.daemon.push(sent(id));
        rig.step();
        let mut replaced = sent(id);
        replaced.summary = "Two new mails".into();
        rig.daemon.push(replaced);
        rig.step();
        let feed = rig.feed();
        assert_eq!(feed.banners.len(), 1);
        assert_eq!(feed.banners[0].notification.title, "Two new mails");
        assert!(rig.live(id), "a replacement is no close");

        assert!(rig.daemon.request_close(id));
        rig.step();
        assert!(rig.feed().banners.is_empty());
        assert!(rig.history().is_empty(), "the app took it back");
    }

    phase choosing_a_scheduled_notification_names_the_target_it_rings_for;
    {
        let rig = rig();
        let id = rig.daemon.alloc_id();
        let mut ringing = sent(id);
        ringing.scheduled = Some(Occurrence {
            workspace: "local".into(),
            token: "0123456789abcdef0123456789abcdef".into(),
            occurrence_ms: 1_000,
            calendar_alarm: true,
            uri: "tilo://clock/timer-1".into(),
        });
        rig.daemon.push(ringing);
        rig.step();
        rig.ask(Ask::Banner(BannerAsk::Activate(rig.banner().id)));
        rig.step();
        assert_eq!(
            rig.bridge.borrow().take_opened(),
            [("local".to_owned(), "tilo://clock/timer-1".to_owned())],
            "the session opens it in the app that takes its scheme"
        );
        assert!(rig.bridge.borrow().take_opened().is_empty(), "taken once");
    }

    phase a_chosen_banner_hands_its_app_a_token_to_raise_its_window;
    {
        let rig = rig();
        let id = rig.daemon.alloc_id();
        let mut notification = sent(id);
        notification.actions = vec![("default".into(), "Go".into())];
        rig.daemon.push(notification);
        rig.step();
        rig.ask(Ask::Banner(BannerAsk::Activate(rig.banner().id)));
        let mut minted = 0;
        rig.step_minting(|| {
            minted += 1;
            Some(format!("token-{minted}"))
        });
        assert_eq!(rig.heard(), [(id, "action default".into())]);
        assert_eq!(rig.tokens(), [Some("token-1".into())]);
        assert!(!rig.live(id), "and the banner closes behind it");
    }

    phase a_critical_arrival_gets_the_error_sound_and_a_silenced_one_none;
    {
        let mut critical = sent(1);
        critical.urgency = 2;
        assert_eq!(
            sound_event(&critical),
            Some(SystemSoundEvent::Error),
            "a failed job gets the error voice, which plays through quiet modes"
        );

        let mut device = sent(2);
        device.category = Some("device.added".into());
        assert_eq!(
            sound_event(&device),
            Some(SystemSoundEvent::DeviceConnected),
            "an ordinary arrival keeps its category's sound"
        );

        let mut silenced = sent(3);
        silenced.urgency = 2;
        silenced.suppress_sound = true;
        assert_eq!(sound_event(&silenced), None, "a sender may ask for none");
    }
}

tilo_test_env::scenario! {
    fn the_centre_keeps_what_was_read_and_publishes_it;

    phase a_transient_notification_leaves_no_trace_in_the_centre;
    {
        let rig = rig();
        let id = rig.daemon.alloc_id();
        let mut transient = sent(id);
        transient.transient = true;
        rig.daemon.push(transient);
        rig.step();
        rig.ask(Ask::Banner(BannerAsk::Dismiss(rig.banner().id)));
        rig.step();
        assert!(rig.history().is_empty());
        assert!(!rig.live(id));
    }

    phase read_in_full_moves_it_to_the_centre;
    {
        let rig = rig();
        let id = rig.daemon.alloc_id();
        rig.daemon.push(sent(id));
        rig.step();
        rig.ask(Ask::Read(rig.banner().id));
        rig.step();
        assert!(rig.feed().banners.is_empty());
        assert_eq!(rig.history(), ["New mail"]);
    }

    phase the_centre_the_panel_reads_counts_what_the_bell_counts;
    // The centre the panel reads counts what the bar's bell counts: a fresh notification is one the
    // person has not read, before it is kept, so the panel's row is never "None" while the bell shows
    // one.
    {
        let rig = rig();
        let id = rig.daemon.alloc_id();
        rig.daemon.push(sent(id));
        rig.step();
        assert_eq!(rig.desktop.unread(), 1, "the bell counts it unread");
        assert_eq!(
            rig.bridge.borrow().centre().count,
            1,
            "the row that opens the centre counts it too, while it is still a banner"
        );

        rig.desktop.mark_read();
        rig.step();
        assert_eq!(
            rig.bridge.borrow().centre().count,
            0,
            "and reads nothing once the person has opened the centre"
        );
    }

    phase opening_the_centre_reads_what_it_keeps;
    // Opening the centre is the person reading it: the bar's bell stops counting, and what the centre
    // keeps stays kept.
    {
        let rig = rig();
        let id = rig.daemon.alloc_id();
        rig.daemon.push(sent(id));
        rig.step();
        assert_eq!(rig.desktop.unread(), 1, "the bell counts it unread");

        rig.desktop.mark_read();
        rig.step();
        assert_eq!(rig.desktop.unread(), 0, "opening the centre reads it");
        assert_eq!(
            rig.feed().banners.len(),
            1,
            "reading it does not take it off the screen"
        );
    }

    phase an_open_centre_holds_new_banners_until_it_closes;
    // A banner over an open centre would take the presses meant for its rows: an arrival while the
    // centre is open goes straight into it, and banners come back once it closes.
    {
        let rig = rig();
        rig.bridge.borrow().desktop().set_centre_open(true);
        let id = rig.daemon.alloc_id();
        rig.daemon.push(sent(id));
        rig.step();
        assert!(
            rig.feed().banners.is_empty(),
            "no banner over the centre's rows"
        );
        assert_eq!(
            rig.history(),
            ["New mail"],
            "it waits in the centre instead"
        );

        rig.bridge.borrow().desktop().set_centre_open(false);
        let id = rig.daemon.alloc_id();
        rig.daemon.push(sent(id));
        rig.step();
        assert_eq!(rig.feed().banners.len(), 1, "and shows again after");
    }

    phase the_centre_opens_with_what_the_last_session_kept;
    // What the centre kept is written to the device's records, and the next session opens the
    // centre the last one left.
    {
        let records = tilo_session_client::device_records::DeviceRecords::held();
        let rig = rig_at(Some(super::KeptCentre {
            record: records.record(super::KEPT),
            arrived: tilo_session_client::device_records::Arrived::default(),
        }));
        let id = rig.daemon.alloc_id();
        rig.daemon.push(from_app(sent(id), "so.tilo.mail"));
        rig.step();
        rig.ask(Ask::Read(rig.banner().id));
        rig.step();
        assert!(
            records.record(super::KEPT).read().unwrap().is_some(),
            "the centre was written"
        );

        let next_daemon = Notifications::new();
        let reopened = DesktopNotifications::with_ids(next_daemon.ids());
        let options = crate::Options {
            records: Some(records.clone()),
            ..crate::Options::default()
        };
        let kept = restore_history(&reopened, &options);
        let next = SessionNotifications::new(
            next_daemon,
            reopened,
            Arc::clone(&rig.policy),
            None,
            kept,
        );
        let centre = next.centre();
        assert_eq!(centre.count, 1, "the next session opens the centre it had");

        // The centre is followed while the session runs: one Settings or an agent cleared on
        // this device is the one the person sees, with no restart.
        let mut next = next;
        records.write_elsewhere(super::KEPT, serde_json::json!({ "notifications": [] }));
        next.step(&mut || None);
        assert_eq!(next.centre().count, 0, "the centre cleared elsewhere shows cleared");
    }

    phase the_centre_publishes_what_it_keeps_and_the_verbs_that_change_it;
    // The centre's own resource is what the shell reads and invokes: how many it keeps, and the verbs
    // that dismiss, run, clear and bring back. What people said to this person is personal, so only a
    // caller the workspace grants reads it.
    {
        let rig = rig();
        let second = rig.daemon.alloc_id();
        rig.daemon.push(sent(second));
        let first = rig.daemon.alloc_id();
        let mut acting = from_app(sent(first), "so.tilo.mail");
        acting.actions = vec![("open".into(), "Open".into())];
        rig.daemon.push(acting);
        rig.step();
        let up: Vec<u32> = rig
            .feed()
            .banners
            .iter()
            .map(|banner| banner.notification.id)
            .collect();
        for id in up {
            rig.ask(Ask::Read(id));
            rig.step();
        }
        assert_eq!(rig.history().len(), 2, "both are kept");

        let mut served = Served::new(Rc::clone(&rig.bridge));
        let _resource = served.resources().remove(0);
        assert!(served.poll(), "what the centre keeps is a reading");
        assert_eq!(centre_of(&served).count, 2, "the centre counts them");
        let newest = rig
            .desktop
            .log()
            .history()
            .iter()
            .find(|notification| notification.app_id.as_deref() == Some("so.tilo.mail"))
            .map(|notification| notification.id)
            .expect("the mail is kept");

        // The person runs the notification's own action from its row.
        invoke(
            &mut served,
            "act",
            serde_json::json!({ "notification": newest, "action": "open" }),
        );
        rig.step();
        assert_eq!(
            rig.heard.taken.lock().unwrap().as_slice(),
            [(first, "action open".to_owned())],
            "the action reached the app that sent it"
        );

        // Dismissing it takes it out of the centre.
        invoke(
            &mut served,
            "dismiss",
            serde_json::json!({ "notification": newest }),
        );
        assert!(served.poll(), "the centre moved");
        assert_eq!(centre_of(&served).count, 1, "it is no longer kept");

        // Clearing the rest can be brought back.
        invoke(&mut served, "clear", serde_json::json!({}));
        assert!(served.poll());
        assert_eq!(centre_of(&served).count, 0, "the centre is empty");
        invoke(&mut served, "undo-clear", serde_json::json!({}));
        assert!(served.poll());
        assert_eq!(centre_of(&served).count, 1, "what was cleared is back");
    }
}

/// The centre as the service publishes it now.
fn centre_of(served: &Served) -> NotificationCentre {
    serde_json::from_value(served.read(RESOURCE).expect("the centre is published"))
        .expect("a reading")
}

/// Invoke one of the centre's verbs with `arguments` , as the panel does.
fn invoke(served: &mut Served, action: &str, arguments: serde_json::Value) {
    let arguments: Map<String, Value> =
        serde_json::from_value(arguments).expect("the verb's arguments");
    served
        .invoke(RESOURCE, action, &arguments)
        .expect("the centre answers its own verbs");
}

tilo_test_env::scenario! {
    fn do_not_disturb_and_presenting_hold_the_banner;

    phase do_not_disturb_holds_the_banner_and_the_bar_says_why;
    {
        let rig = rig();
        rig.policy.lock().unwrap().do_not_disturb = true;
        let id = rig.daemon.alloc_id();
        rig.daemon.push(sent(id));
        rig.step();
        assert!(rig.feed().banners.is_empty(), "quiet holds the banner");
        assert_eq!(rig.history(), ["New mail"], "it goes to the centre");
        assert!(rig.desktop.quiet(), "the bar shows a silenced bell");
        assert_eq!(rig.desktop.unread(), 1, "and counts it unread");
        assert!(rig.desktop.quiet());

        rig.policy.lock().unwrap().do_not_disturb = false;
        let id = rig.daemon.alloc_id();
        rig.daemon.push(sent(id));
        rig.step();
        assert_eq!(rig.feed().banners.len(), 1, "and shows it again after");
        assert!(!rig.desktop.quiet());
    }

    phase the_do_not_disturb_switch_is_a_verb_of_the_centre;
    // The switch the panel shows is a verb of the centre: turning it on holds the next banner back,
    // and the centre says why it is held.
    {
        let rig = rig();
        let mut served = Served::new(Rc::clone(&rig.bridge));

        invoke(&mut served, "set-quiet", serde_json::json!({ "on": true }));
        assert!(served.poll(), "the switch changed the centre's reading");
        assert_eq!(
            rig.bridge.borrow().quiet_status().as_deref(),
            Some(tilo_notifications_service::centre::quiet_label(&QuietReason::DoNotDisturb).as_str()),
            "the centre's header says why banners are held"
        );

        let id = rig.daemon.alloc_id();
        rig.daemon.push(sent(id));
        rig.step();
        assert!(rig.feed().banners.is_empty(), "quiet holds the banner");
        assert_eq!(rig.history(), ["New mail"], "it goes to the centre");

        invoke(&mut served, "set-quiet", serde_json::json!({ "on": false }));
        assert!(served.poll(), "the switch changed the centre's reading");
        let id = rig.daemon.alloc_id();
        rig.daemon.push(sent(id));
        rig.step();
        assert_eq!(rig.feed().banners.len(), 1, "banners come back");
        assert!(rig.bridge.borrow().quiet_status().is_none());
    }

    phase presenting_holds_the_banner_and_silences_it_without_touching_do_not_disturb;
    // While an app presents it holds the machine from going idle, which is how the shell knows the
    // screen is being watched by others: a notification arriving then makes no sound, its banner is
    // held, and the bar and the centre say why without the person's own Do Not Disturb switch moving.
    {
        let rig = rig();
        let presenting = rig.power.registry().acquire_for("Presenting", INHIBIT_IDLE);
        assert!(rig.power.idle_held());
        let id = rig.daemon.alloc_id();
        rig.daemon.push(sent(id));
        rig.step();
        assert!(rig.feed().banners.is_empty(), "quiet holds the banner");
        assert_eq!(rig.history(), ["New mail"], "it goes to the centre");
        assert!(rig.desktop.quiet(), "the bar shows a silenced bell");
        assert_eq!(rig.desktop.unread(), 1, "and counts it unread");
        assert!(
            !rig.policy.lock().unwrap().do_not_disturb,
            "presenting never rewrites the person's switch"
        );
        let label = tilo_notifications_service::centre::quiet_label(&QuietReason::Presenting);
        assert_eq!(
            rig.bridge.borrow().quiet_status().as_deref(),
            Some(label.as_str()),
            "the bar and the centre say the person is presenting"
        );
        assert!(
            !should_play(
                SystemSoundEvent::Notification,
                &SystemSoundPrefs::default(),
                rig.bridge.borrow().quiet_state(),
                true,
            ),
            "an arrival while presenting makes no sound"
        );

        drop(presenting);
        assert!(!rig.power.idle_held());
        let id = rig.daemon.alloc_id();
        rig.daemon.push(sent(id));
        rig.step();
        assert_eq!(
            rig.feed().banners.len(),
            1,
            "it shows again once the hold is gone"
        );
        assert!(!rig.desktop.quiet());
        assert!(rig.bridge.borrow().quiet_status().is_none());
        assert!(
            should_play(
                SystemSoundEvent::Notification,
                &SystemSoundPrefs::default(),
                rig.bridge.borrow().quiet_state(),
                true,
            ),
            "and sounds again"
        );
    }
}

tilo_test_env::scenario! {
    fn an_apps_notification_rule_decides_what_it_shows;

    phase an_app_with_its_banners_off_still_reaches_the_centre;
    // An app the person silenced on screen still tells them what arrived: the banner is held, the
    // centre keeps it and the bar counts it unread.
    {
        let rig = rig();
        rig.policy.lock().unwrap().per_app.insert(
            "so.tilo.mail".into(),
            AppNotificationRule {
                banners: Some(false),
                ..AppNotificationRule::default()
            },
        );
        let id = rig.daemon.alloc_id();
        rig.daemon.push(from_app(sent(id), "so.tilo.mail"));
        rig.step();
        assert!(rig.feed().banners.is_empty(), "nothing is put on screen");
        assert_eq!(rig.history(), ["New mail"], "the centre keeps it");
        assert_eq!(rig.desktop.unread(), 1, "the bar counts it unread");

        // An app with no rule of its own keeps its banners.
        let id = rig.daemon.alloc_id();
        rig.daemon.push(from_app(sent(id), "so.tilo.chat"));
        rig.step();
        assert_eq!(
            rig.feed().banners.len(),
            1,
            "only the silenced app is quiet"
        );
        assert_eq!(rig.desktop.unread(), 2);
    }

    phase an_app_with_previews_off_shows_no_body_on_its_banner;
    // An app whose previews are off shows its banner without the body, and the centre still has what
    // was said.
    {
        let rig = rig();
        rig.policy.lock().unwrap().per_app.insert(
            "so.tilo.mail".into(),
            AppNotificationRule {
                previews: Some(false),
                ..AppNotificationRule::default()
            },
        );
        let id = rig.daemon.alloc_id();
        rig.daemon.push(from_app(sent(id), "so.tilo.mail"));
        rig.step();
        let banner = rig.banner();
        assert!(!banner.show_preview, "the body stays hidden");
        assert_eq!(banner.body, "From Ada", "but it is not lost");
        assert_eq!(banner.title, "New mail", "the title still says it arrived");

        rig.ask(Ask::Read(banner.id));
        rig.step();
        assert_eq!(
            rig.desktop.log().history()[0].body,
            "From Ada",
            "the centre lists it in full"
        );
    }

    phase an_app_kept_off_the_lock_screen_says_so_on_its_notification;
    // An app the person keeps off the lock screen is marked so, while an app following the global
    // preference is shown there.
    {
        let rig = rig();
        rig.policy.lock().unwrap().show_on_lock_screen = true;
        rig.policy.lock().unwrap().per_app.insert(
            "so.tilo.mail".into(),
            AppNotificationRule {
                lock_screen: Some(false),
                ..AppNotificationRule::default()
            },
        );
        for app_id in ["so.tilo.mail", "so.tilo.chat"] {
            let id = rig.daemon.alloc_id();
            rig.daemon.push(from_app(sent(id), app_id));
        }
        rig.step();
        let feed = rig.feed();
        assert_eq!(feed.banners.len(), 2);
        let allowed = |app_id: &str| {
            feed.banners
                .iter()
                .find(|banner| banner.notification.app_id.as_deref() == Some(app_id))
                .map(|banner| banner.notification.show_on_lock_screen)
                .expect("its banner")
        };
        assert!(!allowed("so.tilo.mail"), "kept off the lock screen");
        assert!(
            allowed("so.tilo.chat"),
            "shown there as the global rule says"
        );
    }

    phase an_apps_badge_follows_its_count_until_this_person_hides_it;
    {
        let rig = rig();
        let id = rig.daemon.alloc_id();
        let mut message = sent(id);
        message.caller = Some(Caller {
            app_id: "so.tilo.chat".into(),
            workspace: None,
        });
        message.badge_count = Some(7);
        rig.daemon.push(message);
        rig.step();
        assert_eq!(rig.desktop.app_badge("so.tilo.chat"), 7);
        assert_eq!(rig.desktop.app_badge("so.tilo.mail"), 0, "nothing for others");

        // What the shell publishes is already the person's verdict: its count stays to show
        // again, and no view paints it while the badge is off.
        rig.policy.lock().unwrap().show_badges = false;
        rig.step();
        assert_eq!(rig.desktop.app_badge("so.tilo.chat"), 0, "hidden, not lost");

        rig.policy.lock().unwrap().show_badges = true;
        rig.step();
        assert_eq!(rig.desktop.app_badge("so.tilo.chat"), 7, "shown again as it is");

        // One app's own rule decides its badge over the global preference.
        rig.policy.lock().unwrap().per_app.insert(
            "so.tilo.chat".into(),
            AppNotificationRule {
                badges: Some(false),
                ..AppNotificationRule::default()
            },
        );
        rig.step();
        assert_eq!(rig.desktop.app_badge("so.tilo.chat"), 0, "its own rule hides it");

        rig.policy.lock().unwrap().per_app.clear();
        let id = rig.daemon.alloc_id();
        let mut cleared = sent(id);
        cleared.caller = Some(Caller {
            app_id: "so.tilo.chat".into(),
            workspace: None,
        });
        cleared.badge_count = Some(0);
        rig.daemon.push(cleared);
        rig.step();
        assert_eq!(rig.desktop.app_badge("so.tilo.chat"), 0, "the app says none");
    }
}

// ---- Notifications that continue on the person's other devices ----

/// The person's own workspace as the device's daemon keeps it: one daemon, holding it, that each
/// of the person's devices here reads the record of their devices through and changes it at, as
/// the session does. The daemon's person is the fixture's root, `[1; 32]`.
struct PersonsWorkspace {
    daemon: crate::daemon_fixture::TestDaemon,
    /// The person's root, which certifies their devices.
    root: ed25519_dalek::SigningKey,
    /// Their workspace's id.
    workspace: String,
}

impl PersonsWorkspace {
    /// The daemon of one of the person's devices, once it holds the person's own workspace.
    fn start() -> Self {
        let daemon = crate::daemon_fixture::TestDaemon::start();
        let workspaces = daemon.workspaces().clone();
        tilo_rt::app()
            .block_on(async move {
                tilo_workspace_service::workspaces::person_workspace::found_named_by_the_fixture(
                    &workspaces,
                )
                .await
            })
            .expect("the app runtime runs the step")
            .expect("the daemon holds the person's own workspace");
        let root = ed25519_dalek::SigningKey::from_bytes(&[1; 32]);
        let workspace =
            tilo_server_protocol::servers::person_workspace_id(&root.verifying_key().to_bytes());
        Self {
            daemon,
            root,
            workspace,
        }
    }

    /// The record of the person's devices, followed as the session follows it.
    fn record(&self) -> crate::followed_resource::FollowedResource<Devices> {
        let member = tilo_member_types::PersonId::from_root(self.root.verifying_key().to_bytes());
        crate::followed_resource::FollowedResource::follow(
            &self.daemon.shell(),
            (&self.workspace, DEVICES.0, DEVICES.1),
            member.as_str(),
            Arc::new(|| {}),
        )
    }

    /// A device of the person, called `label`, its key drawn from `seed`.
    fn device(&self, label: &str, seed: u8) -> tilo_user_identity::DeviceCert {
        let key = ed25519_dalek::SigningKey::from_bytes(&[seed; 32]);
        member_cert_with(&self.root, &key, label, tilo_clock::unix_now_ns(), None)
    }
}

/// Continuity as the person set it: on, or `off` in Settings.
fn continuity(on: bool) -> crate::platform::fabric::Continuity {
    let continuity = crate::platform::fabric::Continuity::default();
    let document = if on {
        Map::new()
    } else {
        serde_json::json!({ "continuity": { "enabled": false } })
            .as_object()
            .cloned()
            .unwrap_or_default()
    };
    continuity.read(&document);
    continuity
}

/// Two devices of one person, a desktop and a laptop, each a session over the one record of their
/// devices.
struct TwoDevices {
    desktop: Rig,
    laptop: Rig,
    desktop_cert: tilo_user_identity::DeviceCert,
    /// The desktop's switch for notifications continuing.
    desktop_continuity: crate::platform::fabric::Continuity,
    /// The record, as the test reads it.
    record: crate::followed_resource::FollowedResource<Devices>,
    /// Dropped last: the daemon both devices reach the record through.
    _workspace: PersonsWorkspace,
}

fn two_devices() -> TwoDevices {
    let workspace = PersonsWorkspace::start();
    let desktop_cert = workspace.device("Desktop", 2);
    let laptop_cert = workspace.device("Laptop", 3);
    let desktop_continuity = continuity(true);
    let attached = |cert: &tilo_user_identity::DeviceCert,
                    continuity: crate::platform::fabric::Continuity| {
        let record = workspace.record();
        record
            .invoke(&Devices::keeping(cert).expect("a certificate the record keeps"))
            .expect("the record keeps the device");
        let rig = rig();
        rig.bridge.borrow().attach_record(record, cert, continuity);
        rig
    };
    let desktop = attached(&desktop_cert, desktop_continuity.clone());
    let laptop = attached(&laptop_cert, continuity(true));
    TwoDevices {
        desktop,
        laptop,
        desktop_cert,
        desktop_continuity,
        record: workspace.record(),
        _workspace: workspace,
    }
}

impl TwoDevices {
    /// Run both devices' passes until `done` holds.
    fn until(&self, what: &str, mut done: impl FnMut(&Self) -> bool) {
        let deadline = tilo_test_env::hang_deadline();
        loop {
            self.desktop.step();
            self.laptop.step();
            if done(self) {
                return;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "{what} never happened: the desktop shows {:?}, the laptop {:?}",
                titles(&self.desktop),
                titles(&self.laptop),
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// The notifications the record of the person's devices shows now.
    fn in_record(&self) -> usize {
        self.record
            .read_now()
            .expect("the daemon answers the record it follows");
        self.record.get().notices.len()
    }
}

/// What `rig` shows: its live banners' and its centre's titles.
fn titles(rig: &Rig) -> Vec<String> {
    let log = rig.desktop.log();
    log.active()
        .iter()
        .chain(log.history().iter())
        .map(|notification| notification.title.clone())
        .collect()
}

/// What an app sent on a device: a mail under `id`, titled `title`.
fn mail(rig: &Rig, title: &str) -> u32 {
    let id = rig.daemon.alloc_id();
    let mut notification = from_app(sent(id), "so.tilo.mail");
    notification.summary = title.into();
    notification.actions = vec![("archive".into(), "Archive".into())];
    rig.daemon.push(notification);
    id
}

tilo_test_env::scenario! {
    fn what_is_told_here_is_shown_on_the_persons_other_devices;

    phase an_apps_notification_is_shown_on_the_laptop_named_after_this_device;
    {
        let devices = two_devices();
        mail(&devices.desktop, "New mail");
        devices.until("the laptop showing the desktop's mail", |devices| {
            !devices.laptop.desktop.log().active().is_empty()
        });
        let shown = devices.laptop.banner();
        assert_eq!(shown.title, "New mail");
        assert_eq!(shown.body, "From Ada");
        assert_eq!(shown.app_name.as_deref(), Some("Mail from Desktop"));
        assert_eq!(shown.app_id.as_deref(), Some("so.tilo.mail"));
        assert_eq!(shown.actions, [("archive".to_owned(), "Archive".to_owned())]);
        let route = shown.remote_route.clone().expect("a way back to the desktop");
        assert_eq!(route.source_device, hex::encode(devices.desktop_cert.device_public_key));
        assert_eq!(route.source_label, "Desktop");
        assert!(!shown.show_on_lock_screen, "the desktop's text stays off this lock screen");
        assert!(
            devices.desktop.desktop.log().active()[0].remote_route.is_none(),
            "the desktop shows its own mail as its own"
        );
    }

    phase with_previews_off_the_text_stays_on_the_device_it_was_told;
    {
        let devices = two_devices();
        devices.desktop.policy.lock().unwrap().show_previews = false;
        mail(&devices.desktop, "New mail");
        devices.until("the laptop showing the mail", |devices| {
            !devices.laptop.desktop.log().active().is_empty()
        });
        assert!(devices.laptop.banner().body.is_empty(), "the text never leaves the desktop");
        assert!(!devices.laptop.banner().show_preview);
    }

    phase the_desktops_own_notice_and_what_the_person_holds_back_stay_here;
    // The desktop's own notice is about the machine that raises it; with continuity off, or the
    // person's own switch off, an app's notification stays where it was sent too. Each comes
    // before a mail that does cross, which the laptop then shows alone.
    {
        let devices = two_devices();
        devices
            .desktop
            .bridge
            .borrow_mut()
            .tell(&crate::notices::update_state_notice());
        devices.desktop.step();
        devices.desktop_continuity.read(
            serde_json::json!({ "continuity": { "enabled": false } })
                .as_object()
                .expect("a document"),
        );
        mail(&devices.desktop, "With continuity off");
        devices.desktop.step();
        devices.desktop_continuity.read(&Map::new());
        devices.desktop.policy.lock().unwrap().cross_device = false;
        mail(&devices.desktop, "With the switch off");
        devices.desktop.step();
        devices.desktop.policy.lock().unwrap().cross_device = true;
        mail(&devices.desktop, "Crosses");
        devices.until("the laptop showing the mail that crosses", |devices| {
            !devices.laptop.desktop.log().active().is_empty()
        });
        assert_eq!(titles(&devices.laptop), ["Crosses"]);
        assert_eq!(devices.in_record(), 1, "the record keeps only the mail that crosses");
    }

    phase a_notification_replaced_on_the_desktop_updates_the_laptops_row;
    {
        let devices = two_devices();
        let id = mail(&devices.desktop, "New mail");
        devices.until("the laptop showing the mail", |devices| {
            !devices.laptop.desktop.log().active().is_empty()
        });
        let first = devices.laptop.banner().id;
        let mut again = from_app(sent(id), "so.tilo.mail");
        again.summary = "Two new mails".into();
        devices.desktop.daemon.push(again);
        devices.until("the laptop showing the update", |devices| {
            devices.laptop.banner().title == "Two new mails"
        });
        assert_eq!(devices.laptop.desktop.log().active().len(), 1, "one row, not two");
        assert_eq!(devices.laptop.banner().id, first, "the same row shows the update");
    }
}

tilo_test_env::scenario! {
    fn what_the_person_does_with_it_on_one_device_holds_on_every_one;

    phase dismissed_on_the_laptop_it_is_gone_on_the_desktop;
    {
        let devices = two_devices();
        let id = mail(&devices.desktop, "New mail");
        devices.until("the laptop showing the mail", |devices| {
            !devices.laptop.desktop.log().active().is_empty()
        });
        let shown = devices.laptop.banner().id;
        devices.laptop.desktop.dismiss_history(shown);
        devices.until("the desktop's mail closing", |devices| !devices.desktop.live(id));
        assert!(devices.desktop.heard().is_empty(), "dismissing it runs none of its actions");
        devices.until("every copy going", |devices| {
            titles(&devices.desktop).is_empty()
                && titles(&devices.laptop).is_empty()
                && devices.in_record() == 0
        });
    }

    phase choosing_an_action_on_the_laptop_runs_it_on_the_desktop;
    {
        let devices = two_devices();
        let id = mail(&devices.desktop, "New mail");
        devices.until("the laptop showing the mail", |devices| {
            !devices.laptop.desktop.log().active().is_empty()
        });
        let shown = devices.laptop.banner().id;
        devices.laptop.desktop.invoke_action(shown, "archive");
        devices.until("the desktop's mail closing", |devices| !devices.desktop.live(id));
        assert_eq!(devices.desktop.heard(), [(id, "action archive".into())]);
        devices.until("every copy going", |devices| {
            titles(&devices.desktop).is_empty()
                && titles(&devices.laptop).is_empty()
                && devices.in_record() == 0
        });
    }

    phase a_forged_answer_runs_nothing_on_the_desktop;
    // Another of the person's devices shows the desktop's mail again, offering `wipe`, and
    // answers it so: both are the record's own actions, which the workspace takes. The desktop's
    // mail never offered `wipe`, so the desktop runs nothing and puts the mail away.
    {
        let devices = two_devices();
        let id = mail(&devices.desktop, "New mail");
        devices.until("the laptop showing the mail", |devices| {
            !devices.laptop.desktop.log().active().is_empty()
        });
        devices.record.read_now().expect("the daemon answers the record it follows");
        let (kept, shown) = devices
            .record
            .get()
            .notices
            .iter()
            .map(|(kept, shown)| (kept.as_str().to_owned(), shown.clone()))
            .next()
            .expect("the record keeps the mail");
        let wipe = NoticeAction { key: "wipe".into(), label: "Wipe".into() };
        let forged = SharedNotice { actions: vec![wipe], ..shown };
        let shown = Devices::showing_notice(&kept, &forged);
        devices.record.invoke(&shown).expect("the workspace takes it");
        let answered = Devices::answering_notice(&kept, &[3; 32], "wipe");
        devices.record.invoke(&answered).expect("and the answer");
        devices.until("the desktop's mail closing", |devices| !devices.desktop.live(id));
        let heard = devices.desktop.heard();
        assert!(heard.is_empty(), "the desktop runs nothing its mail did not offer");
        assert_eq!(devices.desktop.closed(), [(id, CloseReason::Dismissed)]);
    }

    phase dismissed_on_the_desktop_it_leaves_the_laptop;
    {
        let devices = two_devices();
        mail(&devices.desktop, "New mail");
        devices.until("the laptop showing the mail", |devices| {
            !devices.laptop.desktop.log().active().is_empty()
        });
        let shown = devices.desktop.banner().id;
        devices.desktop.ask(Ask::Banner(BannerAsk::Dismiss(shown)));
        devices.desktop.step();
        devices.desktop.desktop.dismiss_history(shown);
        devices.until("the laptop's copy going", |devices| {
            titles(&devices.laptop).is_empty() && devices.in_record() == 0
        });
        assert!(
            devices.laptop.desktop.log().history().is_empty(),
            "the laptop's centre keeps no copy either"
        );
    }
}

#[test]
fn the_reading_says_how_long_ago_each_notice_arrived_and_whether_it_may_show() {
    let rig = rig();
    let id = rig.daemon.alloc_id();
    rig.daemon.push(sent(id));
    rig.step();
    let mut served = Served::new(Rc::clone(&rig.bridge));
    assert!(served.poll(), "what the centre keeps is a reading");
    let reading = served.read(RESOURCE).expect("the centre is published");
    let notice = reading
        .get("notices")
        .and_then(Value::as_array)
        .and_then(|notices| notices.first())
        .expect("the notice it keeps");
    assert!(
        notice.get("age_seconds").and_then(Value::as_u64).is_some(),
        "the notice says how long ago it arrived: {notice}"
    );
    assert_eq!(
        notice.get("preview").and_then(Value::as_bool),
        Some(true),
        "a sender that asked for a preview says so: {notice}"
    );
    // What the panel reads is unchanged: it knows neither field.
    let centre: NotificationCentre =
        serde_json::from_value(reading).expect("the centre still reads");
    assert_eq!(centre.count, 1);
}

/// Invoke one of the banners' verbs with `arguments`, as the shell's banner does.
fn invoke_banner(served: &mut Served, action: &str, arguments: serde_json::Value) {
    let arguments: Map<String, Value> =
        serde_json::from_value(arguments).expect("the verb's arguments");
    served
        .invoke(BANNERS, action, &arguments)
        .expect("the banners answer their own verbs");
}

/// A banner on screen offering `actions`, and the service publishing it.
fn banner_rig(actions: &[(&str, &str)]) -> (Rig, Served, u32) {
    let rig = rig();
    let mut note = sent(rig.daemon.alloc_id());
    note.actions = actions
        .iter()
        .map(|(key, label)| ((*key).to_owned(), (*label).to_owned()))
        .collect();
    rig.daemon.push(note);
    rig.step();
    let mut served = Served::new(Rc::clone(&rig.bridge));
    assert!(served.poll(), "what the banners show is a reading");
    let id = rig
        .feed()
        .banners
        .last()
        .expect("the notification is on screen")
        .notification
        .id;
    (rig, served, id)
}

/// A banner from the app `app` on screen offering `actions`, and the service publishing it.
fn banner_rig_from(app: &str, actions: &[(&str, &str)]) -> (Rig, Served, u32) {
    let rig = rig();
    let mut note = from_app(sent(rig.daemon.alloc_id()), app);
    note.actions = actions
        .iter()
        .map(|(key, label)| ((*key).to_owned(), (*label).to_owned()))
        .collect();
    rig.daemon.push(note);
    rig.step();
    let mut served = Served::new(Rc::clone(&rig.bridge));
    assert!(served.poll(), "what the banners show is a reading");
    let id = rig
        .feed()
        .banners
        .last()
        .expect("the notification is on screen")
        .notification
        .id;
    (rig, served, id)
}

/// The banner closes and opens through its published actions, each naming the row it read.
#[test]
fn a_banner_dismisses_and_opens_through_its_published_actions() {
    let (rig, mut served, id) = banner_rig(&[("open", "Open")]);
    invoke_banner(
        &mut served,
        "dismiss",
        serde_json::json!({ "banner": id.to_string() }),
    );
    rig.step();
    assert!(
        rig.feed().banners.is_empty(),
        "the banner left when it was dismissed"
    );

    let (rig, mut served, id) = banner_rig(&[("open", "Open")]);
    invoke_banner(
        &mut served,
        "open-banner",
        serde_json::json!({ "banner": id.to_string() }),
    );
    rig.step();
    let taken = rig.heard.taken.lock().unwrap().clone();
    assert!(
        taken.iter().any(|(_, said)| said == "action open"),
        "opening ran the action the sender offered: {taken:?}"
    );
}

/// A choice is named by its label as a person reads it, and a reply reaches the sender.
#[test]
fn a_banner_chooses_by_label_and_replies() {
    let (rig, mut served, id) = banner_rig(&[
        ("snooze", "Snooze"),
        (tilo_notifications_service::INLINE_REPLY, "Reply"),
    ]);
    invoke_banner(
        &mut served,
        "act",
        serde_json::json!({ "banner": id.to_string(), "choice": "Snooze" }),
    );
    rig.step();
    let taken = rig.heard.taken.lock().unwrap().clone();
    assert!(
        taken.iter().any(|(_, said)| said == "action snooze"),
        "the label chose the key it names: {taken:?}"
    );

    let (rig, mut served, id) = banner_rig(&[(tilo_notifications_service::INLINE_REPLY, "Reply")]);
    invoke_banner(
        &mut served,
        "reply",
        serde_json::json!({ "banner": id.to_string(), "text": "On it" }),
    );
    rig.step();
    let taken = rig.heard.taken.lock().unwrap().clone();
    assert!(
        taken.iter().any(|(_, said)| said == "reply On it"),
        "the reply reached the sender: {taken:?}"
    );
}

/// An app replies in a notice only when it posted it: another app is told no notice is there,
/// and the sender hears nothing. The person replies in any of them, and so does an agent acting
/// for them.
#[test]
fn an_app_replies_only_in_the_notice_it_posted() {
    let rig = rig();
    let mut note = from_app(sent(rig.daemon.alloc_id()), "so.tilo.chat");
    note.actions = vec![(
        tilo_notifications_service::INLINE_REPLY.into(),
        "Reply".into(),
    )];
    rig.daemon.push(note);
    rig.step();
    let mut served = Served::new(Rc::clone(&rig.bridge));
    assert!(served.poll(), "the banner is a reading");
    let id = rig
        .feed()
        .banners
        .last()
        .expect("the notification is on screen")
        .notification
        .id;
    let answering = |text: &str| {
        serde_json::Map::from_iter([
            ("notification".to_owned(), serde_json::json!(id)),
            ("text".to_owned(), serde_json::json!(text)),
        ])
    };

    let (mail, chat) = (through("so.tilo.mail"), through("so.tilo.chat"));
    // Another app's reply names nothing, and the sender hears nothing.
    let by_mail = served.invoke_for(&mail, "", RESOURCE, "reply", &answering("forged"));
    assert!(
        matches!(by_mail, Err(ApiError::Refused { .. })),
        "another app cannot reply in Chat's notice: {by_mail:?}"
    );
    // A banner's reply is the notice's sender's too.
    let by_banner = served.invoke_for(
        &mail,
        "",
        BANNERS,
        "reply",
        &serde_json::Map::from_iter([
            ("banner".to_owned(), serde_json::json!(id.to_string())),
            ("text".to_owned(), serde_json::json!("forged")),
        ]),
    );
    assert!(
        matches!(by_banner, Err(ApiError::Refused { .. })),
        "another app cannot reply in Chat's banner: {by_banner:?}"
    );
    rig.step();
    assert_eq!(rig.feed().banners.len(), 1, "the notice stays on screen");
    let taken = rig.heard.taken.lock().unwrap().clone();
    assert!(
        !taken.iter().any(|(_, said)| said.starts_with("reply")),
        "the sender heard nothing: {taken:?}"
    );

    // The app that posted it may reply in it, and the person may reply in any.
    let by_chat = served.invoke_for(&chat, "", RESOURCE, "reply", &answering("On it"));
    assert!(
        by_chat.is_ok(),
        "Chat replies in its own notice: {by_chat:?}"
    );
    rig.step();
    let taken = rig.heard.taken.lock().unwrap().clone();
    assert!(
        taken.iter().any(|(_, said)| said == "reply On it"),
        "the sender heard its own app's reply: {taken:?}"
    );

    let (rig, mut served, id) = banner_rig(&[(tilo_notifications_service::INLINE_REPLY, "Reply")]);
    invoke(
        &mut served,
        "reply",
        serde_json::json!({ "notification": id, "text": "On it" }),
    );
    rig.step();
    let taken = rig.heard.taken.lock().unwrap().clone();
    assert!(
        taken.iter().any(|(_, said)| said == "reply On it"),
        "the person still replies: {taken:?}"
    );

    // An agent acting for the person replies as they do.
    let (rig, mut served, id) = banner_rig(&[(tilo_notifications_service::INLINE_REPLY, "Reply")]);
    let agent = tilo_actions::ActionInvoker::agent("agent-1", "ada".to_owned());
    let by_agent = served.invoke_for(
        &agent,
        "",
        RESOURCE,
        "reply",
        &serde_json::Map::from_iter([
            ("notification".to_owned(), serde_json::json!(id)),
            ("text".to_owned(), serde_json::json!("On it")),
        ]),
    );
    assert!(
        by_agent.is_ok(),
        "an agent acting for the person replies as they do: {by_agent:?}"
    );
    rig.step();
    let taken = rig.heard.taken.lock().unwrap().clone();
    assert!(
        taken.iter().any(|(_, said)| said == "reply On it"),
        "the sender heard the agent's reply: {taken:?}"
    );
}

/// An app acts on the centre only through the notices it posted: another app's row is refused as
/// if it named nothing, and handing it to the agent is the person's or the poster's.
#[test]
fn an_app_acts_only_on_the_centre_notices_it_posted() {
    let rig = rig();
    let mut note = from_app(sent(rig.daemon.alloc_id()), "so.tilo.chat");
    note.actions = vec![("archive".to_owned(), "Archive".to_owned())];
    rig.daemon.push(note);
    rig.step();
    let mut served = Served::new(Rc::clone(&rig.bridge));
    assert!(served.poll(), "the notice is a reading");
    let id = rig
        .feed()
        .banners
        .last()
        .expect("the notice is on screen")
        .notification
        .id;
    let acting = |action: &str| {
        serde_json::Map::from_iter([
            ("notification".to_owned(), serde_json::json!(id)),
            ("action".to_owned(), serde_json::json!(action)),
        ])
    };

    let by_mail = served.invoke_for(
        &through("so.tilo.mail"),
        "",
        RESOURCE,
        "act",
        &acting("archive"),
    );
    assert!(
        matches!(by_mail, Err(ApiError::Refused { .. })),
        "another app cannot act on Chat's notice: {by_mail:?}"
    );
    rig.step();
    assert_eq!(rig.feed().banners.len(), 1, "the notice stays on screen");
    assert!(rig.heard().is_empty(), "Chat heard nothing");
    let by_chat = served.invoke_for(
        &through("so.tilo.chat"),
        "",
        RESOURCE,
        "act",
        &acting("archive"),
    );
    assert!(by_chat.is_ok(), "Chat acts on its own notice: {by_chat:?}");
    rig.step();
    assert_eq!(rig.heard(), [(id, "action archive".to_owned())]);
    assert!(
        rig.feed().banners.is_empty(),
        "its action took the notice away"
    );

    let (rig, mut served, id) = banner_rig_from("so.tilo.chat", &[("open", "Open")]);
    let by_mail = served.invoke_for(
        &through("so.tilo.mail"),
        "",
        RESOURCE,
        "hand-to-agent",
        &serde_json::Map::from_iter([("notification".to_owned(), serde_json::json!(id))]),
    );
    assert!(
        matches!(by_mail, Err(ApiError::Refused { .. })),
        "another app cannot hand Chat's notice to the agent: {by_mail:?}"
    );
    assert!(
        rig.bridge.borrow_mut().take_handed().is_empty(),
        "nothing was handed on"
    );
    served
        .invoke_for(
            &through("so.tilo.chat"),
            "",
            RESOURCE,
            "hand-to-agent",
            &serde_json::Map::from_iter([("notification".to_owned(), serde_json::json!(id))]),
        )
        .expect("Chat hands its own notice to the agent");
    assert_eq!(rig.bridge.borrow_mut().take_handed(), [id]);
}

/// Clearing the centre, bringing back what it took and posting to it are the person's: an app is
/// refused all three.
#[test]
fn clearing_and_posting_to_the_centre_are_the_persons() {
    let rig = rig();
    rig.daemon
        .push(from_app(sent(rig.daemon.alloc_id()), "so.tilo.chat"));
    rig.step();
    rig.desktop.retire_banners();
    assert_eq!(rig.history(), ["New mail"], "a notice waits in the centre");
    let mut served = Served::new(Rc::clone(&rig.bridge));
    assert!(served.poll(), "the centre is a reading");

    let by_mail = served.invoke_for(
        &through("so.tilo.mail"),
        "",
        RESOURCE,
        "clear",
        &serde_json::Map::new(),
    );
    assert!(
        matches!(by_mail, Err(ApiError::Refused { .. })),
        "an app cannot clear the centre: {by_mail:?}"
    );
    rig.step();
    assert_eq!(rig.history(), ["New mail"], "the centre still keeps it");
    served
        .invoke(RESOURCE, "clear", &serde_json::Map::new())
        .expect("the person clears the centre");
    rig.step();
    assert!(rig.history().is_empty(), "the person's clear took it");

    let telling = serde_json::Map::from_iter([
        ("title".to_owned(), serde_json::json!("Loaded")),
        ("body".to_owned(), serde_json::json!("It is done.")),
    ]);
    let by_mail = served.invoke_for(&through("so.tilo.mail"), "", RESOURCE, "notify", &telling);
    assert!(
        matches!(by_mail, Err(ApiError::Refused { .. })),
        "an app cannot post to the centre as the session: {by_mail:?}"
    );
    assert!(
        rig.bridge
            .borrow()
            .centre()
            .notices
            .iter()
            .all(|notice| notice.title != "Loaded"),
        "nothing was posted"
    );
    served
        .invoke(RESOURCE, "notify", &telling)
        .expect("the person tells the centre");
    assert!(
        rig.bridge
            .borrow()
            .centre()
            .notices
            .iter()
            .any(|notice| notice.title == "Loaded"),
        "the person's notice is there"
    );
}

/// A banner is acted on, put off or closed only by the app that posted it: another app is told no
/// notification is on screen.
#[test]
fn an_app_acts_only_on_its_own_banner() {
    let (rig, mut served, id) = banner_rig_from("so.tilo.chat", &[("archive", "Archive")]);
    let by_mail = served.invoke_for(
        &through("so.tilo.mail"),
        "",
        BANNERS,
        "act",
        &serde_json::Map::from_iter([
            ("banner".to_owned(), serde_json::json!(id.to_string())),
            ("choice".to_owned(), serde_json::json!("Archive")),
        ]),
    );
    assert!(
        matches!(by_mail, Err(ApiError::Refused { .. })),
        "another app cannot choose on Chat's banner: {by_mail:?}"
    );
    rig.step();
    assert_eq!(rig.feed().banners.len(), 1, "the banner stays");
    assert!(rig.heard().is_empty(), "Chat heard nothing");
    served
        .invoke_for(
            &through("so.tilo.chat"),
            "",
            BANNERS,
            "act",
            &serde_json::Map::from_iter([
                ("banner".to_owned(), serde_json::json!(id.to_string())),
                ("choice".to_owned(), serde_json::json!("Archive")),
            ]),
        )
        .expect("Chat chooses on its own banner");
    rig.step();
    assert_eq!(rig.heard(), [(id, "action archive".to_owned())]);

    let (rig, mut served, id) = banner_rig_from("so.tilo.chat", &[("snooze", "Snooze")]);
    let by_mail = served.invoke_for(
        &through("so.tilo.mail"),
        "",
        BANNERS,
        "dismiss",
        &serde_json::Map::from_iter([("banner".to_owned(), serde_json::json!(id.to_string()))]),
    );
    assert!(
        matches!(by_mail, Err(ApiError::Refused { .. })),
        "another app cannot dismiss Chat's banner: {by_mail:?}"
    );
    rig.step();
    assert_eq!(rig.feed().banners.len(), 1, "the banner stays");
    served
        .invoke_for(
            &through("so.tilo.chat"),
            "",
            BANNERS,
            "dismiss",
            &serde_json::Map::from_iter([("banner".to_owned(), serde_json::json!(id.to_string()))]),
        )
        .expect("Chat dismisses its own banner");
    rig.step();
    assert!(rig.feed().banners.is_empty(), "its own dismiss closed it");

    let (rig, mut served, id) = banner_rig_from("so.tilo.chat", &[("snooze", "Snooze")]);
    let by_mail = served.invoke_for(
        &through("so.tilo.mail"),
        "",
        BANNERS,
        "snooze",
        &serde_json::Map::from_iter([("banner".to_owned(), serde_json::json!(id.to_string()))]),
    );
    assert!(
        matches!(by_mail, Err(ApiError::Refused { .. })),
        "another app cannot snooze Chat's banner: {by_mail:?}"
    );
    rig.step();
    assert_eq!(rig.feed().banners.len(), 1, "the banner stays");
    assert!(rig.heard().is_empty(), "its sender heard nothing");
    served
        .invoke_for(
            &through("so.tilo.chat"),
            "",
            BANNERS,
            "snooze",
            &serde_json::Map::from_iter([("banner".to_owned(), serde_json::json!(id.to_string()))]),
        )
        .expect("Chat snoozes its own banner");
    rig.step();
    assert_eq!(rig.heard(), [(id, "action snooze".to_owned())]);
}

/// Snoozing runs the sender's snooze, reading takes the banner to the centre, and focusing says
/// which banner the keys act on.
#[test]
fn a_banner_snoozes_reads_and_focuses() {
    let (rig, mut served, id) = banner_rig(&[("snooze", "Snooze")]);
    invoke_banner(
        &mut served,
        "snooze",
        serde_json::json!({ "banner": id.to_string() }),
    );
    rig.step();
    let taken = rig.heard.taken.lock().unwrap().clone();
    assert!(
        taken.iter().any(|(_, said)| said == "action snooze"),
        "the snooze ran: {taken:?}"
    );

    let (_rig, mut served, id) = banner_rig(&[("open", "Open")]);
    invoke_banner(&mut served, "focus-newest", serde_json::json!({}));
    let reading = served.read(RESOURCE).expect("the centre is published");
    assert_eq!(
        reading.get("focused").and_then(Value::as_u64),
        Some(u64::from(id)),
        "the newest banner took the keyboard: {reading}"
    );

    let (rig, mut served, id) = banner_rig(&[("open", "Open")]);
    invoke_banner(
        &mut served,
        "read",
        serde_json::json!({ "banner": id.to_string() }),
    );
    rig.step();
    assert!(
        rig.feed().banners.is_empty(),
        "reading it took it off the screen into the centre"
    );
}

/// A ringing call is answered or declined from its banner: the key the caller offered runs.
/// A refusal — what the session posts when an action could not run — is a notice of its own kind,
/// and the centre's published dismiss takes it away like any other.
#[test]
fn a_refusal_is_dismissed_through_the_centres_published_action() {
    let rig = rig();
    rig.bridge.borrow().post(
        "Settings did not open",
        "It was not installed",
        "Session",
        "error",
    );
    rig.step();
    let mut served = Served::new(Rc::clone(&rig.bridge));
    assert!(served.poll());
    let reading = served.read(RESOURCE).expect("the centre is published");
    let notice = reading
        .get("notices")
        .and_then(Value::as_array)
        .and_then(|notices| notices.first())
        .expect("the refusal is kept");
    assert_eq!(
        notice.get("kind").and_then(Value::as_str),
        Some("error"),
        "it reads as a failure: {notice}"
    );
    let number = notice
        .get("number")
        .and_then(Value::as_u64)
        .expect("the refusal has a number");
    invoke(
        &mut served,
        "dismiss",
        serde_json::json!({ "notification": number }),
    );
    rig.step();
    assert!(served.poll(), "the centre changed");
    let kept = served.read(RESOURCE).expect("the centre is published");
    assert!(
        kept.get("notices")
            .and_then(Value::as_array)
            .is_none_or(Vec::is_empty),
        "the dismissal took it away: {kept}"
    );
}

#[test]
fn a_call_is_answered_and_declined_from_its_banner() {
    for (verb, key) in [("answer-call", "answer"), ("decline-call", "decline")] {
        let rig = rig();
        let mut call = sent(rig.daemon.alloc_id());
        call.incoming_call = true;
        call.sender_name = Some("Mia".to_owned());
        call.contact_endpoint = Some("mia".to_owned());
        call.actions = [("answer", "Answer"), ("decline", "Decline")]
            .iter()
            .map(|(key, label)| ((*key).to_owned(), (*label).to_owned()))
            .collect();
        rig.daemon.push(call);
        rig.step();
        let mut served = Served::new(Rc::clone(&rig.bridge));
        assert!(served.poll());
        let id = rig
            .feed()
            .banners
            .last()
            .expect("the call rings on screen")
            .notification
            .id;
        invoke_banner(
            &mut served,
            verb,
            serde_json::json!({ "banner": id.to_string() }),
        );
        rig.step();
        let taken = rig.heard.taken.lock().unwrap().clone();
        assert!(
            taken
                .iter()
                .any(|(_, said)| said == &format!("action {key}")),
            "{verb} ran the caller's {key}: {taken:?}"
        );
    }
}

/// What the centre is reading whole, as its reading says.
fn reading_of(served: &Served) -> Option<u64> {
    let reading = served.read(RESOURCE).expect("the centre is published");
    reading.get("reading").and_then(Value::as_u64)
}

/// A notice nothing can open (the session's own, with no app and no actions) is read whole in
/// the centre, and the way back lists its notices again.
#[test]
fn a_notice_nothing_can_open_is_read_in_full_and_back_returns_to_the_list() {
    let rig = rig();
    let mut note = sent(rig.daemon.alloc_id());
    note.app_name = String::new();
    note.actions.clear();
    rig.daemon.push(note);
    rig.step();
    // The centre is open on the shell: the banner up when it opened went into it.
    rig.desktop.set_shell_centre(true);
    rig.step();
    let mut served = Served::new(Rc::clone(&rig.bridge));
    assert!(served.poll(), "what the centre keeps is a reading");
    let shown = rig
        .desktop
        .log()
        .history()
        .last()
        .expect("the notice is kept")
        .id;
    assert_eq!(reading_of(&served), None, "the centre lists its notices");

    invoke(
        &mut served,
        "open-notice",
        serde_json::json!({ "notification": shown }),
    );
    rig.bridge.borrow().open(shown);
    assert!(served.poll(), "the centre moved");
    assert_eq!(
        reading_of(&served),
        Some(u64::from(shown)),
        "a notice that names nowhere to lead is read whole"
    );

    invoke(&mut served, "close-reading", serde_json::json!({}));
    assert!(served.poll(), "the centre moved");
    assert_eq!(
        reading_of(&served),
        None,
        "the way back lists the centre's notices"
    );
}

/// A banner the person asks to read in full moves to the centre and lands on its page, without
/// answering or dismissing its sender.
#[test]
fn a_banner_read_in_full_lands_on_its_page_in_the_centre() {
    let (rig, mut served, id) = banner_rig(&[]);
    assert_eq!(reading_of(&served), None, "nothing is read whole yet");
    invoke_banner(&mut served, "read", serde_json::json!({}));
    assert!(served.poll(), "the centre moved");
    assert_eq!(
        reading_of(&served),
        Some(u64::from(id)),
        "the banner's notice is read whole in the centre"
    );
    assert!(
        rig.feed().banners.is_empty(),
        "the banner left the stack for the centre"
    );
    assert!(
        rig.heard.taken.lock().unwrap().is_empty(),
        "reading a notice answers its sender nothing"
    );
    assert!(
        rig.heard.closed.lock().unwrap().is_empty(),
        "and closes nothing: it stays in the centre"
    );
}

/// A thing the person's assistant told them, waiting for them, as the log keeps it.
fn told_waits(
    id: &str,
    kind: tilo_person_services::person_telling::Kind,
) -> tilo_person_services::person_telling::Told {
    use tilo_person_services::person_telling::{About, Mark, Offered, OfferedTarget, Teller, Told};
    let target = |action: &str| OfferedTarget {
        app: "so.tilo.chat".into(),
        record: "issue/1".into(),
        resource: "issue".into(),
        action: action.into(),
    };
    Told {
        seq: 0,
        id: id.into(),
        at_ms: 0,
        kind,
        from: Some(Teller {
            agent: "agent-1".into(),
            name: "Pilot".into(),
        }),
        title: "May I deploy?".into(),
        words: "The build is green; shall I ship it?".into(),
        about: Some(About {
            workspace: "ws-1".into(),
            app: "so.tilo.chat".into(),
            record: "issue/1".into(),
            resource: "issue".into(),
        }),
        task: None,
        cause: None,
        mark: Mark::default(),
        reaches: true,
        outside: true,
        actions: vec![
            Offered {
                id: "decline".into(),
                label: "Not now".into(),
                main: false,
                target: target("decline"),
                arguments: serde_json::Map::new(),
            },
            Offered {
                id: "approve".into(),
                label: "Ship it".into(),
                main: true,
                target: target("approve"),
                arguments: serde_json::json!({ "release": "42" })
                    .as_object()
                    .cloned()
                    .unwrap_or_default(),
            },
        ],
        offered_by: None,
        insists: None,
        acknowledged: None,
        withdrawn_at_ms: None,
        pushed: Vec::new(),
    }
}

/// Take `list` as what the person's log answered, read in the workspace the scenarios use.
fn takes(rig: &Rig, list: tilo_person_services::person_telling::ToldList) {
    rig.bridge.borrow().take_told(list, "ws-1", Some("ws-1"));
}

// What the person's assistant told them arrives in the one centre the shell shows, and what they
// do with a notice goes back to their log: the rows group under whoever told them, the answer a
// thing expects ends the row, a thing answered elsewhere goes, and a thing's words stay off a
// banner where the host keeps them.
tilo_test_env::scenario! {
    fn what_the_person_was_told_stands_in_the_centre;

    phase only_the_question_already_in_the_shell_skips_its_banner;
    {
        use tilo_person_services::person_telling::{Kind, ToldList};
        let rig = rig();
        let mut here = told_waits("asked:ws-1/a", Kind::Question);
        here.about.as_mut().unwrap().app = tilo_actions::remote::WORKSPACE_INVOCATIONS_PROVIDER.into();
        let mut elsewhere = here.clone();
        elsewhere.id = "asked:ws-2/b".into();
        elsewhere.about.as_mut().unwrap().workspace = "ws-2".into();
        elsewhere.title = "In another workspace".into();
        takes(&rig, ToldList { told: vec![here, elsewhere], newest: 2 });
        assert_eq!(rig.bridge.borrow().centre().notices.len(), 2);
        assert_eq!(rig.feed().banners.len(), 1);
        assert_eq!(rig.banner().title, "In another workspace");
    }

    phase a_waiting_thing_stands_under_whoever_told_it;
    {
        use tilo_person_services::person_telling::{Kind, ToldList};
        let rig = rig();
        takes(&rig, ToldList {
            told: vec![told_waits("question:ws-1:1", Kind::Question)],
            newest: 1,
        });
        let centre = rig.bridge.borrow().centre();
        assert_eq!(centre.notices.len(), 1, "the thing stands in the centre");
        let notice = &centre.notices[0];
        assert_eq!(notice.title, "May I deploy?");
        assert_eq!(notice.from, "Pilot", "the row groups under whoever told it");
        assert_eq!(
            notice.actions.iter().map(|action| action.key.as_str()).collect::<Vec<_>>(),
            ["decline", "approve"],
            "the answer it expects first ends the row"
        );
        assert_eq!(centre.count, 1, "it waits unread");
    }

    phase what_another_device_answered_goes_from_this_one;
    {
        use tilo_person_services::person_telling::{Kind, ToldList};
        let rig = rig();
        let mut waiting = told_waits("question:ws-1:1", Kind::Question);
        waiting.acknowledged = Some(tilo_person_services::person_telling::Acknowledged {
            at_ms: 10,
            device: "phone".into(),
            by: "approve".into(),
        });
        takes(&rig, ToldList { told: vec![waiting], newest: 2 });
        assert!(
            rig.bridge.borrow().centre().notices.is_empty(),
            "a thing answered on another device of theirs goes from this one"
        );
    }

    phase choosing_a_thing_runs_its_own_action_and_answers_it;
    {
        use tilo_person_services::person_telling::{Kind, ToldList, TOLD};
        let rig = rig();
        takes(&rig, ToldList { told: vec![told_waits("question:ws-1:2", Kind::Question)], newest: 1 });
        let number = u32::try_from(rig.bridge.borrow().centre().notices[0].number).unwrap();
        rig.bridge.borrow().run_action(number, "approve");
        let asks = rig.bridge.borrow().take_told_asks();
        assert_eq!(asks.len(), 2, "the action, then the answer");
        assert_eq!(asks[0].target.provider, "application:ws-1:so.tilo.chat:issue/1");
        assert_eq!(asks[0].target.address.action, "approve");
        assert_eq!(
            asks[0].arguments.get("release").and_then(|value| value.as_str()),
            Some("42"),
            "the thing's own arguments go with its action"
        );
        assert_eq!(
            asks[1].target,
            tilo_person_services::person_telling::target(TOLD, "acknowledge")
        );
        assert_eq!(
            asks[1].arguments.get("by").and_then(|value| value.as_str()),
            Some("approve"),
            "the thing hears which answer it was"
        );
    }

    phase opening_where_a_thing_is_answers_it_as_seen;
    {
        use tilo_person_services::person_telling::{Kind, ToldList};
        let rig = rig();
        takes(&rig, ToldList { told: vec![told_waits("question:ws-1:3", Kind::Question)], newest: 1 });
        let number = u32::try_from(rig.bridge.borrow().centre().notices[0].number).unwrap();
        assert_eq!(
            rig.bridge.borrow().open(number),
            tilo_notifications_service::centre::HistoryActivation::Invoked,
            "a thing of the log opens where it says, not as a page"
        );
        let asks = rig.bridge.borrow().take_told_asks();
        assert_eq!(
            asks[0].arguments.get("by").and_then(|value| value.as_str()),
            Some(tilo_person_services::person_telling::BY_OPENED),
        );
        let places = rig.bridge.borrow().take_told_places();
        assert_eq!(places[0].0, "ws-1", "it opens in the workspace it is in");
        assert_eq!(places[0].1.app, "so.tilo.chat");
        assert_eq!(places[0].1.resource, "issue");
    }

    phase putting_a_notice_away_answers_it_dismissed_and_takes_the_row;
    {
        use tilo_person_services::person_telling::{Kind, ToldList};
        let rig = rig();
        takes(&rig, ToldList { told: vec![told_waits("question:ws-1:4", Kind::Question)], newest: 1 });
        let number = u32::try_from(rig.bridge.borrow().centre().notices[0].number).unwrap();
        rig.bridge.borrow().dismiss(Some(number), None);
        assert!(rig.bridge.borrow().centre().notices.is_empty(), "the row goes");
        let asks = rig.bridge.borrow().take_told_asks();
        assert_eq!(
            asks[0].arguments.get("by").and_then(|value| value.as_str()),
            Some(tilo_person_services::person_telling::BY_DISMISSED),
        );
    }

    phase a_thing_whose_words_may_not_leave_the_host_keeps_them_off_a_banner;
    {
        use tilo_person_services::person_telling::{Kind, ToldList};
        let rig = rig();
        let mut kept = told_waits("question:ws-1:5", Kind::Question);
        kept.outside = false;
        takes(&rig, ToldList { told: vec![kept], newest: 1 });
        let log = rig.desktop.log();
        let notice = log
            .active()
            .last()
            .or_else(|| log.history().first())
            .expect("the thing stands in the centre");
        assert!(!notice.show_preview, "its words stay on the host");
        drop(log);
        assert_eq!(
            rig.bridge.borrow().centre().notices[0].body,
            "Open Tilo to see it.",
            "the notice says only where to look"
        );
    }

    phase a_mention_is_told_once_by_the_record_it_names;
    {
        use tilo_person_services::person_telling::{Kind, ToldList};
        let rig = rig();
        takes(&rig, ToldList {
            told: vec![told_waits("mention:ws-1:6", Kind::Mention)],
            newest: 1,
        });
        assert!(
            rig.bridge.borrow().centre().notices.is_empty(),
            "the session's own mention notice is the one the person reads"
        );
    }
}

/// Contacts hands the person's starred cards to the notification centre: the people whose
/// messages may break through focus and Do Not Disturb, each with the addresses its messages
/// come from.
#[test]
fn the_centre_keeps_the_people_whose_messages_may_break_through() {
    use tilo_service::Service as _;
    let rig = rig();
    let arguments = serde_json::json!({
        "ids": ["ada", "grace"],
        "names": ["Ada Lovelace", "Grace Hopper"],
        "endpoints": ["ada@example.org\n+15550100", "grace@example.org"],
    });
    let mut served = Served::new(rig.bridge.clone());
    served
        .invoke(
            RESOURCE,
            "set-priority-contacts",
            arguments.as_object().expect("an object"),
        )
        .expect("the centre takes the people over");
    let kept = rig.daemon.priority_contacts().contacts();
    assert_eq!(kept.len(), 2, "both are kept");
    assert_eq!(kept[0].name, "Ada Lovelace");
    assert_eq!(kept[1].name, "Grace Hopper");
    assert!(
        rig.daemon.priority_contacts().matches("ada@example.org"),
        "a message from an address the person starred breaks through"
    );
}

/// Do Not Disturb and the people who may break through it are the person's own settings: an app
/// is refused, while the person, the Contacts app and an agent acting for them change them.
#[test]
fn the_persons_notification_settings_are_refused_to_apps_alone() {
    use tilo_service::Service as _;
    let rig = rig();
    let mut served = Served::new(Rc::clone(&rig.bridge));

    let quiet = serde_json::Map::from_iter([("on".to_owned(), serde_json::json!(true))]);
    let spy = served.invoke_for(
        &through("org.example.Spy"),
        "",
        RESOURCE,
        "set-quiet",
        &quiet,
    );
    assert!(
        matches!(spy, Err(ApiError::Refused { .. })),
        "an app cannot hold the person's banners back: {spy:?}"
    );
    assert!(
        rig.bridge.borrow().quiet_status().is_none(),
        "nothing was held back"
    );

    let people = serde_json::Map::from_iter([
        ("ids".to_owned(), serde_json::json!(["ada"])),
        ("names".to_owned(), serde_json::json!(["Ada Lovelace"])),
        (
            "endpoints".to_owned(),
            serde_json::json!(["ada@example.org"]),
        ),
    ]);
    let spy = served.invoke_for(
        &through("org.example.Spy"),
        "",
        RESOURCE,
        "set-priority-contacts",
        &people,
    );
    assert!(
        matches!(spy, Err(ApiError::Refused { .. })),
        "an app cannot choose who breaks through: {spy:?}"
    );
    assert_eq!(
        rig.daemon.priority_contacts().contacts().len(),
        0,
        "nobody was chosen"
    );

    // An agent acting for the person reaches both, as it did: its own grants decide what it may
    // do, not this service.
    let agent = tilo_actions::ActionInvoker::agent("agent-1", "ada".to_owned());
    served
        .invoke_for(&agent, "", RESOURCE, "set-quiet", &quiet)
        .expect("the agent holds banners back for the person");
    assert!(
        rig.bridge.borrow().quiet_status().is_some(),
        "the agent's switch held the person's banners back"
    );
    served
        .invoke_for(&agent, "", RESOURCE, "set-priority-contacts", &people)
        .expect("the agent chooses who breaks through for the person");
    assert!(
        rig.daemon.priority_contacts().matches("ada@example.org"),
        "the agent's contact breaks through"
    );

    // The person still holds banners back, and the Contacts app still says who breaks through.
    served
        .invoke(RESOURCE, "set-quiet", &quiet)
        .expect("the person's own switch");
    assert!(
        rig.bridge.borrow().quiet_status().is_some(),
        "the person's banners are held back"
    );
    served
        .invoke_for(
            &through(tilo_app_id::apps::CONTACTS),
            "",
            RESOURCE,
            "set-priority-contacts",
            &people,
        )
        .expect("the Contacts app says who may break through");
    assert!(
        rig.daemon.priority_contacts().matches("ada@example.org"),
        "a message from the person's starred contact breaks through"
    );
}

/// A read of the person's log the daemon refuses is not asked again on the next pass: the reads
/// pause, twice as long after each refusal up to a minute, so a refusal that stands settles to one
/// ask a minute instead of many a second, and an answer brings the reads back live.
#[test]
fn a_refused_read_of_the_log_pauses_longer_each_time_and_an_answer_ends_the_pause() {
    use std::time::Duration;
    let reading = super::telling::Reading::default();
    let mut pauses = Vec::new();
    for _ in 0..8 {
        reading.begin();
        pauses.push(reading.refused());
        assert!(reading.out(), "nothing is asked while the reads pause");
        reading.resume();
        assert!(!reading.out(), "the pause over, the next pass asks");
    }
    let secs: Vec<u64> = pauses.iter().map(Duration::as_secs).collect();
    assert_eq!(secs, [1, 2, 4, 8, 16, 32, 60, 60]);
    reading.begin();
    reading.answered();
    assert!(!reading.out());
    reading.begin();
    assert_eq!(
        reading.refused(),
        Duration::from_secs(1),
        "an answer ended the long pause"
    );
}

/// The banner a person reads for a peer notice, another protocol version or member changes it
/// refused: the title names the device on one line and the body says what happens here. The shell's banner, the toolkit's own,
/// paints both whole at a banner's width, never cut with an ellipsis.
#[test]
fn a_version_notice_reads_whole_on_its_banner() {
    let ours = neighbour_wire::PEER_PROTOCOL_VERSION;
    for notice in [
        tilo_peer_state::direct::PeerNotice::Protocol(ours.wrapping_add(2)),
        tilo_peer_state::direct::PeerNotice::Protocol(ours.wrapping_sub(2)),
        tilo_peer_state::direct::PeerNotice::Unsigned(collab_types::WorkspaceId::new()),
    ] {
        let named = tilo_runtime::device::version_notice::Named {
            device: Some("Framework 16"),
            workspace: Some("Design Studio"),
            owner: Some("Ada Lovelace"),
        };
        for named in [
            named,
            tilo_runtime::device::version_notice::Named::default(),
        ] {
            let (title, body) = tilo_runtime::device::version_notice::text(notice, named);
            let content = ui::widget::BannerContent::new(ui::widget::BannerKind::Warning, &title)
                .with_message(Some(body.clone()))
                .with_source(Some("Updates"));
            let painted = |width: f64| {
                let theme = tilo_ui_base::Theme::dark();
                let mut text = tilo_ui_base::TextRenderer::new();
                let height = ui::widget::Banner::height(&content, width, &mut text, &theme);
                let rect = tilo_ui_base::vello::kurbo::Rect::new(0.0, 0.0, width, height);
                let mut scene = tilo_ui_base::vello::Scene::new();
                ui::widget::Banner::paint(
                    &mut tilo_ui_base::paint::PaintCtx::new(
                        &mut scene,
                        tilo_ui_base::vello::kurbo::Affine::IDENTITY,
                        &mut text,
                        &theme,
                    ),
                    rect,
                    &content,
                    tilo_ui_base::vello::kurbo::Point::new(-1.0, -1.0),
                );
                let runs = &scene.encoding().resources.glyph_runs;
                let glyphs = runs.iter().map(|run| run.glyphs.len()).sum::<usize>();
                (glyphs, runs.len())
            };
            let (banner_glyphs, banner_lines) = painted(360.0);
            let (whole_glyphs, whole_lines) = painted(2000.0);
            assert_eq!(
                banner_glyphs + (banner_lines - whole_lines),
                whole_glyphs,
                "the banner cut the notice: {title} / {body}"
            );
        }
    }
}

/// A workspace id a test posts notices in, and another: the notice's own row names the one it was
/// posted in.
const STUDIO: &str = "8b0e8f5e-6c1f-4f4e-9d4a-1f2e3d4c5b6a";
const HOME: &str = "2f4b8c1a-0d3e-4f5a-9b6c-7d8e9f0a1b2c";

/// An app answers, declines, opens and reads only the banner it posted: another app's call keeps
/// ringing, its banner stays on screen, and its notice is not read. The app that posted the call
/// answers it.
#[test]
fn an_app_reaches_only_the_banners_it_posted() {
    for verb in ["answer-call", "decline-call", "open-banner", "read"] {
        let rig = rig();
        let mut call = from_app(sent(rig.daemon.alloc_id()), "so.tilo.chat");
        call.incoming_call = true;
        call.sender_name = Some("Mia".to_owned());
        call.contact_endpoint = Some("mia".to_owned());
        call.actions = [("answer", "Answer"), ("decline", "Decline")]
            .iter()
            .map(|(key, label)| ((*key).to_owned(), (*label).to_owned()))
            .collect();
        rig.daemon.push(call);
        rig.step();
        let mut served = Served::new(Rc::clone(&rig.bridge));
        assert!(served.poll(), "the call is a reading");
        let id = rig
            .feed()
            .banners
            .last()
            .expect("the call rings on screen")
            .notification
            .id;
        let bannered = Map::from_iter([("banner".to_owned(), serde_json::json!(id.to_string()))]);
        let by_mail = served.invoke_for(&through("so.tilo.mail"), "", BANNERS, verb, &bannered);
        assert!(
            matches!(by_mail, Err(ApiError::Refused { .. })),
            "another app cannot {verb} Chat's banner: {by_mail:?}"
        );
        rig.step();
        assert!(
            rig.heard.taken.lock().unwrap().is_empty(),
            "{verb} ran nothing on another app's word"
        );
        assert_eq!(rig.feed().banners.len(), 1, "the call keeps ringing");
        served.poll();
        assert_eq!(reading_of(&served), None, "the notice is not read");
    }

    // The app that posted the call answers it.
    let rig = rig();
    let mut call = from_app(sent(rig.daemon.alloc_id()), "so.tilo.chat");
    call.incoming_call = true;
    call.sender_name = Some("Mia".to_owned());
    call.contact_endpoint = Some("mia".to_owned());
    call.actions = [("answer", "Answer")]
        .iter()
        .map(|(key, label)| ((*key).to_owned(), (*label).to_owned()))
        .collect();
    rig.daemon.push(call);
    rig.step();
    let mut served = Served::new(Rc::clone(&rig.bridge));
    assert!(served.poll());
    let id = rig
        .feed()
        .banners
        .last()
        .expect("the call rings")
        .notification
        .id;
    invoke_banner(
        &mut served,
        "answer-call",
        serde_json::json!({ "banner": id.to_string() }),
    );
    rig.step();
    let taken = rig.heard.taken.lock().unwrap().clone();
    assert!(
        taken.iter().any(|(_, said)| said == "action answer"),
        "its own app answers the call: {taken:?}"
    );
}

/// Undoing the person's clear and closing the notice they read are theirs: an app is refused,
/// and neither happens.
#[test]
fn an_app_cannot_undo_the_persons_clear_or_close_their_reading() {
    let rig = rig();
    let mut served = Served::new(Rc::clone(&rig.bridge));
    for verb in ["undo-clear", "close-reading"] {
        let spy = served.invoke_for(&through("org.example.Spy"), "", RESOURCE, verb, &Map::new());
        assert!(
            matches!(spy, Err(ApiError::Refused { .. })),
            "an app cannot {verb}: {spy:?}"
        );
    }
}

/// A notice is the app's in the workspace it was posted in: the same app id in another workspace
/// closes nothing, and in its own it still does.
#[test]
fn a_notice_belongs_to_its_app_in_the_workspace_it_was_posted_in() {
    let rig = rig();
    let mut note = from_app(sent(rig.daemon.alloc_id()), "so.tilo.chat");
    note.caller = Some(Caller {
        app_id: "so.tilo.chat".into(),
        workspace: Some(STUDIO.to_owned()),
    });
    rig.daemon.push(note);
    rig.step();
    let mut served = Served::new(Rc::clone(&rig.bridge));
    assert!(served.poll(), "the notice is a reading");
    let id = rig
        .feed()
        .banners
        .last()
        .expect("the notice is on screen")
        .notification
        .id;
    let dismiss = Map::from_iter([("notification".to_owned(), serde_json::json!(id))]);

    let elsewhere = served.invoke_for(
        &through("so.tilo.chat"),
        HOME,
        RESOURCE,
        "dismiss",
        &dismiss,
    );
    assert!(
        matches!(elsewhere, Err(ApiError::Refused { .. })),
        "the same app id in another workspace closes nothing: {elsewhere:?}"
    );
    rig.step();
    assert_eq!(rig.feed().banners.len(), 1, "the notice stays");

    let here = served.invoke_for(
        &through("so.tilo.chat"),
        STUDIO,
        RESOURCE,
        "dismiss",
        &dismiss,
    );
    assert!(
        here.is_ok(),
        "the app in the workspace it posted in closes it: {here:?}"
    );
    rig.step();
    assert!(rig.feed().banners.is_empty(), "the notice left");
}

/// Dismissing a group is per workspace: the same app id's group in another workspace stays, and in
/// its own it goes.
#[test]
fn a_group_dismissal_stays_in_the_workspace_the_group_was_posted_in() {
    let rig = rig();
    let mut note = from_app(sent(rig.daemon.alloc_id()), "so.tilo.chat");
    note.caller = Some(Caller {
        app_id: "so.tilo.chat".into(),
        workspace: Some(STUDIO.to_owned()),
    });
    rig.daemon.push(note);
    rig.step();
    rig.desktop.retire_banners();
    assert_eq!(
        rig.history(),
        ["New mail"],
        "the notice waits in the centre"
    );
    let mut served = Served::new(Rc::clone(&rig.bridge));
    assert!(served.poll(), "the centre is a reading");
    let key = centre::group_key(&rig.bridge.borrow().desktop.log().history()[0])
        .expect("the notice groups under its app");
    let dismissing = Map::from_iter([("group".to_owned(), serde_json::json!(key))]);

    let elsewhere = served.invoke_for(
        &through("so.tilo.chat"),
        HOME,
        RESOURCE,
        "dismiss",
        &dismissing,
    );
    assert!(
        matches!(elsewhere, Err(ApiError::Refused { .. })),
        "the same app id in another workspace dismisses no group: {elsewhere:?}"
    );
    rig.step();
    assert_eq!(rig.history(), ["New mail"], "the notice stays");

    let here = served.invoke_for(
        &through("so.tilo.chat"),
        STUDIO,
        RESOURCE,
        "dismiss",
        &dismissing,
    );
    assert!(
        here.is_ok(),
        "the app in the workspace it posted in dismisses its group: {here:?}"
    );
    rig.step();
    assert!(rig.history().is_empty(), "the notice left");
}

/// A notice with no workspace is no workspace's: an app in one cannot dismiss it.
#[test]
fn a_notice_with_no_workspace_is_no_workspaces() {
    let rig = rig();
    let mut note = from_app(sent(rig.daemon.alloc_id()), "so.tilo.chat");
    note.actions = vec![("archive".to_owned(), "Archive".to_owned())];
    rig.daemon.push(note);
    rig.step();
    let mut served = Served::new(Rc::clone(&rig.bridge));
    assert!(served.poll(), "the notice is a reading");
    let id = rig
        .feed()
        .banners
        .last()
        .expect("the notice is on screen")
        .notification
        .id;
    let closing = Map::from_iter([("notification".to_owned(), serde_json::json!(id))]);
    let elsewhere = served.invoke_for(
        &through("so.tilo.chat"),
        HOME,
        RESOURCE,
        "dismiss",
        &closing,
    );
    assert!(
        matches!(elsewhere, Err(ApiError::Refused { .. })),
        "a workspace cannot dismiss a notice that belongs to none: {elsewhere:?}"
    );
    let reading = Map::from_iter([("banner".to_owned(), serde_json::json!(id.to_string()))]);
    let read = served.invoke_for(&through("so.tilo.chat"), HOME, BANNERS, "read", &reading);
    assert!(
        matches!(read, Err(ApiError::Refused { .. })),
        "a workspace cannot read a banner that belongs to none: {read:?}"
    );
    rig.step();
    assert_eq!(rig.feed().banners.len(), 1, "the notice stays");
    served.poll();
    assert_eq!(reading_of(&served), None, "the notice is not read");
}

/// Contacts is the app by its own id: a package id the fleet maps to it, like `dev.tilo.contacts`,
/// is another app, and refuses to choose who breaks through.
#[test]
fn only_the_contacts_apps_own_id_chooses_the_priority_contacts() {
    let rig = rig();
    let mut served = Served::new(Rc::clone(&rig.bridge));
    let people = Map::from_iter([
        ("ids".to_owned(), serde_json::json!(["ada"])),
        ("names".to_owned(), serde_json::json!(["Ada Lovelace"])),
        (
            "endpoints".to_owned(),
            serde_json::json!(["ada@example.org"]),
        ),
    ]);
    let impostor = served.invoke_for(
        &through("dev.tilo.contacts"),
        "",
        RESOURCE,
        "set-priority-contacts",
        &people,
    );
    assert!(
        matches!(impostor, Err(ApiError::Refused { .. })),
        "a development id is not Contacts: {impostor:?}"
    );
    assert_eq!(
        rig.daemon.priority_contacts().contacts().len(),
        0,
        "nobody was chosen"
    );
}
