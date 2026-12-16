//! Inviting people from the invite sheet into the workspace in front: the bar offers it to the
//! person the workspace lets invite, the sheet makes a link at the part they pick, and a second
//! person's own device joins with what was handed to them.

#![cfg(target_os = "linux")]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::too_many_lines,
    reason = "test fixtures: a failed step is the assertion"
)]

use std::sync::Arc;
use std::time::{Duration, SystemTime};

use ed25519_dalek::SigningKey;
use tilo_compositor::InputEvent;
use tilo_desktop_model::WorkspaceId;
use tilo_session::Session;
use tilo_ui_base::a11y::Action as A11yAction;
use tilo_user_identity::{DeviceCapabilities, DeviceCert};
use tilo_workspace_join::Role;

use crate::common::held::{certified, this_computer_with_an_identity};
use crate::common::{HEIGHT, WIDTH};

fn settle(session: &mut Session) {
    for _ in 0..6 {
        session.step(Duration::from_millis(1)).expect("a frame");
    }
}

/// Her device, joined to the workspace the link names: its own workspace service on a store of
/// its own, and the runtime that serves it.
struct Joined {
    runtime: tokio::runtime::Runtime,
    opened: tilo_workspace_service::own_device::Opened,
    _state: tempfile::TempDir,
}

/// Who her device's copy of `workspace` has in it, by person, in the part each holds.
fn members(joined: &Joined, workspace: WorkspaceId) -> Vec<(String, Option<Role>)> {
    joined.runtime.block_on(async {
        let state = joined
            .opened
            .service
            .workspaces()
            .state(&workspace.to_string())
            .await
            .expect("her device holds the workspace");
        let list = state
            .governance()
            .member_list(SystemTime::now())
            .expect("the workspace's people are readable");
        list.members
            .into_iter()
            .map(|member| {
                (
                    member.id.person_id().unwrap_or_default().to_owned(),
                    member.role,
                )
            })
            .collect()
    })
}

/// Redeem `link` as `cert` 's device through its own workspace service, on this machine's own
/// transport, and answer with the device that holds the copy.
fn joins_with(
    link: &str,
    workspace: WorkspaceId,
    cert: &DeviceCert,
    key: &SigningKey,
) -> Result<Joined, String> {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .map_err(|error| error.to_string())?;
    let state = tempfile::tempdir().expect("her state directory");
    let opened = runtime.block_on(async {
        let endpoint = tilo_workspace_service::workspaces::fixtures::loopback_endpoint(key).await;
        let signer: Arc<dyn collab_types::signer::DeviceSigner> = Arc::new(key.clone());
        let opened = tilo_workspace_service::own_device::open_in(
            &state.path().join("device"),
            tilo_workspace_service::own_device::Device {
                cert,
                signer: &signer,
                itself: None,
            },
            tilo_workspace_service::own_device::vault_key(key),
            endpoint,
            |config| tilo_workspace_service::service::ServiceConfig {
                reaching: tilo_endpoint_reachability::Reaching::WhenNeeded,
                founding_registries: tilo_workspace_service::service::RegistriesFile::default(),
                ..config
            },
        )
        .await
        .map_err(|error| error.to_string())?;
        let joined = opened.service.workspaces().join_member(link).await?;
        if joined != workspace {
            return Err("her device joined another workspace".to_owned());
        }
        Ok(opened)
    })?;
    Ok(Joined {
        runtime,
        opened,
        _state: state,
    })
}

/// Where the bar's invite control stands, when the person may invite here: the bar draws it
/// beside the faces, and pressing it opens the invite sheet.
fn bar_control(session: &Session) -> Option<(f64, f64, f64, f64)> {
    session.shell_control("Invite someone")
}

/// A press at the centre of `rect` , through the compositor's own input.
fn press(session: &mut Session, rect: (f64, f64, f64, f64)) {
    crate::common::helpers::click_rect(session, rect, Duration::from_millis(16));
}

/// The invite sheet as the session publishes it (`desktop:invite-sheet`): what the shell draws.
#[derive(Debug, serde::Deserialize)]
struct Sheet {
    open: bool,
    may_invite: bool,
    roles: Vec<Part>,
    shown: Option<Link>,
    pending: Vec<serde_json::Value>,
    note: Option<Note>,
}

#[derive(Debug, serde::Deserialize)]
struct Part {
    label: String,
}

#[derive(Debug, serde::Deserialize)]
struct Link {
    link: String,
}

#[derive(Debug, serde::Deserialize)]
struct Note {
    text: String,
}

fn sheet(session: &Session) -> Sheet {
    let reading = session
        .read("desktop:invite-sheet")
        .expect("the session publishes the invite sheet");
    serde_json::from_value(reading).expect("the invite sheet reads as published")
}

/// The invitations the invite sheet lists for the workspace in front, once there are `count`.
fn invitations_on_the_sheet(session: &mut Session, count: usize) -> usize {
    let mut listed = 0;
    crate::common::until(session, "the sheet lists the links made", |session| {
        listed = sheet(session).pending.len();
        listed == count
    });
    listed
}

/// Press the control of the sheet the shell draws that assistive technology names `label`, as a
/// person does: a button, or one of a chooser's segments. `false` when the sheet shows none.
fn press_named(session: &mut Session, label: &str) -> bool {
    let found = session
        .a11y_windows()
        .into_iter()
        .find_map(|(place, _, tree)| {
            tree.nodes
                .iter()
                .find(|(_, node)| {
                    matches!(
                        node.role(),
                        ui::accesskit::Role::Button | ui::accesskit::Role::RadioButton
                    ) && node.label() == Some(label)
                })
                .map(|(id, _)| (place, *id))
        });
    let Some((place, node)) = found else {
        return false;
    };
    assert!(session.a11y_perform(place, node, &A11yAction::Activate));
    settle(session);
    true
}

/// Decode the pixels the session shows on its display, using the same detector as Camera. The
/// decoder returns the QR payload and version.
fn scanned(session: &mut Session, name: &str) -> Result<(Vec<u8>, usize), String> {
    settle(session);
    let shot = crate::common::shot(session, name);
    let rgba = image::RgbaImage::from_raw(shot.width, shot.height, shot.rgba)
        .ok_or("the screen did not paint")?;
    let mut prepared =
        rqrr::PreparedImage::prepare(image::DynamicImage::ImageRgba8(rgba).to_luma8());
    for grid in prepared.detect_grids() {
        let mut read = Vec::new();
        if let Ok(meta) = grid.decode_to(&mut read) {
            return Ok((read, meta.version.0));
        }
    }
    Err("a scanner finds no readable QR on the sheet's screen".into())
}

/// A session on a shell showing the workspace it made, as the shell of the device's daemon,
/// with the invite sheet up as the person who may invite there sees it: everything either
/// test does before it can make a link.
struct Hosted {
    session: crate::common::held::Hosted,
    /// This computer's person, by their key.
    person: [u8; 32],
    workspace: WorkspaceId,
}

/// [`Hosted`] — this computer holding the workspace its session made, its bar offering Invite,
/// and the sheet the person's press puts up.
fn hosted(home: &mut tilo_test_env::TestHome) -> Hosted {
    let (_root, person) = this_computer_with_an_identity(home);
    let mut session = crate::common::held::hosted(
        tilo_session::Options {
            collab: true,
            person: "Ada".to_owned(),
            ..tilo_session::Options::default()
        },
        &[tilo_compositor::OutputConfig::new(
            "HEADLESS-1",
            WIDTH,
            HEIGHT,
        )],
    );
    settle(&mut session);
    // The daemon founds the person's own workspace: Invite is offered once it is here.
    crate::common::until(&mut session, "the daemon's workspace is here", |session| {
        session
            .handle()
            .read(|tree| tree.active_workspace().is_some())
    });

    // The person the workspace lets invite finds Invite on the bar, and
    // pressing it puts the sheet up. The pointer comes up to the bar first,
    // as the person's does to press it.
    session
        .compositor()
        .input(InputEvent::PointerMotion { x: 1100.0, y: 16.0 })
        .expect("the pointer");
    let mut place = None;
    crate::common::until(&mut session, "the bar offers Invite", |session| {
        place = bar_control(session);
        place.is_some()
    });
    press(&mut session, place.expect("the bar's Invite"));
    settle(&mut session);
    assert!(
        sheet(&session).open,
        "the bar's Invite puts the invite sheet up"
    );
    crate::common::until(
        &mut session,
        "the shell draws the invite sheet",
        |session| session.shell_control("Create link").is_some(),
    );
    assert!(sheet(&session).may_invite, "the person may invite here");
    let workspace = session
        .handle()
        .read(|tree| {
            tree.active_workspace()
                .map(tilo_desktop_model::Workspace::id)
        })
        .expect("the workspace the session made");
    Hosted {
        session,
        person,
        workspace,
    }
}

/// Press the sheet's create button, and answer with the link it shows once the session has it: a
/// short link is shown when its site has kept it.
fn press_create(session: &mut Session) -> String {
    assert!(
        press_named(session, "Create link") || press_named(session, "Create another link"),
        "the sheet offers to make a link: {:?}",
        session.accessible_labels()
    );
    let mut link = String::new();
    let mut note = None;
    let made = crate::common::reached(session, |session| {
        let invite = sheet(session);
        link = invite
            .shown
            .as_ref()
            .map(|shown| shown.link.clone())
            .unwrap_or_default();
        note = invite.note.map(|note| note.text);
        !link.is_empty()
    });
    assert!(
        made,
        "the sheet shows the link it made: it says {note:?}; the shell's refusals: {:?}; the \
         session says: {:?}",
        session.shell_refusals(),
        session.accessible_labels()
    );
    link
}

#[test]
fn a_link_the_sheet_makes_admits_a_second_persons_device() {
    let _settled = tilo_ui_base::motion::testing::settled();
    tilo_secrets::keep_in_memory_for_process();
    let mut home = tilo_test_env::TestHome::new().expect("a test home");
    // The sheet hands over the link that names the invitation this computer keeps in the
    // workspace, and her device fetches it from here: no site is asked for anything.
    let community = home.config().join("community.toml");
    std::fs::write(&community, "site = ''").expect("no community site");
    home.env().set("TILO_COMMUNITY_CONFIG", &community);
    // It relays through no one: the link names the addresses of this computer's own
    // network, which her device dials directly, rather than a public relay a test cannot count on.
    home.env().set(settings_store::relay::ENV, "none");
    let Hosted {
        mut session,
        person,
        workspace,
    } = hosted(&mut home);
    let person = hex::encode(person);

    // They make a link at the part the sheet opens on: the sheet asks, the session makes it through
    // the shell, and the sheet shows the link back.
    let link = press_create(&mut session);
    let locator = tilo_workspace_join::native::InvitationLink::parse(&link)
        .unwrap_or_else(|| panic!("the link names the invitation its workspace keeps: {link:?}"));
    assert_eq!(locator.reference.workspace, workspace);
    assert_eq!(
        invitations_on_the_sheet(&mut session, 1),
        1,
        "the link is the workspace's invitation the person made"
    );

    // The link is shown as a code to scan: a scanner reads back exactly what the person hands over.
    assert_eq!(
        scanned(&mut session, "invite-sheet").map(|(read, _)| read),
        Ok(link.clone().into_bytes()),
        "the code is the link, read back out of the QR the shell draws"
    );
    // Every part the sheet offers makes a link of its own, and every link's code is that link the
    // same way.
    let mut shown = link.clone();
    for part in sheet(&session).roles {
        assert!(
            press_named(&mut session, &part.label),
            "the sheet offers the part {:?}",
            part.label
        );
        let made = press_create(&mut session);
        // The link is signed off the loop and shows once it landed.
        crate::common::until(&mut session, "the sheet shows the part's link", |session| {
            sheet(session).shown.is_some_and(|made| made.link != shown)
        });
        let made = sheet(&session).shown.map_or(made, |made| made.link);
        shown.clone_from(&made);
        assert_eq!(
            scanned(&mut session, "invite-sheet-part").map(|(read, _)| read),
            Ok(made.into_bytes()),
            "the code of a link at part {:?} is its link, read back",
            part.label
        );
    }

    // Her own device, of her own person, joins with what was handed to her.
    let her_root = SigningKey::from_bytes(&[0x81; 32]);
    let her_key = SigningKey::from_bytes(&tilo_test_env::node_key());
    let her = certified(
        &her_root,
        &her_key,
        "Her laptop",
        DeviceCapabilities::member(),
    );
    let hers = joins_with(&link, workspace, &her, &her_key)
        .expect("the link admits her device into the workspace");

    // The workspace she took in has this computer's person in it already, and her in the part the
    // link grants.
    let people = members(&hers, workspace);
    assert!(
        people.iter().any(|(who, _)| who == &person),
        "she took in the workspace's people, not only her own admission: {people:?}"
    );
    assert_eq!(
        people
            .iter()
            .find(|(who, _)| *who == hex::encode(her.user_public_key))
            .map(|(_, role)| *role),
        Some(Some(Role::Editor)),
        "in the part the sheet asked for: {people:?}"
    );

    // The session that made the link serves the workspace on the direct connection as well: her device
    // dials it there, names the workspace, and is admitted as one of its devices — the same link
    // every workspace's devices sync on.
    let (_, host_addr) = hers.runtime.block_on(async {
        let state = hers
            .opened
            .service
            .workspaces()
            .state(&workspace.to_string())
            .await
            .expect("her device holds the workspace");
        tilo_workspace_service::workspaces::standing::keeping_device_elsewhere(
            &state,
            &her_key.verifying_key().to_bytes(),
        )
        .expect("the workspace's host is named")
    });
    let her_link = hers
        .opened
        .service
        .workspaces()
        .member_link(workspace)
        .expect("her copy of the workspace serves a direct link");
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .expect("a runtime for the link");
    let endpoint = runtime
        .block_on(async {
            iroh::Endpoint::builder(iroh::endpoint::presets::Minimal)
                .relay_mode(iroh::RelayMode::Disabled)
                .secret_key(iroh::SecretKey::from_bytes(&her_key.to_bytes()))
                .bind()
                .await
        })
        .expect("her endpoint");
    let dialed = runtime.block_on(async {
        tokio::time::timeout(
            Duration::from_secs(5),
            her_link.connect(&endpoint, host_addr),
        )
        .await
    });
    assert!(
        dialed.is_err(),
        "the session keeps the workspace's direct link up, rather than refusing it or serving no \
         such link: {dialed:?}"
    );
    runtime.block_on(endpoint.close());
}

#[test]
fn a_native_invitation_scans_from_the_sheet_and_admits_over_iroh() {
    let _settled = tilo_ui_base::motion::testing::settled();
    tilo_secrets::keep_in_memory_for_process();
    let mut home = tilo_test_env::TestHome::new().expect("a test home");
    let community = home.config().join("community.toml");
    std::fs::write(&community, "site = ''").expect("no community site");
    home.env().set("TILO_COMMUNITY_CONFIG", &community);
    // Use the signed direct routes.
    home.env().set(settings_store::relay::ENV, "none");
    let Hosted {
        mut session,
        workspace,
        ..
    } = hosted(&mut home);
    let link = press_create(&mut session);
    let locator = tilo_workspace_join::native::InvitationLink::parse(&link)
        .expect("a compact native invitation");
    assert_eq!(locator.reference.workspace, workspace);
    assert_eq!(invitations_on_the_sheet(&mut session, 1), 1);
    // The code reads in either appearance the person chooses, as Settings sets it.
    let mut read = String::new();
    for mode in ["light", "dark"] {
        let arguments = serde_json::json!({ "value": mode })
            .as_object()
            .expect("an object")
            .clone();
        session
            .invoke(
                "settings/appearance",
                &settings_store::workspace::verb("mode"),
                &arguments,
            )
            .unwrap_or_else(|error| panic!("the appearance turns {mode}: {error:?}"));
        crate::common::until(&mut session, "the appearance to turn", |session| {
            session
                .read("settings/appearance")
                .and_then(|section| section.get("mode").cloned())
                == Some(serde_json::json!(mode))
        });
        let (bytes, _) = scanned(&mut session, &format!("invite-sheet-native-{mode}"))
            .expect("Camera can read the painted QR");
        assert_eq!(bytes, link.as_bytes(), "the code reads in {mode}");
        read = String::from_utf8(bytes).expect("the QR carries a link");
    }

    let root = SigningKey::from_bytes(&[0x81; 32]);
    let key = SigningKey::from_bytes(&tilo_test_env::node_key());
    let cert = certified(&root, &key, "Guest", DeviceCapabilities::member());
    let owner = joins_with(&read, workspace, &cert, &key)
        .expect("the scanned link fetches the signed invitation and joins");
    assert!(
        members(&owner, workspace)
            .contains(&(hex::encode(cert.user_public_key), Some(Role::Editor),))
    );
    assert!(
        joins_with(&read, workspace, &cert, &key).is_err(),
        "a spent link cannot be fetched again"
    );
}

/// The person's press in Settings must make the code available there,
/// without putting it in an unscoped session reading.
#[test]
fn adding_a_device_delivers_the_approved_code_to_settings() {
    use tilo_app_id::apps::SETTINGS;
    let _settled = tilo_ui_base::motion::testing::settled();
    let mut fixture = crate::common::linked::Builder::of(SETTINGS)
        .installing_beside(&["settings"])
        .start();
    let session = &mut fixture.session;
    let offers = |session: &Session, name: &str| {
        session
            .controls()
            .into_iter()
            .any(|c| c.name == name && c.pressable)
    };
    crate::common::until(session, "the Settings navigation", |s| {
        offers(s, "Devices and access")
    });
    session
        .press_action(
            "Devices and access",
            ui::window_targets::TargetAction::Activate,
            tilo_session_core::surfaces::PressBy::Caller,
        )
        .unwrap();
    crate::common::until(session, "Settings offers pairing", |s| {
        offers(s, "Add a device")
    });
    assert!(!offers(session, "Copy code"));
    crate::common::press_control(session, "Add a device");
    crate::common::until(session, "Settings offers to copy the code", |s| {
        offers(s, "Copy code")
    });
    assert!(offers(session, "Show code"));
    let unscoped = session.read("session:invite").unwrap();
    assert!(unscoped["ticket"].as_str().is_some_and(str::is_empty));
}
