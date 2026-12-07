//! The live notifications as resources: one per notification, read as its
//! data, with the actions its banner offers, carried out exactly as the
//! banner would. Beside them, what outlives a notification: the deadlines
//! apps handed over and the person's priority contacts, each with the
//! actions that change them.

use crate::scheduled::LOCAL_WORKSPACE;
use serde_json::{Map, Value};
use tilo_actions::{ActionAddress, ActionOutput, ApiError, ResourcePresentation, ResourceSpec};
use tilo_app_id::apps::CONTACTS;
use tilo_resource::Effect;
use tilo_service::{Service, Started, decode, offer, reading};

use crate::priority::{ContactProjection, PriorityContact};
use crate::scheduled::{AlarmRequest, Deadline, Owner, ScheduleRequest};
use crate::{INLINE_REPLY, Notification, Notifications};

/// The resource the live notifications are published under.
pub const NOTIFICATIONS_RESOURCE: &str = "notifications";
/// The kind of [`NOTIFICATIONS_RESOURCE`].
pub const NOTIFICATIONS_KIND: &str = "session.notifications";
/// The kind of each notification's resource.
pub const NOTIFICATION_KIND: &str = "session.notification";

/// What a notification's resource id starts with, before its id.
const NOTIFICATION_PREFIX: &str = "notification:";

/// The resource the deadlines apps handed over are published under.
pub const SCHEDULES_RESOURCE: &str = "notification-schedules";
/// The kind of [`SCHEDULES_RESOURCE`].
pub const SCHEDULES_KIND: &str = "session.notification-schedules";
/// The kind of each deadline's resource.
pub const SCHEDULE_KIND: &str = "session.notification-schedule";
const SCHEDULE_PREFIX: &str = "notification-schedule:";

/// The resource the priority contacts are published under.
pub const PRIORITY_CONTACTS_RESOURCE: &str = "priority-contacts";
/// The kind of [`PRIORITY_CONTACTS_RESOURCE`].
pub const PRIORITY_CONTACTS_KIND: &str = "session.priority-contacts";
/// The kind of each priority contact's resource.
pub const PRIORITY_CONTACT_KIND: &str = "session.priority-contact";
const PRIORITY_CONTACT_PREFIX: &str = "priority-contact:";

/// The resource id the deadline with `token` is published as.
#[must_use]
pub fn schedule_resource(token: &str) -> String {
    format!("{SCHEDULE_PREFIX}{token}")
}

/// The resource id priority contact `id` is published as.
#[must_use]
pub fn priority_contact_resource(id: &str) -> String {
    format!("{PRIORITY_CONTACT_PREFIX}{id}")
}

/// The resource id notification `id` is published as.
#[must_use]
pub fn notification_resource(id: u32) -> String {
    format!("{NOTIFICATION_PREFIX}{id}")
}

/// The live notifications, as a declared type.
#[derive(tilo_resource::Row)]
#[row(kind = "session.notifications", label = "Notifications")]
pub struct NotificationsReading;

/// One live notification, as a declared type: what its banner offers.
#[derive(tilo_resource::Row)]
#[row(kind = "session.notification", label = "Notification")]
pub struct NotificationRow;

/// The deadlines apps handed over, as a declared type.
#[derive(tilo_resource::Row)]
#[row(
    kind = "session.notification-schedules",
    label = "Scheduled notifications"
)]
pub struct SchedulesReading;

/// One deadline, as a declared type.
#[derive(tilo_resource::Row)]
#[row(
    kind = "session.notification-schedule",
    label = "Scheduled notification"
)]
pub struct ScheduleRow;

/// The person's priority contacts, as a declared type.
#[derive(tilo_resource::Row)]
#[row(kind = "session.priority-contacts", label = "Priority contacts")]
pub struct PriorityContactsReading;

/// One priority contact, as a declared type.
#[derive(tilo_resource::Row)]
#[row(kind = "session.priority-contact", label = "Priority contact")]
pub struct PriorityContactRow;

/// What a notification's resource offers: what its banner does.
#[derive(Clone, Debug, PartialEq, Effect)]
#[effect(operation = "so.tilo.session.notification")]
pub enum NotificationEffect {
    /// Close the notification
    #[effect(kind = "outside")]
    #[effect(own_device, idempotent)]
    Close,
    /// Invoke one of the notification's actions
    #[effect(kind = "outside")]
    #[effect(own_device)]
    Invoke {
        #[param("The key of one of the notification's actions")]
        action: String,
    },
    /// Reply to the notification
    #[effect(kind = "outside")]
    #[effect(own_device)]
    Reply {
        #[param("The reply")]
        text: String,
    },
}

/// What the deadlines offer: a new one, for an app.
#[derive(Clone, Debug, PartialEq, Effect)]
#[effect(operation = "so.tilo.session.notification-schedules")]
pub enum SchedulesEffect {
    /// Schedule a notification
    #[effect(kind = "outside")]
    #[effect(own_device)]
    Schedule {
        #[param("The app the notification is from, by its id")]
        app_id: String,
        #[param("The workspace the app runs in; left out, none")]
        workspace: Option<String>,
        #[param("Names it among the app's own; scheduling it again replaces it")]
        tag: String,
        #[param("The notification's title")]
        title: String,
        #[param("The notification's text")]
        body: Option<String>,
        #[param("The address the app opens at when the notification is chosen")]
        activation: Option<String>,
        #[param("When it is due, in milliseconds since 1970; for an alarm, its first time")]
        at_ms: i64,
        #[param("An alarm's hour, in local time; left out, it rings once at the time given")]
        alarm_hour: Option<u8>,
        #[param("An alarm's minute")]
        alarm_minute: Option<u8>,
        #[param(
            "The weekdays an alarm repeats on, Monday as 1, Tuesday as 2, Wednesday as 4 and so on; none rings once"
        )]
        alarm_weekdays: Option<u8>,
    },
}

/// What one deadline offers.
#[derive(Clone, Debug, PartialEq, Effect)]
#[effect(operation = "so.tilo.session.notification-schedule")]
pub enum ScheduleEffect {
    /// Cancel the scheduled notification
    #[effect(kind = "outside")]
    #[effect(own_device, idempotent)]
    Cancel,
    /// Dismiss the snoozed alarm
    #[effect(kind = "outside")]
    #[effect(own_device, idempotent)]
    DismissSnooze,
}

/// What the priority contacts offer: another one.
#[derive(Clone, Debug, PartialEq, Effect)]
#[effect(operation = "so.tilo.session.priority-contacts")]
pub enum PriorityContactsEffect {
    /// Mark as priority contact
    #[effect(kind = "outside")]
    #[effect(own_device, idempotent)]
    Mark {
        #[param("The contact's id")]
        id: String,
        #[param("The contact's name")]
        name: String,
        #[param("The email addresses and phone numbers their messages come from")]
        endpoints: Vec<String>,
    },
}

/// What one priority contact offers.
#[derive(Clone, Debug, PartialEq, Effect)]
#[effect(operation = "so.tilo.session.priority-contact")]
pub enum PriorityContactEffect {
    /// Unmark as priority contact
    #[effect(kind = "outside")]
    #[effect(own_device, idempotent)]
    Unmark,
}

fn schedule(deadline: &Deadline) -> ResourceSpec {
    let mut published = offer::<ScheduleEffect>(tilo_resource::typed_resource::<ScheduleRow>(
        schedule_resource(&deadline.token),
        deadline.title.clone(),
    ))
    .with_presentation(ResourcePresentation {
        detail: Some(bounded(&deadline.app_id, ResourcePresentation::MAX_DETAIL_BYTES).to_owned()),
        badge: None,
        preview: Some(deadline.body.as_str())
            .filter(|body| !body.is_empty())
            .map(|body| bounded(body, ResourcePresentation::MAX_PREVIEW_BYTES).to_owned()),
    });
    let snoozed = deadline.snoozed_until.is_some();
    published.retain_actions(|spec| spec.id != "dismiss-snooze" || snoozed);
    published
}

fn priority_contact(contact: &PriorityContact) -> ResourceSpec {
    let label = if contact.name.is_empty() {
        contact.id.clone()
    } else {
        contact.name.clone()
    };
    offer::<PriorityContactEffect>(tilo_resource::typed_resource::<PriorityContactRow>(
        priority_contact_resource(&contact.id),
        label,
    ))
}

fn done() -> Started {
    Started::Done(ActionOutput::default())
}

/// Why an app that is not the Contacts app cannot change the priority contacts, as it reads it.
fn only_contacts() -> ApiError {
    ApiError::Refused {
        code: "priority_contacts".to_owned(),
        reason: crate::i18n::message(
            "notification-priority-contacts-only",
            "Only the person at this device and the Contacts app mark priority contacts.",
            Vec::new(),
        ),
    }
}

/// The longest prefix of `text` within `max` bytes.
fn bounded(text: &str, max: usize) -> &str {
    let mut end = text.len().min(max);
    while !text.is_char_boundary(end) {
        end = end.saturating_sub(1);
    }
    text.get(..end).unwrap_or_default()
}

/// The keys of `notification`'s actions a caller may invoke: all but the
/// inline reply, which takes its text through `reply`.
fn invocable(notification: &Notification) -> impl Iterator<Item = &str> {
    notification
        .actions
        .iter()
        .map(|(key, _)| key.as_str())
        .filter(|key| *key != INLINE_REPLY)
}

fn resource(notification: &Notification) -> ResourceSpec {
    let label = if notification.summary.is_empty() {
        notification.app_name.clone()
    } else {
        notification.summary.clone()
    };
    let presentation = ResourcePresentation {
        detail: Some(notification.app_name.as_str())
            .filter(|name| !name.is_empty())
            .map(|name| bounded(name, ResourcePresentation::MAX_DETAIL_BYTES).to_owned()),
        badge: None,
        preview: Some(notification.body.as_str())
            .filter(|body| !body.is_empty())
            .map(|body| bounded(body, ResourcePresentation::MAX_PREVIEW_BYTES).to_owned()),
    };
    let invokes = invocable(notification).next().is_some();
    let replies = notification.takes_reply();
    let mut published =
        offer::<NotificationEffect>(tilo_resource::typed_resource::<NotificationRow>(
            notification_resource(notification.id),
            label,
        ))
        .with_presentation(presentation);
    published.retain_actions(|spec| match spec.id.as_str() {
        "invoke" => invokes,
        "reply" => replies,
        _ => true,
    });
    published
}

impl Service for Notifications {
    fn resources(&self) -> Vec<ResourceSpec> {
        vec![
            tilo_resource::typed_resource::<NotificationsReading>(
                NOTIFICATIONS_RESOURCE,
                crate::i18n::name(NOTIFICATIONS_KIND, "Notifications"),
            )
            .with_children(self.live().iter().map(resource)),
            offer::<SchedulesEffect>(tilo_resource::typed_resource::<SchedulesReading>(
                SCHEDULES_RESOURCE,
                crate::i18n::name(SCHEDULES_KIND, "Scheduled notifications"),
            ))
            .with_children(self.schedules().deadlines().iter().map(schedule)),
            offer::<PriorityContactsEffect>(
                tilo_resource::typed_resource::<PriorityContactsReading>(
                    PRIORITY_CONTACTS_RESOURCE,
                    crate::i18n::name(PRIORITY_CONTACTS_KIND, "Priority contacts"),
                ),
            )
            .with_children(
                self.priority_contacts()
                    .contacts()
                    .iter()
                    .map(priority_contact),
            ),
        ]
    }

    /// The root reads as every live notification, oldest first; each
    /// notification as its own data, without its pixels, which travel only
    /// in the drained [`crate::Arrival`]. The deadlines and the priority
    /// contacts read as their lists, each one as itself; a priority contact
    /// never with its endpoints.
    fn read(&self, resource: &str) -> Option<Value> {
        if resource == NOTIFICATIONS_RESOURCE {
            return Some(reading(&self.live()));
        }
        if resource == SCHEDULES_RESOURCE {
            return Some(reading(&self.schedules().deadlines()));
        }
        if resource == PRIORITY_CONTACTS_RESOURCE {
            return Some(reading(&self.priority_contacts().contacts()));
        }
        if let Some(token) = resource.strip_prefix(SCHEDULE_PREFIX) {
            return self
                .schedules()
                .deadlines()
                .into_iter()
                .find(|deadline| deadline.token == token)
                .map(|deadline| reading(&deadline));
        }
        if let Some(id) = resource.strip_prefix(PRIORITY_CONTACT_PREFIX) {
            return self
                .priority_contacts()
                .contacts()
                .into_iter()
                .find(|contact| contact.id == id)
                .map(|contact| reading(&contact));
        }
        let id = resource.strip_prefix(NOTIFICATION_PREFIX)?.parse().ok()?;
        self.notification(id)
            .map(|notification| reading(&notification))
    }

    fn invoke(
        &mut self,
        resource: &str,
        action: &str,
        arguments: &Map<String, Value>,
    ) -> Result<Started, ApiError> {
        self.carry_out(resource, action, arguments, None, "")
    }

    /// An app asks as itself: it closes, replies in, or runs the actions of only a notification it
    /// posted, cancels or dismisses only its own deadlines, and schedules under its own id. The
    /// priority contacts are the person's and the Contacts app's.
    ///
    /// # Errors
    /// The API's refusal.
    fn invoke_as(
        &mut self,
        invoker: &tilo_actions::ActionInvoker,
        resource: &str,
        action: &str,
        arguments: &Map<String, Value>,
    ) -> Result<Started, ApiError> {
        let app = invoker.acting.app().map(tilo_member_types::AppId::as_str);
        self.carry_out(resource, action, arguments, app, "")
    }

    /// The call carries the app and the workspace it was admitted in: an app reaches only what
    /// it posted or scheduled there, never the same app id's rows in another workspace.
    fn invoke_for(
        &mut self,
        app: &str,
        workspace: &str,
        resource: &str,
        action: &str,
        arguments: &Map<String, Value>,
    ) -> Result<Started, ApiError> {
        self.carry_out(
            resource,
            action,
            arguments,
            (!app.is_empty()).then_some(app),
            workspace,
        )
    }

    fn poll(&mut self) -> bool {
        self.take_changed()
    }

    fn own_person(&mut self, person: &str, _earlier: &[String]) {
        self.schedules().own_person(person);
    }

    /// The deadlines are kept as the person's records in the workspace: taken in from there the
    /// first time, and each change written there on the pass after it.
    fn keep_in_workspace(
        &mut self,
        store: &std::rc::Rc<dyn tilo_service::WorkspaceStore>,
    ) -> Result<bool, String> {
        // A deadline the workspace did not take stays here and is written again on the next
        // pass; the other services' moves are not held up by it.
        match self.schedules().keep_in(store.as_ref()) {
            Ok(true) => self.changed(),
            Ok(false) => {}
            Err(error) => {
                tracing::warn!(target: "notifications", %error, "the deadlines are not kept in the workspace");
            }
        }
        Ok(false)
    }
}

/// The workspace `workspace` names as an app's rows keep it: empty is the device's own, where
/// an app runs in every workspace.
fn workspace_of(workspace: &str) -> &str {
    if workspace.is_empty() {
        LOCAL_WORKSPACE
    } else {
        workspace
    }
}

impl Notifications {
    /// Carry out `action` of `resource`, as the app `app` when it asks, in the workspace
    /// `asked_in`, and as the person otherwise: an app reaches only what it posted or scheduled
    /// there, or is the Contacts app for.
    #[allow(
        clippy::too_many_lines,
        reason = "one table of the centre's verbs, each decided beside the action it names"
    )]
    fn carry_out(
        &self,
        resource: &str,
        action: &str,
        arguments: &Map<String, Value>,
        app: Option<&str>,
        asked_in: &str,
    ) -> Result<Started, ApiError> {
        let published = self.resources();
        let unknown = || ApiError::Unknown(ActionAddress::new(resource, action));
        let refused = |error: String| ApiError::InvalidArguments(error);
        if resource == SCHEDULES_RESOURCE {
            let SchedulesEffect::Schedule {
                app_id,
                workspace,
                tag,
                title,
                body,
                activation,
                at_ms,
                alarm_hour,
                alarm_minute,
                alarm_weekdays,
            } = decode(&published, resource, action, arguments)?;
            // An app schedules under its own id and workspace, whatever the arguments say
            // another's are.
            let app_id = app.map_or(app_id, str::to_owned);
            let workspace = app.map_or(workspace, |_| Some(workspace_of(asked_in).to_owned()));
            let owner = Owner::of(&crate::Caller { app_id, workspace });
            let alarm = alarm_hour.map(|hour| AlarmRequest {
                hour,
                minute: alarm_minute.unwrap_or(0),
                weekdays: alarm_weekdays.unwrap_or(0),
                enabled_at_ms: tilo_clock::unix_now_ms_i64(),
                last_rung: None,
            });
            self.schedules()
                .schedule(
                    &owner,
                    ScheduleRequest {
                        tag,
                        title,
                        body: body.unwrap_or_default(),
                        activation: activation.unwrap_or_default(),
                        at_ms,
                        alarm,
                    },
                )
                .map_err(refused)?;
            self.changed();
            return Ok(done());
        }
        if let Some(token) = resource.strip_prefix(SCHEDULE_PREFIX) {
            let effect: ScheduleEffect = decode(&published, resource, action, arguments)?;
            if app.is_some_and(|app| {
                !self.schedules().deadlines().iter().any(|deadline| {
                    deadline.token == token
                        && deadline.app_id == app
                        && deadline.workspace == workspace_of(asked_in)
                })
            }) {
                return Err(unknown());
            }
            let found = match effect {
                ScheduleEffect::Cancel => self.schedules().cancel_token(token),
                ScheduleEffect::DismissSnooze => self
                    .schedules()
                    .dismiss_snooze(token, tilo_clock::unix_now_ms_i64())
                    .map_err(refused)?,
            };
            self.changed();
            return found.then(done).ok_or_else(unknown);
        }
        if resource == PRIORITY_CONTACTS_RESOURCE {
            if app.is_some_and(|app| app != CONTACTS) {
                return Err(only_contacts());
            }
            let PriorityContactsEffect::Mark {
                id,
                name,
                endpoints,
            } = decode(&published, resource, action, arguments)?;
            self.priority_contacts()
                .mark(&ContactProjection {
                    id,
                    name,
                    endpoints,
                })
                .map_err(refused)?;
            self.changed();
            return Ok(done());
        }
        if let Some(id) = resource.strip_prefix(PRIORITY_CONTACT_PREFIX) {
            if app.is_some_and(|app| app != CONTACTS) {
                return Err(only_contacts());
            }
            let PriorityContactEffect::Unmark = decode(&published, resource, action, arguments)?;
            let found = self.priority_contacts().unmark(id).map_err(refused)?;
            self.changed();
            return found.then(done).ok_or_else(unknown);
        }
        let effect: NotificationEffect = decode(&published, resource, action, arguments)?;
        let id: u32 = resource
            .strip_prefix(NOTIFICATION_PREFIX)
            .and_then(|id| id.parse().ok())
            .ok_or_else(unknown)?;
        let notification = self.notification(id).ok_or_else(unknown)?;
        // A notification is the poster's alone, in the workspace it posted it in, as if no
        // other were there.
        if app.is_some_and(|app| {
            notification.caller.as_ref().is_none_or(|caller| {
                caller.app_id != app
                    || workspace_of(caller.workspace.as_deref().unwrap_or_default())
                        != workspace_of(asked_in)
            })
        }) {
            return Err(unknown());
        }
        match effect {
            NotificationEffect::Close => {}
            NotificationEffect::Invoke { action: key } => {
                if !invocable(&notification).any(|offered| offered == key) {
                    return Err(ApiError::InvalidArguments(key));
                }
                self.action_invoked(id, &key, self.mint());
            }
            NotificationEffect::Reply { text } => self.replied(id, &text),
        }
        // The banner closes once the person acted on it; the session takes
        // it away when it drains the close.
        if self.dismiss(id) {
            Ok(done())
        } else {
            Err(unknown())
        }
    }
}
