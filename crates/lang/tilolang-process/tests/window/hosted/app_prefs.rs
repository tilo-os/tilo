//! An app's own preferences in its window, kept by the session's settings service as a session
//! keeps them: the window follows `settings/apps/<app>` and invokes its fields' setters on the
//! session's services, which answer an app's call as the session's app wire does
//! ([`tilo_service::Services::invoke_for`], [`tilo_service::Services::read_for`]). A person who
//! never set one sees what the app declares; a control bound to one sets it, the service keeps
//! it, and the window shows it.

use std::cell::RefCell;
use std::sync::{Arc, Mutex};

use serde_json::{Map, Value as Json, json};
use tilolang_tilo::platform_apps::{PublishedSource, Reading, Seen};

use crate::change_marks::{Driven as _, settle};

const STEPS: &str = "so.tilo.lang.prefs";

/// The workspace the window's app acts in, as the session's app wire names its caller's.
const WORKSPACE: &str = "ws";

thread_local! {
    /// The session's services, on the thread the window's host runs on: the settings service.
    static SERVICES: RefCell<Option<tilo_service::Services>> = const { RefCell::new(None) };
}

/// The session's services as an app's process reaches them: each followed resource read as the
/// session reads it for the app, again after every change.
#[derive(Clone)]
struct SessionServices {
    person: String,
    followed: Arc<Mutex<Vec<(String, Slot)>>>,
}

/// What a followed resource last read, until the window takes it.
type Slot = Arc<Mutex<Option<Seen>>>;

/// The app whose preferences `resource` is, which is the only app that reaches them.
fn app_of(resource: &str) -> &str {
    resource.strip_prefix("settings/apps/").unwrap_or_default()
}

/// What the session publishes of `resource` for its app now.
fn reading_of(resource: &str) -> Seen {
    SERVICES.with_borrow(|services| {
        let services = services.as_ref().expect("the session's services run");
        match services.read_for(app_of(resource), WORKSPACE, resource) {
            Some(reading) => Seen::Reading(reading.to_string()),
            None => Seen::Pending,
        }
    })
}

impl PublishedSource for SessionServices {
    fn follow(
        &self,
        resource: &str,
        _wake: tilo_rt::wake::WakeHandle,
    ) -> Result<Box<dyn Reading>, String> {
        let slot = Arc::new(Mutex::new(Some(reading_of(resource))));
        self.followed
            .lock()
            .unwrap()
            .push((resource.to_owned(), Arc::clone(&slot)));
        Ok(Box::new(Followed(slot)))
    }

    fn invoke(
        &self,
        resource: &str,
        action: &str,
        arguments: &Map<String, Json>,
    ) -> Result<(), String> {
        let done = SERVICES.with_borrow_mut(|services| {
            let services = services.as_mut().expect("the session's services run");
            let invoker = tilo_actions::ActionInvoker::admitted(
                &tilo_actions::Acting::person(&self.person).in_app(app_of(resource)),
            );
            services.invoke_for(&invoker, WORKSPACE, resource, action, arguments)
        });
        match done {
            None => return Err(format!("this session publishes no `{resource}` resource")),
            Some(Err(error)) => return Err(error.to_string()),
            Some(Ok(_)) => {}
        }
        for (followed, slot) in self.followed.lock().unwrap().iter() {
            *slot.lock().unwrap() = Some(reading_of(followed));
        }
        Ok(())
    }
}

/// One window's end of a followed resource: each reading once.
struct Followed(Slot);

impl Reading for Followed {
    fn latest(&self) -> Option<Seen> {
        self.0.lock().unwrap().take()
    }
}

/// The session's settings service for `person`, reached through the process's published source.
fn session_for(person: &str) {
    ui::settings_device::read_settings_on(settings_sections::DEVICE);
    let mut settings = settings_sections::service::SettingsService::new();
    tilo_service::Service::own_person(&mut settings, person, &[]);
    let mut services = tilo_service::Services::default();
    services.add(Box::new(settings));
    SERVICES.with_borrow_mut(|held| *held = Some(services));
    tilolang_tilo::platform_apps::install(Box::new(SessionServices {
        person: person.to_owned(),
        followed: Arc::default(),
    }));
}

/// Whether the window shows `text`.
fn shows(app: &mut super::Session, text: &str) -> bool {
    app.window.node_named(text).is_some()
}

/// What the settings service keeps of the app's preferences.
fn kept() -> Option<Json> {
    SERVICES.with_borrow(|services| {
        services
            .as_ref()
            .expect("the session's services run")
            .read(&tilolang_tilo::platform::prefs_address(STEPS))
    })
}

/// The id of the control whose accessible name is `name`.
fn control_named(app: &mut super::Session, name: &str) -> String {
    let named = |node: &&ui::headless::InspectionNode| {
        node.semantics
            .as_ref()
            .is_some_and(|access| access.name.as_deref() == Some(name))
    };
    (app.harness().inspection().root.nodes().into_iter())
        .filter(named)
        .find_map(|node| node.test_id.clone())
        .unwrap_or_else(|| panic!("no control named `{name}`"))
}

/// Ada never set the app's preferences: the window shows what the app declares. She ticks the
/// box bound to one; its setter runs on the settings service, which keeps it, and the window
/// shows it, with the preference she did not set still as declared.
#[test]
fn a_preference_set_from_its_window_is_kept_by_the_settings_service_and_shown() {
    let _home = tilo_test_env::TestHome::new().unwrap();
    let _settings = settings_sections::in_memory::scoped();
    session_for("ada");
    let mut app = super::Session::new(STEPS, "ada");
    settle(&mut app);
    assert!(
        shows(&mut app, "13 steps"),
        "a preference nobody set reads as declared"
    );
    assert!(shows(&mut app, "Counting in ones"));

    let tens = control_named(&mut app, "Count in tens");
    app.harness().click_named(&tens).unwrap();
    settle(&mut app);

    assert_eq!(
        kept(),
        Some(json!({ "in_tens": true })),
        "the settings service keeps what she set"
    );
    assert!(
        shows(&mut app, "Counting in tens"),
        "the window shows what she set"
    );
    assert!(
        shows(&mut app, "13 steps"),
        "the preference she did not set still reads as declared"
    );
}
