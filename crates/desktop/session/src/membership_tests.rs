//! The workspace's own governance takes the people the settings change,
//! and refuses what it refuses, whatever this session holds; and what it has
//! of them is what the session's copy shows.

use tilo_peer_state::fixture::primary_cert;
tilo_automerge_isolate::test_worker!();

use ed25519_dalek::SigningKey;
use pollster::FutureExt as _;
use tilo_action_policy::PolicyEdit;
use tilo_action_policy::{Change, Grantee, Role, WorkspacePolicy};
use tilo_desktop_model::{Workspace, WorkspaceId};
use tilo_network_actor::DeviceIdentity;
use tilo_peer_state::owner::testing::{self, workspace::TestWorkspace};
use tilo_peer_state::workspace_membership::{SettingsChange, WorkspaceMembershipCommand};
use tilo_session_client::engine::Engine;
use tilo_session_client::membership::{Membership, project};

const WORKSPACE: &str = testing::WORKSPACE;

/// This device's engine, holding the workspaces it keeps under `state` .
fn engine_at(state: &std::path::Path, identity: DeviceIdentity) -> Engine {
    let path = state.join("tilo").join("workspaces.json");
    std::fs::create_dir_all(path.parent().expect("a state directory"))
        .expect("this device's state directory");
    let owner = tilo_peer_state::owner::open_file(&tilo_peer_state::owner::owner_file_of(&path))
        .expect("this device's workspaces");
    Engine::holding(owner, identity)
}

/// The identity of the device certified as `cert` , signing with `key` .
fn identity(cert: &tilo_user_identity::DeviceCert, key: &SigningKey) -> DeviceIdentity {
    DeviceIdentity::kept(cert.clone(), key.clone())
}

/// This device's engine, holding the workspace it hosts, and the session's own view of it with
/// the person in it as its owner. `joiner` joins the workspace too, as their own device, and
/// comes back as the person the workspace knows them by.
fn workspace_here(joiner: &str) -> (Engine, Workspace, String, tempfile::TempDir) {
    let person_root = SigningKey::from_bytes(&[9; 32]);
    let person_key = SigningKey::from_bytes(&[10; 32]);
    let cert = primary_cert(&person_root, &person_key, "This device");
    let directory = tempfile::TempDir::new().expect("a state directory");
    let identity = identity(&cert, &person_key);
    let engine = engine_at(directory.path(), identity);
    let admitting = TestWorkspace::empty_interactive(cert.clone(), person_key.clone(), WORKSPACE)
        .expect("this device hosts its workspace");
    let mut admitting = testing::enroll_into(admitting, engine.owner(), &person_key, &cert)
        .expect("this device's workspace is its own");
    // The person the settings change, as their own device of the same workspace: a person the
    // workspace has a device of is one it has.
    let her_root = SigningKey::from_bytes(&[21; 32]);
    let her_key = SigningKey::from_bytes(&[22; 32]);
    let her = primary_cert(&her_root, &her_key, joiner);
    let joining = tempfile::TempDir::new().expect("her state directory");
    let hers = tilo_peer_state::owner::open_file(&joining.path().join("owner.json"))
        .expect("her owner opens");
    admitting = testing::enroll_into(admitting, &hers, &her_key, &her)
        .expect("the workspace admits her device");
    // What her admission changed reaches this device's copy of the workspace, as it would over
    // the workspace's own peer network.
    let workspace_id = WorkspaceId::parse(WORKSPACE).expect("a workspace");
    let now = tilo_clock::wall();
    for (bytes, _) in admitting.outgoing() {
        engine
            .owner()
            .receive(
                workspace_id,
                tilo_peer_state::TransportOrigin::RetainedServerDelta(cert.device_public_key),
                postcard::from_bytes(&bytes).expect("a workspace change"),
                now,
            )
            .expect("this device takes the workspace as its host has it");
    }
    let mut workspace = Workspace::new(workspace_id, "Test");
    workspace
        .policy
        .members
        .insert(hex::encode(cert.user_public_key), Role::Owner.into());
    workspace
        .policy
        .members
        .insert(joiner.to_owned(), Role::Editor.into());
    (
        engine,
        workspace,
        hex::encode(her.user_public_key),
        directory,
    )
}

/// The role the workspace `WORKSPACE` gives `person` , as its governance here has it.
fn role_of(engine: &Engine, person: &str) -> Option<Role> {
    engine
        .people(WORKSPACE)
        .expect("the workspace's people")
        .into_iter()
        .find(|held| held.id.person_id() == Some(person) && !held.removed)
        .and_then(|held| held.role)
}

/// Two devices of one workspace: the owner's, which signs for the workspace, and this session's,
/// both holding what the workspace admitted.
struct TwoSessions {
    workspace_id: WorkspaceId,
    owner: Engine,
    owner_cert: tilo_user_identity::DeviceCert,
    session: Engine,
    session_cert: tilo_user_identity::DeviceCert,
    person: String,
    now: tilo_clock::time::SystemTime,
    _states: (tempfile::TempDir, tempfile::TempDir, tempfile::TempDir),
}

impl TwoSessions {
    /// What the owner's device published reaches this session, as the workspace's host carries it.
    fn deliver(&self) {
        let written = self
            .owner
            .owner()
            .frames(self.workspace_id)
            .into_iter()
            .map(|bytes| postcard::from_bytes(&bytes).map_err(|error| error.to_string()))
            .collect::<Result<Vec<neighbour_wire::NeighbourMsg>, String>>()
            .expect("the device's write is a frame");
        assert!(
            !written.is_empty(),
            "the owner's device published something"
        );
        for message in written {
            self.session
                .owner()
                .receive(
                    self.workspace_id,
                    tilo_peer_state::TransportOrigin::RetainedServerDelta(
                        self.owner_cert.device_public_key,
                    ),
                    message,
                    self.now,
                )
                .expect("this session takes the change");
        }
    }
}

/// The workspace's owner admits ada as their own device, and what that changed reaches both
/// devices' copies of the workspace, as the workspace's host carries it.
fn the_owner_admitted_ada() -> TwoSessions {
    let workspace_id = WorkspaceId::parse(WORKSPACE).expect("a workspace");
    let now = tilo_clock::wall();
    // The workspace's owner, whose own device signs for it.
    let a_root = SigningKey::from_bytes(&[51; 32]);
    let a_key = SigningKey::from_bytes(&[52; 32]);
    let a_cert = primary_cert(&a_root, &a_key, "The owner's laptop");
    let admitting = TestWorkspace::empty_interactive(a_cert.clone(), a_key.clone(), WORKSPACE)
        .expect("the workspace's owner hosts it");
    let a_state = tempfile::TempDir::new().expect("a state directory");
    let a_engine = engine_at(a_state.path(), identity(&a_cert, &a_key));
    let mut admitting = testing::enroll_into(admitting, a_engine.owner(), &a_key, &a_cert)
        .expect("the workspace is the owner's");
    // The person at this session joins it as their own device, and so does another member.
    let b_root = SigningKey::from_bytes(&[53; 32]);
    let b_key = SigningKey::from_bytes(&[54; 32]);
    let b_cert = primary_cert(&b_root, &b_key, "This session");
    let b_state = tempfile::TempDir::new().expect("this session's state directory");
    let b_engine = engine_at(b_state.path(), identity(&b_cert, &b_key));
    admitting = testing::enroll_into(admitting, b_engine.owner(), &b_key, &b_cert)
        .expect("the workspace admits this session");
    let her_root = SigningKey::from_bytes(&[55; 32]);
    let her_key = SigningKey::from_bytes(&[56; 32]);
    let her = primary_cert(&her_root, &her_key, "ada");
    let hers_at = tempfile::TempDir::new().expect("her state directory");
    let hers = tilo_peer_state::owner::open_file(&hers_at.path().join("owner.json"))
        .expect("her owner opens");
    admitting = testing::enroll_into(admitting, &hers, &her_key, &her)
        .expect("the workspace admits her device");
    // Each device already holds the workspace as it stood when it joined. What the host carries
    // after that is each later device's own signed admission, relayed as the workspace's sync
    // relays it: the device's change and its row together, which is what every receiver judges.
    for (engine, own) in [
        (&a_engine, a_cert.device_public_key),
        (&b_engine, b_cert.device_public_key),
    ] {
        for (device, changes) in admitting.admissions() {
            if device == own {
                continue;
            }
            engine
                .owner()
                .receive(
                    workspace_id,
                    tilo_peer_state::TransportOrigin::RetainedServerDelta(a_cert.device_public_key),
                    neighbour_wire::NeighbourMsg::SyncResp {
                        changes,
                        workspace: WORKSPACE.to_owned(),
                    },
                    now,
                )
                .expect("a device takes the workspace as its host has it");
        }
    }
    TwoSessions {
        workspace_id,
        owner: a_engine,
        owner_cert: a_cert,
        session: b_engine,
        session_cert: b_cert,
        person: hex::encode(her.user_public_key),
        now,
        _states: (a_state, b_state, hers_at),
    }
}

/// What this session holds of a workspace two devices share after the owner
/// raised ada from their own device: the people the workspace has here,
/// the owner, this session's person, and ada, as the owner's change left her.
fn the_owner_raised_ada() -> (WorkspaceId, WorkspacePolicy, String, String, String) {
    let sessions = the_owner_admitted_ada();
    assert_eq!(
        role_of(&sessions.session, &sessions.person),
        Some(Role::Editor),
        "the workspace has her as an editor"
    );

    // The owner gives her moderation from their own device, and what they wrote reaches this
    // session.
    Membership::of(&sessions.owner, sessions.workspace_id)
        .commit(&Change::SetRole {
            person: sessions.person.clone(),
            role: Role::Moderator,
        })
        .block_on()
        .expect("the workspace takes the change");
    sessions.deliver();
    assert_eq!(
        role_of(&sessions.session, &sessions.person),
        Some(Role::Moderator),
        "this session's workspace has her as a moderator"
    );
    let policy = sessions
        .session
        .policy(WORKSPACE)
        .expect("the workspace's people");
    (
        sessions.workspace_id,
        policy,
        hex::encode(sessions.owner_cert.user_public_key),
        hex::encode(sessions.session_cert.user_public_key),
        sessions.person,
    )
}

/// What the owner lets an app reach, on their own device, is the workspace's: it reaches another
/// member's session, so that member's device starts the app without asking its person again.
#[test]
fn what_one_member_lets_an_app_reach_reaches_every_members_session() {
    use tilo_permissions::caps::Access;
    use tilo_permissions::caps::CapOverride;
    use tilo_permissions::caps::Scope;
    let sessions = the_owner_admitted_ada();
    let owner = hex::encode(sessions.owner_cert.user_public_key);
    let mut workspace = Workspace::new(sessions.workspace_id, "Test");
    workspace.policy.owner = Some(owner.clone());
    let network = CapOverride::grant(
        Grantee::person(owner.clone()),
        Scope::NetHost("*".into()),
        Access::Read,
    )
    .through("so.tilo.mail");
    let edit = tilo_permissions::caps::sandbox::grant_as_at(
        &workspace.policy,
        &mut workspace.sandbox,
        &owner,
        network,
        tilo_clock::unix_now(),
    )
    .expect("the owner may let an app reach the network");
    // A member who may not grant in the workspace lets no app reach anything for everyone: the
    // workspace refuses it, here and on every device.
    let member = hex::encode(sessions.session_cert.user_public_key);
    let theirs = CapOverride::grant(
        Grantee::person(member.clone()),
        Scope::NetHost("*".into()),
        Access::Read,
    )
    .through("so.tilo.mail")
    .granted_by(tilo_member_types::MemberId::person(member));
    assert!(
        Membership::of(&sessions.session, sessions.workspace_id)
            .write(&[WorkspaceMembershipCommand::Settings(
                SettingsChange::GrantSandbox { capability: theirs },
            )])
            .block_on()
            .is_err(),
        "the workspace refuses a member's network grant for its apps"
    );
    let membership = Membership::of(&sessions.owner, sessions.workspace_id);
    membership
        .write(&membership.changes(&workspace, &edit))
        .block_on()
        .expect("the workspace takes it");
    sessions.deliver();

    // This member's shell takes it from the workspace: a capability that lasts only while this
    // session does stays, one the workspace took back goes.
    let listed = sessions
        .session
        .owner()
        .with_current(sessions.workspace_id, |view| {
            view.peer().governance().member_sandbox()
        })
        .expect("this session holds the workspace");
    let mut shown = Workspace::new(sessions.workspace_id, "Test");
    let session_only = CapOverride::grant(
        Grantee::person(owner.clone()),
        Scope::NetHost("example.test".into()),
        Access::Read,
    )
    .through("so.tilo.notes")
    .lasting(tilo_action_types::Lifetime::Session);
    let taken_back = CapOverride::grant(
        Grantee::person(owner),
        Scope::NetHost("old.example.test".into()),
        Access::Read,
    )
    .through("so.tilo.notes");
    shown.sandbox = vec![session_only.clone(), taken_back];
    assert!(super::project_sandbox(&mut shown, listed));
    assert!(
        shown
            .sandbox
            .iter()
            .any(|cap| cap.names_app("so.tilo.mail") && matches!(cap.scope, Scope::NetHost(_))),
        "this member's shell lets Mail reach the network"
    );
    assert!(shown.sandbox.contains(&session_only));
    assert_eq!(
        shown.sandbox.len(),
        2,
        "what the workspace took back is gone"
    );
}

/// A role one member's device sets reaches another member's session: what this session has of the
/// workspace's people — the roster the People tab shows — has her with it, though the device
/// that set it is not here.
#[test]
fn a_role_another_member_sets_reaches_this_shells_people() {
    let (workspace_id, policy, owner, session, person) = the_owner_raised_ada();
    // What this session had of the workspace's people before the change is the owner's and this
    // person's; after it, what the workspace has.
    let mut workspace = Workspace::new(workspace_id, "Test");
    workspace.policy.owner = Some(owner.clone());
    workspace
        .policy
        .members
        .insert(session.clone(), Role::Editor.into());
    assert!(
        project(&mut workspace, &policy),
        "the people the workspace has are projected on to this session"
    );
    assert_eq!(
        workspace.policy.role_of(&person),
        Some(Role::Moderator),
        "the People tab shows her with the role the owner set"
    );
    assert_eq!(
        workspace.policy.role_of(&session),
        Some(Role::Editor),
        "and this person as the workspace has her"
    );
    assert!(
        !workspace.policy.members.contains_key(&owner),
        "the owner is the workspace's owner, not one more of its members"
    );
    assert!(
        !project(&mut workspace, &policy),
        "a session already showing them is not written again"
    );
}

/// A person named in the workspace's settings is given another role,
/// removed, and named again: each is a change the workspace's own
/// admission makes, so it reaches every member, not only this session.
#[test]
fn the_workspace_takes_the_people_its_settings_change() {
    let (engine, mut workspace, person, _state) = workspace_here("ada");
    let membership = Membership::of(&engine, workspace.id());
    assert_eq!(
        role_of(&engine, &person),
        Some(Role::Editor),
        "the workspace has her as an editor"
    );

    // The person gives her moderation.
    workspace
        .policy
        .members
        .insert(person.clone(), Role::Moderator.into());
    let set = membership.changes(
        &workspace,
        &PolicyEdit {
            members: vec![person.clone()],
            ..PolicyEdit::default()
        },
    );
    assert_eq!(
        set,
        vec![WorkspaceMembershipCommand::Member {
            change: Change::SetRole {
                person: person.clone(),
                role: Role::Moderator
            }
        }],
        "a person the workspace has has their role set"
    );
    membership
        .write(&set)
        .block_on()
        .expect("the workspace takes the change");
    assert_eq!(
        role_of(&engine, &person),
        Some(Role::Moderator),
        "the workspace has made her a moderator"
    );

    workspace.policy.members.remove(&person);
    let removed = membership.changes(
        &workspace,
        &PolicyEdit {
            members: vec![person.clone()],
            ..PolicyEdit::default()
        },
    );
    assert_eq!(
        removed,
        vec![WorkspaceMembershipCommand::Member {
            change: Change::RemoveMember {
                person: person.clone()
            }
        }],
        "a person the settings drop is removed"
    );
    membership
        .write(&removed)
        .block_on()
        .expect("the workspace takes the removal");
    assert_eq!(
        role_of(&engine, &person),
        None,
        "the workspace has her no more"
    );

    // And the settings name her again, as a person the workspace does not have: that takes her
    // back in.
    workspace
        .policy
        .members
        .insert(person.clone(), Role::Editor.into());
    let added = membership.changes(
        &workspace,
        &PolicyEdit {
            members: vec![person.clone()],
            ..PolicyEdit::default()
        },
    );
    assert_eq!(
        added,
        vec![WorkspaceMembershipCommand::Member {
            change: Change::AddMember {
                person: person.clone(),
                role: Role::Editor
            }
        }],
        "a person the workspace does not have is added"
    );
    membership
        .write(&added)
        .block_on()
        .expect("the workspace takes her back");
    assert_eq!(
        role_of(&engine, &person),
        Some(Role::Editor),
        "the workspace has her again"
    );
}

/// A change the workspace's admission refuses leaves its people as they were, whatever this
/// session's copy of them says.
#[test]
fn a_change_the_workspace_refuses_leaves_its_people_as_they_were() {
    let (engine, workspace, _, _state) = workspace_here("ada");
    let membership = Membership::of(&engine, workspace.id());
    // A person this session's copy names and the workspace never took in: a role for her is
    // refused, because there is no membership of hers to give a role.
    let stranger = hex::encode(SigningKey::from_bytes(&[31; 32]).verifying_key().to_bytes());
    assert!(
        membership
            .commit(&Change::SetRole {
                person: stranger.clone(),
                role: Role::Editor,
            })
            .block_on()
            .is_err(),
        "the workspace refuses a role for someone it does not have"
    );
    assert_eq!(
        role_of(&engine, &stranger),
        None,
        "the workspace never had her"
    );
    let owner = workspace
        .policy
        .members
        .iter()
        .find(|(_, role)| role.role() == Role::Owner)
        .map(|(person, _)| person.clone())
        .expect("the workspace's owner");
    let before = role_of(&engine, &owner);
    assert!(
        membership
            .commit(&Change::RemoveMember {
                person: owner.clone(),
            })
            .block_on()
            .is_err(),
        "the workspace refuses to remove its owner"
    );
    assert_eq!(
        role_of(&engine, &owner),
        before,
        "the workspace's owner stays its owner"
    );
    assert!(
        before.is_some(),
        "the workspace had its owner to begin with"
    );
}

/// The session this computer keeps under `state` , acting as `person` , on the device's daemon,
/// which holds this computer's workspace — the workspace's owner — with ada admitted into it.
struct ListedSession {
    session: Option<Served>,
    /// The state the daemon keeps the workspace under, which lives as long as the session.
    _state: tempfile::TempDir,
    _identity: tempfile::TempDir,
    _home: tilo_test_env::TestHome,
    workspace_id: WorkspaceId,
    person: String,
    ada: String,
}

fn a_listed_session() -> ListedSession {
    listed_session()
}

/// A session of this computer on the device's daemon, whose person has ada in the workspace as
/// an editor, as her device's admission into it put her there.
fn listed_session() -> ListedSession {
    let mut home = tilo_test_env::TestHome::new().expect("a home for this computer");
    let (identity, cert, key) = provisioned_identity(&mut home);
    let person = hex::encode(cert.user_public_key);
    let state = tempfile::tempdir().expect("a state directory");
    // The daemon keeps this device's workspaces under the state home, so the workspace is held
    // there once its daemon starts.
    home.env().set("XDG_STATE_HOME", state.path());
    let (workspace_id, ada) = a_workspace_on_the_shell(state.path(), &cert, &key);
    let mut session = session_serving(state.path());
    session
        .step(std::time::Duration::from_millis(1))
        .expect("a frame");
    ListedSession {
        session: Some(session),
        _state: state,
        _identity: identity,
        _home: home,
        workspace_id,
        person,
        ada,
    }
}

impl ListedSession {
    /// The session this session runs.
    fn session(&mut self) -> &mut Served {
        self.session.as_mut().expect("the session runs")
    }

    /// The session's sheet as the session holds it.
    fn settings(&mut self) -> tilo_device_surfaces::workspace_settings::WorkspaceSettings {
        self.session()
            .workspace_settings()
            .expect("the session hosts workspace settings")
            .settings()
    }

    /// Run one frame of the session's session.
    fn frames(&mut self) {
        self.session()
            .step(std::time::Duration::from_millis(1))
            .expect("a frame");
    }

    /// Step the session until `done` says so, or the time a test may hang ran out: what the
    /// workspace answers a change lands on a pass after the one that asked.
    fn frames_until(&mut self, mut done: impl FnMut(&mut Self) -> bool) {
        let deadline = tilo_test_env::hang_deadline();
        while !done(self) && std::time::Instant::now() < deadline {
            self.frames();
        }
    }
}

/// Workspace settings on the workspace in front, open on its People tab, as the person at this
/// session opens them.
fn settings_sheet(session: &mut ListedSession) {
    session
        .session()
        .invoke(
            tilo_session_core::desktop::verbs::CHROME_RESOURCE,
            "workspace-settings",
            &serde_json::Map::new(),
        )
        .expect("settings opens on the workspace in front");
    session.frames();
    ask(
        session,
        &tilo_device_surfaces::workspace_settings::WorkspaceSettingsEffect::ShowTab {
            tab: "people".to_owned(),
        },
    );
}

/// Ask the settings for `effect`, as the shell's view does when the person presses its control.
fn ask(
    session: &mut ListedSession,
    effect: &tilo_device_surfaces::workspace_settings::WorkspaceSettingsEffect,
) {
    use tilo_resource::Effect as _;
    session
        .session()
        .invoke(
            crate::workspace_settings::WORKSPACE_SETTINGS,
            effect.id(),
            &effect.arguments(),
        )
        .unwrap_or_else(|error| panic!("the settings take {}: {error:?}", effect.id()));
    session.frames();
}

/// The role the sheet shows for `who` .
fn shown_role(session: &mut ListedSession, who: &str) -> Option<String> {
    let who = who.to_owned();
    session
        .settings()
        .people
        .people
        .into_iter()
        .find(|listed| listed.key == who)
        .and_then(|listed| listed.role_key)
}

/// The People tab shows the workspace's people as its governance has them, and the role the
/// person gives there is the workspace's own change: what its governance has is what every copy
/// of the workspace reads.
#[test]
fn a_role_the_people_tab_sets_is_the_workspaces_own() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let mut session = a_listed_session();
    settings_sheet(&mut session);
    let ada = session.ada.clone();
    session.frames_until(|session| shown_role(session, &ada).is_some());
    assert_eq!(
        shown_role(&mut session, &ada).as_deref(),
        Some("editor"),
        "the People tab shows her as the workspace has her"
    );
    ask(
        &mut session,
        &tilo_device_surfaces::workspace_settings::WorkspaceSettingsEffect::SetRole {
            member: ada.clone(),
            role: "commenter".to_owned(),
        },
    );
    session.frames_until(|session| shown_role(session, &ada).as_deref() == Some("commenter"));
    assert_eq!(
        shown_role(&mut session, &ada).as_deref(),
        Some("commenter"),
        "the sheet's row says what the workspace now has her as"
    );
    // The sheet shows the change before the daemon's reading of the workspace reaches the view,
    // which is where its people are read: wait for it there.
    let workspace_id = session.workspace_id;
    let deadline = tilo_test_env::hang_deadline();
    let held = loop {
        let held = held_role(&session.session().people(workspace_id), &ada);
        if held == Some(Role::Commenter) || std::time::Instant::now() >= deadline {
            break held;
        }
        session.frames();
    };
    assert_eq!(
        held,
        Some(Role::Commenter),
        "the workspace's own people have the role the person set here"
    );
}

/// A role change the workspace refuses says why in the sheet, and leaves the person with the
/// role they had.
#[test]
fn a_refused_role_change_says_why_and_keeps_the_role() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let mut session = a_listed_session();
    settings_sheet(&mut session);
    let ada = session.ada.clone();
    session.frames_until(|session| shown_role(session, &ada).is_some());
    ask(
        &mut session,
        &tilo_device_surfaces::workspace_settings::WorkspaceSettingsEffect::SetRole {
            member: ada,
            role: "owner".to_owned(),
        },
    );
    session.frames_until(|session| session.settings().notice.is_some());
    let notice = session
        .settings()
        .notice
        .expect("the sheet says the workspace refused it");
    assert_eq!(notice.title, "The workspace refused that change");
    assert!(
        notice.detail.as_deref().is_some_and(|detail| {
            detail.contains("ownership is handed over by the workspace's owner")
        }),
        "the sheet says why: {:?}",
        notice.detail
    );
    let ada = session.ada.clone();
    let workspace_id = session.workspace_id;
    assert_eq!(
        held_role(&session.session().people(workspace_id), &ada),
        Some(Role::Editor),
        "she keeps the role she had"
    );
    let mut listed = None;
    session.frames_until(|session| {
        listed = session.session().handle().read(|tree| {
            tree.workspaces
                .first()
                .and_then(|ws| ws.policy.role_of(&ada))
        });
        listed == Some(Role::Editor)
    });
    assert_eq!(
        listed,
        Some(Role::Editor),
        "and the workspace never had her as anything else"
    );
}

/// A grant change the workspace has none of is refused, saying so, and the workspace keeps what
/// it has: nothing the sheet still shows changes it.
#[test]
fn a_refused_grant_change_says_why_and_keeps_the_grant() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let mut session = a_listed_session();
    // The workspace grants an app the camera, as one of its devices wrote.
    let mut tree = session.session().handle().read(Clone::clone);
    tilo_permissions::caps::sandbox::grant(
        &mut tree
            .active_workspace_mut()
            .expect("a workspace in front")
            .sandbox,
        tilo_permissions::caps::CapOverride::grant(
            tilo_action_policy::Grantee::person("ada"),
            tilo_permissions::caps::Scope::Device(tilo_permissions::caps::DeviceCap::Camera),
            tilo_permissions::caps::Access::Read,
        )
        .through("so.tilo.notes")
        .lasting(tilo_action_types::Lifetime::Session),
    );
    session.session().handle().replace_tree(tree);
    settings_sheet(&mut session);
    ask(
        &mut session,
        &tilo_device_surfaces::workspace_settings::WorkspaceSettingsEffect::ShowTab {
            tab: "permissions".to_owned(),
        },
    );
    session.frames_until(|session| {
        session
            .settings()
            .permissions
            .sections
            .iter()
            .any(|section| !section.permissions.is_empty())
    });
    let granted = session
        .settings()
        .permissions
        .sections
        .into_iter()
        .flat_map(|section| section.permissions)
        .next()
        .expect("the sheet lists the permission the workspace gives");
    // Another of the workspace's devices takes the grant back, so what this sheet has is out of
    // date.
    let mut tree = session.session().handle().read(Clone::clone);
    tilo_session_core::desktop::workspace_settings::apply_revoke(
        tree.active_workspace_mut().expect("a workspace in front"),
        &session.person.clone(),
        &granted.key,
    )
    .expect("another device takes the grant back");
    session.session().handle().replace_tree(tree);
    // The person asks the workspace to take the grant back, as the sheet's own revoke does. The
    // workspace refuses: the grant the sheet still shows was another device's, and is gone.
    let view = session
        .session()
        .shared
        .view
        .clone()
        .expect("the session reads the workspace the daemon holds");
    let reason = tilo_session_client::membership::Membership::of(&*view, session.workspace_id)
        .commit(&Change::Revoke(tilo_action_policy::GrantId::new(
            granted.key.clone(),
        )))
        .block_on()
        .expect_err("the workspace refuses to take back a grant it does not have");
    assert!(
        reason.contains("no grant"),
        "the workspace says why: {reason}"
    );
    assert!(
        session.session().handle().read(|tree| {
            tree.workspaces
                .first()
                .is_some_and(|workspace| workspace.sandbox.iter().all(|cap| cap.id != granted.key))
        }),
        "the workspace keeps the grant as the other device left it"
    );
}

/// A person the workspace took in is on this session's copy of it, in the part the workspace
/// gives them, when the session comes back: the People tab shows the workspace's people, not
/// only those this session put there.
#[test]
fn the_people_another_device_admits_are_on_this_shells_people() {
    let mut home = tilo_test_env::TestHome::new().expect("a home for this computer");
    let (_identity, cert, key) = provisioned_identity(&mut home);
    let state = tempfile::tempdir().expect("a state directory");
    // The daemon keeps this device's workspaces under the state home, so the workspace is held
    // there once its daemon starts.
    home.env().set("XDG_STATE_HOME", state.path());
    // The workspace took ada in here, as another device of it did before this session opened.
    let (_workspace_id, person) = a_workspace_on_the_shell(state.path(), &cert, &key);
    // A session of the same device shows the workspace's people.
    let mut session = session_serving(state.path());
    let deadline = tilo_test_env::hang_deadline();
    let role = loop {
        let role = session.handle().read(|tree| {
            tree.workspaces
                .first()
                .and_then(|ws| ws.policy.role_of(&person))
        });
        if role == Some(Role::Editor) || std::time::Instant::now() >= deadline {
            break role;
        }
        session
            .step(std::time::Duration::from_millis(1))
            .expect("a frame");
    };
    assert_eq!(
        role,
        Some(Role::Editor),
        "the session's workspace has the person the workspace took in"
    );
    // The sheet shows her in the People tab.
    session
        .invoke(
            tilo_session_core::desktop::verbs::CHROME_RESOURCE,
            "workspace-settings",
            &serde_json::Map::new(),
        )
        .expect("settings opens on the workspace in front");
    session
        .step(std::time::Duration::from_millis(1))
        .expect("a frame");
    let row = session
        .workspace_settings()
        .expect("the session hosts workspace settings")
        .settings()
        .people
        .people
        .into_iter()
        .find(|listed| listed.key == person)
        .expect("the People tab lists her");
    assert_eq!(
        row.role_key.as_deref(),
        Some("editor"),
        "the People tab says which part the workspace gives her"
    );
}

/// This computer provisioned as one of its person's devices: where the session reads the device
/// it signs with, and the fleet that admits it.
pub(crate) fn provisioned_identity(
    home: &mut tilo_test_env::TestHome,
) -> (
    tempfile::TempDir,
    tilo_user_identity::DeviceCert,
    SigningKey,
) {
    let root = tempfile::tempdir().expect("a root for this computer's device");
    let paths = tilo_device_identity::IdentityPaths::under(root.path());
    home.env()
        .set("TILO_IDENTITY_ROOT", root.path())
        .set(tilo_identity::provisioning::FILE_SECRETS_ENV, "1");
    // The account's own store below the identity directory, where every reader looks.
    tilo_identity::sources::test_trust::install();
    // Provisioned as the device's daemon provisions: with the device key taken, and let go of
    // once this test holds it, for the daemon this test starts takes it itself. The person's
    // root is the one the fixtures which admit a member sign for, so a workspace founded here
    // takes a fixture's invitation as its own.
    let taken = tilo_identity::provisioning::device_key_taken_as_daemon(&paths)
        .expect("this device's key is taken");
    let words = tilo_user_identity::recovery_words::encode(&[1; 32])
        .expect("the person's root encodes as a recovery key");
    tilo_identity::provisioning::restore_from_recovery_words(
        &tilo_identity::store::account_identity_dir(&home.config().join("tilo").join("identity")),
        &paths,
        &words,
        None,
        tilo_identity::provisioning::IdentityStorage::Files,
    )
    .expect("this computer is provisioned as a device");
    let key = taken.key().clone();
    drop(taken);
    let cert = tilo_device_identity::persist::read_owner_cert(&paths)
        .expect("this computer's certificate")
        .expect("the owner's certificate");
    (root, cert, key)
}

/// A directory for the session's app wire that only this user reaches: it refuses to serve one
/// anybody else could open.
#[cfg(target_os = "linux")]
fn private_directory() -> tempfile::TempDir {
    use std::os::unix::fs::PermissionsExt as _;
    let root = tempfile::tempdir().expect("a directory to serve the actions in");
    std::fs::set_permissions(root.path(), std::fs::Permissions::from_mode(0o700))
        .expect("the actions directory is this user's");
    root
}

/// The device's daemon over a profile of the test's own, and the session this computer runs in
/// this process as its shell on the link the daemon made: where its person changes a workspace's
/// people, and what its device writes.
#[cfg(target_os = "linux")]
struct Served {
    /// Stopped first: its link closing is what ends the providers it served there.
    session: crate::Session,
    _daemon: tilo_runtime::daemon::Running,
    /// The profile the daemon serves, its sockets inside it.
    _profile: tempfile::TempDir,
    /// The directory the session's app wire listens in, which lives as long as it does.
    _app_wire: tempfile::TempDir,
}

#[cfg(target_os = "linux")]
impl std::ops::Deref for Served {
    type Target = crate::Session;

    fn deref(&self) -> &Self::Target {
        &self.session
    }
}

#[cfg(target_os = "linux")]
impl std::ops::DerefMut for Served {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.session
    }
}

#[cfg(target_os = "linux")]
impl Served {
    /// The device's one dispatch over the session's link: where a call goes, and where it is
    /// followed, as the person the link was made for or the caller the session names.
    fn dispatch(&self) -> runtime_collab::ShellDispatch {
        let link = self
            .session
            .shared
            .daemon
            .link()
            .expect("the session runs on the daemon's link");
        let _entered = tilo_rt::app().handle().enter();
        link.dispatch()
    }

    /// The workspace's people as the device's daemon holds them: the workspace's own governance,
    /// which every change the session makes is written to.
    fn people(&self, workspace_id: WorkspaceId) -> Vec<tilo_peer_state::Member> {
        let view = self
            .session
            .shared
            .view
            .as_ref()
            .expect("the session reads the workspaces its daemon holds");
        view.people(&workspace_id.to_string())
            .expect("the workspace's people")
    }
}

/// The session this computer runs, keeping `state` and serving its own actions on the device's
/// daemon, its app wire on a socket in a private directory: where its person changes a
/// workspace's people.
#[cfg(target_os = "linux")]
fn session_serving(state: &std::path::Path) -> Served {
    use std::os::unix::fs::PermissionsExt as _;

    let app_wire = private_directory();
    let profile = tempfile::tempdir().expect("a profile for the daemon");
    std::fs::set_permissions(profile.path(), std::fs::Permissions::from_mode(0o700))
        .expect("the profile is this user's");
    let (daemon, mut session) = crate::shell_session::start_in_process(
        profile.path(),
        crate::Options {
            presentation: ui::headless::fixture_runner_inputs,
            collab: false,
            state: Some(state.to_path_buf()),
            app_socket: crate::AppSocket::At(app_wire.path().join("collab.sock")),
            ..crate::Options::default()
        },
        &[tilo_compositor::OutputConfig::new("HEADLESS-1", 1280, 800)],
        std::time::Duration::from_secs(60),
    )
    .expect("the daemon starts and the session runs as its shell");
    session
        .step(std::time::Duration::from_millis(1))
        .expect("a frame");
    Served {
        session,
        _daemon: daemon,
        _profile: profile,
        _app_wire: app_wire,
    }
}

/// The person's own workspace and the person "ada" it has as an editor, as this computer's
/// device holds them: founded and admitted on its own workspace service before its daemon
/// starts, which keeps and serves both from then on, and as the shell shows them.
#[cfg(target_os = "linux")]
fn a_workspace_on_the_shell(
    state: &std::path::Path,
    cert: &tilo_user_identity::DeviceCert,
    key: &SigningKey,
) -> (WorkspaceId, String) {
    let (workspace, ada) = founded_person_workspace(state, cert, key);
    let mut session = session_serving(state);
    let deadline = tilo_test_env::hang_deadline();
    while !session
        .held_workspaces()
        .iter()
        .any(|held| held == &workspace.to_string())
        && std::time::Instant::now() < deadline
    {
        session
            .step(std::time::Duration::from_millis(1))
            .expect("a frame");
    }
    assert!(
        session
            .held_workspaces()
            .iter()
            .any(|held| held == &workspace.to_string()),
        "the session's daemon holds the person's own workspace"
    );
    let shown = session
        .handle()
        .read(|tree| tree.workspaces.first().map(Workspace::id))
        .expect("the person's own workspace on the session");
    assert_eq!(
        shown, workspace,
        "the shell shows the person's own workspace"
    );
    drop(session);
    (workspace, ada)
}

/// The person's own workspace founded on this computer, as the device that made their root
/// founds it: placed on the device's own workspace service, which its daemon serves, and
/// installed in the owner store the session's membership is read against. `ada`, a person the
/// workspace admits as an editor, is the second answer: her device joined it here.
#[cfg(target_os = "linux")]
fn founded_person_workspace(
    state: &std::path::Path,
    cert: &tilo_user_identity::DeviceCert,
    key: &SigningKey,
) -> (WorkspaceId, String) {
    let workspace_id = crate::identity::persons_workspace(&hex::encode(cert.user_public_key))
        .expect("the person's own workspace id");
    let owner = tilo_peer_state::owner::open_file(&tilo_peer_state::owner::owner_file_of(
        &state.join("tilo").join("workspaces.json"),
    ))
    .expect("this device's workspaces");
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .expect("a runtime for this device's own workspace service");
    let ada = runtime.block_on(async {
        let endpoint = iroh::Endpoint::builder(iroh::endpoint::presets::Minimal)
            .relay_mode(iroh::RelayMode::Disabled)
            .secret_key(iroh::SecretKey::from_bytes(&key.to_bytes()))
            .bind()
            .await
            .expect("this device's endpoint");
        let signer: std::sync::Arc<dyn collab_types::signer::DeviceSigner> =
            std::sync::Arc::new(key.clone());
        let tilo_workspace_service::own_device::Opened { service, keys: _ } =
            tilo_workspace_service::own_device::open_in(
                &state.join("tilo").join("device").join("own"),
                tilo_workspace_service::own_device::Device {
                    cert,
                    signer: &signer,
                    itself: None,
                },
                tilo_workspace_service::own_device::vault_key(key),
                endpoint.clone(),
                std::sync::Arc::new(tilo_workspace_keys::NoSealChecks),
                |config| tilo_workspace_service::service::ServiceConfig {
                    reaching: tilo_endpoint_reachability::Reaching::WhenNeeded,
                    founding_registries: tilo_workspace_service::service::RegistriesFile::default(),
                    ..config
                },
            )
            .await
            .expect("this device's own workspace service opens");
        let invitation = service
            .place_own_workspace(&workspace_id.to_string(), "Home", cert)
            .await
            .expect("this device's service places the workspace");
        let enrollment = tilo_peer_state::owner::enroll::prepare_and_complete(
            tilo_peer_state::join_transport::WorkspaceJoinClient::local(
                service.join_service(),
                cert.device_public_key,
            ),
            tilo_identity::identity_store::DeviceIdentity::kept(cert.clone(), key.clone()),
            workspace_id,
            None,
            invitation,
            owner.clone(),
        )
        .await
        .expect("this device's service admits it");
        owner
            .install(&enrollment, std::time::SystemTime::now())
            .expect("the founding installs here");
        let (_her_key, her) = tilo_workspace_service::workspaces::fixtures::admit_device(
            service.workspaces(),
            &workspace_id.to_string(),
            cert,
            1,
        )
        .await;
        let ada = hex::encode(her.user_public_key);
        drop(service);
        endpoint.close().await;
        ada
    });
    (workspace_id, ada)
}

/// This session's device changes `change` in the workspace's people on the device's daemon, as
/// the settings sheet's own effect does, and the workspace answers as taken.
#[cfg(target_os = "linux")]
#[track_caller]
fn change_governance(session: &Served, workspace_id: WorkspaceId, change: &Change) {
    let workspace = workspace_id.to_string();
    let (person, action, arguments) = member_change(change);
    let request = tilo_actions::remote::InvokeRequest {
        asks: false,
        invocation: tilo_actions::InvocationId::new(),
        on_behalf_of: None,
        target: tilo_actions::remote::RemoteActionTarget {
            provider: tilo_actions::remote::WORKSPACE_GOVERNANCE_PROVIDER.to_owned(),
            address: tilo_actions::ActionAddress::new(
                tilo_actions::remote::workspace_member(&workspace, &person),
                action,
            ),
        },
        argument: tilo_actions::remote::InvokeArgument::Json(
            arguments
                .as_object()
                .expect("a change names its fields")
                .clone(),
        ),
        context: None,
        confirmation: None,
        revision: None,
        wait_ms: None,
        appearance: None,
        signed: None,
    };
    let dispatch = session.dispatch();
    let answered = tilo_rt::app().block_on(dispatch.settled(Some(workspace), request));
    if let Err(reason) = answered {
        panic!("this device's person may change the workspace's people: {reason}");
    }
}

/// The person `change` moves, the action the workspace publishes it under, and its arguments:
/// a member's part, or their removal from the workspace.
#[cfg(target_os = "linux")]
#[track_caller]
fn member_change(change: &Change) -> (String, &'static str, serde_json::Value) {
    match change {
        Change::SetRole { person, role } => (
            person.clone(),
            tilo_actions::remote::WORKSPACE_MEMBER_PLACED,
            serde_json::json!({ "role": role }),
        ),
        Change::RemoveMember { person } => (
            person.clone(),
            tilo_actions::remote::WORKSPACE_MEMBER_REMOVED,
            serde_json::json!({}),
        ),
        other => panic!("the settings sheet changes a member's part or removes them: {other:?}"),
    }
}

/// [`change_governance`] one of the people changes the settings sheet makes.
#[cfg(target_os = "linux")]
#[track_caller]
fn change_people(session: &Served, workspace_id: WorkspaceId, change: &Change) {
    change_governance(session, workspace_id, change);
}

/// Run frames until the session shows `person` in `expected` 's part of the workspace.
#[cfg(target_os = "linux")]
#[track_caller]
fn the_shell_shows(session: &mut crate::Session, person: &str, expected: Option<Role>) {
    let deadline = tilo_test_env::hang_deadline();
    loop {
        let shown = session.handle().read(|tree| {
            tree.workspaces
                .first()
                .and_then(|ws| ws.policy.role_of(person))
        });
        if shown == expected {
            return;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "the session never showed the change: {shown:?}"
        );
        session
            .step(std::time::Duration::from_millis(1))
            .expect("a frame");
    }
}

/// The part the workspace holds `person` in, among `people`: the person's own acts at their
/// device are the workspace's, so what its governance has is what every copy of it has.
fn held_role(people: &[tilo_peer_state::Member], person: &str) -> Option<Role> {
    people
        .iter()
        .find(|held| held.id.person_id() == Some(person) && !held.removed)
        .and_then(|held| held.role)
}

/// A person's own device changes a workspace's people through the session this computer runs:
/// the role they give and the member they remove are the workspace's own change, signed with
/// this device's key, so the workspace the device's daemon holds has them, and the session
/// shows what the workspace now has.
#[cfg(target_os = "linux")]
#[test]
fn a_person_changes_a_workspaces_people_through_the_session_this_computer_runs() {
    let mut home = tilo_test_env::TestHome::new().expect("a home for this computer");
    let (_identity, cert, key) = provisioned_identity(&mut home);
    let state = tempfile::tempdir().expect("a state directory");
    // The daemon keeps this device's workspaces under the state home, so the workspace is held
    // there once its daemon starts.
    home.env().set("XDG_STATE_HOME", state.path());
    let (workspace_id, her_person) = a_workspace_on_the_shell(state.path(), &cert, &key);
    // The role the person gives her, and then the member they remove: each through this
    // session's device, as the person's own settings sheet asks it.
    for change in [
        Change::SetRole {
            person: her_person.clone(),
            role: Role::Moderator,
        },
        Change::RemoveMember {
            person: her_person.clone(),
        },
    ] {
        let expected = match &change {
            Change::SetRole { .. } => Some(Role::Moderator),
            _ => None,
        };
        let mut session = session_serving(state.path());
        // The session's daemon holds this computer's key, and every other program reads the
        // device from it: what the session reads as the device is the one this computer's
        // daemon took.
        assert_eq!(
            crate::sync::device_identity()
                .expect("this computer is a device")
                .device_cert,
            cert,
            "the session reads this computer's own device"
        );
        change_people(&session, workspace_id, &change);
        // What the session shows is the workspace the device's daemon holds: the role is hers, or
        // she is gone from it.
        the_shell_shows(&mut session, &her_person, expected);
        assert_eq!(
            held_role(&session.people(workspace_id), &her_person),
            expected,
            "the workspace's own people have her as the session shows her"
        );
    }
}

/// Whether the device's daemon refuses an agent's re-role of `person` in `workspace_id`: the
/// person's session handed the agent its work, and a workspace's people change at its person's
/// device only. The daemon takes the shell's calls for its own person, and what names an agent
/// is turned away on the link it came on; a workspace nobody may change also answers a caller it
/// does not know as it answers one it forbids.
#[cfg(target_os = "linux")]
#[track_caller]
fn an_agent_is_refused_a_role(
    session: &Served,
    cert: &tilo_user_identity::DeviceCert,
    workspace_id: WorkspaceId,
    person: &str,
) -> bool {
    use tilo_actions::remote::ActionProvider as _;

    let workspace = workspace_id.to_string();
    let agent =
        tilo_actions::remote::Caller::authenticated(cert.user_public_key, cert.device_public_key)
            .in_workspace(workspace.clone())
            .in_new_execution()
            .delegated_to("scribe");
    let answer = session
        .dispatch()
        .invoke(
            &agent,
            tilo_actions::remote::InvokeRequest {
                asks: false,
                invocation: tilo_actions::InvocationId::new(),
                on_behalf_of: None,
                target: tilo_actions::remote::RemoteActionTarget {
                    provider: tilo_actions::remote::WORKSPACE_GOVERNANCE_PROVIDER.into(),
                    address: tilo_actions::ActionAddress::new(
                        tilo_actions::remote::workspace_member(&workspace, person),
                        tilo_actions::remote::WORKSPACE_MEMBER_PLACED,
                    ),
                },
                argument: tilo_actions::remote::InvokeArgument::Json(
                    serde_json::json!({ "role": "moderator" })
                        .as_object()
                        .expect("an object")
                        .clone(),
                ),
                context: None,
                confirmation: None,
                revision: None,
                wait_ms: None,
                appearance: None,
                signed: None,
            },
        )
        .wait_timeout(tilo_test_env::hang_bound())
        .ok()
        .flatten()
        .expect("the device answers");
    matches!(
        answer,
        Err(tilo_actions::remote::ActionCallError::NotPermitted
            | tilo_actions::remote::ActionCallError::UnknownAction
            | tilo_actions::remote::ActionCallError::Unavailable { .. }
            | tilo_actions::remote::ActionCallError::Refused { .. })
    )
}

/// An agent the person's device handed its session to cannot change a workspace's people: that
/// is the person's own act at their device.
#[cfg(target_os = "linux")]
#[test]
fn an_agent_cannot_change_a_workspaces_people() {
    let mut home = tilo_test_env::TestHome::new().expect("a home for this computer");
    let (_identity, cert, key) = provisioned_identity(&mut home);
    let state = tempfile::tempdir().expect("a state directory");
    // The daemon keeps this device's workspaces under the state home, so the workspace is held
    // there once its daemon starts.
    home.env().set("XDG_STATE_HOME", state.path());
    let (workspace_id, _ada) = a_workspace_on_the_shell(state.path(), &cert, &key);
    let stranger = SigningKey::from_bytes(&[0x73; 32])
        .verifying_key()
        .to_bytes();
    let session = session_serving(state.path());
    assert!(
        an_agent_is_refused_a_role(&session, &cert, workspace_id, &hex::encode(stranger)),
        "an agent is refused the workspace's people"
    );
    // And nobody was added to the workspace it asked for: the people the daemon holds, which
    // the session shows, are still those it had.
    assert!(
        session
            .people(workspace_id)
            .iter()
            .all(|held| held.id.person_id() != Some(hex::encode(stranger).as_str())),
        "the agent's change is not the workspace's"
    );
}
