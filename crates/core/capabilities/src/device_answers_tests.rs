#![allow(
    clippy::unwrap_used,
    reason = "test fixtures: a failed step is the assertion"
)]

use std::sync::{Arc, Mutex};

use tilo_action_policy::Answer;
use tilo_action_types::Lifetime;

use crate::DeviceCap;
use crate::device_answers::{AnsweringDevice, AnswersRecord, DeviceAnswer, DeviceGrants};

/// A record of kept answers that takes each write only when `catch_up` is called, as the person's
/// record does once its action has gone through.
fn lagging_record() -> (DeviceGrants, impl Fn(), Arc<Mutex<Vec<DeviceAnswer>>>) {
    let laptop = [7; 32];
    let shown: Arc<Mutex<Vec<DeviceAnswer>>> = Arc::default();
    let sent: Arc<Mutex<Vec<DeviceAnswer>>> = Arc::default();
    let record = AnswersRecord {
        this_device: laptop,
        kept: Arc::new({
            let shown = Arc::clone(&shown);
            move || shown.lock().unwrap().clone()
        }),
        revision: Arc::new({
            let shown = Arc::clone(&shown);
            move || u64::try_from(shown.lock().unwrap().len()).unwrap()
        }),
        devices: Arc::new(move || {
            vec![AnsweringDevice {
                device: laptop,
                label: "laptop".to_owned(),
            }]
        }),
        answer: Arc::new({
            let sent = Arc::clone(&sent);
            move |answer| sent.lock().unwrap().push(answer)
        }),
        take_back: Arc::new({
            let shown = Arc::clone(&shown);
            move |device, app, cap| {
                shown
                    .lock()
                    .unwrap()
                    .retain(|kept| !(kept.device == device && kept.app == app && kept.cap == cap));
            }
        }),
    };
    let grants = DeviceGrants::unkept();
    grants.keep_in(record);
    let catch_up = {
        let shown = Arc::clone(&shown);
        move || shown.lock().unwrap().append(&mut sent.lock().unwrap())
    };
    (grants, catch_up, shown)
}

#[test]
fn a_kept_answer_holds_from_the_moment_it_is_given_not_once_the_record_catches_up() {
    let (grants, catch_up, shown) = lagging_record();
    let app = "com.example.shapes";

    grants.answer(
        app,
        DeviceCap::Native,
        Answer::Allow,
        Lifetime::UntilRevoked,
    );
    assert_eq!(
        grants.decide(app, Some("workspace"), DeviceCap::Native),
        Answer::Allow,
        "the app was just allowed, before the record shows it",
    );
    assert_eq!(
        grants.allowed_here(),
        vec![(app.to_owned(), DeviceCap::Native)]
    );

    catch_up();
    assert_eq!(shown.lock().unwrap().len(), 1);
    assert_eq!(grants.decide(app, None, DeviceCap::Native), Answer::Allow);
    assert_eq!(
        grants.allowed_here(),
        vec![(app.to_owned(), DeviceCap::Native)]
    );

    assert!(grants.revoke_here(app, DeviceCap::Native));
    assert_eq!(grants.decide(app, None, DeviceCap::Native), Answer::Ask);
    assert!(grants.allowed_here().is_empty());
}

#[test]
fn an_answer_taken_back_before_the_record_shows_it_stands_no_more() {
    let (grants, _, _) = lagging_record();
    let app = "com.example.shapes";

    grants.answer(
        app,
        DeviceCap::Native,
        Answer::Allow,
        Lifetime::UntilRevoked,
    );
    assert!(grants.revoke_here(app, DeviceCap::Native));
    assert_eq!(grants.decide(app, None, DeviceCap::Native), Answer::Ask);
    assert!(grants.allowed_here().is_empty());
}
