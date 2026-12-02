//! Installing an app into a workspace gives it its own records for as long as it is installed:
//! the app's trigger writes them with nobody at it, reaches nothing of another app's, stops once
//! the app is uninstalled (and says so in its window, in words a person reads), and keeps them
//! again once it is installed again. No grant is made by hand here.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    reason = "in a test these are the assertion, not a hazard"
)]

use std::sync::Arc;

use tilo_action_policy::{Answer, Authority, Context, TreePath, WorkspacePolicy, roles};
use tilo_action_types::ActionKind;
use tilo_member_types::Acting;
use tilo_workspace_service::tl_records::{Compiled, Package};
use tilo_workspace_service::workspaces::Workspaces;
use tilo_workspace_service::workspaces::fixtures::{
    TestGroupKeys, declare_app, hosting_device, install_app, test_host_holding, uninstall_app,
};
use tilo_workspace_service::workspaces::press_runs::{PressRun, PressRuns};
use tilolang_workspace::records::{Packages, built_in, member, with_tl_record};

use super::mount;
use super::wakeups_tests::{APP, alarm};

/// The workspace's policy as this device holds it now.
async fn policy(workspaces: &Workspaces, workspace: &str) -> WorkspacePolicy {
    workspaces
        .policy_of(workspace)
        .await
        .expect("the workspace's policy is held here")
}

/// What `app`, acting by itself, is answered for changing what is at `node`: the decision every
/// admission of its writes makes.
fn app_may_change(policy: &WorkspacePolicy, app: &str, node: &TreePath) -> Answer {
    Authority::of_acting(&Acting::by_app(app), policy, &[])
        .decide(
            node,
            ActionKind::Undoable,
            &Context::at_time(tilo_clock::wall()),
        )
        .answer
}

/// Run what Clocks' triggers have next, as the device whose turn it is: how many ran, and what
/// Clocks said in its window meanwhile.
async fn ring_next(
    workspaces: &Workspaces,
    workspace: &str,
    packages: &Packages,
    person: &str,
) -> (usize, Vec<String>) {
    let who = member(tilo_actions::MemberId::person(person.to_owned()));
    with_tl_record(workspaces, workspace, packages, (who, person), |opened| {
        let host = opened.host();
        let now = tilo_clock::unix_now_ms_i64() / 1000;
        let at = host
            .next_trigger(now)
            .ok_or("no alarm of Clocks is to ring")?;
        let ran = host.run_triggers(at);
        let said = host
            .runtime()
            .take_said()
            .into_iter()
            .map(|said| said.text)
            .collect();
        Ok((ran, said))
    })
    .await
    .unwrap()
}

// USER REQUIREMENT: an app I install keeps its own records by itself (its alarms ring and write
// what they rang) without my granting it anything by hand; once I uninstall it, it stops and
// tells me plainly it can't keep its records, rather than failing silently; installing it again
// lets it carry on.
#[tokio::test]
async fn installing_an_app_gives_it_its_own_records_until_it_is_uninstalled() {
    let dir = tempfile::tempdir().unwrap();
    let (key, cert) = hosting_device();
    let desk = test_host_holding(dir.path(), &key, &cert, Arc::new(TestGroupKeys::default())).await;
    let workspaces = desk.workspaces().clone();
    mount(&workspaces);
    let person = hex::encode(cert.user_public_key);
    let workspace = workspaces
        .create("Home")
        .await
        .expect("a workspace is made")
        .workspace;
    assert!(workspaces.join_keys(&workspace).await);
    let packages = built_in(APP).unwrap().expect("Clocks is built in");
    declare_app(
        &desk,
        APP,
        &packages.surface(APP).expect("Clocks declares its surface"),
    );
    let own = TreePath::workspace(&workspace).app(APP);
    let grant = roles::app_records_grant_id(APP);
    assert_eq!(
        app_may_change(&policy(&workspaces, &workspace).await, APP, &own),
        Answer::Deny,
        "an app nobody installed keeps nothing"
    );

    // The person installs Clocks: the workspace's policy gives it its own records, as theirs.
    install_app(&workspaces, &workspace, APP)
        .await
        .expect("the person installs Clocks");
    let installed = policy(&workspaces, &workspace).await;
    let given = installed
        .grants
        .iter()
        .find(|held| held.id == grant)
        .expect("installing gives Clocks its own records");
    assert!(roles::is_app_records_grant(given), "{given:?}");
    assert_eq!(given.granted_by.person_id(), Some(person.as_str()));
    assert_eq!(app_may_change(&installed, APP, &own), Answer::Allow);
    // Another app's records are no part of it: a write there by Clocks alone is not allowed.
    let tasks = TreePath::workspace(&workspace)
        .app("so.tilo.tasks")
        .kind("tl.so.tilo.tasks.Task");
    assert_ne!(
        app_may_change(&installed, APP, &tasks),
        Answer::Allow,
        "Clocks reaches no other app's records by being installed"
    );

    // A write of Clocks' records that names no one who made it is refused before it is signed:
    // it would be decided as the person whose device signed it, with their rights.
    let nameless = collab_types::store::wire::Command::Put {
        kind: "tl.so.tilo.clocks.Alarm".to_owned(),
        id: "nameless".to_owned(),
        resource: collab_types::store::Resource {
            readers: String::new(),
            parent: None,
            order: None,
            fields: std::collections::BTreeMap::new(),
            read: None,
        },
        stamp: tilo_resource_store::Stamp::default(),
    };
    match workspaces
        .record_command(&workspace, APP, &person, nameless)
        .await
    {
        Err(tilo_workspace_service::workspaces::RecordFailure::Refused(why)) => {
            assert!(why.contains("names no one"), "{why}");
        }
        other => panic!("a write naming no one is refused: {other:?}"),
    }

    // Its trigger writes its own record, the alarm's notice, with nobody at it.
    alarm(
        &workspaces,
        &workspace,
        &packages,
        &person,
        ("Standup", 6, 0, ""),
    )
    .await;
    let (ran, said) = ring_next(&workspaces, &workspace, &packages, &person).await;
    assert_eq!(ran, 1, "the trigger wrote Clocks' own record: {said:?}");
    assert!(said.is_empty(), "nothing went wrong to say: {said:?}");
    let notices = workspaces
        .app_notices(
            &workspace,
            APP,
            Some(&Package::Compiled(Compiled::new(packages.clone()))),
            &person,
        )
        .await
        .expect("Clocks' notices read");
    assert!(
        notices.iter().any(|notice| notice.title == "Standup"),
        "the alarm's notice is Clocks' record: {notices:?}"
    );

    // The person uninstalls Clocks: its own records go with it, in the same change.
    uninstall_app(&workspaces, &workspace, APP)
        .await
        .expect("the person uninstalls Clocks");
    let uninstalled = policy(&workspaces, &workspace).await;
    assert!(
        !uninstalled.grants.iter().any(|held| held.id == grant),
        "uninstalling takes Clocks' own records with it"
    );
    assert_eq!(app_may_change(&uninstalled, APP, &own), Answer::Deny);

    // The next write Clocks makes by itself is refused, and Clocks says why in its window.
    alarm(
        &workspaces,
        &workspace,
        &packages,
        &person,
        ("Gym", 7, 0, ""),
    )
    .await;
    let (ran, said) = ring_next(&workspaces, &workspace, &packages, &person).await;
    assert_eq!(ran, 0, "the workspace refuses what Clocks writes by itself");
    assert!(
        said.iter()
            .any(|text| text.contains("Clocks") && text.contains("isn't installed")),
        "Clocks tells the person it can't keep its records: {said:?}"
    );

    // Installed again, it keeps its records again: the alarm that was refused rings.
    install_app(&workspaces, &workspace, APP)
        .await
        .expect("the person installs Clocks again");
    assert_eq!(
        app_may_change(&policy(&workspaces, &workspace).await, APP, &own),
        Answer::Allow,
        "installing again gives Clocks its own records again"
    );
    let (ran, said) = ring_next(&workspaces, &workspace, &packages, &person).await;
    assert_eq!(ran, 1, "Clocks writes its own record again: {said:?}");
    assert!(said.is_empty(), "{said:?}");
}

// USER REQUIREMENT: what an app writes by itself in the background (a timer, a sync, anything
// nobody asked it for just then) is the app's doing, never mine because I happen to have its
// window open: it keeps only its own records, and only while it is installed.
#[tokio::test]
async fn a_native_apps_own_write_is_the_apps_and_stops_when_it_is_uninstalled() {
    use collab_types::store::{Cell, Resource, Value, wire::Command};
    use tilo_app_host::services::ResourceRequestContext;
    use tilo_resource_store::Stamp;

    let dir = tempfile::tempdir().unwrap();
    let (key, cert) = hosting_device();
    let desk = test_host_holding(dir.path(), &key, &cert, Arc::new(TestGroupKeys::default())).await;
    let workspaces = desk.workspaces().clone();
    mount(&workspaces);
    let workspace = workspaces
        .create("Home")
        .await
        .expect("a workspace is made")
        .workspace;
    assert!(workspaces.join_keys(&workspace).await);
    let packages = built_in(APP).unwrap().expect("Clocks is built in");
    declare_app(
        &desk,
        APP,
        &packages.surface(APP).expect("Clocks declares its surface"),
    );
    install_app(&workspaces, &workspace, APP)
        .await
        .expect("the person installs Clocks");

    // Clocks' own process's route on this device, its person's window open: the caller the
    // device certifies is the person, through Clocks. No invocation is delivered to it.
    let route = ResourceRequestContext::authenticated(
        APP,
        workspace.clone(),
        tilo_actions::remote::Caller::authenticated(cert.user_public_key, cert.device_public_key)
            .in_workspace(workspace.clone())
            .through_app(APP),
    )
    .of_app_process();
    let city = |id: &str, name: &str| Command::Put {
        kind: "tl.so.tilo.clocks.WorldClock".into(),
        id: id.into(),
        resource: Resource {
            readers: "*".into(),
            parent: None,
            order: None,
            fields: [
                ("city".to_owned(), Cell::One(Value::Text(name.into()))),
                (
                    "zone".to_owned(),
                    Cell::One(Value::Text("Asia/Tokyo".into())),
                ),
            ]
            .into(),
            read: None,
        },
        stamp: Stamp {
            verb: "$create".into(),
            invocation: format!("background-{id}"),
            ..Stamp::default()
        },
    };
    workspaces
        .resource_command(tilo_app_host::services::Decided::by_the_test_device(
            route.clone(),
            city("tokyo", "Tokyo"),
        ))
        .await
        .expect("Clocks keeps its own record by itself");

    // Uninstalled, its next background write is refused, though the owner it would otherwise
    // pass for may write anything here.
    uninstall_app(&workspaces, &workspace, APP)
        .await
        .expect("the person uninstalls Clocks");
    let refused = workspaces
        .resource_command(tilo_app_host::services::Decided::by_the_test_device(
            route.clone(),
            city("osaka", "Osaka"),
        ))
        .await
        .expect_err("the workspace refuses what Clocks writes by itself");
    assert!(
        refused.contains("Clocks") && refused.contains("isn't installed"),
        "{refused}"
    );
}

// USER REQUIREMENT: what I write with a press in an app's window is mine, though the app's one
// process serves everyone at its windows; what it writes with no press of mine stays its own, and
// a call someone else signed makes nothing of its mine. Once what my press made ended, the app
// can't keep my press and write as me with it, however fresh its signature.
#[tokio::test]
async fn an_app_process_write_is_its_persons_only_under_the_press_they_signed() {
    use collab_types::store::wire::{Command, Reply};
    use collab_types::store::{Cell, Resource, Value};
    use tilo_app_host::services::ResourceRequestContext;
    use tilo_resource_store::Stamp;

    let dir = tempfile::tempdir().unwrap();
    let (key, cert) = hosting_device();
    let desk = test_host_holding(dir.path(), &key, &cert, Arc::new(TestGroupKeys::default())).await;
    let workspaces = desk.workspaces().clone();
    mount(&workspaces);
    let workspace = workspaces.create("Home").await.unwrap().workspace;
    assert!(workspaces.join_keys(&workspace).await);
    let packages = built_in(APP).unwrap().expect("Clocks is built in");
    declare_app(&desk, APP, &packages.surface(APP).unwrap());
    install_app(&workspaces, &workspace, APP).await.unwrap();
    let person =
        tilo_actions::remote::Caller::authenticated(cert.user_public_key, cert.device_public_key)
            .in_workspace(workspace.clone());
    // Clocks' own process's route on this device, as the person's window reaches it.
    let process = ResourceRequestContext::authenticated(
        APP,
        workspace.clone(),
        person.clone().through_app(APP),
    )
    .of_app_process();
    // A press in the window, as the person's device signs it, and the write it serves.
    let signed_at =
        |key: &ed25519_dalek::SigningKey, cert: &tilo_user_identity::DeviceCert, at_ns: u64| {
            let press = serde_json::json!({"key": "add", "event": "press"});
            tilo_server_protocol::invocation::sign_act_now(
                (&workspace, APP),
                press.as_object().unwrap().clone(),
                cert,
                key,
                at_ns,
            )
            .unwrap()
        };
    let signed = |key: &ed25519_dalek::SigningKey, cert: &tilo_user_identity::DeviceCert| {
        signed_at(key, cert, tilo_clock::unix_now_ns())
    };
    let city = |id: &str, call: Option<tilo_actions::remote::SignedCall>| Command::Put {
        kind: "tl.so.tilo.clocks.WorldClock".into(),
        id: id.into(),
        resource: Resource {
            readers: "*".into(),
            parent: None,
            order: None,
            fields: [
                ("city".to_owned(), Cell::One(Value::Text(id.into()))),
                (
                    "zone".to_owned(),
                    Cell::One(Value::Text("Asia/Tokyo".into())),
                ),
            ]
            .into(),
            read: None,
        },
        stamp: Stamp {
            verb: "$create".into(),
            invocation: call.as_ref().map_or_else(
                || format!("background-{id}"),
                |call| call.signed.statement().invocation.0.to_string(),
            ),
            signed: call.map(Box::new),
            ..Stamp::default()
        },
    };
    let made_by = async |id: &str| {
        let device = ResourceRequestContext::authenticated(APP, workspace.clone(), person.clone());
        let Reply::Versions(versions) = workspaces
            .resource_command(tilo_app_host::services::Decided::by_the_test_device(
                device.clone(),
                Command::Versions {
                    kind: "tl.so.tilo.clocks.WorldClock".into(),
                    id: id.into(),
                },
            ))
            .await
            .unwrap()
        else {
            panic!("a record's versions");
        };
        versions
            .iter()
            .map(|version| version.stamp.as_ref().and_then(Stamp::invoked_by))
            .collect::<Vec<_>>()
    };

    workspaces
        .resource_command(tilo_app_host::services::Decided::by_the_test_device(
            process.clone(),
            city("pressed", Some(signed(&key, &cert))),
        ))
        .await
        .expect("the person's press writes");
    workspaces
        .resource_command(tilo_app_host::services::Decided::by_the_test_device(
            process.clone(),
            city("unpressed", None),
        ))
        .await
        .expect("Clocks writes by itself");
    let (other_key, other) = tilo_workspace_service::workspaces::fixtures::guest_device();
    let lent = workspaces
        .resource_command(tilo_app_host::services::Decided::by_the_test_device(
            process.clone(),
            city("lent", Some(signed(&other_key, &other))),
        ))
        .await;

    // The press's run, as the broker that delivered the call the press made says it stands.
    struct Run(std::sync::Mutex<PressRun>);
    impl PressRuns for Run {
        fn run(&self, _press: &tilo_actions::InvocationId) -> PressRun {
            *self.0.lock().unwrap()
        }
    }
    let run = Arc::new(Run(std::sync::Mutex::new(PressRun::Open)));
    let runs: Arc<dyn PressRuns> = run.clone();
    workspaces.serve_press_runs(&runs);
    let press = signed(&key, &cert);
    workspaces
        .resource_command(tilo_app_host::services::Decided::by_the_test_device(
            process.clone(),
            city("running", Some(press.clone())),
        ))
        .await
        .expect("the person's press writes while what it made runs");
    *run.0.lock().unwrap() = PressRun::Ended;
    // The same act, its signature seconds old, kept by the app and put on a write of its own.
    let replayed = workspaces
        .resource_command(tilo_app_host::services::Decided::by_the_test_device(
            process.clone(),
            city("replayed", Some(press)),
        ))
        .await;
    // A press in a window whose instance runs the action itself: no broker here delivered its
    // call, so it lasts its bound from its signed time, the signature's five minutes. A minute
    // on, what the app writes under it is still the person's.
    *run.0.lock().unwrap() = PressRun::Unheard;
    let minute_ago = tilo_clock::unix_now_ns() - 60 * 1_000_000_000;
    workspaces
        .resource_command(tilo_app_host::services::Decided::by_the_test_device(
            process.clone(),
            city("window", Some(signed_at(&key, &cert, minute_ago))),
        ))
        .await
        .expect("a window's press writes within its bound");

    let them = tilo_actions::Actor::Member(tilo_actions::MemberId::person(hex::encode(
        cert.user_public_key,
    )));
    let clocks = tilo_actions::Actor::App(APP.into());
    assert_eq!(
        made_by("running").await,
        [Some(them.clone())],
        "a press makes its writes the person's while its run is open"
    );
    match replayed {
        Ok(_) => assert_eq!(
            made_by("replayed").await,
            [Some(clocks.clone())],
            "a press whose run ended makes nothing more the person's"
        ),
        Err(refused) => assert!(made_by("replayed").await.is_empty(), "{refused}"),
    }
    assert_eq!(
        made_by("window").await,
        [Some(them.clone())],
        "a window's press keeps its writes the person's within its bound"
    );
    assert_eq!(
        made_by("pressed").await,
        [Some(them)],
        "the press the person signed made it, not the app whose process carried it"
    );
    assert_eq!(
        made_by("unpressed").await,
        [Some(clocks.clone())],
        "what Clocks writes with no press is its own"
    );
    match lent {
        Ok(_) => assert_eq!(
            made_by("lent").await,
            [Some(clocks)],
            "another person's call makes no write of this route theirs"
        ),
        Err(refused) => assert!(made_by("lent").await.is_empty(), "{refused}"),
    }
}
