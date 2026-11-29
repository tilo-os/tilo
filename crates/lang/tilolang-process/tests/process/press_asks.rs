//! A press of a control in a window an app's instance serves is the app's own step: the window
//! tells the app the control fired, the app runs it, and an action whose press waits for the
//! person's yes leaves the press open on that yes, which the shell asks them. The window runs
//! none of it with a session of its own.

use super::*;

const SENDER: &str = "so.tilo.lang.sender";

/// A draft whose one button sends it away: nothing in the workspace takes a send back, so the
/// press waits for the person's yes first.
const SENDER_SOURCE: &str = r#"app so.tilo.lang.sender "Sender" (icon: .send, category: .utility)

/// A draft the person sends away.
type Draft {
    sent: Int merge counter
}

root Draft

default view draft for Draft

/// Sends the draft away.
destructive action deliver(d: Draft) (icon: .send, label: "Send") {
    d.sent += 1
}

view draft(d: Draft) {
    std.page(d) {
        section("Draft") {
            ui.Text("{d.sent}")
        }
        button(deliver(d)) as send
    }
}
"#;

fn sender() -> Bundle {
    let compiled = compile(SENDER_SOURCE, &tilolang::IdsLock::new(), &[])
        .unwrap_or_else(|diagnostics| panic!("the sender package compiles: {diagnostics:?}"));
    Bundle::new(&compiled, [])
}

/// The draft's `sent` count, as the instance keeps it.
fn sent_count(host: &TilolangProcess) -> i64 {
    let hosted = host.instances().next().expect("the app runs");
    let instance = hosted.instance();
    let host = instance.host().unwrap();
    let root = host.root_of(SENDER).unwrap();
    match host.runtime().read(&root, "sent").unwrap() {
        Value::Int(value) => value,
        other => panic!("the draft's sent count is {other:?}"),
    }
}

tilo_test_env::scenario! {
    fn a_press_in_a_hosted_window_reaches_the_app_and_waits_for_the_persons_yes;

    phase the_window_tells_the_app_the_control_fired_and_it_asks_the_person;
    {
        let (mut host, mut window, sent, _inbox, _route) = running_app("ada", SENDER, sender());
        settle(&mut host, &mut window);
        let (key, event) = {
            let root = window.root.as_ref().expect("the window shows the draft");
            root.of_kind("ui.Button")
                .into_iter()
                .find_map(|button| {
                    button
                        .events
                        .keys()
                        .next()
                        .map(|event| (button.key.clone(), event.clone()))
                })
                .expect("the Send button is drawn, with the press it runs")
        };
        // The window tells the app the control fired, as a window an app's instance serves does:
        // it runs nothing of the press with a session of its own. The serial is the person's
        // press, which the window sends before what it runs.
        tilo_ui_base::press::note(7);
        window.send(&[
            ToApp::Pressed(7),
            ToApp::Fire {
                level: Level::Root,
                key,
                event,
                value: None,
                gesture: None,
            },
        ]);
        settle(&mut host, &mut window);
        assert_eq!(window.took, 1, "the instance took the press");
        assert_eq!(
            sent_count(&host),
            0,
            "nothing ran before the person's yes (sent {:?}, notices {:?})",
            sent.borrow(),
            window.notices,
        );
        assert!(
            host.instances().next().unwrap().waits_on_calls(),
            "the press waits on the person's yes, which the shell asks them"
        );
        tilo_ui_base::press::forget();
    }
}
