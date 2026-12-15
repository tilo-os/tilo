use super::*;
use collab_types::store::wire::Command;
use tilo_action_policy::Answer;
use tilo_capabilities::device_answers::DeviceAnswer;
use tilo_user_identity::DeviceCapabilities;
use tilo_workspace_join::Role;

async fn read_by(workspaces: &Workspaces, workspace: &str, id: (&str, &str), who: &str) -> bool {
    let Ok(state) = workspaces.workspace(workspace).await else {
        return false;
    };
    let mut hosted = state.lock().await;
    let store = workspaces.store_of(&mut hosted);
    let get = Command::Get {
        kind: id.0.to_owned(),
        id: id.1.to_owned(),
    };
    matches!(
        tilo_resource_store::wire::read(&store, &get, &tilo_resource_store::wire::reads_as(who)),
        Some(collab_types::store::wire::Reply::Resource(Some(_)))
    )
}

#[tokio::test]
async fn someone_else_reads_none_of_the_persons_own_records() {
    let dir = tempfile::tempdir().unwrap();
    let (key, cert) = hosting_device_with(DeviceCapabilities::primary());
    let server = test_host(dir.path(), &key, &cert).await;
    let workspaces = server.workspaces().clone();
    let person = cert.user_public_key;
    let own = person_workspace::found_named_by_the_fixture(&workspaces)
        .await
        .unwrap();
    person_workspace::devices::keep(&workspaces, &cert)
        .await
        .unwrap();
    person_workspace::apply(
        &workspaces,
        person_workspace::device_answers::DEVICE_ANSWERS,
        person_workspace::device_answers::DeviceAnswers::answering(&DeviceAnswer {
            device: hex::encode(cert.device_public_key),
            app: "so.tilo.files".to_owned(),
            cap: tilo_capabilities::DeviceCap::Camera,
            answer: Answer::Allow,
            lifetime: tilo_action_types::Lifetime::UntilRevoked,
        }),
    )
    .await
    .expect("the person's answer is kept");
    // No one else is let in, and someone else reads none of the person's records.
    let member = [9u8; 32];
    let added = workspaces
        .add_member(
            &own,
            &cert,
            AddMemberRequest {
                request_id: [4; 32],
                user_public_key: member,
                place: MemberPlace::Role(Role::Viewer),
                name: None,
            },
        )
        .await;
    let said = added
        .expect_err("the person's own workspace takes no one else")
        .to_string();
    assert_eq!(said, crate::workspaces::collaboration::own_takes_no_one());

    let (theirs, other) = (hex::encode(person), hex::encode(member));
    for id in [
        ("tilo.devices", person_workspace::devices::DEVICES.1),
        (
            "tilo.device-answers",
            person_workspace::device_answers::DEVICE_ANSWERS.1,
        ),
    ] {
        assert!(read_by(&workspaces, &own, id, &theirs).await, "{}", id.0);
        assert!(
            !read_by(&workspaces, &own, id, &other).await,
            "someone else reads none of the person's {}",
            id.0
        );
    }
    server.shutdown().await;
}

/// A write of the person's own records asked on a current-thread runtime, as the daemon's part of
/// the person asks for the record of their devices, is kept on the service's writes thread: that
/// part's one thread answers every shell's and app's call, and keeping a change can replay the
/// history members wrote, minutes on a device that just took a long one in.
#[tokio::test(flavor = "current_thread")]
async fn the_persons_record_is_kept_off_the_thread_that_asked() {
    let dir = tempfile::tempdir().unwrap();
    let (key, cert) = hosting_device_with(DeviceCapabilities::primary());
    let server = test_host(dir.path(), &key, &cert).await;
    let workspaces = server.workspaces().clone();
    let own = person_workspace::found_named_by_the_fixture(&workspaces)
        .await
        .unwrap();
    let asking = std::thread::current().id();
    person_workspace::devices::keep(&workspaces, &cert)
        .await
        .expect("the person's device is kept");
    let kept_on = crate::workspaces::resources::kept_on::threads();
    assert!(
        !kept_on.is_empty(),
        "the write was kept as this device's own change"
    );
    assert!(
        !kept_on.contains(&asking),
        "the person's record is kept off the thread that asked"
    );
    assert!(
        read_by(
            &workspaces,
            &own,
            ("tilo.devices", person_workspace::devices::DEVICES.1),
            &hex::encode(cert.user_public_key),
        )
        .await,
        "the record reads back once its write is answered"
    );
    server.shutdown().await;
}
