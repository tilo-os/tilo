//! The person's notifications on the desktop: what apps sent the notifications service, and what
//! the session's own roles tell, shown by the banners app and kept in the shell's centre. Every
//! notification passes through one log, and what an app sent also continues on the person's other
//! devices ([`across`]).

mod across;
pub(crate) mod telling;

use crate::banners::Banners as _;
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::banners::BannerAsk;
use crate::hosted::NotificationCentre;
use serde_json::{Map, Value};
use settings_store::notification_policy::{EffectiveNotificationPolicy, NotificationPolicy};
use settings_store::system_sounds::{QuietState, SystemSoundEvent};
use tilo_actions::{ActionAddress, ActionOutput, ApiError, ResourceSpec};
use tilo_app_id::apps;
use tilo_lock::MutexRecover as _;
use tilo_notifications_service::centre;
use tilo_notifications_service::centre::{DesktopNotifications, NotificationOutcome};
use tilo_notifications_service::centre::{
    Notification, NotificationIconKind, NotificationPerson, QuietReason, RemoteNotificationRoute,
    ScheduledNotificationTarget,
};
use tilo_notifications_service::{
    Arrival, Caller, Callers, CloseReason, ContactProjection, Notifications, Sender,
};
use tilo_resource::Effect as _;
use tilo_service::{Service, Started, decode, offer, reading};
use tilo_session_client::device_records::{Arrived, DeviceRecord};
use tilo_session_power::PowerLink;
use tilo_workspace_service::workspaces::person_workspace::devices::SharedNotice;

use crate::app_icons;
use crate::i18n::{t, t_args};
use crate::platform::notice::{Closed, Notice, Notices, Place};
use crate::portal_link::PortalSide;
use crate::system_sounds::SystemSounds;

pub(crate) const fn severity_name(severity: centre::NotificationSeverity) -> &'static str {
    match severity {
        centre::NotificationSeverity::Info => "info",
        centre::NotificationSeverity::Warning => "warning",
        centre::NotificationSeverity::Error => "error",
    }
}

/// `notice` as the notifications service carries it: the session's own word about the machine, or a
/// role's, shown as any other notification.
#[must_use]
pub(crate) fn served(notice: &Notice, id: u32) -> tilo_notifications_service::Notification {
    tilo_notifications_service::Notification {
        id,
        app_name: notice.app.clone(),
        summary: notice.title.clone(),
        body: notice.body.clone(),
        actions: notice.actions.clone(),
        expire_timeout: notice.expires_after.map_or(-1, |after| {
            i32::try_from(after.as_millis()).unwrap_or(i32::MAX)
        }),
        urgency: notice.urgency,
        machine_wide: notice.machine_wide,
        suppress_sound: notice.sound.is_some(),
        // The session raises its own notice: it is the system's word about the machine, not a
        // sender's.
        system: true,
        ..tilo_notifications_service::Notification::new(0)
    }
}

/// Show `notice` through the notifications service, and say which notification went out: a producer
/// whose notice the person acts on finds their answer by that id.
pub(crate) fn tell_daemon(notice: &Notice, notifications: &Notifications) -> u32 {
    let id = notifications.alloc_id();
    notifications.push(served(notice, id));
    id
}

/// The most unread notifications one app's icon counts to.
const MAX_BADGE: u32 = 9_999;

/// How long the read of the person's log is held for something new: a device that waits counts
/// as looking, so a thing told while the session runs reaches it at once.
const TELLING_WAIT_MS: u64 = 3_000;

/// How long the ask for it may take end to end: longer than the hold, so the log's own wait is
/// what answers it.
const TELLING_REQUEST_WAIT_MS: u64 = 5_000;

/// Keep what the centre holds, so the next session opens the centre this one had: its titles, its
/// bodies, its senders and how old each is. What a row could act on does not survive: the sender,
/// its actions and the session's routes are gone with it.
pub(crate) fn save_history(notices: &DesktopNotifications, kept: &DeviceRecord) {
    let encoded = match notices
        .kept(tilo_process_services::time::wall())
        .and_then(|encoded| serde_json::from_slice::<serde_json::Value>(&encoded))
    {
        Ok(encoded) => encoded,
        Err(error) => {
            tracing::warn!(%error, "the notification centre was not written");
            return;
        }
    };
    kept.set(encoded);
}

/// The device record the centre is kept in.
const KEPT: &str = "so.tilo.session-notifications";

/// Where the centre is kept: one of the device's records, followed, so a change Settings or an
/// agent writes there while the session runs is the centre the person sees.
pub(crate) struct KeptCentre {
    record: DeviceRecord,
    arrived: Arrived,
}

impl KeptCentre {
    /// Show what was written elsewhere since the last pass as the centre's history.
    fn take_up(&self, desktop: &DesktopNotifications) {
        let Some(value) = self.arrived.take() else {
            return;
        };
        let replaced = serde_json::to_vec(
            &value.unwrap_or_else(|| serde_json::json!({ "notifications": [] })),
        )
        .map_err(|error| error.to_string())
        .and_then(|bytes| {
            desktop
                .replace_kept(&bytes, tilo_process_services::time::wall())
                .map_err(|error| error.to_string())
        });
        if let Err(error) = replaced {
            tracing::warn!(%error, "the notification centre written elsewhere was not read");
        }
    }
}

/// Open the centre the last session left, as old as it was, and hand back where it is kept so this
/// session writes it back there and follows it: one of the device's records, as the rest of what
/// the session keeps.
pub(crate) fn restore_history(
    notices: &DesktopNotifications,
    options: &crate::Options,
) -> Option<KeptCentre> {
    let kept = options.records.as_ref()?.record(KEPT);
    match kept.read() {
        Ok(Some(value)) => {
            let restored = serde_json::to_vec(&value)
                .map_err(|error| error.to_string())
                .and_then(|bytes| {
                    notices
                        .restore_kept(&bytes, tilo_process_services::time::wall())
                        .map_err(|error| error.to_string())
                });
            if let Err(error) = restored {
                tracing::warn!(%error, "the notification centre kept was not read");
            }
        }
        Ok(None) => {}
        Err(error) => tracing::warn!(%error, "the notification centre kept was not read"),
    }
    let (record, arrived) = kept
        .follow_waking(options.wake.handle())
        .inspect_err(|error| tracing::warn!(%error, "the notification centre is not followed"))
        .unwrap_or_else(|_| (kept, Arrived::default()));
    Some(KeptCentre { record, arrived })
}

/// The event sound an arrival asks for: a `suppress-sound` sender asks for
/// none, a critical one gets the machine's error voice — something failed,
/// and that sound plays through quiet modes — and anything else gets its
/// category's.
fn sound_event(sent: &tilo_notifications_service::Notification) -> Option<SystemSoundEvent> {
    if sent.suppress_sound {
        return None;
    }
    Some(if sent.urgency == 2 {
        SystemSoundEvent::Error
    } else {
        SystemSoundEvent::for_notification_category(sent.category.as_deref())
    })
}

/// The desktop's notification for what an app sent the daemon, or for the notice the session told
/// (`told`): the tier and the time on screen are the sender's, as `stated` reads them. Critical
/// urgency stays until the person acts, as the specification asks; otherwise `-1` is the desktop's
/// default, `0` stays, and a positive timeout is that many milliseconds on screen.
pub(crate) fn shown(
    sent: tilo_notifications_service::Notification,
    generation: u64,
    told: Option<&Notice>,
) -> Notification {
    let app_id = sent.caller.as_ref().map(|caller| caller.app_id.clone());
    let expires = match sent.expire_timeout {
        timeout if timeout < 0 => None,
        0 => Some(Duration::ZERO),
        ms => Some(Duration::from_millis(u64::try_from(ms).unwrap_or(0))),
    };
    let mut notification = Notification::new(sent.summary, sent.body).stated(sent.urgency, expires);
    // The daemon's id is the notification's: its sender is answered under it.
    notification.id = sent.id;
    notification.answers_sender = true;
    // `app_name` is the sender's own word: an attributed app is named by what the device calls that
    // app — a program with no app behind it by what it calls itself — and an unattributed sender's
    // name is shown as its claim, never as who it is.
    // The desktop's own notice is neither: the session raises it in its own name, so it keeps the
    // name it carries and leads with what the telling said it is about, or the system's mark rather
    // than being read as some app's claim.
    if sent.system {
        notification.app_name = (!sent.app_name.trim().is_empty()).then(|| sent.app_name.clone());
        notification.icon_kind = told.map_or(NotificationIconKind::System, |notice| notice.leading);
    } else {
        notification.app_name = match app_id.as_deref() {
            // A program the launcher proved with no installed app behind it is a command line
            // sender: it is named by the name it gives, the entry it says it comes from, or the
            // terminal it was typed into, never by its file name.
            Some(id) if id.trim().starts_with('/') => Some(crate::app_names::program_sender_name(
                id,
                &sent.app_name,
                sent.desktop_entry.as_deref(),
            )),
            Some(id) => Some(crate::app_names::app_name(id)),
            None => centre::sender_claim(&sent.app_name),
        };
    }
    // Artwork from what proves the app first, then lower-trust hints that can only supply pixels,
    // then the sender's own decoded image. Only ever pixels: it never names or groups the app.
    notification.app_image = app_icons::notification(
        format!("notification:{}:{generation}", sent.id),
        app_id.as_deref(),
        sent.desktop_entry.as_deref(),
        sent.app_icon.as_deref(),
        sent.image_data
            .map(|pixels| ui::raster::rgba8(pixels.rgba, pixels.width, pixels.height)),
        notification.app_name.as_deref(),
    );
    notification.app_id = app_id;
    // The workspace the sending app runs in, as the session knows it: a notice is that app's
    // there, and never the same app's id in another workspace.
    notification.source_workspace = sent
        .caller
        .as_ref()
        .and_then(|caller| caller.workspace.as_deref())
        .and_then(tilo_desktop_model::WorkspaceId::parse);
    // A person named by an attributed communications app leads the banner; the endpoint only picks
    // their colour and is never shown.
    notification.from = sent
        .sender_name
        .zip(sent.contact_endpoint)
        .map(|(name, identity)| NotificationPerson {
            name,
            identity,
            agent: false,
        });
    // A call rings for the person it is from; the category alone is only the app's word.
    if sent.incoming_call && notification.from.is_some() {
        notification.rings = true;
    }
    notification.machine_wide = sent.machine_wide;
    let alarm = sent
        .scheduled
        .as_ref()
        .is_some_and(|occurrence| occurrence.calendar_alarm);
    let alarm_labels = if alarm {
        centre::alarm_action_labels()
    } else {
        Vec::new()
    };
    notification.actions = sent
        .actions
        .into_iter()
        .map(|(key, label)| {
            let label = if key == "default" {
                centre::open_action_label()
            } else {
                alarm_labels
                    .iter()
                    .find(|(alarm_key, _)| *alarm_key == key)
                    .map_or(label, |(_, said)| said.clone())
            };
            (key, label)
        })
        .collect();
    notification.scheduled_target = sent
        .scheduled
        .map(|occurrence| ScheduledNotificationTarget {
            workspace: occurrence.workspace,
            token: occurrence.token,
            occurrence_ms: occurrence.occurrence_ms,
            calendar_alarm: occurrence.calendar_alarm,
            snoozed: false,
            uri: occurrence.uri,
        });
    // Never from the wire: an app that could pierce Do Not Disturb would ask every time.
    notification.show_on_lock_screen = false;
    notification
}

/// The keys a call's answer or decline goes by, as senders name them.
const ANSWER_KEYS: [&str; 2] = ["accept", "answer"];
const DECLINE_KEYS: [&str; 3] = ["decline", "reject", "hangup"];

/// Who a notification came from: the app the session sees in the sender's process (the one it shows
/// a window for), or, for a sender with no window of its own, the app its process is named by — its
/// systemd unit, the installed entry it runs, or its program — as the portal names one. Nothing the
/// sender says about itself is believed.
pub(crate) struct AppCallers {
    /// The apps the session sees run, by process.
    running: Arc<Mutex<BTreeMap<u32, String>>>,
    /// The shell: which workspace an app runs in.
    side: PortalSide,
    /// Where a process with no window of its own is named from.
    requesters: tilo_portal::Requesters,
    /// What a process was already named: naming one reads its cgroup, its program and the installed
    /// entries.
    named: Mutex<BTreeMap<u32, Option<String>>>,
}

impl AppCallers {
    pub(crate) fn new(running: Arc<Mutex<BTreeMap<u32, String>>>, side: PortalSide) -> Self {
        Self {
            running,
            side,
            requesters: tilo_portal::Requesters::host(),
            named: Mutex::new(BTreeMap::new()),
        }
    }

    /// The app the process `pid` belongs to, as the session knows it.
    fn app_of(&self, pid: u32) -> Option<String> {
        if let Some(app_id) = self.running.lock_recover().get(&pid) {
            return Some(app_id.clone());
        }
        let mut named = self.named.lock_recover();
        named
            .entry(pid)
            .or_insert_with(|| self.requesters.identify(pid).map(|caller| caller.app_id))
            .clone()
    }
}

impl Callers for AppCallers {
    fn caller(&self, sender: Sender<'_>) -> Option<Caller> {
        let app_id = self.app_of(sender.pid?)?;
        Some(Caller {
            workspace: self.side.workspace_of(&app_id),
            app_id,
        })
    }
}

/// Where a chosen scheduled notification opens, as `(workspace, uri)` .
type Opened = Rc<RefCell<Vec<(String, String)>>>;

/// The senders whose notification the person chose, as `(sender, action)` .
type Chosen = Rc<RefCell<Vec<(u32, Option<String>)>>>;

/// Where each notice a role told opens, by the shell's notification showing it.
type Noted = Rc<RefCell<BTreeMap<u32, (String, Option<Place>)>>>;

/// The places the person chose from a role's notices since the last look.
type PlacesChosen = Rc<RefCell<Vec<Place>>>;

/// The actions the person chose on a role's notices since the last look, by the notice's tag.
type ActionsChosen = Rc<RefCell<Vec<(String, String)>>>;

/// The notices that closed since the host last took them, each with why.
type ClosedTags = Rc<RefCell<Vec<(String, Closed)>>>;

/// What a person does on a banner the shell shows: each one reaches the desktop's log, the app
/// that sent it or the call it rings for.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Ask {
    Banner(BannerAsk),
    Reply { id: u32, text: String },
    Read(u32),
    AnswerCall(u32),
    DeclineCall(u32),
}

impl SessionNotifications {
    /// Replace the people whose messages may break through focus and Do Not Disturb: what
    /// Contacts hands over, each with the addresses their messages come from.
    fn replace_priority_contacts(&self, contacts: &[ContactProjection]) -> Result<usize, String> {
        self.daemon.priority_contacts().replace_verified(contacts)
    }
}

/// What ties the daemon, the desktop's log and the banners the shell draws together.
pub(crate) struct SessionNotifications {
    daemon: Notifications,
    desktop: DesktopNotifications,
    /// What holding the machine from going idle says: someone is watching (a slideshow, a call).
    power: Option<PowerLink>,
    /// The person's notification policy, kept current by the session's settings watch: what each
    /// arrival is judged by.
    policy: Arc<Mutex<NotificationPolicy>>,
    sounds: SystemSounds,
    /// Each attributed app's latest unread count, kept while its badges are off.
    badges: BTreeMap<String, u32>,
    opened: Opened,
    opening: RefCell<Vec<u32>>,
    /// The kept notifications the person handed to an agent, by id, until the pass sends them.
    handed: RefCell<Vec<u32>>,
    chosen: Chosen,
    up: BTreeSet<u32>,
    /// The shell's banners up at the last look: a new one is news since then.
    banners_up: BTreeSet<u32>,
    /// Desktop notifications kept out of the centre once their banner left.
    transient: BTreeSet<u32>,
    /// Whether the tilolang shell draws the banners itself: then the session ages them here, as a
    /// banner's stack would, so a banner goes a few seconds after it arrived.
    shell_banners: Cell<bool>,
    /// Counts arrivals, keeping each one's artwork apart.
    generation: u64,
    /// The Do Not Disturb change since the readout last said one: whoever flipped the switch, on
    /// screen it says so.
    quiet_changed: Cell<Option<bool>>,
    /// The banner the person sent keyboard focus to ([`BannerAction::FocusNewest`]), while it
    /// stands: the shell draws it as the one the keys act on.
    focused: Cell<Option<u32>>,
    /// The notice the centre is reading in full, by its id: one that names nowhere to lead, or one
    /// the person asked to read from its banner. `None` lists the centre's notices.
    reading: Cell<Option<u32>>,
    /// Where the centre is written between sessions; `None` keeps it in memory.
    history: Option<KeptCentre>,
    /// What continues on the person's other devices, and what they showed here.
    mirror: Rc<across::Across>,
    noted: Noted,
    places_chosen: PlacesChosen,
    /// The actions the person chose on them since it was last taken, by the notice's tag.
    actions_chosen: ActionsChosen,
    /// The notification showing each notice a role told, by its tag.
    showing: RefCell<BTreeMap<String, u32>>,
    closed: ClosedTags,
    /// The notice each notification the session told carries, until the shell shows it.
    told: RefCell<BTreeMap<u32, Notice>>,
    /// What the person's assistant told them, as one more sender in this centre
    /// ([`telling::Telling`]).
    telling: telling::Telling,
    /// What the person's other devices call this one, as an answer to a telling names it.
    device: RefCell<String>,
}

/// Now, in ms since the epoch, as the record of the person's devices keeps times.
fn unix_ms() -> i64 {
    i64::try_from(tilo_clock::unix_now_ms()).unwrap_or(i64::MAX)
}

impl SessionNotifications {
    /// Show `daemon` 's notifications in `desktop` 's log.
    pub(crate) fn new(
        daemon: Notifications,
        desktop: DesktopNotifications,
        policy: Arc<Mutex<NotificationPolicy>>,
        power: Option<PowerLink>,
        history: Option<KeptCentre>,
    ) -> Self {
        assert!(
            desktop.numbered_from(&daemon.ids()),
            "the centre numbers its notifications from the daemon's ids"
        );
        let opened: Opened = Rc::default();
        let choosing = Rc::clone(&opened);
        let chosen: Chosen = Rc::default();
        let answering = Rc::clone(&chosen);
        let mirror = Rc::new(across::Across::new());
        let answered = Rc::clone(&mirror);
        let noted: Noted = Rc::default();
        let showing_noted = Rc::clone(&noted);
        let places_chosen: PlacesChosen = Rc::default();
        let telling_places = Rc::clone(&places_chosen);
        let actions_chosen: ActionsChosen = Rc::default();
        let telling_actions = Rc::clone(&actions_chosen);
        let closed: ClosedTags = Rc::default();
        let telling_closed = Rc::clone(&closed);
        desktop.on_outcome(move |outcome| match outcome {
            NotificationOutcome::Activated {
                notification,
                action,
            } => {
                // A notice a role told: the person went where it named, and it leaves with the
                // banner they chose.
                if let Some((tag, place)) = showing_noted.borrow_mut().remove(&notification.id) {
                    if let Some(place) = place {
                        telling_places.borrow_mut().push(place);
                    }
                    if let Some(action) = action {
                        telling_actions.borrow_mut().push((tag, action.clone()));
                    }
                }
                // A notification another device shows here is answered there: the action the
                // person chose, or the end of it when they only opened it.
                if let Some(route) = notification.remote_route.clone() {
                    let chosen = action.as_deref().filter(|key| {
                        notification
                            .actions
                            .iter()
                            .any(|(offered, _)| offered == key)
                    });
                    answered.answer_route(&route, chosen);
                }
                // Choosing a scheduled notification opens what it rang for,
                // in the workspace that scheduled it.
                if let Some(target) = notification
                    .scheduled_target
                    .as_ref()
                    .filter(|target| target.valid())
                {
                    choosing
                        .borrow_mut()
                        .push((target.workspace.clone(), target.uri.clone()));
                }
                // Choosing answers the sender, with a token its app may raise its window by: the
                // loop mints it.
                if notification.answers_sender {
                    answering
                        .borrow_mut()
                        .push((notification.id, action.clone()));
                }
            }
            NotificationOutcome::Dismissed { id, answers_sender } => {
                if let Some((tag, _)) = showing_noted.borrow_mut().remove(id) {
                    telling_closed.borrow_mut().push((tag, Closed::Dismissed));
                }
                // Dismissing another device's notification here dismisses it there too: the app's
                // notification closes, and every other copy goes with it.
                answered.dismissed(*id);
                // The sender hears the notification go, with no action to take: dismissed, not run
                // out. Answering it here keeps it ahead of the pass that settles the banner.
                if *answers_sender {
                    answering.borrow_mut().push((*id, None));
                }
            }
        });
        Self {
            daemon,
            desktop,
            power,
            policy,
            sounds: SystemSounds::new(),
            badges: BTreeMap::new(),
            opened,
            opening: RefCell::new(Vec::new()),
            handed: RefCell::default(),
            chosen,
            up: BTreeSet::new(),
            banners_up: BTreeSet::new(),
            transient: BTreeSet::new(),
            shell_banners: Cell::new(false),
            generation: 0,
            quiet_changed: Cell::new(None),
            focused: Cell::new(None),
            reading: Cell::new(None),
            history,
            mirror,
            noted,
            places_chosen,
            actions_chosen,
            showing: RefCell::default(),
            closed,
            told: RefCell::default(),
            telling: telling::Telling::default(),
            device: RefCell::new("Desktop".to_owned()),
        }
    }

    /// The policy as it stands for `app_id` at the local time now; `None` asks for the desktop's
    /// own, which no per-app rule narrows.
    fn effective(
        &self,
        app_id: Option<&str>,
        priority_contact: bool,
    ) -> EffectiveNotificationPolicy {
        let (unix, minute, weekday) = local_now();
        self.policy.lock_recover().effective_for_context(
            app_id,
            priority_contact,
            unix,
            minute,
            weekday,
        )
    }

    /// Whether an app holds the machine from going idle: someone is watching a slideshow or a call.
    fn presenting(&self) -> bool {
        self.power.as_ref().is_some_and(PowerLink::idle_held)
    }

    /// How the person's calm settings stand at the local time now, as the event sounds read them.
    fn quiet_state(&self) -> QuietState {
        let presenting = self.presenting();
        let (_, minute, weekday) = local_now();
        let policy = self.policy.lock_recover();
        QuietState {
            do_not_disturb: policy.do_not_disturb,
            focus: policy.focus.active_at(minute, weekday),
            presenting,
        }
    }

    /// Why fresh banners are held, as the bar and the centre header say it. A focus schedule is
    /// pierced by priority senders, so it is applied per arrival too.
    fn quiet_status(&self) -> Option<String> {
        let (_, minute, weekday) = local_now();
        let policy = self.policy.lock_recover();
        if policy.do_not_disturb {
            return Some(centre::quiet_label(&QuietReason::DoNotDisturb));
        }
        let focus = policy.focus.active_until(minute, weekday);
        drop(policy);
        if self.presenting() {
            return Some(centre::quiet_label(&QuietReason::Presenting));
        }
        focus.map(|end| {
            centre::quiet_label(&QuietReason::FocusUntil(tilo_ui_base::clock::hour_minute(
                (end / 60).into(),
                (end % 60).into(),
            )))
        })
    }

    /// The banner `named` names, or the newest when it names none; `None` when nothing is on
    /// screen or the named one has left.
    fn live_banner(&self, named: Option<&str>) -> Option<Notification> {
        let log = self.desktop.log();
        let active = log.active();
        match named {
            Some(named) => {
                let id = named.trim().parse::<u32>().ok()?;
                active.iter().find(|banner| banner.id == id).cloned()
            }
            None => active.last().cloned(),
        }
    }

    /// Send keyboard focus to the newest banner, and say which one took it.
    ///
    /// # Errors
    /// Nothing is on screen to take it.
    pub(crate) fn focus_newest(&self) -> Result<u32, String> {
        let id = self
            .live_banner(None)
            .ok_or_else(|| "no notification is on screen".to_owned())?
            .id;
        self.focused.set(Some(id));
        Ok(id)
    }

    /// The banner the keyboard is on, while it stands.
    fn focused_banner(&self) -> Option<u32> {
        let id = self.focused.get()?;
        let log = self.desktop.log();
        let stands = log.active().iter().any(|banner| banner.id == id);
        stands.then_some(id)
    }

    /// Turn Do Not Disturb on or off: the one persisted switch, applied here at once so what the
    /// person just flipped is what everything else reads.
    ///
    /// # Errors
    /// The settings document could not be written.
    pub(crate) fn set_do_not_disturb(&self, on: bool) -> std::io::Result<()> {
        self.policy.lock_recover().do_not_disturb = on;
        self.quiet_changed.set(Some(on));
        NotificationPolicy::save_do_not_disturb(on)
    }

    /// The Do Not Disturb change since the readout last confirmed one.
    pub(crate) fn take_quiet_change(&self) -> Option<bool> {
        self.quiet_changed.take()
    }

    /// The shell's log of what it shows: the live banners and the centre kept behind them.
    pub(crate) fn desktop(&self) -> DesktopNotifications {
        self.desktop.clone()
    }

    /// The notifications daemon these arrive in: what an app's own connection shows into, so a
    /// notification it sent is a banner and a row like the desktop's own notices.
    pub(crate) fn daemon(&self) -> Notifications {
        self.daemon.clone()
    }

    /// Keep this device's notifications in the record of the person's devices followed as
    /// `devices` from now on, as the device `cert` names, while their `continuity` lets them
    /// continue, and show what their other devices keep there: the follow wakes the session's pass
    /// each time the record moves.
    pub(crate) fn attach_record(
        &self,
        devices: crate::followed_resource::FollowedResource<
            tilo_workspace_service::workspaces::person_workspace::devices::Devices,
        >,
        cert: &tilo_user_identity::DeviceCert,
        continuity: crate::platform::fabric::Continuity,
    ) {
        self.mirror.attach(devices, cert, continuity);
    }

    /// Show here what the record of the person's devices says moved: what they answered elsewhere
    /// of this device's notifications is carried out, and what their other devices show is shown,
    /// or taken away.
    fn follow_devices(&mut self) {
        let now = unix_ms();
        let Some(followed) = self.mirror.follow(now) else {
            return;
        };
        for (daemon_id, chosen) in followed.answered {
            self.answer_local(daemon_id, chosen.as_deref());
        }
        for (route, notice) in followed.show {
            self.remote_project(&route, notice, now);
        }
        for (source, id) in followed.gone {
            self.desktop.retire_remote(&source, id);
        }
    }

    /// Show what another of the person's devices shows, which `route` leads back to: an app's
    /// notification there, named after that device, when this person lets this app's
    /// notifications cross.
    fn remote_project(&self, route: &RemoteNotificationRoute, notice: SharedNotice, now_ms: i64) {
        let effective = self.effective(Some(notice.app_id.as_str()), false);
        if !effective.cross_device {
            return;
        }
        let source_label = route.source_label.clone();
        let mut notification = Notification::new(notice.title.clone(), notice.body.clone()).stated(
            u8::try_from(notice.urgency).unwrap_or(0),
            Some(Duration::from_millis(
                u64::try_from(notice.until_ms.saturating_sub(now_ms)).unwrap_or(0),
            )),
        );
        // The app's own name beside the device it was told on: a row here says what was told, and
        // whose device told it.
        notification.app_name = Some(match notice.app_name.trim() {
            "" => t_args(
                "notification-from-device-only",
                &[("device", source_label.into())],
            ),
            app => t_args(
                "notification-from-device",
                &[("app", app.into()), ("device", source_label.into())],
            ),
        });
        notification.app_id = Some(notice.app_id.clone());
        notification.actions = notice
            .actions
            .iter()
            .map(|action| (action.key.clone(), action.label.clone()))
            .collect();
        notification.remote_route = Some(route.clone());
        // A device's notification never expands what the lock screen says here, and its text only
        // shows when previews may.
        notification.show_on_lock_screen = false;
        notification.show_preview = !notice.redacted;
        let id = if let Some(existing) = self.desktop.replace_remote(&notification) {
            existing
        } else if effective.banners && !self.presenting() && !self.desktop.centre_open() {
            self.desktop.post(notification)
        } else {
            self.desktop.post_quiet(notification)
        };
        self.mirror.shown(id, route, notice);
    }

    /// Carry out what the person answered on another device of the notification this one keeps in
    /// the record: `action` the one they chose there, or `None` for being done with it. Every
    /// other copy goes with it.
    fn answer_local(&mut self, daemon_id: u32, action: Option<&str>) {
        if let Some(key) = action {
            self.daemon.action_invoked(daemon_id, key, None);
        }
        self.daemon.closed(daemon_id, CloseReason::Dismissed);
        self.desktop.withdraw(daemon_id);
        self.transient.remove(&daemon_id);
        self.up.remove(&daemon_id);
        self.mirror.retire(daemon_id);
    }

    /// The notifications the shell shows now, live or kept.
    fn shown_ids(&self) -> BTreeSet<u32> {
        let log = self.desktop.log();
        log.active()
            .iter()
            .chain(log.history().iter())
            .map(|notification| notification.id)
            .collect()
    }

    /// The targets of scheduled notifications the person chose since the last look, as
    /// `(workspace, uri)` , for the session to open.
    pub(crate) fn take_opened(&self) -> Vec<(String, String)> {
        std::mem::take(&mut *self.opened.borrow_mut())
    }

    /// The notification centre as the session publishes it.
    pub(crate) fn centre(&self) -> NotificationCentre {
        let log = self.desktop.log();
        let notices = log
            .active()
            .iter()
            .chain(log.history().iter())
            .rev()
            .map(|notification| crate::hosted::Notice {
                number: u64::from(notification.id),
                title: notification.title.clone(),
                body: notification.body.clone(),
                from: notification.app_name.clone().unwrap_or_default(),
                kind: severity_name(notification.severity).to_owned(),
                seen: !self.desktop.is_unread(notification.id),
                actions: notification
                    .actions
                    .iter()
                    .map(|(key, label)| crate::hosted::NoticeAction {
                        key: key.clone(),
                        label: label.clone(),
                    })
                    .collect(),
            })
            .collect();
        NotificationCentre {
            count: self.desktop.unread(),
            quiet: self.quiet_status(),
            notices,
            banners: log
                .active()
                .iter()
                .rev()
                .map(|notice| u64::from(notice.id))
                .collect(),
            banner: log.active().last().map(|notice| u64::from(notice.id)),
            undo: self.desktop.can_undo_clear(),
        }
    }

    /// Tell the person something, as an app's `notify` does: `kind` is the centre's severity
    /// (`info` unless `warning` or `error`), and `from` who it is from when it is named.
    pub(crate) fn post(&self, title: &str, body: &str, from: &str, kind: &str) {
        use centre::{Notification, NotificationSeverity};
        let severity = match kind {
            "warning" => NotificationSeverity::Warning,
            "error" => NotificationSeverity::Error,
            _ => NotificationSeverity::Info,
        };
        let notification =
            Notification::new(title.to_owned(), body.to_owned()).with_severity(severity);
        self.desktop.post(if from.is_empty() {
            notification
        } else {
            notification.with_app_name(from)
        });
    }

    /// Choose a retained notification in the centre, as the panel asks: one that names nowhere to
    /// lead is read whole there instead, where it stays until the way back.
    pub(crate) fn open(&self, id: u32) -> centre::HistoryActivation {
        // A notice of what the person's assistant told them opens where the thing says, and the
        // thing hears it was seen.
        if self.telling.of(id).is_some() {
            self.telling.opened(id, &self.device.borrow());
            return centre::HistoryActivation::Invoked;
        }
        let activation = self.desktop.activate_history(id);
        if activation == centre::HistoryActivation::Unavailable {
            self.read_in_centre(id);
        }
        activation
    }

    /// Open the retained notification `id` in the app that sent it: what a press on it in the
    /// centre asks, carried out by the loop that opens apps.
    pub(crate) fn ask_open(&self, id: u32) {
        self.opening.borrow_mut().push(id);
    }

    /// The notifications the person chose to open since the last look.
    pub(crate) fn take_opening(&self) -> Vec<u32> {
        std::mem::take(&mut *self.opening.borrow_mut())
    }

    /// Read the notification `id` in full in the centre: what a notice that names nowhere to lead
    /// opens as, and what a banner's Read lands on.
    pub(crate) fn read_in_centre(&self, id: u32) {
        if self.notice_of(id).is_some() {
            self.reading.set(Some(id));
        }
    }

    /// Back from reading a notice in full: the centre lists its notices again.
    pub(crate) fn close_reading(&self) {
        self.reading.set(None);
    }

    /// The notice the centre is reading in full, while it is still one it keeps.
    fn reading_notice(&self) -> Option<u32> {
        let id = self.reading.get()?;
        let log = self.desktop.log();
        let kept = log
            .active()
            .iter()
            .chain(log.history().iter())
            .any(|notice| notice.id == id);
        if kept {
            Some(id)
        } else {
            self.reading.set(None);
            None
        }
    }

    /// Hand the notification `id` the centre shows to the agent the person keeps in the
    /// workspace in front: what the row asks, carried out by the pass that sends it to the agent
    /// ([`Shared::deliver_hands`]). A notification no longer shown is not handed on.
    pub(crate) fn hand(&self, id: u32) {
        if self.notice_of(id).is_some() {
            self.handed.borrow_mut().push(id);
        }
    }

    /// The notification `id`, still up as a banner or kept in the centre.
    pub(crate) fn notice_of(&self, id: u32) -> Option<centre::Notification> {
        let log = self.desktop.log();
        log.active()
            .iter()
            .find(|notification| notification.id == id)
            .or_else(|| log.history_entry(id))
            .cloned()
    }

    /// The notifications handed to an agent since the last look.
    pub(crate) fn take_handed(&self) -> Vec<u32> {
        std::mem::take(&mut *self.handed.borrow_mut())
    }

    /// What the person's other devices call this one, as an answer to a telling names it.
    pub(crate) fn name_this_device(&self, name: String) {
        if !name.trim().is_empty() {
            *self.device.borrow_mut() = name;
        }
    }

    /// What this device is called, as an answer to a telling names it.
    pub(crate) fn device_name(&self) -> String {
        self.device.borrow().clone()
    }

    /// The place in the log of what the person was told this has read up to.
    pub(crate) fn telling_after(&self) -> u64 {
        self.telling.after()
    }

    /// Take what the person's log says into the centre, read in `workspace`: a thing that still
    /// waits stands there, and one answered or taken back goes. What is held back from banners is
    /// held back here too.
    pub(crate) fn take_told(
        &self,
        list: tilo_person_services::person_telling::ToldList,
        workspace: &str,
    ) {
        let quiet = self.quiet_status().is_some();
        self.telling
            .take(list, &self.desktop, quiet, workspace, self.reading_notice());
    }

    /// What the person did on a notice of the log, to ask the daemon on this pass.
    pub(crate) fn take_told_asks(&self) -> Vec<telling::Invocation> {
        self.telling.take_asks()
    }

    /// Where the person asked to go from a notice of the log, with the workspace it is in.
    pub(crate) fn take_told_places(&self) -> Vec<(String, crate::platform::notice::Place)> {
        self.telling.take_places()
    }

    /// Dismiss a retained notification, or every one an app grouped: the centre and the panel list
    /// them no more.
    pub(crate) fn dismiss(&self, id: Option<u32>, group: Option<&str>) {
        match (id, group) {
            (Some(id), _) => {
                // A notice of the log answers its thing as dismissed, and goes.
                if self.telling.of(id).is_some() {
                    self.telling
                        .dismissed(id, &self.device.borrow(), &self.desktop);
                    return;
                }
                self.desktop.dismiss_history(id);
            }
            (None, Some(group)) => {
                let ids: Vec<u32> = self
                    .desktop
                    .log()
                    .history()
                    .iter()
                    .filter(|notification| {
                        centre::group_key(notification).as_deref() == Some(group)
                    })
                    .map(|notification| notification.id)
                    .collect();
                for id in ids {
                    self.desktop.dismiss_history(id);
                }
            }
            (None, None) => {}
        }
    }

    /// Run one of a retained notification's own actions.
    pub(crate) fn run_action(&self, id: u32, key: &str) {
        // A notice of the log runs the thing's own action and answers it by that button.
        if self.telling.of(id).is_some() {
            self.telling.acted(id, key, &self.device.borrow());
            return;
        }
        self.desktop.invoke_action(id, key);
    }

    /// Reply in a banner that offers a reply: what the person typed reaches its sender, and the
    /// banner goes, as the banners' own reply field carries it.
    pub(crate) fn reply(&self, id: u32, text: &str) {
        let Some(banner) = self.banner(id) else {
            return;
        };
        let takes_reply = banner
            .actions
            .iter()
            .any(|(key, _)| key == tilo_notifications_service::INLINE_REPLY);
        if banner.answers_sender && takes_reply {
            self.daemon.replied(banner.id, text);
            self.desktop.answer(crate::banners::BannerAsk::Dismiss(id));
        }
    }

    /// Clear the centre, or bring back what the last Clear all took.
    pub(crate) fn clear(&self) {
        self.desktop.clear_history();
    }

    pub(crate) fn undo_clear(&self) {
        self.desktop.undo_clear();
    }

    /// Tell the person `notice`, replacing one showing under its tag. The notifications service
    /// carries it as it carries an app's, and the shell shows it from there.
    pub(crate) fn tell(&self, notice: &Notice) {
        // The session raises the notice, so it plays its sound here: a sender's category never
        // reaches the events only the session may claim, and the notification carries none for the
        // arrival to repeat.
        if let Some(event) = notice.sound {
            self.sounds.play(event, self.quiet_state(), true);
        }
        self.withdraw_notice(&notice.tag);
        let id = tell_daemon(notice, &self.daemon);
        self.told.borrow_mut().insert(id, notice.clone());
        self.showing.borrow_mut().insert(notice.tag.clone(), id);
    }

    /// Take the notice under `tag` back: what it told is gone.
    pub(crate) fn withdraw_notice(&self, tag: &str) {
        let Some(id) = self.showing.borrow_mut().remove(tag) else {
            return;
        };
        self.told.borrow_mut().remove(&id);
        self.daemon.request_close(id);
        self.closed
            .borrow_mut()
            .push((tag.to_owned(), Closed::Withdrawn));
    }

    /// When the shell's banners next change with no one asking: one running out, or a Clear all's
    /// undo closing.
    pub(crate) fn next_deadline(&self) -> Option<Instant> {
        self.desktop.next_deadline()
    }

    /// The tilolang shell draws this device's banners itself: the session ages them here, so a
    /// banner goes a few seconds after it arrived rather than waiting for a dismissal.
    pub(crate) fn set_shell_banners(&self) {
        self.shell_banners.set(true);
    }

    /// The places the person chose from a role's notices since this was last taken.
    pub(crate) fn take_places_chosen(&self) -> Vec<Place> {
        std::mem::take(&mut *self.places_chosen.borrow_mut())
    }

    /// The actions the person chose on a role's notices since this was last taken, by the notice's
    /// tag: those whose tag starts with `tagged`, or every other one for `None`, so that each role
    /// takes only the answers to its own notices.
    pub(crate) fn take_actions_chosen(&self, tagged: Option<&str>) -> Vec<(String, String)> {
        let mut chosen = self.actions_chosen.borrow_mut();
        let (mine, others): (Vec<_>, Vec<_>) =
            std::mem::take(&mut *chosen)
                .into_iter()
                .partition(|(tag, _)| match tagged {
                    Some(prefix) => tag.starts_with(prefix),
                    None => !OWN_TAGS.iter().any(|prefix| tag.starts_with(prefix)),
                });
        *chosen = others;
        mine
    }

    /// The notices that closed since this was last taken, each with why.
    pub(crate) fn take_closed(&self) -> Vec<(String, Closed)> {
        std::mem::take(&mut *self.closed.borrow_mut())
    }

    /// Take in what arrived and what the banners asked, and hand the banners what they show now.
    /// `token` mints the token an app raises its window by. Answers whether a banner the person was
    /// not shown before is up now, for their visual alert.
    pub(crate) fn step(&mut self, token: &mut dyn FnMut() -> Option<String>) -> bool {
        // The tilolang shell draws its banners from the log, so the session ages them: every live
        // banner counts as on screen, so one goes a few seconds after it arrived, with nothing
        // over it holding it.
        if self.shell_banners.get() {
            let now = tilo_process_services::time::now();
            let on_screen: Vec<u32> = self
                .desktop
                .log()
                .active()
                .iter()
                .rev()
                .map(|notice| notice.id)
                .collect();
            self.desktop.present(now, &on_screen, false);
        }
        // What the person's other devices show, and what they answered of this device's
        // notifications, comes in before the banners age.
        self.follow_devices();
        // What the person chose is answered before the pass settles what left the stack: choosing a
        // banner retires it into the centre like an expiring one, and closing its sender first
        // would take the choice with it — the app would hear only that its notification expired.
        self.answer_chosen(token);
        // Banners whose time on screen ran out leave next.
        self.desktop.expire(tilo_process_services::time::now());
        self.settle(CloseReason::Expired);
        // Whether fresh banners are held, for the bar's bell and the centre header, before they are
        // published.
        self.desktop.set_quiet(self.quiet_status());
        // The machine's graphics stopped for good: the person is told once, in the pass the
        // renderers' record first says so.
        crate::notices::tell_graphics_fallback(&self.daemon);
        for arrival in self.daemon.drain() {
            self.arrive(arrival);
        }
        self.settle(CloseReason::Dismissed);
        // What the shell no longer shows of this device's notifications leaves the person's other
        // devices with it.
        let shown = self.shown_ids();
        self.mirror.prune(&shown, unix_ms());
        // A notice the service no longer holds and the shell no longer shows is done with: nothing
        // is taken back under its tag again, so it is not kept for that.
        self.showing
            .borrow_mut()
            .retain(|_, id| self.daemon.notification(*id).is_some());
        // A notice whose row left the shell keeps nothing of it.
        self.noted.borrow_mut().retain(|id, _| shown.contains(id));
        // Every banner the shell puts up passes through its log, whether an app sent it or the
        // session raised it: a new one there is what the person was just told.
        let banners: BTreeSet<u32> = self
            .desktop
            .log()
            .active()
            .iter()
            .map(|notification| notification.id)
            .collect();
        let appeared = banners.difference(&self.banners_up).next().is_some();
        self.banners_up = banners;
        // What the centre kept since the last look is written to this person's state, so a restart
        // opens the centre it had.
        if let Some(kept) = &self.history {
            kept.take_up(&self.desktop);
        }
        if self.desktop.take_history_dirty()
            && let Some(kept) = &self.history
        {
            save_history(&self.desktop, &kept.record);
        }
        self.publish_badges();
        appeared
    }

    fn arrive(&mut self, arrival: Arrival) {
        match arrival {
            Arrival::Notify(sent) => {
                let sender = sent.id;
                let transient = sent.transient;
                let app_id = sent.caller.as_ref().map(|caller| caller.app_id.clone());
                let system = sent.system;
                let badge_count = sent.badge_count;
                let sound = sound_event(&sent);
                let effective = self.effective(app_id.as_deref(), sent.priority_contact);
                // A notification under a shown one's id replaces it.
                self.desktop.withdraw(sender);
                self.transient.remove(&sender);
                self.generation = self.generation.wrapping_add(1);
                // What only the telling knows of this notification: its mark, its place, and the
                // tag it is taken back under.
                let told = self.told.borrow_mut().remove(&sender);
                let mut notification = shown(sent, self.generation, told.as_ref());
                notification.show_preview = effective.previews;
                notification.show_on_lock_screen = effective.lock_screen;
                // What the person's other devices show of it, judged by the same policy: their own
                // rules decide whether it is shown there, and its text leaves this device only when
                // previews may. The desktop's own news is about this machine and stays here.
                if effective.cross_device && !system {
                    self.mirror.project(
                        sender,
                        (
                            notification.app_id.as_deref().unwrap_or_default(),
                            notification.app_name.as_deref().unwrap_or_default(),
                        ),
                        &notification,
                        effective.previews,
                        unix_ms(),
                    );
                }
                // Held banners go straight to the centre, unread: quiet asks for calm, not to be
                // kept uninformed. Presenting is held whatever the sender's own rule says, and so
                // is a banner while the centre stands open: it joins the list the person is reading
                // rather than covering it.
                let id = if effective.banners && !self.presenting() && !self.desktop.centre_open() {
                    self.desktop.post(notification)
                } else {
                    self.desktop.post_quiet(notification)
                };
                // A notice the session told is the shell's notification `id` now: that is what
                // choosing it names.
                if let Some(told) = told {
                    self.noted.borrow_mut().insert(id, (told.tag, told.place));
                }
                if transient {
                    self.transient.insert(id);
                }
                // The app's latest count is kept even while this person has
                // its badges off: turning them back on shows the number now,
                // not the last one painted.
                if let (Some(app_id), Some(count)) = (app_id, badge_count) {
                    if count == 0 {
                        self.badges.remove(&app_id);
                    } else {
                        self.badges.insert(app_id, count.min(MAX_BADGE));
                    }
                }
                if let Some(event) = sound {
                    // Notifications and messages carry the policy's own verdict, which lets a
                    // priority sender through focus time; other events follow System sounds alone.
                    let allows = !matches!(
                        event,
                        SystemSoundEvent::Notification | SystemSoundEvent::Message
                    ) || effective.sounds;
                    self.sounds.play(event, self.quiet_state(), allows);
                }
            }
            Arrival::Close(sender) => {
                self.told.borrow_mut().remove(&sender);
                self.noted.borrow_mut().remove(&sender);
                self.desktop.withdraw(sender);
                self.transient.remove(&sender);
                self.up.remove(&sender);
            }
        }
    }

    /// Answer the apps whose notification the person chose: the token, the action, then the close.
    fn answer_chosen(&self, token: &mut dyn FnMut() -> Option<String>) {
        for (sender, action) in std::mem::take(&mut *self.chosen.borrow_mut()) {
            if let Some(key) = &action {
                self.daemon.action_invoked(sender, key, token());
            }
            self.daemon.closed(sender, CloseReason::Dismissed);
        }
    }

    /// The live banner `id` .
    fn banner(&self, id: u32) -> Option<Notification> {
        self.desktop
            .log()
            .active()
            .iter()
            .find(|notification| notification.id == id)
            .cloned()
    }

    fn ask(&self, ask: Ask) {
        match ask {
            Ask::Banner(ask) => self.desktop.answer(ask),
            Ask::Reply { id, text } => {
                let Some(banner) = self.banner(id) else {
                    return;
                };
                let takes_reply = banner
                    .actions
                    .iter()
                    .any(|(key, _)| key == tilo_notifications_service::INLINE_REPLY);
                if banner.answers_sender && takes_reply {
                    self.daemon.replied(banner.id, &text);
                    self.desktop.answer(BannerAsk::Dismiss(id));
                }
            }
            Ask::Read(id) => {
                // It opens as the page that reads it whole, once it has moved to the centre.
                self.read_in_centre(id);
                if self.banner(id).is_some() {
                    self.desktop.answer(BannerAsk::Dismiss(id));
                }
                self.desktop.ask_centre(true);
            }
            Ask::AnswerCall(id) => self.call(id, true),
            Ask::DeclineCall(id) => self.call(id, false),
        }
    }

    /// Answer or decline the call banner `id` rings for: the caller's own answer or decline when it
    /// offers one, else opening the call (its default action) or closing the banner.
    fn call(&self, id: u32, answer: bool) {
        let Some(banner) = self.banner(id) else {
            return;
        };
        let keys: &[&str] = if answer { &ANSWER_KEYS } else { &DECLINE_KEYS };
        let offered = banner
            .actions
            .iter()
            .map(|(key, _)| key.clone())
            .find(|key| keys.contains(&key.as_str()));
        self.desktop.answer(match offered {
            Some(key) => BannerAsk::Invoke(id, key),
            None if answer => BannerAsk::Activate(id),
            None => BannerAsk::Dismiss(id),
        });
    }

    /// Tell the senders of banners no longer up that they closed, for `reason` ; keep a transient
    /// one out of the centre.
    fn settle(&mut self, reason: CloseReason) {
        let up: BTreeSet<u32> = self
            .desktop
            .log()
            .active()
            .iter()
            .filter(|notification| notification.answers_sender)
            .map(|notification| notification.id)
            .collect();
        let left: Vec<u32> = self.up.difference(&up).copied().collect();
        self.up = up;
        for sender in left {
            self.daemon.closed(sender, reason);
            if self.transient.remove(&sender) {
                self.desktop.withdraw(sender);
            }
        }
    }
}

/// What the shell publishes of each app's badge after each pass: its unread count as the person's
/// policy shows it, so every view that reads the badge needs no rule of its own.
impl SessionNotifications {
    fn publish_badges(&self) {
        let badges: BTreeMap<String, u32> = {
            let policy = self.policy.lock_recover();
            self.badges
                .iter()
                .map(|(app_id, count)| {
                    let shown = policy
                        .per_app
                        .get(app_id)
                        .and_then(|rule| rule.badges)
                        .unwrap_or(policy.show_badges);
                    (app_id.clone(), if shown { *count } else { 0 })
                })
                .collect()
        };
        self.desktop.show_badges(badges);
    }
}

/// The resource the notification centre is published under.
pub const RESOURCE: &str = "session:notifications";

/// The notification centre as the session publishes it: what was kept there and what each
/// notification does. Its kind is what an app's signed manifest declares to read it: what was
/// told to the person is theirs, and the app that shows their notifications names the kind.
#[derive(tilo_resource::Row)]
#[row(
    kind = "so.tilo.session.notifications",
    label = "Notifications",
    effects = CentreAction
)]
pub struct NotificationCentreRoot;

pub(crate) use tilo_device_surfaces::notifications::{
    BannerAction, CentreAction, NotificationsView, view,
};

/// The resource the live banners are published under: what a banner on screen offers, with the
/// newest banner standing for one nothing names.
pub const BANNERS: &str = "session:banners";

/// The live banners as the session publishes them, where a press, the palette, an agent and a
/// script close one, choose on it, reply to it or answer the call it rings for.
#[derive(tilo_resource::Row)]
#[row(
    kind = "notifications.banners",
    label = "Notification banners",
    effects = BannerAction
)]
pub struct BannersRoot;

/// The centre as the session's services publish it: what it keeps, why fresh banners are held, and
/// the verbs that change it.
pub(crate) struct Served {
    notifications: Rc<RefCell<SessionNotifications>>,
    /// The reading last reported, so a pass that changed nothing is no revision: what moved, and
    /// how old each notice was when that reading was made.
    published: RefCell<Option<Value>>,
}

impl Served {
    /// The service publishing what `notifications` keeps.
    pub(crate) fn new(notifications: Rc<RefCell<SessionNotifications>>) -> Self {
        Self {
            notifications,
            published: RefCell::new(None),
        }
    }

    /// What the centre and the banners read now, as one view: the centre's own record, how long
    /// ago each notice arrived, which may show, and the banner the keyboard is on.
    fn render(&self) -> Value {
        let centre = {
            let notifications = self.notifications.borrow();
            notifications.centre()
        };
        let mut view = self.view_of(&centre);
        self.add_when(&mut view);
        reading(&view)
    }

    /// Add to each notice how long ago it arrived and whether its body may show, which a view
    /// reads and the centre's own record does not carry. The rest of the reading is the centre's,
    /// so a reader that knows only its fields reads it as before.
    fn add_when(&self, view: &mut NotificationsView) {
        let notifications = self.notifications.borrow();
        let log = notifications.desktop.log();
        let now = Instant::now();
        let when: std::collections::HashMap<u64, (u64, bool)> = log
            .active()
            .iter()
            .chain(log.history().iter())
            .map(|notification| {
                (
                    u64::from(notification.id),
                    (
                        now.saturating_duration_since(notification.created_at)
                            .as_secs(),
                        notification.show_preview,
                    ),
                )
            })
            .collect();
        drop(log);
        for notice in &mut view.notices {
            let Some((age, preview)) = when.get(&notice.number) else {
                continue;
            };
            notice.age_seconds = *age;
            notice.preview = *preview;
        }
    }

    /// The centre as a view of another language reads it: its fields and its notices', the
    /// notices without a time until [`Self::add_when`] gives each one.
    fn view_of(&self, centre: &NotificationCentre) -> NotificationsView {
        NotificationsView {
            count: centre.count,
            quiet: centre.quiet.clone(),
            notices: centre
                .notices
                .iter()
                .map(|notice| view::Notice {
                    number: notice.number,
                    title: notice.title.clone(),
                    body: notice.body.clone(),
                    from: notice.from.clone(),
                    kind: notice.kind.clone(),
                    seen: notice.seen,
                    actions: notice
                        .actions
                        .iter()
                        .map(|action| view::NoticeAction {
                            key: action.key.clone(),
                            label: action.label.clone(),
                        })
                        .collect(),
                    age_seconds: 0,
                    preview: true,
                })
                .collect(),
            banners: centre.banners.clone(),
            banner: centre.banner,
            undo: centre.undo,
            focused: self.notifications.borrow().focused_banner().map(u64::from),
            reading: self.notifications.borrow().reading_notice().map(u64::from),
        }
    }
}

impl Served {
    /// Run one of the banners' actions: what the banner `named` names (the newest when it names
    /// none) does, as the Rust shell's banners did, through the same asks the desktop answers.
    fn run_banner(&self, action: &str, arguments: &Map<String, Value>) -> Result<(), ApiError> {
        let notifications = self.notifications.borrow();
        match decode::<BannerAction>(&self.resources(), BANNERS, action, arguments)? {
            BannerAction::OpenBanner { banner } => {
                let id = live_id(&notifications, banner.as_deref())?;
                notifications.ask(Ask::Banner(BannerAsk::Activate(id)));
            }
            BannerAction::Dismiss { banner } => {
                let id = live_id(&notifications, banner.as_deref())?;
                notifications.ask(Ask::Banner(BannerAsk::Dismiss(id)));
            }
            BannerAction::Act { banner, choice } => {
                let live = live_banner(&notifications, banner.as_deref())?;
                let key = choice_key(&live, choice.trim())
                    .ok_or_else(|| refused(format!("this notification offers no {choice}")))?;
                notifications.ask(Ask::Banner(BannerAsk::Invoke(live.id, key)));
            }
            BannerAction::Reply { banner, text } => {
                if text.trim().is_empty() {
                    return Err(ApiError::InvalidArguments(
                        "a reply needs some text".to_owned(),
                    ));
                }
                let live = live_banner(&notifications, banner.as_deref())?;
                if !live
                    .actions
                    .iter()
                    .any(|(key, _)| key == tilo_notifications_service::INLINE_REPLY)
                {
                    return Err(refused("this notification takes no reply".to_owned()));
                }
                notifications.ask(Ask::Reply { id: live.id, text });
            }
            BannerAction::Snooze { banner } => {
                let live = live_banner(&notifications, banner.as_deref())?;
                if choice_key(&live, "snooze").is_none() {
                    return Err(refused("this notification cannot be snoozed".to_owned()));
                }
                notifications.ask(Ask::Banner(BannerAsk::Invoke(live.id, "snooze".to_owned())));
            }
            BannerAction::FocusNewest => {
                notifications.focus_newest().map_err(refused)?;
            }
            BannerAction::Read { banner } => {
                let id = live_id(&notifications, banner.as_deref())?;
                notifications.ask(Ask::Read(id));
            }
            BannerAction::AnswerCall { banner } => {
                let live = live_banner(&notifications, banner.as_deref())?;
                if !live.rings {
                    return Err(refused("no call is ringing".to_owned()));
                }
                notifications.ask(Ask::AnswerCall(live.id));
            }
            BannerAction::DeclineCall { banner } => {
                let live = live_banner(&notifications, banner.as_deref())?;
                if !live.rings {
                    return Err(refused("no call is ringing".to_owned()));
                }
                notifications.ask(Ask::DeclineCall(live.id));
            }
        }
        Ok(())
    }

    /// Refuse an app what is not its: a reply in, an action on, or the closing of a notification
    /// it did not post — on screen or kept in the centre — and the person's own settings, holding
    /// banners back, choosing the priority contacts, clearing the centre and closing the notice
    /// they read. A notice is its poster's in the workspace it was posted in, so the same app in
    /// another workspace is refused. `workspace` is the one the call was admitted in, empty when
    /// none is known. The person, and anyone acting for them, is not refused here: what it
    /// reaches is decided by its own grants.
    fn refuse_an_app(
        &self,
        resource: &str,
        action: &str,
        arguments: &Map<String, Value>,
        app: Option<&str>,
        workspace: &str,
    ) -> Result<(), ApiError> {
        let Some(app) = app else {
            return Ok(());
        };
        let wanted = tilo_desktop_model::WorkspaceId::parse(workspace);
        let id = match resource {
            RESOURCE => {
                match decode::<CentreAction>(&self.resources(), resource, action, arguments)? {
                    CentreAction::Reply { notification, .. }
                    | CentreAction::Act { notification, .. }
                    | CentreAction::OpenNotice { notification }
                    | CentreAction::HandToAgent { notification } => Some(notice(notification)?),
                    CentreAction::Dismiss {
                        notification,
                        group,
                    } => {
                        if let Some(id) = notification {
                            Some(notice(id)?)
                        } else {
                            if let Some(group) = group
                                && !grouped_by(&group, app, workspace)
                            {
                                return Err(refused(t("notification-none-in-group")));
                            }
                            None
                        }
                    }
                    CentreAction::SetQuiet { .. } => {
                        return Err(refused(t("notification-only-person-holds-back")));
                    }
                    CentreAction::SetPriorityContacts { .. } => {
                        if app != apps::CONTACTS {
                            return Err(refused(t("notification-only-person-or-contacts")));
                        }
                        None
                    }
                    CentreAction::Clear => {
                        return Err(refused(t("notification-only-person-clears")));
                    }
                    CentreAction::UndoClear => {
                        return Err(refused(t("notification-only-person-undoes-clear")));
                    }
                    CentreAction::CloseReading => {
                        return Err(refused(t("notification-only-person-closes-reading")));
                    }
                    CentreAction::Notify { .. } => {
                        return Err(refused(t("notification-only-person-posts")));
                    }
                }
            }
            BANNERS => {
                let (BannerAction::Reply { banner, .. }
                | BannerAction::Act { banner, .. }
                | BannerAction::Dismiss { banner }
                | BannerAction::Snooze { banner }
                | BannerAction::OpenBanner { banner }
                | BannerAction::Read { banner }
                | BannerAction::AnswerCall { banner }
                | BannerAction::DeclineCall { banner }) =
                    decode::<BannerAction>(&self.resources(), resource, action, arguments)?
                else {
                    // Focusing the newest banner is the person's own screen: it names no notice
                    // an app could reach.
                    return Ok(());
                };
                let live = self.notifications.borrow().live_banner(banner.as_deref());
                if live.is_none_or(|live| {
                    live.app_id.as_deref() != Some(app) || live.source_workspace != wanted
                }) {
                    return Err(no_such_banner(banner.as_deref()));
                }
                return Ok(());
            }
            _ => return Ok(()),
        };
        let Some(id) = id else { return Ok(()) };
        let owned = {
            let notifications = self.notifications.borrow();
            posted_by(&notifications, id).is_some_and(|(posted, at)| posted == app && at == wanted)
        };
        owned.then_some(()).ok_or_else(|| no_such_notice(id))
    }
}

/// The app that posted the notification `id`, and the workspace it runs in: read from the
/// banners and the centre alike, so a row answers for its app wherever it stands. `None` when no
/// notice has that id, or the session posted it itself.
fn posted_by(
    notifications: &SessionNotifications,
    id: u32,
) -> Option<(String, Option<tilo_desktop_model::WorkspaceId>)> {
    let log = notifications.desktop.log();
    log.active()
        .iter()
        .chain(log.history().iter())
        .find(|notification| notification.id == id)
        .and_then(|notification| {
            Some((notification.app_id.clone()?, notification.source_workspace))
        })
}

/// Whether `group` names rows of the app `app` in `workspace`, the one the call was admitted in:
/// its own id and that workspace, and the caption it grouped them under when it sent one.
fn grouped_by(group: &str, app: &str, workspace: &str) -> bool {
    let mut parts = group.split('\u{1f}');
    parts.next() == Some(app) && parts.next() == Some(workspace)
}

/// The banner `named` names, or the newest when it names none.
fn live_banner(
    notifications: &SessionNotifications,
    named: Option<&str>,
) -> Result<Notification, ApiError> {
    notifications
        .live_banner(named)
        .ok_or_else(|| no_such_banner(named))
}

/// The id of the banner `named` names, or the newest when it names none.
fn live_id(notifications: &SessionNotifications, named: Option<&str>) -> Result<u32, ApiError> {
    live_banner(notifications, named).map(|live| live.id)
}

/// The key of the action `choice` names by its key or its label, as a person reads it.
fn choice_key(banner: &Notification, choice: &str) -> Option<String> {
    banner
        .actions
        .iter()
        .find(|(key, label)| key == choice || label.eq_ignore_ascii_case(choice))
        .map(|(key, _)| key.clone())
}

/// The notification a caller's id names: the rows publish the centre's ids, which always fit.
fn notice(id: u64) -> Result<u32, ApiError> {
    u32::try_from(id).map_err(|_| no_such_notice(id))
}

/// Why the notice `id` is not there, as the caller reads it: a notice an app may not touch reads
/// the same, so it cannot tell one it may not have from one that is not there.
fn no_such_notice(id: impl std::fmt::Display) -> ApiError {
    refused(t_args(
        "notification-none-by-id",
        &[("id", tilo_ui_base::i18n::ArgValue::from(id.to_string()))],
    ))
}

/// Why there is no banner on screen, or none under the name `named`, as the caller reads it.
fn no_such_banner(named: Option<&str>) -> ApiError {
    refused(match named {
        Some(named) => t_args(
            "notification-not-on-screen",
            &[("name", tilo_ui_base::i18n::ArgValue::from(named))],
        ),
        None => t("notification-none-on-screen"),
    })
}

/// Why the banners would not do it, as the caller reads it.
fn refused(reason: String) -> ApiError {
    ApiError::Refused {
        code: "notifications".to_owned(),
        reason,
    }
}

impl Service for Served {
    fn resources(&self) -> Vec<ResourceSpec> {
        let mut resource = offer::<CentreAction>(
            tilo_resource::LiveRow::typed::<NotificationCentreRoot>(
                RESOURCE,
                t("session-notifications"),
            )
            .into_resource()
            .with_personal_reading(),
        );
        // The panel keeps the words the rest of the desktop names them by.
        for spec in &mut resource.actions {
            let label = match spec.id.as_str() {
                "dismiss" => t("session-notifications-dismiss"),
                "act" => t("session-notifications-act"),
                "clear" => t("session-notifications-clear"),
                "undo-clear" => t("session-notifications-undo-clear"),
                "reply" => t("session-notifications-reply"),
                "open-notice" => t("session-notifications-open"),
                "hand-to-agent" => t("session-notifications-hand-to-agent"),
                _ => continue,
            };
            spec.type_mut().label = label;
        }
        // The live banners are their own resource, as the Rust shell published them: a row on
        // screen offers what the centre's kept notice does not (answer the call, reply, snooze,
        // focus it), and the newest banner stands for one no row names.
        let banners = offer::<BannerAction>(
            tilo_resource::LiveRow::typed::<BannersRoot>(BANNERS, t("session-banners"))
                .into_resource()
                .with_personal_reading()
                .with_view(tilo_actions::ResourceViewSpec::new(
                    "banners",
                    t("session-banners"),
                    "open-banner",
                )),
        );
        vec![resource, banners]
    }

    /// What the centre keeps, newest first: what people said to this person,
    /// so only a grant the workspace gives reads it.
    fn read(&self, resource: &str) -> Option<Value> {
        (resource == RESOURCE || resource == BANNERS).then(|| self.render())
    }

    fn invoke(
        &mut self,
        resource: &str,
        action: &str,
        arguments: &Map<String, Value>,
    ) -> Result<Started, ApiError> {
        if resource == BANNERS {
            self.run_banner(action, arguments)?;
            return Ok(Started::Done(ActionOutput::default()));
        }
        if resource != RESOURCE {
            return Err(ApiError::Unknown(ActionAddress::new(resource, action)));
        }
        match decode::<CentreAction>(&self.resources(), resource, action, arguments)? {
            CentreAction::Dismiss {
                notification,
                group,
            } => self
                .notifications
                .borrow()
                .dismiss(notification.map(notice).transpose()?, group.as_deref()),
            CentreAction::Act {
                notification,
                action,
            } => self
                .notifications
                .borrow()
                .run_action(notice(notification)?, &action),
            CentreAction::Clear => self.notifications.borrow().clear(),
            CentreAction::UndoClear => self.notifications.borrow().undo_clear(),
            CentreAction::CloseReading => self.notifications.borrow().close_reading(),
            CentreAction::Reply { notification, text } => {
                self.notifications
                    .borrow()
                    .reply(notice(notification)?, &text);
            }
            CentreAction::OpenNotice { notification } => {
                self.notifications.borrow().ask_open(notice(notification)?);
            }
            CentreAction::HandToAgent { notification } => {
                self.notifications.borrow().hand(notice(notification)?);
            }
            CentreAction::Notify {
                title,
                body,
                from,
                kind,
            } => self.notifications.borrow().post(
                &title,
                body.as_deref().unwrap_or_default(),
                from.as_deref().unwrap_or_default(),
                kind.as_deref().unwrap_or_default(),
            ),
            CentreAction::SetQuiet { on } => {
                if let Err(error) = self.notifications.borrow().set_do_not_disturb(on) {
                    tracing::warn!(%error, "do not disturb was not kept");
                }
            }
            CentreAction::SetPriorityContacts {
                ids,
                names,
                endpoints,
            } => {
                // What Contacts hands over, each contact with the addresses its messages come
                // from: the store turns them into digests nothing reads back as an address.
                let contacts: Vec<ContactProjection> = ids
                    .iter()
                    .enumerate()
                    .map(|(at, id)| ContactProjection {
                        id: id.clone(),
                        name: names.get(at).cloned().unwrap_or_default(),
                        endpoints: endpoints
                            .get(at)
                            .map(|lines| {
                                lines
                                    .split('\n')
                                    .map(str::trim)
                                    .filter(|endpoint| !endpoint.is_empty())
                                    .map(str::to_owned)
                                    .collect()
                            })
                            .unwrap_or_default(),
                    })
                    .collect();
                if let Err(error) = self
                    .notifications
                    .borrow()
                    .replace_priority_contacts(&contacts)
                {
                    tracing::warn!(%error, "the priority contacts were not kept");
                }
            }
        }
        Ok(Started::Done(ActionOutput::default()))
    }

    /// An app's call carries the app it came through, never the person's own word: it replies
    /// in, acts on, opens, reads, answers, declines and closes only a notification it posted in
    /// the workspace it posted it in, and it does not change the person's own settings. The
    /// person's own call, and one from an agent, a bot or an automation acting for them, is not
    /// narrowed here: their own grants decide what it reaches.
    fn invoke_as(
        &mut self,
        invoker: &tilo_actions::ActionInvoker,
        resource: &str,
        action: &str,
        arguments: &Map<String, Value>,
    ) -> Result<Started, ApiError> {
        let app = invoker.acting.app().map(tilo_member_types::AppId::as_str);
        self.refuse_an_app(resource, action, arguments, app, "")?;
        self.invoke(resource, action, arguments)
    }

    /// The app's call carries the workspace it was admitted in, which the call's own arguments
    /// never say: what it posted is that app's there and no other workspace's. An empty app is
    /// the person's own press on their surface.
    fn invoke_for(
        &mut self,
        app: &str,
        workspace: &str,
        resource: &str,
        action: &str,
        arguments: &Map<String, Value>,
    ) -> Result<Started, ApiError> {
        let app = (!app.is_empty()).then_some(app);
        self.refuse_an_app(resource, action, arguments, app, workspace)?;
        self.invoke(resource, action, arguments)
    }

    fn poll(&mut self) -> bool {
        let now = self.render();
        let mut published = self.published.borrow_mut();
        if published.as_ref() == Some(&now) {
            return false;
        }
        *published = Some(now);
        true
    }

    /// A reading says how long ago each notice arrived, so it is read again as each minute turns.
    fn wakes_in(&self) -> Option<Duration> {
        let second = tilo_ui_base::clock::local_now()
            .timestamp()
            .as_second()
            .rem_euclid(60);
        Some(Duration::from_secs(
            60_u64.saturating_sub(u64::try_from(second).unwrap_or(0)),
        ))
    }
}

impl crate::Shared {
    /// What the session's own roles tell the person, as the one place that shows it.
    pub(crate) fn telling(&self) -> Rc<dyn Notices> {
        RoleNotices::of(&self.notifications)
    }

    /// Follow the log of what the person's assistant told them, on the session's one shell
    /// connection: one held read stands while nothing is new, what it answers goes into the
    /// centre, and what the person did with those notices goes back to the log.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn follow_telling(&self) {
        self.answer_telling();
        #[cfg(target_os = "linux")]
        self.open_told_places();
        if self.telling_read.out() {
            return;
        }
        let Some(view) = self.view.as_deref() else {
            return;
        };
        // The log belongs to the person, and is read in their own workspace, which only they
        // read: another member's workspace in front refuses it. A computer with no identity yet
        // has no workspace of the person's, and reads it in the one in front, or the first.
        let workspace = crate::identity::persons_workspace(&self.person).or_else(|| {
            let mut workspace = self.active_workspace_id();
            if workspace.is_empty() {
                workspace = view
                    .workspaces()
                    .first()
                    .map(ToString::to_string)
                    .unwrap_or_default();
            }
            tilo_desktop_model::WorkspaceId::parse(&workspace)
        });
        let Some(workspace) = workspace else {
            return;
        };
        let reading_in = workspace.to_string();
        let after = self.notifications.borrow().telling_after();
        let asking = tilo_person_services::person_telling::ToldAction::List {
            after: Some(after),
            wait_ms: Some(TELLING_WAIT_MS),
            device: Some(self.notifications.borrow().device_name()),
        };
        let answer = crate::landing::off_loop(view.ask_in_waiting(
            workspace,
            tilo_person_services::person_telling::target(
                tilo_person_services::person_telling::TOLD,
                asking.id(),
            ),
            asking.arguments(),
            TELLING_REQUEST_WAIT_MS,
        ));
        let notifications = Rc::clone(&self.notifications);
        let reading = self.telling_read.clone();
        let landings = Rc::clone(&self.landings);
        self.landings.then(answer, move |answer| match answer {
            Some(Ok(value)) => {
                reading.answered();
                match serde_json::from_value::<tilo_person_services::person_telling::ToldList>(
                    value,
                ) {
                    Ok(list) => notifications.borrow().take_told(list, &reading_in),
                    Err(error) => {
                        tracing::warn!(%error, "what the person was told does not read");
                    }
                }
            }
            Some(Err(failure)) => {
                let pause = reading.refused();
                tracing::warn!(
                    error = %failure.message,
                    code = %failure.code,
                    pause_ms = pause.as_millis(),
                    "the person's log of what they were told is not read"
                );
                let resumed = reading.clone();
                landings.then(crate::landing::off_loop(tilo_rt::sleep(pause)), move |_| {
                    resumed.resume();
                });
            }
            None => reading.resume(),
        });
        self.telling_read.begin();
    }

    /// Ask the daemon what the person did on the notices of their log: the thing's own action as
    /// they chose it, and the answer written into the log.
    #[cfg(not(target_arch = "wasm32"))]
    fn answer_telling(&self) {
        let asks = self.notifications.borrow().take_told_asks();
        for ask in asks {
            let Some(view) = self.view.as_deref() else {
                return;
            };
            let Some(workspace) = tilo_desktop_model::WorkspaceId::parse(&ask.workspace) else {
                continue;
            };
            let what = ask.what;
            let answer =
                crate::landing::off_loop(view.ask_in(workspace, ask.target, ask.arguments));
            self.landings.then(answer, move |answer| {
                if let Some(Err(failure)) = answer {
                    tracing::warn!(error = %failure.message, code = %failure.code, %what, "what the person answered of a telling was refused");
                }
            });
        }
    }

    /// Open where the person asked to go from a notice of their log, in the workspace it is in.
    #[cfg(target_os = "linux")]
    fn open_told_places(&self) {
        let places = self.notifications.borrow().take_told_places();
        if places.is_empty() {
            return;
        }
        let Some(apps) = &self.apps else {
            return;
        };
        for (workspace, place) in places {
            let open = tilo_desktop_search::InvokeTarget::place(workspace.as_str(), &place);
            if let Err(error) =
                crate::search::AppActions::invoke(&**apps, open.remote(), open.arguments)
            {
                tracing::warn!(%error, app = %place.app, "what a telling names is not opened");
            }
        }
    }

    /// Send each kept notification the person handed to an agent ([`SessionNotifications::hand`])
    /// to the agent they keep in the workspace in front, through the session's one send: the
    /// notification's title is what it is asked, and the whole of it is what the agent reads. A
    /// new agent is kept where the workspace keeps none, as the canvas and search do.
    pub(crate) fn deliver_hands(&self) {
        let handed = self.notifications.borrow().take_handed();
        for id in handed {
            let Some(notification) = self.notifications.borrow().notice_of(id) else {
                continue;
            };
            let title: String = notification.title.chars().take(240).collect();
            let body = if notification.body.is_empty() {
                title.clone()
            } else {
                format!("{title}\n\n{}", notification.body)
            };
            let workspace = self.active_workspace_id();
            let to = crate::agents::agent_recipient(self.search.kept_agent(&workspace));
            let mut arguments = serde_json::Map::new();
            arguments.insert("to".into(), serde_json::json!([to]));
            arguments.insert("text".into(), serde_json::json!(body));
            arguments.insert("workspace".into(), serde_json::json!(workspace));
            // The send goes out in the pass that took it, as any other: its answer is nobody's
            // here, and the person reads where it landed in Chat.
            if let Err(error) = self.sends.send(None, &arguments) {
                tracing::warn!(%error, "a notification was not handed to an agent");
            }
        }
    }

    /// Open what the person chose on a scheduled notification, in the workspace that scheduled it,
    /// and the centre's kept ones in the app that sent them: the app that takes its scheme.
    pub(crate) fn open_notifications(&self) {
        for (workspace, uri) in self.notifications.borrow().take_opened() {
            let opened = self.search.perform(
                &workspace,
                tilo_desktop_search::Target::Open {
                    uri,
                    fallback: None,
                },
                &mut |own| {
                    self.published
                        .invoke(
                            &own.address,
                            &own.arguments,
                            &mut tilo_session_core::surfaces::Look::none(),
                        )
                        .map(drop)
                },
            );
            if let Err(error) = opened {
                self.answer_failed(&crate::i18n::t("action-failed-that-notification"), &error);
            }
        }
        for id in self.notifications.borrow().take_opening() {
            let workspace = self.active_workspace_id();
            let activation = self.notifications.borrow().open(id);
            match activation {
                centre::HistoryActivation::OpenApp { app_id, .. } => {
                    let opened = self.search.perform(
                        &workspace,
                        tilo_desktop_search::Target::Launch {
                            app: app_id,
                            place: tilo_desktop_search::LaunchPlace::Focus,
                        },
                        &mut |own| {
                            self.published
                                .invoke(
                                    &own.address,
                                    &own.arguments,
                                    &mut tilo_session_core::surfaces::Look::none(),
                                )
                                .map(drop)
                        },
                    );
                    if let Err(error) = opened {
                        self.answer_failed(&crate::i18n::t("action-failed-that-app"), &error);
                    }
                }
                other => tracing::debug!(?other, "notification chosen"),
            }
        }
    }
}

/// The tag beginnings of the roles whose notices answer only to themselves
/// ([`RoleNotices::tagged`]).
const OWN_TAGS: &[&str] = &[crate::program_asks::NOTICE_TAG];

/// The person's notifications as a role's own: what a role tells them, and where they chose to go.
/// A role that tags its notices with its own beginning takes only the actions chosen on those.
pub(crate) struct RoleNotices(Rc<RefCell<SessionNotifications>>, Option<&'static str>);

impl RoleNotices {
    /// The notices `notifications` show.
    #[cfg(test)]
    pub(crate) fn over(notifications: Rc<RefCell<SessionNotifications>>) -> Self {
        Self(notifications, None)
    }

    /// The notices `notifications` show, as a role tells them.
    pub(crate) fn of(
        notifications: &Rc<RefCell<SessionNotifications>>,
    ) -> Rc<dyn crate::platform::notice::Notices> {
        Rc::new(Self(Rc::clone(notifications), None))
    }

    /// The notices `notifications` show, for the role whose notice tags all start with `tags`.
    pub(crate) fn tagged(
        notifications: &Rc<RefCell<SessionNotifications>>,
        tags: &'static str,
    ) -> Rc<dyn crate::platform::notice::Notices> {
        Rc::new(Self(Rc::clone(notifications), Some(tags)))
    }
}

impl Notices for RoleNotices {
    fn show(&self, notice: &Notice) {
        self.0.borrow().tell(notice);
    }

    fn withdraw(&self, tag: &str) {
        self.0.borrow().withdraw_notice(tag);
    }

    fn take_chosen(&self) -> Vec<Place> {
        self.0.borrow().take_places_chosen()
    }

    fn take_chosen_actions(&self) -> Vec<(String, String)> {
        self.0.borrow().take_actions_chosen(self.1)
    }

    fn take_closed(&self) -> Vec<(String, Closed)> {
        self.0.borrow().take_closed()
    }
}

/// The local wall clock as the notification policy reads it: unix seconds,
/// minutes since midnight and the weekday counted from Monday.
fn local_now() -> (i64, u16, u8) {
    let now = jiff::Zoned::now();
    (
        now.timestamp().as_second(),
        u16::try_from(
            i16::from(now.hour())
                .saturating_mul(60)
                .saturating_add(i16::from(now.minute())),
        )
        .unwrap_or(u16::MAX),
        u8::try_from(now.weekday().to_monday_zero_offset()).unwrap_or(u8::MAX),
    )
}

#[cfg(test)]
mod tests;
#[cfg(test)]
pub(crate) mod told;
