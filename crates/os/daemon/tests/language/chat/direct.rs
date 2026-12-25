//! Two independently founded devices. The control socket carries the invitation, device
//! identity and timing signals only. The conversation travels over the workspace link.
use super::{CHAT, CHAT_PACKAGE, CHAT_RESOURCE, host};
use serde_json::json;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::time::{Duration, Instant};
use tilo_action_policy::Role;
use tilo_actions::{ActionAddress, InvocationUpdate, remote::ActionCallError};
use tilo_server_protocol::page::{
    PageAction,
    window::{WindowAsk, WindowLink},
};

const WORDS: [&str; 2] = ["Copper lagoon", "Silver river"];

fn line(peer: &UnixStream) -> String {
    let mut line = String::new();
    assert!(
        BufReader::new(peer).read_line(&mut line).unwrap() > 0,
        "peer stopped"
    );
    line.trim().to_owned()
}

fn chat(host: &host::Host, workspace: &str) -> WindowLink {
    let caller =
        tilo_workspace_service::service::local_caller(host.daemon().workspaces().device_cert())
            .in_workspace(workspace);
    WindowLink::over(
        host.daemon()
            .open_view(&caller, CHAT, workspace, None, None)
            .unwrap(),
    )
}

fn showing(window: &mut WindowLink, needle: &str) -> String {
    let start = Instant::now();
    loop {
        let body = window.open(None).unwrap().2;
        if body.contains(needle) {
            return body;
        }
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "Chat did not show {needle}"
        );
        std::thread::sleep(Duration::from_millis(40));
    }
}

fn press(
    (host, workspace): (&host::Host, &str),
    window: &mut WindowLink,
    body: &str,
    name: &str,
    action: PageAction,
) {
    let id = host::button_labelled(body, name).unwrap_or_else(|| {
        let before = body
            .split_once(name)
            .unwrap_or_else(|| panic!("no {name}"))
            .0;
        before
            .rsplit_once("data-p=\"")
            .unwrap()
            .1
            .split('"')
            .next()
            .unwrap()
            .parse()
            .unwrap()
    });
    let tag = body
        .split_once(&format!("data-p=\"{id}\""))
        .unwrap()
        .1
        .split('>')
        .next()
        .unwrap();
    let target = tag
        .split_once("data-t=\"")
        .map(|(_, x)| x.split('"').next().unwrap().to_owned());
    // A window link carries the page's signed act. Sign exactly what this device
    // sees and check the act against its own workspace before handing it to the
    // window. No compositor serial or authority to attest one travels on this link.
    let daemon = host.daemon();
    let ws = daemon.workspaces();
    let device = ws.signing_device();
    let call = tag
        .split_once("data-c=\"")
        .and_then(|(_, s)| s.split('"').next());
    let act = json!({"id": id, "target": target, "action": action, "call": call});
    let signed = tilo_server_protocol::invocation::sign_act_now(
        (workspace, CHAT),
        act.as_object().unwrap().clone(),
        &device.cert,
        device.signer.as_ref(),
        tilo_clock::unix_now_ns(),
    )
    .unwrap();
    let (cert, _) = tilo_server_protocol::invocation::verify_page_call(
        &signed,
        workspace,
        CHAT,
        (id, target.as_deref(), &action),
        &ws.revocations(),
        tilo_clock::unix_now_ns(),
    )
    .unwrap();
    let caller = tilo_workspace_service::service::local_caller(&cert);
    assert_eq!(caller.acting().person_id(), Some(host.person()));
    let invoker = collab_types::Stamp::by(&caller.acting().by);

    window
        .act(&WindowAsk::Act {
            id,
            action,
            target,
            signed: Some(Box::new(signed)),
            invoker: Some(invoker),
            press: None,
        })
        .unwrap();
}

async fn compose(host: &host::Host, mut peer: UnixStream) {
    let daemon = host.daemon();
    let ws = daemon.workspaces();
    peer.set_read_timeout(Some(Duration::from_secs(60)))
        .unwrap();
    writeln!(peer, "{}", host.person()).unwrap();
    let id = ws
        .join_member_as(&line(&peer), Some("Grace"))
        .await
        .unwrap();
    let workspace = id.to_string();
    let mut ready = ws.member_caught_up(id).unwrap();
    ready.wait_for(|x| *x).await.unwrap();
    assert!(ws.join_keys(&workspace).await);
    let sender = (host, workspace.as_str());
    let mut window = chat(host, &workspace);
    let body = showing(&mut window, "Everyone");
    press(
        sender,
        &mut window,
        &body,
        "key:item:/people",
        PageAction::Activate,
    );
    let body = showing(&mut window, "Message");
    press(sender, &mut window, &body, "Message", PageAction::Activate);
    for text in WORDS {
        let body = showing(&mut window, "RichInput");
        press(
            sender,
            &mut window,
            &body,
            "data-w=\"RichInput\"",
            PageAction::Focus,
        );
        let body = showing(&mut window, "RichInput");
        press(
            sender,
            &mut window,
            &body,
            "data-w=\"RichInput\"",
            PageAction::Value(text.into()),
        );
        let body = showing(&mut window, text);
        let device = hex::encode(ws.signing_device().device());
        writeln!(peer, "{device}").unwrap();
        press(sender, &mut window, &body, "Send", PageAction::Activate);
        assert_eq!(line(&peer), "received");
    }
}

async fn check_conversation(host: &host::Host, workspace: &str, sender: &str) {
    // Read as the recipient through the native client, then give a third editor the
    // exact same address. Neither reading nor sending is available to that editor.
    let notes = host
        .daemon()
        .workspaces()
        .app_notices(workspace, CHAT, None, host.person())
        .await
        .unwrap();
    assert_eq!(notes.len(), 2);
    assert_ne!(notes[0].doc, notes[1].doc);
    assert_eq!(notes[0].opens, notes[1].opens);
    for text in WORDS {
        assert!(notes.iter().any(|note| note.body == text));
    }
    let to = format!("{CHAT_RESOURCE}:{}", notes[0].opens.1);
    let reader = host.member("Reader", workspace).await;
    let (other, _) = host.other_person("Bo", workspace).await;
    let read = ActionAddress::new(&to, "read");
    let args = json!({"field":"messages"});
    for (target, fields) in [
        (read.clone(), args.clone()),
        (ActionAddress::new(&to, "send"), json!({"body":"Outside"})),
    ] {
        let result = other.call(CHAT, target, &fields).await;
        assert!(
            matches!(
                result,
                Err(ActionCallError::Refused { .. }
                    | ActionCallError::NotPermitted
                    | ActionCallError::UnknownAction)
                    | Ok(InvocationUpdate::Failed { .. })
            ),
            "{result:?}"
        );
    }
    let Ok(InvocationUpdate::Succeeded { output, .. }) = reader.call(CHAT, read, &args).await
    else {
        panic!("recipient cannot read the conversation")
    };
    let value = output.value.unwrap();
    let messages = &value["fields"]["messages"];
    assert_eq!(messages["count"], 2);
    for (i, text) in WORDS.iter().enumerate() {
        let item = &messages["items"][i];
        assert_eq!(item["fields"]["body"], *text);
        assert_eq!(item["created"]["who"]["actor"]["member"]["person"], sender);
    }
}

#[test]
fn two_computers() {
    host::run_deciding(&[CHAT_PACKAGE], |host| async move {
        if let Some(path) = std::env::var_os("TILO_TEST_PEER") {
            return compose(&host, UnixStream::connect(path).unwrap()).await;
        }
        let daemon = host.daemon();
        let ws = daemon.workspaces();
        let workspace = ws.create("Shared").await.unwrap().workspace;
        host.install_app_into(&workspace, CHAT).await;
        assert!(ws.join_keys(&workspace).await);
        let dir = tempfile::tempdir_in("/tmp").unwrap();
        let path = dir.path().join("peer");
        let listener = tokio::net::UnixListener::bind(&path).unwrap();
        let test = std::thread::current().name().unwrap().to_owned();
        let child =
            std::thread::spawn(move || host::sibling(&test, &[CHAT_PACKAGE], &[], Some(&path)));
        let (peer, _) = tokio::time::timeout(Duration::from_secs(60), listener.accept())
            .await
            .expect("the sending device did not start")
            .unwrap();
        let mut peer = peer.into_std().unwrap();
        peer.set_nonblocking(false).unwrap();
        peer.set_read_timeout(Some(Duration::from_secs(60)))
            .unwrap();
        let sender = line(&peer);
        assert_ne!(sender, host.person());
        let link = host::invitation_for(&host, &workspace, Role::Editor, &sender)
            .await
            .unwrap();

        // Leave the recipient in Unread. Only consume ordinary patches until both sends
        // arrive. No refresh, open, search, or record read may cause either to appear.
        let recipient = (host.as_ref(), workspace.as_str());
        let mut window = chat(&host, &workspace);
        let body = showing(&mut window, "Everyone");
        press(
            recipient,
            &mut window,
            &body,
            "key:item:/unread",
            PageAction::Activate,
        );
        showing(&mut window, "All caught up");
        let mut writes = ws.admitted_writes();
        writeln!(peer, "{link}").unwrap();
        for text in WORDS {
            let device = line(&peer);
            assert_ne!(device, hex::encode(ws.signing_device().device()));
            let start = Instant::now();
            let mut arrived = false;
            let mut shown = false;
            while !arrived || !shown {
                for patch in window.changed().unwrap() {
                    shown |= patch.html().is_some_and(|html| html.contains(text));
                }
                while let Ok(write) = writes.try_recv() {
                    if let Some(route) = tilo_app_host::collab_inbound::route_of(&write) {
                        arrived |= route.app_id == CHAT
                            && route.document_id.contains(".Message/")
                            && hex::encode(write.author) == device;
                    }
                }
                assert!(
                    start.elapsed() < Duration::from_secs(15),
                    "{text}: arrived={arrived} shown={shown}"
                );
                std::thread::sleep(Duration::from_millis(20));
            }
            eprintln!("Received {text} in {:?}", start.elapsed());
            writeln!(peer, "received").unwrap();
        }
        child.join().unwrap();
        let body = showing(&mut window, "Grace");
        press(
            recipient,
            &mut window,
            &body,
            "key:item:root-",
            PageAction::Activate,
        );
        let thread = showing(&mut window, WORDS[1]);
        assert!(thread.contains(WORDS[0]));
        check_conversation(&host, &workspace, &sender).await;
    });
}
