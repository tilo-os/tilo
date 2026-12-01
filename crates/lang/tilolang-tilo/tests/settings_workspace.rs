//! Settings' People and access page: the workspace in front's people and their roles, the agents
//! that work there, what it grants beyond those roles, and which app opens each kind of file.

#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::panic,
    reason = "test assertions"
)]

use std::rc::Rc;

use tilolang_runtime::{Actor, Value};

use crate::fixtures::invoker::{Answered as _, Sent};
use crate::fixtures::texts;
use crate::settings_panes::{invoke, open_window, settings};

/// The person at the settings window.
fn me() -> Actor {
    Actor::from(tilolang_tilo::runtime::ids::MemberId::person("ada"))
}

/// The workspace's access as the session publishes it: the workspace in front with its people,
/// its roles and which app opens what, one grant beyond their roles, and one agent at work.
pub(crate) const ACCESS: &str = r#"{
  "known": true,
  "workspaces": [
    {
      "id": "ws-1",
      "name": "Harbour",
      "grants": [
        {
          "id": "grant-1",
          "section": "Files",
          "holder": "Ada",
          "allows": "Read and change it",
          "expiry": "until it is taken back",
          "granted_by": "Bo",
          "app": "so.tilo.files",
          "path": "/home/ada/harbour/plans",
          "workspace": "ws-1",
          "holder_kind": "person",
          "granted_by_name": "Bo",
          "granted_by_kind": "person",
          "granted_by_you": false,
          "device": false,
          "can_revoke": true
        }
      ]
    }
  ],
  "outside": [],
  "shares": [],
  "governance": {
    "workspace": "ws-1",
    "name": "Harbour",
    "you": "ada",
    "owner": "bo",
    "can_govern": true,
    "can_administer": true,
    "can_rename": true,
    "can_invite": true,
    "can_grant": true,
    "can_transfer": true,
    "subjects": [
      {"key": "member:bo", "label": "Bo"},
      {"key": "member:cy", "label": "Cy"},
      {"key": "app:so.tilo.notes", "label": "Notes"}
    ],
    "permissions": [
      {"key": "network", "label": "Reach the network"},
      {"key": "read-files", "label": "Read the workspace's files"},
      {"key": "edit-files", "label": "Change the workspace's files"},
      {"key": "drives", "label": "Let an app drive one of your devices"}
    ],
    "expiries": [
      {"key": "always", "label": "Always"},
      {"key": "until", "label": "Until"}
    ],
    "sole_member": false,
    "holders": [
      {"device": "aa11", "name": "Kitchen NAS", "reads": true, "cloud": false},
      {"device": "bb22", "name": "tilo.sh", "reads": true, "cloud": true}
    ],
    "leavable": true,
    "deletable": false,
    "custom_roles": [{"id": "planner", "name": "Planner"}],
    "roles": [
      {"id": "viewer", "name": "Viewer"},
      {"id": "commenter", "name": "Commenter"},
      {"id": "editor", "name": "Editor"},
      {"id": "moderator", "name": "Moderator"}
    ],
    "people": [
      {"person": "bo", "name": "Bo", "role": "owner", "role_name": "Owner",
       "owner": true, "administrator": false, "you": false,
       "can_change": false, "can_remove": false},
      {"person": "ada", "name": "Ada", "role": "editor", "role_name": "Editor",
       "owner": false, "administrator": false, "you": true,
       "can_change": false, "can_remove": false},
      {"person": "cy", "name": "Cy", "role": "viewer", "role_name": "Viewer",
       "owner": false, "administrator": false, "you": false,
       "can_change": true, "can_remove": true, "custom_roles": ["planner"]}
    ]
  },
  "defaults": [
    {"resource": "ext:pdf", "label": "PDF", "workspace": "Tilo Viewer", "yours": "Tilo Viewer"}
  ],
  "documents": [
    {"app": "so.tilo.notes", "document": "board",
     "rules": [{"recipient": "everyone", "access": "view"}]}
  ],
  "emoji": {
    "can_add": true,
    "emoji": [
      {"name": "party", "picture": "", "added_by": "ada", "mine": true, "can_remove": true}
    ]
  },
  "agent_answers": [
    {"agent": "a1", "person": "ada", "app": "so.tilo.mail",
     "read": "allow", "change": "ask", "outside": "deny",
     "read_explicit": true, "change_explicit": true, "outside_explicit": true,
     "read_narrowed": false, "change_narrowed": false, "outside_narrowed": false,
     "read_choices": ["allow", "ask", "deny"],
     "change_choices": ["allow", "ask", "deny"],
     "outside_choices": ["allow", "ask", "deny"]}
  ],
  "agent_exceptions": []
}"#;

/// The workspace's agents, as its record keeps them: one at work, one retired.
pub(crate) const AGENTS: &str = r#"{
  "agents": [
    {"id": "a1", "name": "Researcher", "acts_for": "ada", "state": "active",
     "created_at": 1700000000000, "spend_limit_micros": 0, "sub_at_once": 4},
    {"id": "a2", "name": "Old helper", "acts_for": "ada", "state": "retired",
     "created_at": 1600000000000, "spend_limit_micros": 0, "sub_at_once": 4}
  ]
}"#;

/// The page over [`ACCESS`] and [`AGENTS`].
fn access_page() -> (tilolang_tilo::host::Host, tilolang_runtime::ViewInstance) {
    let (host, _) = settings();
    crate::fixtures::set_reading(
        &host,
        "workspace/access",
        &serde_json::from_str(ACCESS).expect("the access reading reads"),
    );
    crate::fixtures::set_reading(
        &host,
        "workspace:tilo.workspace.agent",
        &serde_json::from_str(AGENTS).expect("the agents reading reads"),
    );
    invoke(&host, "open_pane", vec![Value::text("workspace")]);
    let view = open_window(&host);
    (host, view)
}

/// The page names everyone in the workspace with their role, the owner's role as a fact, and an
/// agent as a subject of the workspace's grants.
#[test]
fn the_workspace_page_names_its_people_their_roles_and_its_agents() {
    let (_host, view) = access_page();
    let shown = texts(&view);
    for words in [
        "People",
        "You",
        "Cy",
        "Bo",
        "Editor",
        "Viewer",
        "Owner",
        "Agents",
        "Researcher",
        "Old helper",
        "Active",
        "Retired",
    ] {
        assert!(
            shown.iter().any(|text| text.contains(words)),
            "{words} shows on the workspace page: {shown:?}"
        );
    }
    for words in ["Here: Tilo Viewer", "Yours: Tilo Viewer"] {
        assert!(
            shown.iter().any(|text| text.contains(words)),
            "a default app names the workspace's choice and the person's as two facts: {words} in {shown:?}"
        );
    }
    assert!(
        shown.iter().any(|text| text.contains("Permissions")),
        "the grants beyond roles are listed: {shown:?}"
    );
    assert!(
        shown.iter().any(|text| text == "Ada"),
        "the grant names its holder: {shown:?}"
    );
}

/// A role is changed through the workspace's own verb, as the page's menu names it, and a member
/// is removed the same way.
#[test]
fn changing_a_role_and_removing_a_member_are_the_workspaces_verbs() {
    let (host, view) = access_page();
    let sent = Sent::new();
    host.runtime().set_invoker(sent.clone());
    // The role menu names each role a member may be given; choosing one is the change.
    let editor = crate::fixtures::labelled(view.tree(), "ui.MenuItem", "Editor");
    view.fire_answering(&host, &me(), &editor, "choose")
        .expect("the role is chosen");
    let asked = sent.last_args_on("tilo.workspace", "set-role");
    for (named, value) in [
        ("person", Value::text("cy")),
        ("role", Value::text("editor")),
    ] {
        assert_eq!(
            asked
                .iter()
                .find(|(asked, _)| asked == named)
                .map(|(_, value)| value.clone()),
            Some(value),
            "the role change names {named}: {asked:?}"
        );
    }

    let remove = crate::fixtures::labelled(view.tree(), "ui.Button", "Remove Cy");
    view.press_answering(&host, &me(), &remove)
        .expect("the member is removed");
    let asked = sent.last_args_on("tilo.workspace", "remove-member");
    assert_eq!(
        asked
            .iter()
            .find(|(named, _)| named == "person")
            .map(|(_, value)| value.clone()),
        Some(Value::text("cy")),
        "the removal names the member: {asked:?}"
    );
}

/// The permission rows say what each grants and to whom, and taking one back is the workspace's
/// own verb; a kind of file's opener moves to the next app through the workspace's own verbs.
#[test]
fn permissions_and_default_apps_change_through_the_workspaces_verbs() {
    let (host, mut view) = access_page();
    let sent = Sent::new();
    host.runtime().set_invoker(sent.clone());
    let shown = texts(&view);
    for words in ["Permissions", "Given by Bo", "Files"] {
        assert!(
            shown.iter().any(|text| text.contains(words)),
            "{words} shows under Permissions: {shown:?}"
        );
    }
    let take_back = crate::fixtures::labelled(view.tree(), "ui.Button", "Take it back");
    view.press_answering(&host, &me(), &take_back)
        .expect("the grant asks first");
    view.poll_patches().expect("the question draws");
    let dialog = view
        .tree()
        .of_kind("ui.ModalDialog")
        .into_iter()
        .find(|node| node.props.get("open") == Some(&Value::Bool(true)))
        .expect("the revoke question")
        .key
        .clone();
    view.fire_answering(&host, &me(), &dialog, "act_primary")
        .expect("the grant is taken back");
    let asked = sent.last_args_on("tilo.workspace", "revoke");
    assert_eq!(
        asked
            .iter()
            .find(|(named, _)| named == "id")
            .map(|(_, value)| value.clone()),
        Some(Value::text("grant-1"))
    );

    let everyone = crate::fixtures::labelled(view.tree(), "ui.Button", "Everyone");
    view.press_answering(&host, &me(), &everyone)
        .expect("the workspace's opener moves");
    let asked = sent.last_args_on("tilo.workspace", "next-default");
    assert_eq!(
        asked
            .iter()
            .find(|(named, _)| named == "resource")
            .map(|(_, value)| value.clone()),
        Some(Value::text("ext:pdf"))
    );
    let mine = crate::fixtures::labelled(view.tree(), "ui.Button", "Mine");
    view.press_answering(&host, &me(), &mine)
        .expect("the person's opener moves");
    assert_eq!(
        sent.called(),
        (
            "tilo.workspace".to_owned(),
            "next-personal-default".to_owned()
        )
    );
}

/// The composer gives a permission through the workspace's own verb: who, what and how long it
/// offers are the session's, and the grant names the first of each until the person picks.
#[test]
fn a_permission_is_granted_from_the_composer() {
    let (host, view) = access_page();
    let sent = Sent::new();
    host.runtime().set_invoker(sent.clone());
    let shown = texts(&view);
    assert!(
        shown.iter().any(|text| text.contains("Grant a permission")),
        "the composer stands under Permissions: {shown:?}"
    );
    let grant = crate::fixtures::labelled(view.tree(), "ui.Button", "Grant");
    view.press_answering(&host, &me(), &grant)
        .expect("the permission is given");
    let asked = sent.last_args_on("tilo.workspace", "grant");
    for (named, value) in [
        ("subject", Value::text("member:bo")),
        ("permission", Value::text("network")),
    ] {
        assert_eq!(
            asked
                .iter()
                .find(|(asked, _)| asked == named)
                .map(|(_, value)| value.clone()),
            Some(value),
            "the grant names {named}: {asked:?}"
        );
    }
}

/// One of the composer's kinds is a drive: an app, a device of the person's, and the kinds of
/// action it covers, given through the workspace's own verb and not a lifetime.
#[test]
fn an_app_is_let_drive_a_device_from_the_composer() {
    let (host, mut view) = access_page();
    let sent = Sent::new();
    host.runtime().set_invoker(sent.clone());
    let dropdown = |view: &tilolang_runtime::ViewInstance, caption: &str| {
        view.tree()
            .of_kind("ui.Dropdown")
            .into_iter()
            .find(|node| node.props.get("caption") == Some(&Value::text(caption)))
            .expect("the composer's dropdown")
            .key
            .clone()
    };
    let what = dropdown(&view, "What it allows");
    view.edit(&what, &Value::text("drives"))
        .expect("the drive is chosen");
    view.poll_patches().expect("the drive's fields draw");
    let device = dropdown(&view, "The device");
    view.edit(&device, &Value::text("aa11"))
        .expect("the device is chosen");
    view.press_answering(
        &host,
        &me(),
        &crate::fixtures::labelled(view.tree(), "ui.Segment", "Everything"),
    )
    .expect("everything there is chosen");
    view.press_answering(
        &host,
        &me(),
        &crate::fixtures::labelled(view.tree(), "ui.Button", "Grant"),
    )
    .expect("the app may drive the device");
    let asked = sent.last_args_on("tilo.workspace", "set-drive");
    for (named, value) in [
        ("workspace", Value::text("ws-1")),
        ("app", Value::text("so.tilo.notes")),
        ("device", Value::text("aa11")),
        ("kinds", Value::text("all")),
        ("allowed", Value::Bool(true)),
    ] {
        assert_eq!(
            asked
                .iter()
                .find(|(asked, _)| asked == named)
                .map(|(_, value)| value.clone()),
            Some(value),
            "the drive names {named}: {asked:?}"
        );
    }
}

/// Handing the workspace over asks first, then is the workspace's own verb for the member.
#[test]
fn the_workspace_is_handed_over_after_a_question() {
    let (host, mut view) = access_page();
    let sent = Sent::new();
    host.runtime().set_invoker(sent.clone());
    let hand = crate::fixtures::labelled(view.tree(), "ui.Button", "Hand over");
    view.press_answering(&host, &me(), &hand)
        .expect("the question opens");
    view.poll_patches().expect("the question draws");
    let dialog = view
        .tree()
        .of_kind("ui.ModalDialog")
        .into_iter()
        .find(|node| node.props.get("open") == Some(&Value::Bool(true)))
        .expect("the transfer question")
        .key
        .clone();
    view.fire_answering(&host, &me(), &dialog, "act_primary")
        .expect("the workspace is handed over");
    let asked = sent.last_args_on("tilo.workspace", "transfer-ownership");
    assert_eq!(
        asked
            .iter()
            .find(|(named, _)| named == "person")
            .map(|(_, value)| value.clone()),
        Some(Value::text("cy")),
        "the hand-over names the member: {asked:?}"
    );
}

/// Review activity is the workspace's own verb, which asks the session to open its history.
#[test]
fn review_activity_is_the_workspaces_own_verb() {
    let (host, view) = access_page();
    let sent = Sent::new();
    host.runtime().set_invoker(sent.clone());
    let review = crate::fixtures::labelled(view.tree(), "ui.Button", "Review activity");
    view.press_answering(&host, &me(), &review)
        .expect("the activity is asked for");
    assert_eq!(
        sent.called(),
        ("tilo.workspace".to_owned(), "review-activity".to_owned())
    );
}

/// The workspace itself: its name is renamed through the session, leaving is the session's own,
/// and deleting is offered only where the workspace is the person's own and on no other device.
#[test]
fn the_workspace_is_renamed_left_and_deleted_through_the_session() {
    let (host, view) = access_page();
    let sent = Sent::new();
    host.runtime().set_invoker(sent.clone());
    let rename_field = view
        .tree()
        .of_kind("ui.TextInput")
        .into_iter()
        .find(|node| node.props.get("placeholder") == Some(&Value::text("Harbour")))
        .expect("the name field")
        .key
        .clone();
    view.edit(&rename_field, &Value::text("Harbour Lights"))
        .expect("the name is typed");
    view.press_answering(
        &host,
        &me(),
        &crate::fixtures::labelled(view.tree(), "ui.Button", "Rename"),
    )
    .expect("the workspace is renamed");
    let asked = sent.last_args_on("so.tilo.session", "rename");
    for (named, value) in [
        ("workspace", Value::Opt(Some(Box::new(Value::text("ws-1"))))),
        ("name", Value::text("Harbour Lights")),
    ] {
        assert_eq!(
            asked
                .iter()
                .find(|(asked, _)| asked == named)
                .map(|(_, value)| value.clone()),
            Some(value),
            "the rename names {named}: {asked:?}"
        );
    }

    view.press_answering(
        &host,
        &me(),
        &crate::fixtures::labelled(view.tree(), "ui.Button", "Leave this workspace"),
    )
    .expect("the workspace is left");
    assert_eq!(
        sent.called(),
        ("so.tilo.session".to_owned(), "leave-workspace".to_owned())
    );
    assert!(
        view.tree()
            .of_kind("ui.Button")
            .into_iter()
            .all(|node| node.props.get("label")
                != Some(&Value::text("Delete it, with everything in it"))),
        "a workspace on another device is not deleted from here"
    );

    // One that is the person's own and on no other device may be deleted, asked first.
    let mut alone: serde_json::Value = serde_json::from_str(ACCESS).expect("the reading reads");
    alone["governance"]["deletable"] = serde_json::json!(true);
    alone["governance"]["sole_member"] = serde_json::json!(true);
    crate::fixtures::set_reading(&host, "workspace/access", &alone);
    let mut view = view;
    view.poll_patches().expect("the page draws the change");
    view.press_answering(
        &host,
        &me(),
        &crate::fixtures::labelled(view.tree(), "ui.Button", "Delete it, with everything in it"),
    )
    .expect("the question opens");
    view.poll_patches().expect("the question draws");
    let dialog = view
        .tree()
        .of_kind("ui.ModalDialog")
        .into_iter()
        .find(|node| node.props.get("open") == Some(&Value::Bool(true)))
        .expect("the delete question")
        .key
        .clone();
    view.fire_answering(&host, &me(), &dialog, "act_primary")
        .expect("the workspace is deleted");
    let asked = sent.last_args_on("so.tilo.session", "delete-workspace");
    assert_eq!(
        asked
            .iter()
            .find(|(named, _)| named == "workspace")
            .map(|(_, value)| value.clone()),
        Some(Value::Opt(Some(Box::new(Value::text("ws-1")))))
    );
}

/// A role the workspace defines for itself is created, given to a person and removed through the
/// workspace's own verbs.
#[test]
fn a_role_of_the_workspaces_own_is_created_given_and_removed() {
    let (host, view) = access_page();
    let sent = Sent::new();
    host.runtime().set_invoker(sent.clone());
    let name = view
        .tree()
        .of_kind("ui.TextInput")
        .into_iter()
        .find(|node| {
            node.props.get("placeholder") == Some(&Value::text("A name for a role of your own"))
        })
        .expect("the new role's name")
        .key
        .clone();
    view.edit(&name, &Value::text("Curator"))
        .expect("the name is typed");
    view.press_answering(
        &host,
        &me(),
        &crate::fixtures::labelled(view.tree(), "ui.Button", "Create the role"),
    )
    .expect("the role is created");
    let asked = sent.last_args_on("tilo.workspace", "define-role");
    assert_eq!(
        asked
            .iter()
            .find(|(named, _)| named == "name")
            .map(|(_, value)| value.clone()),
        Some(Value::text("Curator"))
    );

    // Giving the role, from the person's row: the menu names what it does.
    let give = crate::fixtures::labelled(view.tree(), "ui.MenuItem", "Take Planner back");
    view.fire_answering(&host, &me(), &give, "choose")
        .expect("the role is taken back");
    let asked = sent.last_args_on("tilo.workspace", "set-custom-role");
    for (named, value) in [
        ("person", Value::text("cy")),
        ("role", Value::text("planner")),
        ("assigned", Value::Bool(false)),
    ] {
        assert_eq!(
            asked
                .iter()
                .find(|(asked, _)| asked == named)
                .map(|(_, value)| value.clone()),
            Some(value),
            "the role change names {named}: {asked:?}"
        );
    }

    let remove = crate::fixtures::labelled(view.tree(), "ui.Button", "Remove");
    view.press_answering(&host, &me(), &remove)
        .expect("the role is removed");
    assert_eq!(
        sent.called(),
        ("tilo.workspace".to_owned(), "remove-custom-role".to_owned())
    );
}

/// A document's rule is set through the workspace's own verb, and an agent's answers are given
/// and taken back through it.
#[test]
fn document_rules_and_agent_answers_are_the_workspaces_verbs() {
    let (host, view) = access_page();
    let sent = Sent::new();
    host.runtime().set_invoker(sent.clone());
    let shown = texts(&view);
    for words in [
        "Who may read documents",
        "so.tilo.notes: board",
        "What agents may do",
    ] {
        assert!(
            shown.iter().any(|text| text.contains(words)),
            "{words} shows on the page: {shown:?}"
        );
    }

    let may_read = crate::fixtures::labelled(view.tree(), "ui.MenuItem", "Everyone: may read it");
    view.fire_answering(&host, &me(), &may_read, "choose")
        .expect("the document's rule is set");
    let asked = sent.last_args_on("tilo.workspace", "set-document-access");
    for (named, value) in [
        ("who", Value::text("everyone")),
        ("app", Value::text("so.tilo.notes")),
        ("document", Value::text("board")),
        ("rule", Value::text("view")),
    ] {
        assert_eq!(
            asked
                .iter()
                .find(|(asked, _)| asked == named)
                .map(|(_, value)| value.clone()),
            Some(value),
            "the rule names {named}: {asked:?}"
        );
    }

    let allow = crate::fixtures::labelled(view.tree(), "ui.MenuItem", "Allow");
    view.fire_answering(&host, &me(), &allow, "choose")
        .expect("the agent's answer is given");
    let asked = sent.last_args_on("tilo.workspace", "set-agent-answer");
    for (named, value) in [
        ("agent", Value::text("a1")),
        ("person", Value::text("ada")),
        ("app", Value::text("so.tilo.mail")),
        ("answer", Value::text("allow")),
    ] {
        assert_eq!(
            asked
                .iter()
                .find(|(asked, _)| asked == named)
                .map(|(_, value)| value.clone()),
            Some(value),
            "the answer names {named}: {asked:?}"
        );
    }

    view.press_answering(
        &host,
        &me(),
        &crate::fixtures::labelled(view.tree(), "ui.Button", "Follow its admission"),
    )
    .expect("the answers are taken back");
    assert_eq!(
        sent.called(),
        (
            "tilo.workspace".to_owned(),
            "reset-agent-answers".to_owned()
        )
    );
}

/// Agents are added, paused and taken out through the workspace's own record of them, and a
/// spend limit is set through it.
#[test]
fn agents_are_added_managed_and_limited_from_the_page() {
    let (host, view) = access_page();
    let sent = Sent::new();
    host.runtime().set_invoker(sent.clone());
    let name = view
        .tree()
        .of_kind("ui.TextInput")
        .into_iter()
        .find(|node| node.props.get("placeholder") == Some(&Value::text("A name for a new agent")))
        .expect("the new agent's name")
        .key
        .clone();
    view.edit(&name, &Value::text("Reader"))
        .expect("the name is typed");
    view.press_answering(
        &host,
        &me(),
        &crate::fixtures::labelled(view.tree(), "ui.Button", "Add an agent"),
    )
    .expect("the agent is added");
    let asked = sent.last_args_on("tilo.workspace", "create-agent");
    assert_eq!(
        asked
            .iter()
            .find(|(named, _)| named == "name")
            .map(|(_, value)| value.clone()),
        Some(Value::text("Reader"))
    );

    let pause = crate::fixtures::labelled(view.tree(), "ui.MenuItem", "Pause it");
    view.fire_answering(&host, &me(), &pause, "choose")
        .expect("the agent is paused");
    assert_eq!(
        sent.called(),
        ("tilo.workspace".to_owned(), "pause-agent".to_owned())
    );
    let retire =
        crate::fixtures::labelled(view.tree(), "ui.MenuItem", "Take it out of the workspace");
    view.fire_answering(&host, &me(), &retire, "choose")
        .expect("the agent is retired");
    assert_eq!(
        sent.called(),
        ("tilo.workspace".to_owned(), "retire-agent".to_owned())
    );

    let agent = view
        .tree()
        .of_kind("ui.TextInput")
        .into_iter()
        .find(|node| {
            node.props.get("placeholder") == Some(&Value::text("The agent, as the list names it"))
        })
        .expect("the agent field")
        .key
        .clone();
    view.edit(&agent, &Value::text("a1"))
        .expect("the agent is named");
    let dollars = view
        .tree()
        .of_kind("ui.TextInput")
        .into_iter()
        .find(|node| {
            node.props.get("placeholder") == Some(&Value::text("Dollars a day; empty for none"))
        })
        .expect("the dollars field")
        .key
        .clone();
    view.edit(&dollars, &Value::text("5"))
        .expect("the limit is typed");
    view.press_answering(
        &host,
        &me(),
        &crate::fixtures::labelled(view.tree(), "ui.Button", "Set its limit"),
    )
    .expect("the limit is set");
    let asked = sent.last_args_on("tilo.workspace", "set-agent-spend-limit");
    assert_eq!(
        asked
            .iter()
            .find(|(named, _)| named == "agent")
            .map(|(_, value)| value.clone()),
        Some(Value::text("a1"))
    );
    assert_eq!(
        asked
            .iter()
            .find(|(named, _)| named == "limit_micros")
            .map(|(_, value)| value.clone()),
        Some(Value::Opt(Some(Box::new(Value::Int(5_000_000)))))
    );
}

/// An invitation is made through the invite resource's own verb, and its link comes back on the
/// invite reading: the page never carries the window into a press.
#[test]
fn an_invitation_is_made_through_the_sessions_invite() {
    let (host, view) = access_page();
    let link = "https://tilo.sh/join/abc";
    let sent = Rc::new(std::cell::RefCell::new(Vec::new()));
    host.runtime().set_foreign_invoker(Answers {
        output: serde_json::json!({ "link": link }),
        sent: Rc::clone(&sent),
    });
    view.press_answering(
        &host,
        &me(),
        &crate::fixtures::labelled(view.tree(), "ui.Button", "Make an invitation"),
    )
    .expect("the invitation is asked for");
    let asked: Vec<String> = sent
        .borrow()
        .iter()
        .map(|invocation| format!("{invocation:?}"))
        .collect();
    assert!(
        asked
            .iter()
            .any(|invocation| invocation.contains("issue-invitation")),
        "the invite resource's own verb is asked: {asked:?}"
    );
}

/// The link the last invitation made here carries is the invite reading's own field, shown on
/// the page where a person hands it over.
#[test]
fn the_invitation_link_is_shown_from_the_invites_reading() {
    let (host, _) = settings();
    crate::fixtures::set_reading(
        &host,
        "workspace/access",
        &serde_json::from_str(ACCESS).expect("the access reading reads"),
    );
    crate::fixtures::set_reading(
        &host,
        "workspace:tilo.workspace.agent",
        &serde_json::from_str(AGENTS).expect("the agents reading reads"),
    );
    crate::fixtures::set_reading(
        &host,
        "session:invite",
        &serde_json::json!({
            "workspace": "ws-1",
            "ticket": "",
            "link": "tilo://join/harbour-abc",
        }),
    );
    invoke(&host, "open_pane", vec![Value::text("workspace")]);
    let mut view = open_window(&host);
    let link = "tilo://join/harbour-abc";
    let shown = texts(&view);
    assert!(
        shown.iter().any(|text| text.contains(link)),
        "the invitation's link is shown: {shown:?}"
    );
    view.poll_patches().expect("the page draws");
    assert!(
        texts(&view).iter().any(|text| text.contains(link)),
        "the page still shows the link the invite reading carries: {:?}",
        texts(&view)
    );
}

/// What answers the page's calls: every call ends with `output`, and what was asked is kept for
/// the test to read.
struct Answers {
    output: serde_json::Value,
    sent: Rc<std::cell::RefCell<Vec<tilolang_runtime::delegate::Invocation>>>,
}

impl tilolang_runtime::delegate::Invoker for Answers {
    fn invoke(
        &self,
        invocation: &tilolang_runtime::delegate::Invocation,
    ) -> tilolang_runtime::delegate::Invoked {
        self.sent.borrow_mut().push(invocation.clone());
        tilolang_runtime::delegate::Invoked::Done(ended(self.output.clone()))
    }
}

/// The invocation record an action API answers with: a call that ended, carrying `output`.
fn ended(output: serde_json::Value) -> Value {
    use tilolang_runtime::value::{EnumValue, RecordInit};
    let mut fields = std::collections::BTreeMap::new();
    fields.insert("Invocation.id".to_owned(), Value::text("call-1"));
    fields.insert(
        "Invocation.status".to_owned(),
        Value::Enum(EnumValue {
            ty: "tilo.invocations#Status".to_owned(),
            variant: "Status.ended".to_owned(),
            fields: std::collections::BTreeMap::new(),
        }),
    );
    fields.insert(
        "Invocation.output".to_owned(),
        Value::some(Value::Json(Box::new(output))),
    );
    fields.insert("Invocation.failure".to_owned(), Value::none());
    fields.insert("Invocation.started_ms".to_owned(), Value::Int(1));
    Value::Rec(RecordInit {
        ty: "tilo.invocations#Invocation".to_owned(),
        fields,
    })
}

/// The workspace's own emoji are listed with their names, and removing one is the workspace's
/// verb; a person who may add one is offered the picture picker.
#[test]
fn the_workspaces_emoji_are_listed_and_removed() {
    let (host, view) = access_page();
    let shown = texts(&view);
    for words in ["Emoji", ":party:", "Yours", "Add a picture"] {
        assert!(
            shown.iter().any(|text| text.contains(words)),
            "{words} shows on the page: {shown:?}"
        );
    }
    let sent = Sent::new();
    host.runtime().set_invoker(sent.clone());
    view.press_answering(
        &host,
        &me(),
        &crate::fixtures::labelled(view.tree(), "ui.Button", "Remove :party:"),
    )
    .expect("the emoji is removed");
    let asked = sent.last_args_on("tilo.workspace", "remove-emoji");
    assert_eq!(
        asked
            .iter()
            .find(|(named, _)| named == "name")
            .map(|(_, value)| value.clone()),
        Some(Value::text("party"))
    );
}

/// What the sheet offered beyond the first pass is here too: a role of the workspace's own is
/// renamed, a document's rule may be no access or back to its app's, and an agent's model is
/// chosen from its row.
#[test]
fn a_role_is_renamed_a_rule_may_be_no_access_and_an_agent_gets_its_model() {
    let (host, view) = access_page();
    let sent = Sent::new();
    host.runtime().set_invoker(sent.clone());

    let typed = view
        .tree()
        .of_kind("ui.TextInput")
        .into_iter()
        .find(|node| node.props.get("placeholder") == Some(&Value::text("A new name for it")))
        .expect("the role's new name")
        .key
        .clone();
    view.edit(&typed, &Value::text("Curator"))
        .expect("the name is typed");
    view.press_answering(
        &host,
        &me(),
        &crate::fixtures::labelled(view.tree(), "ui.Button", "Rename it"),
    )
    .expect("the role is renamed");
    let asked = sent.last_args_on("tilo.workspace", "define-role");
    for (named, value) in [
        ("role", Value::text("planner")),
        ("name", Value::text("Curator")),
    ] {
        assert_eq!(
            asked
                .iter()
                .find(|(asked, _)| asked == named)
                .map(|(_, value)| value.clone()),
            Some(value),
            "the rename names {named}: {asked:?}"
        );
    }

    let no_access =
        crate::fixtures::labelled(view.tree(), "ui.MenuItem", "Everyone: may not read it");
    view.fire_answering(&host, &me(), &no_access, "choose")
        .expect("the rule is set");
    let asked = sent.last_args_on("tilo.workspace", "set-document-access");
    assert_eq!(
        asked
            .iter()
            .find(|(named, _)| named == "rule")
            .map(|(_, value)| value.clone()),
        Some(Value::text("no-access"))
    );
    let again =
        crate::fixtures::labelled(view.tree(), "ui.MenuItem", "Everyone: its app's rule again");
    view.fire_answering(&host, &me(), &again, "choose")
        .expect("the rule is taken back");

    let model = view
        .tree()
        .of_kind("ui.TextInput")
        .into_iter()
        .find(|node| node.props.get("placeholder") == Some(&Value::text("The model it plans with")))
        .expect("the model field")
        .key
        .clone();
    view.edit(&model, &Value::text("google/gemini-3-pro"))
        .expect("the model is typed");
    let agent = view
        .tree()
        .of_kind("ui.TextInput")
        .into_iter()
        .find(|node| {
            node.props.get("placeholder") == Some(&Value::text("The agent, as the list names it"))
        })
        .expect("the agent field")
        .key
        .clone();
    view.edit(&agent, &Value::text("a1"))
        .expect("the agent is named");
    view.press_answering(
        &host,
        &me(),
        &crate::fixtures::labelled(view.tree(), "ui.Button", "Set its model"),
    )
    .expect("the model is set");
    let asked = sent.last_args_on("tilo.workspace", "set-agent-model");
    assert_eq!(
        asked
            .iter()
            .find(|(named, _)| named == "model")
            .map(|(_, value)| value.clone()),
        Some(Value::Opt(Some(Box::new(Value::text(
            "google/gemini-3-pro"
        )))))
    );
}
