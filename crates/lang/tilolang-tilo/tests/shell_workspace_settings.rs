//! Workspace settings as the shell draws them over the desktop (`workspace_settings_sheet`): each
//! control asks the session for the change it names, a change that cannot be taken back with a
//! press asks first, and a name being typed is handed over before the settings move on.

use serde_json::json;
use tilolang_runtime::delegate::Invocation;
use tilolang_runtime::foreign::{LISTED, listing_of};
use tilolang_runtime::{ResourceRef, UiNode, Value, ViewInstance};
use tilolang_tilo::host::Host;

use crate::shell_staged::{Called, SHELL, ada, staged};

/// The shell staged as its scenario `scenario`, with workspace settings open over it.
fn settings(scenario: &str) -> (Host, Called, ViewInstance) {
    let (host, called) = staged(scenario);
    let sheet = settings_view(&host);
    (host, called, sheet)
}

fn settings_view(host: &Host) -> ViewInstance {
    let view = host
        .package(SHELL)
        .unwrap()
        .meta
        .views
        .iter()
        .find(|view| view.name == "workspace_settings_sheet")
        .expect("the shell draws workspace settings")
        .id
        .clone();
    host.runtime().open_view(&ada(), &view, vec![]).unwrap()
}

/// The node of `kind` whose `prop` is `text`.
fn node<'a>(tree: &'a UiNode, kind: &str, prop: &str, text: &str) -> &'a UiNode {
    tree.of_kind(kind)
        .into_iter()
        .find(|node| node.props.get(prop) == Some(&Value::text(text)))
        .unwrap_or_else(|| panic!("a {kind} whose {prop} is {text:?}"))
}

/// Whether the tree holds a node of `kind` whose `prop` is `text`.
fn holds(tree: &UiNode, kind: &str, prop: &str, text: &str) -> bool {
    tree.of_kind(kind)
        .into_iter()
        .any(|node| node.props.get(prop) == Some(&Value::text(text)))
}

/// Press the button `label` says.
fn press(sheet: &mut ViewInstance, label: &str) {
    let key = node(sheet.tree(), "ui.Button", "label", label).key.clone();
    sheet.press(&key).unwrap();
    sheet.poll_patches().unwrap();
}

/// Fire `event` of the dialog titled `title`.
fn answer(sheet: &mut ViewInstance, title: &str, event: &str) {
    let key = node(sheet.tree(), "ui.ModalDialog", "title", title)
        .key
        .clone();
    sheet.fire(&key, event).unwrap();
    sheet.poll_patches().unwrap();
}

/// What the settings asked the session for, in order: each action by its name, with its
/// arguments.
fn asked(called: &Called) -> Vec<(String, Vec<(String, Value)>)> {
    called
        .0
        .borrow()
        .iter()
        .filter_map(|call| match call {
            Invocation::Action { name, args, .. } => Some((name.replace('-', "_"), args.clone())),
            Invocation::Edit { .. } => None,
        })
        .collect()
}

/// The names of what the settings asked for, in order.
fn asked_names(called: &Called) -> Vec<String> {
    asked(called).into_iter().map(|(name, _)| name).collect()
}

/// The argument `name` of the last thing the settings asked for.
fn argument(called: &Called, name: &str) -> Value {
    let asked = asked(called);
    let (_, args) = asked.last().expect("the settings asked for something");
    args.iter().find(|(named, _)| named == name).map_or_else(
        || panic!("the ask names its {name}: {args:?}"),
        |(_, value)| value.clone(),
    )
}

/// The name field, by its placeholder.
fn name_field(sheet: &ViewInstance) -> String {
    node(
        sheet.tree(),
        "ui.TextInput",
        "placeholder",
        "Workspace name",
    )
    .key
    .clone()
}

/// A privileged Grant waits in the sheet that made the call. The pending
/// invocation owns both answers, including a refusal on another device.
#[test]
fn a_permission_question_is_answered_in_the_open_sheet() {
    let (source, _) = staged("workspace settings, permissions");
    let settings = ResourceRef::parse_id(
        "desktop:workspace-settings",
        "so.tilo.device#WorkspaceSettings",
    )
    .unwrap();
    let (permissions, _) = source.runtime().reading(&settings).unwrap();
    let listing = listing_of("tilo.invocations#Invocation");
    for (choice, answer) in [
        ("Don't allow", "decline"),
        ("Grant a permission", "approve"),
    ] {
        let (host, called) = staged("a press on the shell's own surfaces");
        crate::fixtures::reading_of(&host, &settings, permissions.clone());
        let (mut questions, _) = host.runtime().reading(&listing).unwrap();
        let request = &mut questions[LISTED][0]["asked"];
        request["pressed"] = json!(null);
        request["app"] = json!("session.services");
        request["action"] = json!("session.services#grant");
        request["name"] = json!("Grant a permission");
        request["effect"] = json!("outside");
        request["facts"] = json!([{"label":"Permission","value":"Network access"}]);
        let mut elsewhere = questions.clone();
        elsewhere[LISTED][0]["asked"]["workspace"] = json!("home");
        elsewhere[LISTED][0]["asked"]["record"]["workspace"] = json!("home");
        crate::fixtures::reading_of(&host, &listing, elsewhere);
        let mut sheet = settings_view(&host);
        press(&mut sheet, "Give");
        assert_eq!(asked_names(&called), ["grant"]);
        called.take();

        crate::fixtures::reading_of(&host, &listing, questions);
        sheet.poll_patches().unwrap();
        assert!(!holds(sheet.tree(), "ui.Button", "label", "Give"));
        assert!(holds(sheet.tree(), "ui.ModalDialog", "title", "Studio"));
        assert!(asked(&called).is_empty());
        press(&mut sheet, choice);
        assert_eq!(asked_names(&called), ["resolve"]);
        assert_eq!(argument(&called, "resolution"), Value::text(answer));

        crate::fixtures::reading_of(&host, &listing, json!({LISTED: []}));
        sheet.poll_patches().unwrap();
        assert!(holds(sheet.tree(), "ui.Button", "label", "Give"));
        assert!(!holds(sheet.tree(), "ui.Button", "label", "Don't allow"));
    }
}

tilo_test_env::scenario! {
    fn workspace_settings_ask_the_session_for_what_each_control_names;

    phase the_general_tab_shows_the_workspace_and_renames_it_with_enter;
    {
        let (_host, called, sheet) = settings("workspace settings");
        assert!(holds(sheet.tree(), "ui.ModalDialog", "title", "Studio"));
        let field = name_field(&sheet);
        assert_eq!(sheet.bound_value(&field), Some(Value::text("Studio")));
        sheet.edit(&field, &Value::text("Garden")).unwrap();
        sheet
            .fire_with(&field, "submit", Some(&Value::text("Garden")))
            .unwrap();
        assert_eq!(asked_names(&called), ["rename"]);
        assert_eq!(argument(&called, "name"), Value::text("Garden"));
    }

    phase escape_in_the_name_takes_the_typed_name_back;
    {
        let (_host, called, mut sheet) = settings("workspace settings");
        let field = name_field(&sheet);
        sheet.edit(&field, &Value::text("Garden")).unwrap();
        sheet
            .fire_with(&field, "cancel", Some(&Value::text("Garden")))
            .unwrap();
        sheet.poll_patches().unwrap();
        assert_eq!(sheet.bound_value(&field), Some(Value::text("Studio")));
        assert!(asked(&called).is_empty(), "Escape changes nothing");
    }

    phase closing_hands_over_a_typed_name_first;
    {
        let (_host, called, mut sheet) = settings("workspace settings");
        let field = name_field(&sheet);
        sheet.edit(&field, &Value::text("Garden")).unwrap();
        answer(&mut sheet, "Studio", "act_secondary");
        assert_eq!(asked_names(&called), ["rename", "close"]);
    }

    phase escape_with_nothing_typed_closes;
    {
        let (_host, called, mut sheet) = settings("workspace settings");
        answer(&mut sheet, "Studio", "dismiss");
        assert_eq!(asked_names(&called), ["close"]);
    }

    phase a_viewer_cannot_rename;
    {
        let (_host, _called, sheet) = settings("workspace settings, as a viewer");
        let field = node(sheet.tree(), "ui.TextInput", "placeholder", "Workspace name");
        assert_eq!(field.props.get("read_only"), Some(&Value::Bool(true)));
    }

    phase servers_are_removed_by_key_added_by_what_was_typed_and_taken_out_now;
    {
        let (_host, called, mut sheet) = settings("workspace settings, servers");
        let servers = sheet
            .tree()
            .of_kind("ui.Section")
            .into_iter()
            .find(|section| section.props.get("title") == Some(&Value::text("Servers")))
            .expect("the servers section");
        assert_eq!(
            servers
                .of_kind("ui.Button")
                .into_iter()
                .filter(|button| button.props.get("label") == Some(&Value::text("Delete")))
                .count(),
            1,
            "the server here is the one the workspace is kept on, and the waiting one offers \
             Delete now: only the other is removed"
        );
        assert!(
            servers.of_kind("ui.ListRow").into_iter().any(|row| {
                row.props.get("secondary")
                    == Some(&Value::text(
                        "Waiting for parting.example to hand on what it keeps",
                    ))
            }),
            "the server handing what it keeps on says so"
        );
        let remove = servers
            .of_kind("ui.Button")
            .into_iter()
            .find(|button| button.props.get("label") == Some(&Value::text("Delete")))
            .expect("the other server's Delete")
            .key
            .clone();
        sheet.press(&remove).expect("the server's Delete runs");
        assert_eq!(argument(&called, "server"), Value::text("relay.example"));
        let take_out = sheet
            .tree()
            .of_kind("ui.Button")
            .into_iter()
            .find(|button| button.props.get("label") == Some(&Value::text("Delete now")))
            .expect("the waiting server's Delete now")
            .key
            .clone();
        sheet
            .press(&take_out)
            .expect("the waiting server's Delete now runs");
        assert_eq!(argument(&called, "server"), Value::text("parting.example"));
        assert_eq!(
            argument(&called, "now"),
            Value::Opt(Some(Box::new(Value::Int(1)))),
            "Delete now takes it out without waiting"
        );
        let host = node(sheet.tree(), "ui.TextInput", "placeholder", "Server address")
            .key
            .clone();
        sheet.edit(&host, &Value::text("  keep.example ")).unwrap();
        press(&mut sheet, "Add");
        assert_eq!(
            asked_names(&called),
            ["remove_server", "remove_server", "add_server"]
        );
        assert_eq!(argument(&called, "host"), Value::text("keep.example"));
        assert_eq!(sheet.bound_value(&host), Some(Value::text("")), "the field empties");
    }

    phase picking_a_tab_asks_for_it;
    {
        // The strip reports the tab picked by where it stands, and shows the one the session
        // shows: a tab has no press of its own, so it never lights ahead of its page.
        let (_host, called, sheet) = settings("workspace settings");
        let tabs = sheet.tree().of_kind("ui.ViewTabs");
        let [tabs] = tabs.as_slice() else {
            panic!("one strip of tabs: {tabs:?}");
        };
        assert!(
            tabs.of_kind("ui.Segment")
                .iter()
                .all(|tab| !tab.events.contains_key("press") && !tab.props.contains_key("chosen")),
            "a tab says nothing of its own"
        );
        let shown = tabs.props.get("selected").cloned();
        assert!(
            matches!(&shown, Some(Value::Int(0))) || shown == Some(Value::some(Value::Int(0))),
            "the strip shows General, the tab the session shows: {shown:?}"
        );
        let key = tabs.key.clone();
        sheet.fire_with(&key, "change", Some(&Value::Int(1))).unwrap();
        assert_eq!(asked_names(&called), ["show_tab"]);
        assert_eq!(argument(&called, "tab"), Value::text("people"));
    }

    phase the_general_controls_ask_by_what_they_name;
    {
        let (_host, called, mut sheet) = settings("workspace settings");
        press(&mut sheet, "Create invite");
        press(&mut sheet, "Not shown");
        press(&mut sheet, "Move later");
        press(&mut sheet, "Leave");
        assert_eq!(
            asked_names(&called),
            ["invite", "toggle_device", "move", "delete"]
        );
        let asked = asked(&called);
        assert!(
            asked[1].1.contains(&("device".to_owned(), Value::text("bb22"))),
            "the phone's row shows the workspace on the phone: {asked:?}"
        );
        assert!(
            asked[2].1.contains(&("step".to_owned(), Value::Int(1))),
            "later is one place on: {asked:?}"
        );
    }

    phase deleting_asks_first_and_keep_changes_nothing;
    {
        let (_host, called, mut sheet) = settings("workspace settings");
        press(&mut sheet, "Delete");
        assert!(
            holds(sheet.tree(), "ui.ModalDialog", "title", "Delete Studio?"),
            "deleting asks first"
        );
        assert!(holds(sheet.tree(), "ui.Text", "value", "Studio"), "the question names it");
        answer(&mut sheet, "Delete Studio?", "act_secondary");
        assert!(asked(&called).is_empty(), "Keep changes nothing");
        assert!(holds(sheet.tree(), "ui.ModalDialog", "title", "Studio"), "the settings again");
        press(&mut sheet, "Delete");
        answer(&mut sheet, "Delete Studio?", "act_primary");
        assert_eq!(asked_names(&called), ["delete_workspace"]);
    }

    phase removing_someone_asks_first;
    {
        let (_host, called, mut sheet) = settings("workspace settings, people");
        assert_eq!(
            sheet.tree().of_kind("ui.MenuButton").len(),
            1,
            "the owner's role is a fact of her row: only Bo's offers roles"
        );
        press(&mut sheet, "Delete");
        assert!(holds(sheet.tree(), "ui.ModalDialog", "title", "Remove Bo Lindqvist?"));
        answer(&mut sheet, "Remove Bo Lindqvist?", "act_primary");
        assert_eq!(asked_names(&called), ["remove_member"]);
        assert_eq!(argument(&called, "member"), Value::text("bo"));
    }

    phase the_removal_question_leads_to_the_activity_instead;
    {
        let (_host, called, mut sheet) = settings("workspace settings, people");
        press(&mut sheet, "Delete");
        answer(&mut sheet, "Remove Bo Lindqvist?", "act_tertiary");
        assert_eq!(asked_names(&called), ["review_activity"]);
    }

    phase the_owner_hands_the_workspace_over_after_asking;
    {
        let (_host, called, mut sheet) = settings("workspace settings, people");
        press(&mut sheet, "Hand over");
        assert!(holds(sheet.tree(), "ui.ModalDialog", "title", "Hand the workspace over?"));
        let to = Value::text("Bo Lindqvist");
        assert!(
            sheet
                .tree()
                .of_kind("ui.Text")
                .into_iter()
                .any(|text| text.props.values().any(|value| value == &to)),
            "the question names who it goes to"
        );
        assert!(asked(&called).is_empty(), "nothing is asked before the person answers");
        answer(&mut sheet, "Hand the workspace over?", "dismiss");
        assert!(asked(&called).is_empty(), "keeping it changes nothing");
        press(&mut sheet, "Hand over");
        answer(&mut sheet, "Hand the workspace over?", "act_primary");
        assert_eq!(asked_names(&called), ["transfer_ownership"]);
        assert_eq!(argument(&called, "member"), Value::text("bo"));
    }

    phase a_member_who_does_not_own_it_is_offered_no_hand_over;
    {
        let (_host, _called, sheet) = settings("workspace settings, people as a member");
        assert!(
            !holds(sheet.tree(), "ui.Button", "label", "Hand over"),
            "only the owner hands the workspace over"
        );
        assert_eq!(
            sheet.tree().of_kind("ui.MenuButton").len(),
            1,
            "the People tab is drawn, Bo's row with its roles"
        );
    }

    phase an_agent_is_reviewed_and_removed_by_its_key;
    {
        let (_host, called, mut sheet) = settings("workspace settings, agents");
        press(&mut sheet, "Review access");
        press(&mut sheet, "Delete");
        assert_eq!(asked_names(&called), ["review_agent", "remove_agent"]);
        assert_eq!(argument(&called, "agent"), Value::text("analyst"));
    }

    phase a_review_answers_for_an_app_by_its_scope_and_escape_goes_back;
    {
        let (_host, called, mut sheet) = settings("workspace settings, an agent's review");
        let deny = sheet
            .tree()
            .of_kind("ui.Segment")
            .into_iter()
            .find(|segment| segment.props.get("label") == Some(&Value::text("Deny")))
            .expect("the line for changes offers Deny")
            .key
            .clone();
        let labelled = |label: &str| {
            sheet
                .tree()
                .of_kind("ui.Segment")
                .into_iter()
                .filter(|segment| segment.props.get("label") == Some(&Value::text(label)))
                .count()
        };
        assert_eq!(
            (labelled("Allow"), labelled("Ask first"), labelled("Deny")),
            (1, 2, 2),
            "an outside effect is offered only the answers it may be given"
        );
        sheet.press(&deny).unwrap();
        sheet.poll_patches().unwrap();
        assert_eq!(asked_names(&called), ["set_agent_answer"]);
        assert_eq!(argument(&called, "scope"), Value::text("app:so.tilo.notes"));
        assert_eq!(argument(&called, "kind"), Value::text("change"));
        assert_eq!(argument(&called, "answer"), Value::text("deny"));
        press(&mut sheet, "Use defaults");
        press(&mut sheet, "Use");
        assert_eq!(argument(&called, "model"), Value::text("local/haiku"));
        let limit = node(sheet.tree(), "ui.TextInput", "placeholder", "Dollars")
            .key
            .clone();
        sheet.edit(&limit, &Value::text(" 5 ")).unwrap();
        press(&mut sheet, "Set");
        assert_eq!(argument(&called, "dollars"), Value::text("5"));
        answer(&mut sheet, "Studio", "dismiss");
        assert_eq!(
            asked_names(&called),
            [
                "set_agent_answer",
                "reset_agent_app",
                "set_agent_model",
                "set_agent_spend_limit",
                "end_review"
            ],
            "Escape in a review goes back to the agents"
        );
    }

    phase granting_names_who_what_and_for_how_long;
    {
        let (_host, called, mut sheet) = settings("workspace settings, permissions");
        press(&mut sheet, "Give");
        assert_eq!(asked_names(&called), ["grant"]);
        assert_eq!(argument(&called, "subject"), Value::text("member:bo"));
        assert_eq!(argument(&called, "permission"), Value::text("network"));
    }

    phase a_permission_until_a_time_waits_for_the_day_and_time_it_ends;
    {
        let (_host, called, mut sheet) = settings("workspace settings, permissions");
        let until = node(sheet.tree(), "ui.Segment", "label", "Until a time")
            .key
            .clone();
        sheet.press(&until).unwrap();
        sheet.poll_patches().unwrap();
        assert_eq!(sheet.tree().of_kind("ui.DateField").len(), 1, "the day it ends");
        assert_eq!(sheet.tree().of_kind("ui.TimePicker").len(), 1, "and the time");
        let give = node(sheet.tree(), "ui.Button", "label", "Give").key.clone();
        assert!(
            sheet.press(&give).is_err(),
            "with no day and time picked, nothing is given"
        );
        assert!(asked(&called).is_empty());
    }

    phase revoking_asks_first;
    {
        let (_host, called, mut sheet) = settings("workspace settings, permissions");
        press(&mut sheet, "Revoke");
        assert!(holds(sheet.tree(), "ui.ModalDialog", "title", "Revoke this permission?"));
        answer(&mut sheet, "Revoke this permission?", "act_primary");
        assert_eq!(asked_names(&called), ["revoke"]);
        assert_eq!(argument(&called, "grant"), Value::text("grant-2"));
    }

    phase each_app_choice_moves_on_by_its_kind;
    {
        let (_host, called, mut sheet) = settings("workspace settings, apps");
        press(&mut sheet, "Notes");
        press(&mut sheet, "Writer");
        assert_eq!(
            asked_names(&called),
            ["next_workspace_default", "next_personal_default"]
        );
        assert_eq!(argument(&called, "resource"), Value::text("ext:md"));
    }

    phase emoji_are_added_and_removed_by_name;
    {
        let (_host, called, mut sheet) = settings("workspace settings, emoji");
        press(&mut sheet, "Add emoji");
        press(&mut sheet, "Remove :wave:");
        assert_eq!(asked_names(&called), ["add_emoji", "remove_emoji"]);
        assert_eq!(argument(&called, "name"), Value::text("wave"));
    }

    phase a_picture_that_was_not_added_is_put_away;
    {
        // The tab says why the last picture was not added; its dismiss is the session's own
        // action, so the notice goes and the tab is drawn again.
        let (_host, called, mut sheet) = settings("workspace settings, emoji");
        let banner = node(
            sheet.tree(),
            "ui.Banner",
            "title",
            "That picture was not added",
        )
        .key
        .clone();
        sheet.fire(&banner, "dismiss").unwrap();
        sheet.poll_patches().unwrap();
        assert_eq!(asked_names(&called), ["dismiss_emoji_notice"]);
    }
}
