//! The collaboration manager driven by an app: what a window's first frame
//! publishes, its settings and records on the manager's routes. The manager
//! runs against the collab crate's fake broker
//! (`collaboration::test_support`).

use ::collaboration::test_support::Captures;
use ::collaboration::test_support::FakeBroker;
use ::collaboration::test_support::eventually;
use ::collaboration::test_support::manager_on;
use ::collaboration::test_support::ordinary_manager;
use ::collaboration::test_support::stand_up_fake_broker;
use std::sync::Arc;
use uuid::Uuid;

#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
struct MonitorPrefs {
    confirm_kill: bool,
    interval_ms: u64,
}

impl tilo_ui_app::settings_model::SettingsSchema for MonitorPrefs {
    const SCOPE: tilo_ui_app::settings_model::Scope = tilo_ui_app::settings_model::Scope::Personal;
}

/// Whether the calling test `name` (in this module) runs its body here.
/// An app's settings and live-activity channels are process-wide and
/// flush through the transport that connected last, so another test's
/// manager connecting in the same process would take over the route.
fn in_own_process(name: &str) -> bool {
    tilo_ui_app::testing::in_own_process(&tilo_ui_app::testing::test_path(module_path!(), name))
}

// A setting written before the app's settings channel connects is never
// lost: it waits, and lands in the person's records in the order it was
// made once the channel connects.
#[cfg(unix)]
#[test]
fn a_write_before_the_channel_connects_lands_after_it_connects_in_order() {
    use tilo_ui_app::settings_store::SettingsSource;
    const APP: &str = "so.tilo.monitor";
    if !in_own_process("a_write_before_the_channel_connects_lands_after_it_connects_in_order") {
        return;
    }
    let records = Arc::new(tilo_ui_app::settings_store::HostDocument::new(
        serde_json::Map::new(),
        |_| Ok(()),
    ));
    records
        .update_section(
            "app_personal",
            serde_json::from_value(serde_json::json!({APP: {"interval_ms": 1000}})).unwrap(),
        )
        .unwrap();
    // As at launch: the channel is the app's settings before anything
    // reaches the shell.
    ::collaboration::channel_settings::install(APP);
    let prefs = tilo_ui_app::storage::Settings::<MonitorPrefs>::for_app(APP);
    prefs.update(|prefs| prefs.interval_ms = 1500).unwrap();
    prefs.update(|prefs| prefs.confirm_kill = true).unwrap();
    prefs.update(|prefs| prefs.interval_ms = 2000).unwrap();
    assert_eq!(
        prefs.get(),
        MonitorPrefs {
            confirm_kill: true,
            interval_ms: 2000
        },
        "the writes show at once"
    );
    assert_eq!(
        records.load()["app_personal"][APP]["interval_ms"],
        1000,
        "nothing reached the shell yet"
    );

    let captures = Captures {
        settings: Some((
            APP.to_owned(),
            Arc::clone(&records) as Arc<dyn SettingsSource>,
        )),
        ..Captures::default()
    };
    let broker = FakeBroker {
        captures: Arc::new(std::sync::Mutex::new(captures)),
        ..FakeBroker::default()
    };
    let (fd, _, _thread) = stand_up_fake_broker(broker);
    let _manager = manager_on(fd, APP, Uuid::new_v4());
    eventually("the early writes reach the person's record", || {
        let stored = &records.load()["app_personal"][APP];
        stored["confirm_kill"] == true && stored["interval_ms"] == 2000
    });
    assert_eq!(
        prefs.get(),
        MonitorPrefs {
            confirm_kill: true,
            interval_ms: 2000
        },
        "the shell's view, once it answers, is what was written last"
    );
    ::collaboration::channel_settings::uninstall();
}

#[cfg(unix)]
#[test]
fn an_apps_settings_reach_the_shells_records_and_follow_them() {
    use tilo_ui_app::settings_store::SettingsSource;
    const APP: &str = "so.tilo.monitor";
    if !in_own_process("an_apps_settings_reach_the_shells_records_and_follow_them") {
        return;
    }
    let records = Arc::new(tilo_ui_app::settings_store::HostDocument::new(
        serde_json::Map::new(),
        |_| Ok(()),
    ));
    records
        .update_section(
            "app_personal",
            serde_json::from_value(serde_json::json!({APP: {"interval_ms": 1000}})).unwrap(),
        )
        .unwrap();
    let captures = Captures {
        settings: Some((
            APP.to_owned(),
            Arc::clone(&records) as Arc<dyn SettingsSource>,
        )),
        ..Captures::default()
    };
    let broker = FakeBroker {
        captures: Arc::new(std::sync::Mutex::new(captures)),
        ..FakeBroker::default()
    };
    let (fd, _, _thread) = stand_up_fake_broker(broker);
    ::collaboration::channel_settings::install(APP);
    let _manager = manager_on(fd, APP, Uuid::new_v4());
    let prefs = tilo_ui_app::storage::Settings::<MonitorPrefs>::for_app(APP);

    eventually("the shell's view reaches the app", || {
        prefs.get().interval_ms == 1000
    });

    // The app's write lands in the person's record.
    prefs.update(|prefs| prefs.confirm_kill = true).unwrap();
    eventually("the write reaches the person's record", || {
        records.load()["app_personal"][APP]["confirm_kill"] == true
    });
    assert_eq!(records.load()["app_personal"][APP]["interval_ms"], 1000);

    // Another device's write, as the device fabric applies it, reaches
    // the app's settings.
    let before = prefs.revision();
    records
        .update_section(
            "app_personal",
            serde_json::from_value(
                serde_json::json!({APP: {"confirm_kill": true, "interval_ms": 3000}}),
            )
            .unwrap(),
        )
        .unwrap();
    eventually("the record's change reaches the app", || {
        prefs.get().interval_ms == 3000
    });
    assert_ne!(prefs.revision(), before, "views following it refresh");

    // Another app's settings are out of reach: a write that changes
    // them is refused (one that changes nothing writes nothing).
    let error = tilo_ui_app::storage::Settings::<MonitorPrefs>::for_app("so.tilo.notes")
        .set(&MonitorPrefs {
            confirm_kill: true,
            interval_ms: 5000,
        })
        .unwrap_err();
    assert_eq!(error.kind(), std::io::ErrorKind::PermissionDenied);
    assert!(
        records.load()["app_personal"]
            .get("so.tilo.notes")
            .is_none()
    );
    ::collaboration::channel_settings::uninstall();
}

/// The first frame of an app on a live manager publishes what it offers,
/// and publishes it again when the broker refused it.
#[cfg(unix)]
#[test]
fn manager_publishes_the_first_frame_without_input() {
    // Case `first_frame_publishes_actions_without_input`.
    {
        let broker = FakeBroker::default();
        let (fd, captures, _thread) = stand_up_fake_broker(broker);
        let app_id = ::collaboration::local_app_id();
        let manager = manager_on(fd, &app_id, Uuid::new_v4());
        let mut app = tilo_ui_app::App::with_collaboration_manager(
            tilo_ui_app::State::new(),
            Box::new(tilo_ui_app::widget::Button::new("complete", "Complete").on_open(|| {})),
            manager,
        );
        assert!(captures.lock().unwrap().action_publications.is_empty());
        // This calls the production layout/draw passes. No input, palette,
        // explicit publication, or app-owned action invocation primes the app.
        tilo_ui_app::app::testing::draw_prepared_component_test_frame(&mut app);
        tilo_test_env::wait_until(
            "the first rendered frame must publish its semantic actions to the broker without input",
            || {
                let seen = captures.lock().unwrap();
                seen.action_directories.iter().any(|id| id == &app_id)
                    && seen.action_publications.iter().any(|(id, actions)| {
                        id == &app_id
                            && actions
                                .iter()
                                .any(|(label, action)| label == "Complete" && !action.is_empty())
                    })
            },
        );
    }

    // Case `a_refused_action_publication_is_republished`.
    {
        let broker = FakeBroker::default();
        let (fd, captures, _thread) = stand_up_fake_broker(broker);
        captures.lock().unwrap().refuse_action_publications = 1;
        let app_id = ::collaboration::local_app_id();
        let manager = manager_on(fd, &app_id, Uuid::new_v4());
        let mut app = tilo_ui_app::App::with_collaboration_manager(
            tilo_ui_app::State::new(),
            Box::new(tilo_ui_app::widget::Button::new("complete", "Complete").on_open(|| {})),
            manager,
        );
        tilo_ui_app::app::testing::draw_prepared_component_test_frame(&mut app);
        tilo_test_env::wait_until("the broker must see the first surface", || {
            captures.lock().unwrap().refused_action_publications == 1
        });
        // Nothing about the surface changes: only the refusal can make the
        // app publish it again.
        tilo_test_env::wait_until(
            "a surface the broker refused must be republished, not counted as published",
            || {
                app.pump_collab_presence();
                let seen = captures.lock().unwrap();
                seen.action_publications.iter().any(|(id, actions)| {
                    id == &app_id
                        && actions
                            .iter()
                            .any(|(label, action)| label == "Complete" && !action.is_empty())
                })
            },
        );
    }
}

/// An ordinary application's first frame publishes its actions and its pull directory on the
/// route it joined. This socket fixture certifies transport readiness, not broker authority.
#[test]
#[cfg(unix)]
fn an_ordinary_applications_first_frame_publishes_its_actions_and_directory() {
    let cluster = Uuid::new_v4();
    let (manager, captures, worker, admission, healthy) = ordinary_manager(cluster);
    if admission.is_ok() && healthy {
        // What the app publishes, the host files under the route its
        // connection joined: the Browser's.
        let publication_app_id = "so.tilo.browser";
        let mut app = tilo_ui_app::App::with_collaboration_manager(
            tilo_ui_app::State::new(),
            Box::new(tilo_ui_app::widget::Button::new("complete", "Complete").on_open(|| {})),
            manager,
        );
        tilo_ui_app::app::testing::draw_prepared_component_test_frame(&mut app);
        eventually(
            "ordinary first frame publishes its actions and pull directory",
            || {
                let seen = captures.lock().unwrap();
                seen.action_directories
                    .iter()
                    .any(|id| id == publication_app_id)
                    && seen.action_publications.iter().any(|(id, actions)| {
                        id == publication_app_id
                            && actions
                                .iter()
                                .any(|(label, action)| label == "Complete" && !action.is_empty())
                    })
            },
        );
        drop(app);
    } else {
        drop(manager);
    }
    worker.join().unwrap();
    assert!(
        admission.is_ok(),
        "ordinary route must become ready: {admission:?}"
    );
    assert!(healthy, "the application's worker stays connected");
}
