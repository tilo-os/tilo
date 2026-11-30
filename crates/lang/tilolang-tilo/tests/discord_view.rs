//! What the Discord app's window shows: the empty state that brings a server in, the page of a
//! server it bridges with the facts and the people, the calls and emoji problems it reports, and
//! the setup sheet's steps. The words are the view's own, read as any window's tree.

use crate::fixtures::{self, Replica, Workspace};
use tilolang_runtime::value::ResourceRef;
use tilolang_runtime::{Actor, InvokeOutcome, Value};

const DISCORD: &str = include_str!("../../../../apps/tl/discord/app.tl");
const DISCORD_IDS: &str = include_str!("../../../../apps/tl/discord/app.ids");
const APP: &str = "so.tilo.discord";

fn person(name: &str) -> Actor {
    Actor::from(tilolang_tilo::runtime::ids::MemberId::person(name))
}

/// The bridge's program, which alone reports what Discord says: [`invoke`] calls as it the way
/// the host admits that program.
fn bridge() -> Actor {
    Actor::App(tilolang_runtime::ids::AppId::new(APP))
}

/// Invoke `action` as `who`. The bridge calls as the host admits its program: Ada, who set
/// Discord up and so holds its connection, acting through the app from the program the daemon
/// launched for her, with that launch's attestation verified.
fn invoke(
    runtime: &tilolang_runtime::Runtime,
    who: &Actor,
    action: (&str, Vec<Value>),
) -> Result<InvokeOutcome, tilolang_runtime::RuntimeError> {
    if *who == bridge() {
        let launched = tilolang_runtime::Through {
            app: APP,
            holds_connection: true,
        };
        return runtime.invoke_admitted_through(&person("ada"), Some(launched), action, None);
    }
    runtime.invoke_action(who, action)
}

fn digest(text: &str) -> String {
    tilolang::sha256_hex(text.as_bytes())
}

fn read(host: &tilolang_tilo::host::Host, at: &ResourceRef, name: &str) -> Value {
    let package = host.package(APP).expect("the Discord package");
    let declared = package
        .meta
        .types
        .iter()
        .find(|t| t.id == at.ty)
        .expect("the type");
    let field = declared
        .fields
        .iter()
        .find(|f| f.name == name)
        .unwrap_or_else(|| panic!("the type declares {name}"));
    host.runtime().read(at, &field.id).expect("the field")
}

fn run(
    replica: &Replica,
    who: &Actor,
    name: &str,
    args: Vec<Value>,
) -> Result<InvokeOutcome, String> {
    let meta = replica.host.package(APP).expect("the package").meta;
    invoke(
        replica.host.runtime(),
        who,
        (fixtures::action_id(&meta, name).as_str(), args),
    )
    .map_err(|error| format!("{error:?}"))
}

fn done(replica: &Replica, who: &Actor, name: &str, args: Vec<Value>) -> Value {
    match run(replica, who, name, args) {
        Ok(InvokeOutcome::Done(value)) => value,
        other => panic!("{name}: {other:?}"),
    }
}

/// The words the app's window shows: every text any node of it carries.
fn shown(replica: &Replica) -> Vec<String> {
    let view = replica.view(APP);
    fixtures::nodes(view.tree())
        .into_iter()
        .flat_map(|node| node.props.values())
        .filter_map(|value| match value {
            Value::Text(text) => Some(text.clone()),
            _ => None,
        })
        .collect()
}

fn says(words: &[String], what: &str) {
    assert!(
        words.iter().any(|word| word.contains(what)),
        "the window says `{what}`: {words:?}"
    );
}

/// A workspace with Ada its owner and Bo an editor, and the app's root started.
fn workspace() -> (Replica, ResourceRef) {
    let (ada, _) = Replica::new("ada", Workspace::new(), &[(DISCORD, DISCORD_IDS)]);
    // The workspace's people are staged through its own add-member action, as a device that
    // joined them did: the app reads them from the members' resource.
    crate::fixtures::stage_members(
        &ada.host,
        vec![
            tilolang_runtime::members::Member::person("ada", tilo_actions::policy::Role::Owner),
            tilolang_runtime::members::Member::person("bo", tilo_actions::policy::Role::Editor),
        ],
        None,
    );
    let _ = ada.view(APP);
    let root = ada.host.root_of(APP).expect("the app's own root");
    ada.commit();
    (ada, root)
}

/// The app's first account, once the setup started one.
fn started(replica: &Replica, root: &ResourceRef) -> ResourceRef {
    done(
        replica,
        &person("ada"),
        "begin_setup",
        vec![Value::resource(root)],
    );
    replica.commit();
    match read(&replica.host, root, "accounts") {
        Value::List(items) => match items.first() {
            Some(Value::Ref(reference)) => (*reference.target).clone(),
            other => panic!("an account is a resource: {other:?}"),
        },
        other => panic!("the accounts are a list: {other:?}"),
    }
}

/// A server connected to this workspace, bridged both ways.
fn connected() -> (Replica, ResourceRef) {
    let (ada, root) = workspace();
    let account = started(&ada, &root);
    done(
        &ada,
        &person("ada"),
        "connect",
        vec![
            Value::resource(&account),
            Value::text("123"),
            Value::text("Server"),
            Value::text(""),
            Value::Bool(false),
            Value::Bool(false),
        ],
    );
    ada.commit();
    // Adopted: the server is bridged both ways, not still being brought in.
    done(
        &ada,
        &bridge(),
        "finish_import",
        vec![Value::resource(&account), Value::List(Vec::new())],
    );
    ada.commit();
    (ada, account)
}

#[test]
fn an_empty_app_asks_for_a_server_and_offers_to_connect_one() {
    let (ada, _) = workspace();
    let words = shown(&ada);
    says(&words, "Bring a Discord server into this workspace");
    says(&words, "Its channels become conversations here");
    says(&words, "Connect Discord");
}

#[test]
fn a_bridged_server_shows_its_name_its_facts_and_the_people_who_linked() {
    let (ada, account) = connected();
    let words = shown(&ada);
    says(&words, "Server");
    says(&words, "Bridged");
    says(&words, "What people say on either side shows on both.");
    says(&words, "0 channels");
    says(&words, "0 linked accounts");
    says(&words, "People");
    // The server is bridged: the page offers to link the person's own Discord account.
    says(&words, "Link your Discord account");
    says(&words, "The server");

    // The bridge offers an account, and Bo takes it: their link shows under their own row, and
    // Ada, who linked nothing, is still offered to link hers.
    let proof = digest("bo-on-discord");
    done(
        &ada,
        &bridge(),
        "offer_link",
        vec![
            Value::resource(&account),
            Value::text(digest(&proof).as_str()),
            Value::text("1000"),
            Value::text("bo_discord"),
            Value::text("Bo on Discord"),
        ],
    );
    ada.commit();
    done(
        &ada,
        &person("bo"),
        "complete_link",
        vec![Value::resource(&account), Value::text(&proof)],
    );
    ada.commit();
    let words = shown(&ada);
    says(&words, "1 linked account");
    says(&words, "Bo on Discord");
    says(&words, "Linked");
    // Ada's own link, once she takes one, says so and offers Unlink.
    let proof = digest("ada-on-discord");
    done(
        &ada,
        &bridge(),
        "offer_link",
        vec![
            Value::resource(&account),
            Value::text(digest(&proof).as_str()),
            Value::text("2000"),
            Value::text("ada_discord"),
            Value::text("Ada on Discord"),
        ],
    );
    ada.commit();
    done(
        &ada,
        &person("ada"),
        "complete_link",
        vec![Value::resource(&account), Value::text(&proof)],
    );
    ada.commit();
    let words = shown(&ada);
    says(&words, "You: Ada on Discord");
    says(&words, "What you say on Discord shows as you.");
    says(&words, "Unlink your Discord account");
}

#[test]
fn the_calls_and_emoji_problems_the_bridge_reports_show_under_their_sections() {
    let (ada, account) = connected();
    done(
        &ada,
        &bridge(),
        "report_voice",
        vec![
            Value::resource(&account),
            Value::text("Discord did not give the bot a voice server."),
        ],
    );
    done(
        &ada,
        &bridge(),
        "settle_emoji",
        vec![
            Value::resource(&account),
            Value::text("party"),
            Value::text(""),
            Value::text("Discord takes pictures of at most 256 KB."),
        ],
    );
    ada.commit();
    let words = shown(&ada);
    says(&words, "Calls");
    says(&words, "Discord did not give the bot a voice server.");
    says(&words, "Emoji");
    says(&words, "Discord takes pictures of at most 256 KB.");
}

#[test]
fn the_setup_sheet_asks_for_the_bot_token_and_shows_the_press_the_bridge_answers() {
    let (ada, _) = workspace();
    let words = shown(&ada);
    says(&words, "Connect Discord");
    let root = ada.host.root_of(APP).expect("the root");
    done(
        &ada,
        &person("ada"),
        "begin_setup",
        vec![Value::resource(&root)],
    );
    ada.commit();
    let words = shown(&ada);
    says(&words, "Connect a Discord server");
    says(&words, "The bot's token is pasted into your vault");
    says(&words, "Add the bot's token");
    // The sheet's words ask for the token once; the bridge's own step is said while it waits.
    assert!(
        words.iter().any(|word| word.contains("Cancel")),
        "the sheet can be dismissed: {words:?}"
    );
}
