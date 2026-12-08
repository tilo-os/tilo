//! The plan an "on another computer" preparation makes: its choices made or
//! left open, the values the review shows, and the computers already planned.

use super::*;
use crate::hosting::testing::TestHost;
use install_profile_model::plan::Token;

fn token() -> Token {
    Token {
        nonce: "00112233445566778899aabbccddeeff".to_owned(),
        expires_at_ns: 1_700_000_000_000_000_000,
    }
}

fn id() -> String {
    "a".repeat(32)
}

fn server() -> machine::Choices {
    machine::Choices {
        os: Some(machine::Os::TiloServer),
        ..machine::Choices::default()
    }
}

#[test]
fn the_other_computer_chooses_its_os_and_defaults_to_tilo_os() {
    let mut journey = Journey::new();
    journey.destination = Some(Destination::Another);
    assert_eq!(journey.plan.os(), machine::Os::TiloOs);
    journey.next().unwrap();
    assert_eq!(journey.page, Page::Target);

    journey.page = Page::Destination;
    journey.choose("server", true).unwrap();
    assert_eq!(journey.plan.os, Some(machine::Os::TiloServer));
}

#[test]
fn the_server_is_a_destination_and_an_os_plan_never_asks_for_workspaces() {
    let mut journey = Journey::new();
    journey.destination = Some(Destination::Another);
    journey.choose("os", true).unwrap();
    assert!(journey.plan.open().is_empty(), "{:?}", journey.plan.open());
    // Hosting is a server's own choice; an OS plan answers it by installing.
    let plan = journey
        .plan
        .install("spare-laptop")
        .plan(&id(), token())
        .unwrap();
    assert!(
        !plan.open_choices().contains(&"hosting"),
        "{:?}",
        plan.open_choices()
    );
    assert_eq!(plan.destination, "tilo-os");
}

#[test]
fn a_plan_makes_the_choices_set_and_leaves_the_rest_open() {
    let choices = machine::Choices {
        os: Some(machine::Os::TiloOs),
        disk: None,
        updates: None,
        name_open: true,
        ..machine::Choices::default()
    };
    let plan = choices
        .install("spare-laptop")
        .plan(&id(), token())
        .unwrap();
    assert_eq!(plan.destination, "tilo-os");
    assert_eq!(plan.disk.kind, "");
    assert_eq!(plan.updates, "");
    assert_eq!(plan.unlock, "tpm");
    assert_eq!(
        plan.open_choices(),
        vec!["name", "disk", "updates"],
        "the choices the window left open are the document's"
    );
    assert!(!plan.complete());
}

#[test]
fn a_server_answers_workspaces_and_no_purpose_question_is_asked() {
    let plan = server().install("cupboard").plan(&id(), token()).unwrap();
    assert_eq!(plan.destination, "tilo-server");
    assert!(plan.hosting.is_empty());
    let held = machine::Choices {
        hosting: Some(machine::Hosting::Open),
        ..server()
    };
    let plan = held.install("cupboard").plan(&id(), token()).unwrap();
    assert!(plan.open_choices().contains(&"hosting"));
}

#[test]
fn the_delivery_choice_is_the_persons_and_does_not_continue() {
    let mut journey = Journey::new();
    journey.destination = Some(Destination::Another);
    journey.plan.os = Some(machine::Os::TiloServer);
    journey.page = Page::Method;
    journey.choose("netboot", true).unwrap();
    assert_eq!(journey.plan.delivery, machine::Delivery::Netboot);
    assert_eq!(journey.page, Page::Method, "a choice here does not advance");
    journey.next().unwrap();
    assert_eq!(journey.page, Page::Machine);
    journey.page = Page::Machine;
    journey.choose("network-open", true).unwrap();
    assert!(journey.plan.network.is_none());
    journey.next().unwrap();
    assert_eq!(journey.page, Page::Review);
}

#[test]
fn the_plan_screens_paint_at_desktop_and_narrow_widths() {
    for (scenario, ids) in [
        ("installer-plan-os", &["installer.plan.os"][..]),
        ("installer-disk", &["installer.plan.disk"][..]),
        ("installer-method", &["installer.plan.delivery"][..]),
        (
            "installer-machine",
            &[
                "installer.plan.network",
                "installer.plan.unlock",
                "installer.plan.updates",
                "installer.plan.hosting",
                "installer.device-name",
            ][..],
        ),
        (
            "installer-plan-review",
            &[
                "installer.review.plan-disk",
                "installer.review.plan-delivery",
            ][..],
        ),
        ("installer-plan-ready", &[][..]),
        ("installer-plan-waiting", &[][..]),
    ] {
        for (viewport, tag) in [((1180, 2200), "desktop"), ((420, 2600), "narrow")] {
            let mut app = TestHost::capture_at(Some(scenario), viewport);
            app.harness()
                .set_theme(Theme::dark().with_reduce_motion(true));
            harness::paint_app(&mut app, scenario, ids, viewport, tag);
            app.harness().close_components();
        }
    }
}

tilo_test_env::scenario! {
    fn the_review_names_what_the_plan_decides_and_what_the_computer_answers;

    phase the_plan_row_shows_the_value_it_takes;
    {
        let mut app =
            TestHost::capture_at(Some("installer-plan-review"), (1180, 820));
        app.settle();
        app.with_widget::<InstallerPreview, _>(|preview| {
            let plan = &preview.journey.plan;
            assert_eq!(plan.os, Some(machine::Os::TiloServer));
            assert_eq!(plan.disk, None);
            assert_eq!(plan.hosting, Some(machine::Hosting::HoldsNone));
            assert_eq!(plan.open(), vec!["name", "disk"]);
            for id in [
                "installer.review.plan-os",
                "installer.review.plan-disk",
                "installer.review.plan-delivery",
            ] {
                assert!(
                    harness::control(preview, id).is_some(),
                    "the review shows {id}"
                );
            }
            assert!(
                harness::control(preview, "installer.review.plan-hosting").is_some(),
                "a server's review shows what it holds"
            );
            let name = harness::control(preview, "installer.review.plan-name")
                .expect("the review shows the computer's name row")
                .accessibility()
                .expect("the name row is readable");
            assert_eq!(
                (name.name.as_deref(), name.description.as_deref()),
                (
                    Some(t("installer-preview-device-name-label").as_str()),
                    Some(t("installer-preview-name-open-title").as_str())
                ),
                "the name row says what it is and what it takes: {name:?}"
            );
            let model = harness::control(preview, "installer.review.target")
                .expect("the review shows the model row")
                .accessibility()
                .expect("the model row is readable");
            assert_eq!(
                (model.name.as_deref(), model.description.as_deref()),
                (
                    Some(t("installer-preview-target-model-label").as_str()),
                    Some(t("installer-preview-target-review-nameless").as_str())
                ),
                "the model row says what it is and that its hardware is checked when it installs: {model:?}"
            );
        })
        .unwrap();
    }

    phase a_made_plan_names_the_code_and_how_it_travels;
    {
        let mut app =
            TestHost::capture_at(Some("installer-plan-ready"), (1180, 820));
        app.settle();
        app.with_widget::<InstallerPreview, _>(|preview| {
            let created = preview.machine.created.as_ref().unwrap();
            assert_eq!(created.plan.plan, "0123456789abcdef0123456789abcdef");
            assert!(created.token_file.display().to_string().contains("install-plans"));
            assert!(created.commands.medium.contains("tilo-server-installer"));
            for id in ["installer.plan.token", "installer.plan.command"] {
                assert!(
                    harness::control(preview, id).is_some(),
                    "the ready page shows {id}"
                );
            }
        })
        .unwrap();
    }

    phase waiting_computers_show_what_they_still_ask;
    {
        let mut app =
            TestHost::capture_at(Some("installer-plan-waiting"), (1180, 820));
        app.settle();
        app.with_widget::<InstallerPreview, _>(|preview| {
            assert_eq!(preview.machine.waiting.len(), 2);
            assert!(
                harness::control(preview, "installer.waiting.0.disk-answer").is_some(),
                "a waiting computer's disk choice is answered from its reported drives"
            );
            assert!(
                harness::control(preview, "installer.waiting.1.network").is_some(),
                "a question the plan left open is shown"
            );
        })
        .unwrap();
    }
}

/// A computer waiting is shown with the commands that install it from its plan's token, kept in
/// this account's identity directory; with no such directory, the list says so rather than show
/// commands naming a token file relative to wherever they are run.
#[test]
fn waiting_computers_name_no_token_this_account_cannot_keep() {
    let call = waiting_cupboard();
    let mut env = tilo_test_env::ScopedEnv::new();
    env.set("HOME", "").remove("XDG_CONFIG_HOME");

    let listed = machine::listed(&call, install_plan::INSTALLER_URL).unwrap();

    assert!(
        listed.is_err(),
        "{:?}",
        listed.map(|waiting| waiting[0].commands.medium.clone())
    );
}

/// The session answering that the cupboard waits, as it does once it was planned.
fn waiting_cupboard() -> ui::InvocationCall {
    let plan = server().install("cupboard").plan(&id(), token()).unwrap();
    let waiting = install_profile_model::plan::WaitingPlan {
        plan,
        drives: Vec::new(),
        asks: Vec::new(),
    };
    ui::InvocationCall::ready(ui::tilo_actions::InvocationUpdate::Succeeded {
        invocation: tilo_actions::InvocationId::new(),
        output: tilo_actions::ActionOutput {
            value: Some(serde_json::json!([waiting])),
            resources: Vec::new(),
        },
    })
}

/// A computer planned with `tilo machine add` is shown with the token that command kept, in the
/// directory this account keeps it in, so the command shown installs it as it reads.
#[test]
fn a_waiting_computer_names_the_token_its_plan_kept() {
    let config = tempfile::tempdir().unwrap();
    let mut env = tilo_test_env::ScopedEnv::new();
    env.set("XDG_CONFIG_HOME", config.path());
    let identity = tilo_identity::store::identity_dir_from_env().unwrap();
    let kept = install_plan::store_token(&identity, &id(), "ticket", None).unwrap();

    let listed = machine::listed(&waiting_cupboard(), install_plan::INSTALLER_URL)
        .unwrap()
        .unwrap();

    let medium = &listed[0].commands.medium;
    assert!(
        medium.ends_with(&format!("the token in {}", kept.display())),
        "{medium}"
    );
}
