//! An app's window closes: its instance gives up the invocations the device addresses to the
//! app, so the window a session opened next answers them. The instance the closed window left
//! behind is never handed one again, and it is no longer a reader the device can find closed.

use super::*;

/// A log whose one button sends it away: nothing in the workspace takes a send back, so the
/// press waits for the person's yes, and the instance that served the window keeps running it
/// after that window is gone. Its `mark` writes the log without asking anybody.
const LOG: &str = "test.closed.window";

const LOG_SOURCE: &str = r#"app test.closed.window "Log"

type Log {
    count: Int merge counter
}

root Log

default view log for Log

view log(l: Log) {
    std.page(l) {
        section("Log") {
            ui.Text("{l.count}")
        }
        row(gap: .related) {
            button(mark(l)) as mark
            button(deliver(l)) as deliver
        }
    }
}

/// Sends the log away: it reaches a service outside the workspace, so the press waits for the
/// person's yes first.
destructive action deliver(l: Log) {
    outside("post", l.count)
    l.count += 1
}

/// Marks the log, asking nobody.
action mark(l: Log) {
    l.count += 1
}
"#;

fn log() -> Bundle {
    let compiled = compile(LOG_SOURCE, &tilolang::IdsLock::new(), &[])
        .unwrap_or_else(|diagnostics| panic!("the log compiles: {diagnostics:#?}"));
    Bundle::new(&compiled, [])
}

/// Press the log's `deliver` button, as a person does: the app makes it a call that waits for
/// their yes, so the instance that served the window keeps running once the window is gone.
fn press_send(host: &mut TilolangProcess, window: &mut Window) {
    settle(host, window);
    let root = window.root.as_ref().expect("the window shows the log");
    // The window's last button is the one that sends it away; the one before it marks the log
    // without asking anybody.
    let button = root
        .of_kind("ui.Button")
        .into_iter()
        .last()
        .expect("the deliver button is drawn");
    let (key, event) = (
        button.key.clone(),
        button
            .events
            .keys()
            .next()
            .expect("the button fires")
            .clone(),
    );
    tilo_ui_base::press::note(7);
    window.send(&[
        ToApp::Pressed(Some(7)),
        ToApp::Fire {
            level: Level::Root,
            key,
            event,
            value: None,
            gesture: None,
        },
    ]);
    settle(host, window);
    tilo_ui_base::press::forget();
    assert!(
        host.instances().next().unwrap().waits_on_calls(),
        "the press waits on the person's yes, so the instance outlives its window"
    );
}

/// The log's `count`, as `hosted` keeps it in its own document.
fn count_of(hosted: &Hosted) -> i64 {
    let instance = hosted.instance();
    let host = instance.host().expect("the runtime");
    let root = host.root_of(LOG).expect("the log's root");
    match host.runtime().read(&root, "count").unwrap() {
        Value::Int(count) => count,
        other => panic!("the log's count is {other:?}"),
    }
}

/// A window of the app served a session: when it closes, its instance takes no more invocations,
/// and the window a session started next answers one and reads the app's document.
#[test]
fn a_closed_windows_instance_leaves_the_apps_invocations_to_the_window_that_replaces_it() {
    let bus = Rc::<Bus>::default();
    let route = RouteSpec::app(LOG, uuid::Uuid::new_v4());
    let mut host = TilolangProcess::new(wake());
    let (mut window, _first_sent, _first_inbox) = instance_on(
        &mut host,
        spec(1, "ada", &route),
        log(),
        &route,
        Rc::default(),
        &bus,
    );
    press_send(&mut host, &mut window);
    assert!(
        host.instances()
            .next()
            .expect("the instance runs")
            .takes_invocations(),
        "a window's instance takes the invocations the device addresses to its app"
    );

    // The session this window served ends: the window hangs up. The instance keeps the run the
    // person started, and gives up the app's invocations so none is addressed to a reader the
    // device no longer has.
    drop(window);
    settle_with_no_view(&mut host);
    let still = host
        .instances()
        .next()
        .expect("the instance keeps the run the press made");
    assert!(
        still.waits_on_calls(),
        "the run the person started is still on its way"
    );
    assert!(
        !still.takes_invocations(),
        "the closed window's instance takes no more invocations"
    );

    // A session starts again and launches the same app: its window's instance takes the app's
    // invocations, answers one, and reads the app's document.
    let (mut again, sent, inbox) = instance_on(
        &mut host,
        spec(2, "ada", &route),
        log(),
        &route,
        Rc::default(),
        &bus,
    );
    // Its first frame runs, which is when it publishes the actions it offers.
    settle_all(&mut host, &mut [&mut again], |_| false);
    let mark = host
        .instances()
        .last()
        .expect("the window the session started runs")
        .published()
        .iter()
        .find(|action| action.address.action == "mark")
        .expect("the app publishes mark")
        .address
        .clone();
    assert!(
        host.instances()
            .last()
            .expect("the window the session started runs")
            .takes_invocations(),
        "the window that replaces it takes the app's invocations"
    );
    deliver_as(
        &inbox,
        1,
        tilo_actions::InvocationId::new(),
        &mark,
        tilo_actions::MemberId::person("ada").into(),
        None,
    );
    settle_all(&mut host, &mut [&mut again], |_| false);
    let answer = answered(&sent, 1).expect("the device hears how the invocation ended");
    assert!(
        matches!(answer, tilo_actions::InvocationUpdate::Succeeded { .. }),
        "the app answered the invocation: {answer:?}"
    );
    assert_eq!(
        count_of(host.instances().last().expect("the app runs")),
        1,
        "the app's document reads what the action wrote"
    );
}
