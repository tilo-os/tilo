//! An app or an agent reaches the workspace's machine by an ordinary action call: it makes an
//! environment, renames it, grants it a directory and lists the workspace's environments, and a
//! call the record's grants do not cover is refused in the record's own words. A view of them
//! reads the same records as `environments` and is made again whenever one changes, whichever
//! device wrote it.
//!
//! The call is made where an app's goes — the device's dispatch, naming `tilo.environment` and
//! `environment#...` — and the supervisor at the other end is the shell runtime's own, serving
//! a store of this test's under the workspace the call is made in. What a view of the reading
//! makes of it is the language's own to prove: `tilolang-tilo`'s environments reading test.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::panic_in_result_fn,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    reason = "a failed unwrap, index or assertion in a test is its assertion"
)]

use std::io::{BufRead as _, Write as _};
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use collab_types::store::wire::Command;
use serde_json::{Map, Value, json};
use tilo_action_services::environment_commands;
use tilo_actions::api::ActionAddress;
use tilo_actions::remote::{
    ActionCallError, Caller, InvokeRequest, Pending, ReceiptStatus, RemoteActionTarget,
};
use tilo_app_host::services::{Caller as AppCaller, PublishedResources};
use tilo_environment::{DEFAULT_RECORD, Environment, PackageId, host_arch};
use tilo_test_env::hang_bound;
use tilo_workspace_service::workspaces::Workspaces;

use super::environment_directory;
use super::environment_readings::Readings;
use super::services::{Daemon, tests::isolated_root};
use super::shell_runtime::{self, ShellRuntime};
use crate::RuntimeServices as _;

const TEST: &str =
    "device::environment_directory_tests::an_app_makes_changes_and_lists_environments";

/// The kind of Terminal's records an environment is one of.
const ENVIRONMENT: &str = "environment";

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "one scenario walks the calls, the reading they change and a view of it"
)]
fn an_app_makes_changes_and_lists_environments() {
    let Some(root) = isolated_root(TEST) else {
        return;
    };
    // The daemon's shell runtime is this test's supervisor, installed before the daemon takes
    // its providers.
    let socket = root.join("ush.sock");
    shell_runtime::install(Arc::new(ShellRuntime::at(&socket)));
    // The daemon is kept for the whole scenario: dropping it stops what answers the calls.
    let (daemon, tree, caller) = served(&root);

    // It makes one.
    let made =
        call(&tree, &caller, "create", json!({"name": "Writing"})).expect("the call is admitted");
    let created = made["created"]
        .as_str()
        .expect("the made record is named")
        .to_owned();
    let listed = environments(&made);
    assert!(
        listed
            .iter()
            .any(|entry| entry["key"] == json!(created) && entry["name"] == json!("Writing")),
        "the made environment is listed: {listed:?}"
    );

    // It renames it.
    let renamed = call(
        &tree,
        &caller,
        "rename",
        json!({"record": created, "name": "Prose"}),
    )
    .expect("the call is admitted");
    assert!(
        environments(&renamed)
            .iter()
            .any(|entry| entry["key"] == json!(created) && entry["name"] == json!("Prose")),
        "the environment is renamed: {renamed:?}"
    );

    // It grants it a directory.
    let source = root.join("src");
    std::fs::create_dir_all(&source).expect("the directory to grant");
    let granted = call(
        &tree,
        &caller,
        "grant-dir",
        json!({"record": created, "path": source.display().to_string(), "write": true}),
    )
    .expect("the call is admitted");
    assert!(
        environments(&granted).iter().any(|entry| {
            entry["key"] == json!(created)
                && entry["grants"] == json!([[source.display().to_string(), true]])
        }),
        "the environment holds the grant: {granted:?}"
    );

    // A write inside its grant goes through: the record queues it in its outbox, which is a unit
    // of its own, and the store admits what a verb queues there as the peer does.
    let inside = source.join("notes.txt");
    call(
        &tree,
        &caller,
        "touch",
        json!({"record": created, "device": "this-device", "paths": [inside.display().to_string()]}),
    )
    .expect("a path the environment was granted is touched");
    call(
        &tree,
        &caller,
        "append",
        json!({
            "record": created,
            "device": "this-device",
            "paths": [inside.display().to_string()],
            "text": "one line",
        }),
    )
    .expect("a path the environment was granted is appended to");

    // It lists them, and the one it made is there.
    let listed = call(&tree, &caller, "list", json!({})).expect("the call is admitted");
    assert!(
        environments(&listed)
            .iter()
            .any(|entry| entry["key"] == json!(created)),
        "the workspace's environments are listed: {listed:?}"
    );

    // A write outside every grant is refused, in the record's own words: the environments are the
    // workspace's, and what a program reaches of the device's files is what they were granted.
    let refused = call(
        &tree,
        &caller,
        "append",
        json!({
            "record": created,
            "device": "this-device",
            "paths": [root.join("elsewhere").display().to_string()],
            "text": "one line",
        }),
    );
    match refused {
        Err(ActionCallError::Refused { reason }) => assert!(
            reason.contains("not granted to this environment"),
            "the record refuses the path it was not granted: {reason}"
        ),
        other => panic!("an ungranted path is refused: {other:?}"),
    }

    // What a view reads is the same record: the machine's reading carries the environment the
    // app made, renamed, with its grant.
    let reading = Readings::of(
        daemon.workspaces().clone(),
        tilo_broker_core::services::DeviceSelf::of_the_device_key(
            ed25519_dalek::SigningKey::from_bytes(&[0; 32]),
        ),
    );
    let workspace = caller
        .workspace()
        .expect("the connection is in a workspace")
        .to_owned();
    let app = AppCaller {
        app_id: "so.tilo.terminal".to_owned(),
        workspace,
        opened_for: None,
    };
    let first = published(&reading, &app);
    let made_entry = entry_named(&first, "Prose")
        .unwrap_or_else(|| panic!("the made environment is read: {first}"));
    assert_eq!(made_entry["record"], json!(created));
    assert_eq!(made_entry["home"], json!("Persistent"));
    assert!(
        made_entry["runtime"]
            .as_str()
            .is_some_and(|release| !release.is_empty()),
        "the environment names its runtime release: {made_entry:?}"
    );
    assert_eq!(
        made_entry["grants"],
        json!([{ "path": source.display().to_string(), "write": true }]),
        "the reading carries the granted folder, with read/write"
    );

    // A window follows them: a change made through the record's verbs reaches an open reading
    // without a reload.
    let (sink, mut events) = tokio::sync::mpsc::unbounded_channel();
    let _watch = reading
        .watch(&app, environment_commands::ENVIRONMENTS, sink)
        .expect("the environments are watched");
    assert!(
        entry_named(&next_reading(&mut events), "Default").is_some(),
        "the watch begins at what the workspace holds"
    );
    let live =
        call(&tree, &caller, "create", json!({"name": "Live"})).expect("the call is admitted");
    let live_key = live["created"]
        .as_str()
        .expect("the made record")
        .to_owned();
    let after_create = next_reading_matching(&mut events, "Live");
    assert_eq!(
        entry_named(&after_create, "Live").expect("the made environment")["record"],
        json!(live_key)
    );
    let _ = call(
        &tree,
        &caller,
        "rename",
        json!({"record": live_key, "name": "Live prose"}),
    )
    .expect("the call is admitted");
    let after_rename = next_reading_matching(&mut events, "Live prose");
    assert!(
        entry_named(&after_rename, "Live prose").is_some(),
        "a rename reaches the open reading"
    );
    let granted_at = root.join("live");
    std::fs::create_dir_all(&granted_at).expect("the directory to grant");
    let _ = call(
        &tree,
        &caller,
        "grant-dir",
        json!({"record": live_key, "path": granted_at.display().to_string(), "write": false}),
    )
    .expect("the call is admitted");
    let after_grant = next_reading_until(&mut events, |reading| {
        entry_named(reading, "Live prose").is_some_and(|entry| {
            entry["grants"] == json!([{ "path": granted_at.display().to_string(), "write": false }])
        })
    });
    assert!(
        entry_named(&after_grant, "Live prose").is_some(),
        "a granted folder reaches the open reading: {after_grant}"
    );

    // A caller in another workspace reads none of this workspace's environments.
    let elsewhere = AppCaller {
        app_id: app.app_id,
        workspace: "00000000-0000-4000-8000-000000000000".to_owned(),
        opened_for: None,
    };
    assert!(
        published(&reading, &elsewhere)["environments"]
            .as_array()
            .is_some_and(Vec::is_empty),
        "another workspace's caller reads nothing of this one's"
    );
}

/// A listing names its actions in the language its caller reads, whichever language the daemon's
/// own process speaks, and whenever its provider builds the rows: every provider registered on
/// the daemon, listed in German, shows no word in English that a catalogue has in German, and no
/// label that reads the same in English and German unless a German catalogue says it so: a label
/// written in code fails it. Asked in English, the environments' rename reads the English, and
/// asked in a language no catalogue has, the English source.
#[test]
#[expect(
    clippy::too_many_lines,
    reason = "one listing of every provider the daemon reaches, in the languages it reads"
)]
fn a_listing_names_its_actions_in_the_callers_language() {
    let Some(root) = isolated_root(
        "device::environment_directory_tests::a_listing_names_its_actions_in_the_callers_language",
    ) else {
        return;
    };
    let daemon = Arc::new(Daemon::start_reporting(&root, &mut |_| {}).expect("the daemon starts"));
    let (tree, caller) = daemon
        .connection_tree_in(None)
        .expect("the person's own connection");
    let listed = |provider: &str, language: &str| {
        let mut query = tilo_actions::remote::CatalogueQuery {
            provider: Some(provider.to_string()),
            language: Some(language.to_owned()),
            ..tilo_actions::remote::CatalogueQuery::default()
        };
        let mut labels = Vec::new();
        for _ in 0..64 {
            let Ok(page) = answered(tree.query(&caller, query.clone())) else {
                break;
            };
            labels.extend(
                page.rows
                    .into_iter()
                    .filter_map(|row| row.action)
                    .map(|action| (action.address.action, action.action_label)),
            );
            if page.exhausted || page.next_cursor.is_empty() {
                break;
            }
            query.cursor = page.next_cursor;
            query.revision = Some(page.revision);
        }
        labels
    };
    let rename = |language: &str| {
        listed(environment_directory::PROVIDER, language)
            .into_iter()
            .find(|(action, _)| action == "rename")
            .expect("the environments offer their rename")
            .1
    };
    assert_eq!(rename("de-DE"), "Umbenennen");
    assert_eq!(rename("en-US"), "Rename");
    assert_eq!(rename("tlh-QO"), "Rename");

    let mut in_english = Vec::new();
    let check = |provider: &str, labels: Vec<(String, String)>, in_english: &mut Vec<String>| {
        in_english.extend(not_read_from_a_catalogue(provider, &labels, None));
    };
    let read_from_a_catalogue = |provider: &str,
                                 german: Vec<(String, String)>,
                                 source: Vec<(String, String)>,
                                 in_english: &mut Vec<String>| {
        in_english.extend(not_read_from_a_catalogue(provider, &german, Some(&source)));
    };
    for registered in daemon.workspaces().providers().all() {
        read_from_a_catalogue(
            &registered.provider,
            listed(&registered.provider, "de-DE"),
            listed(&registered.provider, "en-US"),
            &mut in_english,
        );
    }
    // The workspace's own service answers the providers registered with it on its own catalogue,
    // where the person's connection does not reach them: the operations of the host keeping the
    // workspace among them, read in the language the query declares.
    let workspace = daemon.workspace().expect("this computer's workspace");
    let id = tilo_server_protocol::WorkspaceId::parse(&workspace).expect("a workspace");
    let cert = daemon.workspaces().device_cert().clone();
    let asking =
        tilo_actions::remote::Caller::authenticated(cert.user_public_key, cert.device_public_key)
            .in_workspace(&workspace);
    let own = |provider: &str, language: &str| {
        let query = tilo_actions::remote::CatalogueQuery {
            provider: Some(provider.to_owned()),
            language: Some(language.to_owned()),
            max_results: tilo_actions::remote::MAX_CATALOGUE_PAGE,
            ..tilo_actions::remote::CatalogueQuery::default()
        };
        let (asking, cert) = (asking.clone(), cert.clone());
        let service = Arc::clone(&daemon);
        let page = crate::device::workspaces::block_on_owned(async move {
            service
                .workspaces()
                .catalogue(Some(id), &asking, Some(&cert), &query)
                .await
        });
        page.rows
            .into_iter()
            .filter_map(|row| row.action)
            .map(|action| (action.address.action, action.action_label))
            .collect::<Vec<_>>()
    };
    for registered in daemon.workspaces().providers().all() {
        read_from_a_catalogue(
            &registered.provider,
            own(&registered.provider, "de-DE"),
            own(&registered.provider, "en-US"),
            &mut in_english,
        );
    }
    // What the providers answer agents and apps with, which a person's listing does not carry:
    // every declaration of theirs is read in the language of the listing all the same.
    let declared =
        |provider: &str, words: Vec<(&'static str, String)>, in_english: &mut Vec<String>| {
            check(
                provider,
                words
                    .into_iter()
                    .map(|(action, label)| (action.to_owned(), label))
                    .collect(),
                in_english,
            );
        };
    tilo_resource::label::reading_in(Some("de-DE"), || {
        use tilo_resource::Effect as _;
        declared(
            tilo_workspace_records::models::PROVIDER,
            tilo_workspace_records::models::ModelsAction::declarations()
                .into_iter()
                .map(|declaration| (declaration.id, declaration.label.read()))
                .collect(),
            &mut in_english,
        );
        declared(
            tilo_workspace_records::accounts::PROVIDER,
            tilo_workspace_records::accounts::AccountsAction::declarations()
                .into_iter()
                .map(|declaration| (declaration.id, declaration.label.read()))
                .collect(),
            &mut in_english,
        );
        declared(
            tilo_workspace_records::vault::PROVIDER,
            tilo_workspace_records::vault::VaultAction::declarations()
                .into_iter()
                .map(|declaration| (declaration.id, declaration.label.read()))
                .collect(),
            &mut in_english,
        );
        declared(
            tilo_workspace_records::connections::PROVIDER,
            tilo_workspace_records::connections::ConnectionsAction::declarations()
                .into_iter()
                .map(|declaration| (declaration.id, declaration.label.read()))
                .collect(),
            &mut in_english,
        );
        declared(
            tilo_person_services::person_telling::PROVIDER,
            tilo_person_services::person_telling::ToldAction::declarations()
                .into_iter()
                .map(|declaration| (declaration.id, declaration.label.read()))
                .collect(),
            &mut in_english,
        );
    });
    assert!(in_english.is_empty(), "listed in English: {in_english:#?}");
    // What a turn is offered, which no provider lists as rows of its own: the words are the
    // catalogue's all the same.
    let tools: Vec<String> = tilo_resource::label::reading_in(
        Some("de-DE"),
        tilo_person_services::person_learned::descriptors,
    )
    .into_iter()
    .map(|descriptor| descriptor.action_label)
    .collect();
    assert_eq!(
        tools,
        [
            "Was gelernt wurde",
            "Einen Fakt behalten",
            "Einen Fakt berichtigen",
            "Einen Fakt vergessen"
        ]
    );
}

/// The labels of `german`, `provider`'s actions listed in German, that no catalogue gave: each
/// English a catalogue has in German, and, beside `source`, the same actions listed in English,
/// each that reads the same in both and that no German catalogue says.
pub(super) fn not_read_from_a_catalogue(
    provider: &str,
    german: &[(String, String)],
    source: Option<&[(String, String)]>,
) -> Vec<String> {
    static WORDS: std::sync::OnceLock<CatalogueWords> = std::sync::OnceLock::new();
    let (english, german_words) = WORDS.get_or_init(catalogue_words);
    let source: std::collections::HashMap<&String, &String> = source
        .unwrap_or_default()
        .iter()
        .map(|(a, l)| (a, l))
        .collect();
    let mut found = Vec::new();
    for (action, label) in german {
        if let Some(german) = english.get(label) {
            found.push(format!("{provider}#{action}: {label:?}, not {german:?}"));
        } else if source.get(action) == Some(&label) && !german_words.contains(label) {
            found.push(format!(
                "{provider}#{action}: {label:?} is written in its code"
            ));
        }
    }
    found
}

type CatalogueWords = (
    std::collections::HashMap<String, String>,
    std::collections::HashSet<String>,
);

/// Every catalogue's English words that its German says otherwise, with the German, where no
/// German catalogue uses the English as it is; and every word a German catalogue says.
fn catalogue_words() -> CatalogueWords {
    fn catalogues(dir: &Path, found: &mut Vec<std::path::PathBuf>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let name = entry.file_name();
            if !path.is_dir() || name == "target" || name.to_string_lossy().starts_with('.') {
                continue;
            }
            if name == "locales" && path.join("de-DE.ftl").is_file() {
                found.push(path);
            } else {
                catalogues(&path, found);
            }
        }
    }
    fn words(path: &Path) -> std::collections::HashMap<String, String> {
        std::fs::read_to_string(path)
            .unwrap_or_default()
            .lines()
            .filter(|line| !line.starts_with([' ', '#', '.']))
            .filter_map(|line| line.split_once(" = "))
            .filter(|(_, text)| !text.contains('{') && !text.trim().is_empty())
            .map(|(key, text)| (key.trim().to_owned(), text.trim().to_owned()))
            .collect()
    }
    let mut found = Vec::new();
    catalogues(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.."),
        &mut found,
    );
    assert!(
        found.len() > 10,
        "the repository's catalogues are read: {found:?}"
    );
    let mut english = std::collections::HashMap::new();
    let mut german_words = std::collections::HashSet::new();
    for locales in found {
        let (source, german) = (
            words(&locales.join("en-US.ftl")),
            words(&locales.join("de-DE.ftl")),
        );
        for (key, said) in &source {
            if let Some(german) = german.get(key)
                && german != said
            {
                english.insert(said.clone(), german.clone());
            }
        }
        german_words.extend(german.into_values());
    }
    english.retain(|said, _| !german_words.contains(said));
    (english, german_words)
}

/// This device and its person's connection: the daemon whose shell runtime is the supervisor at
/// `root`'s socket, over a store of this test's. Its records are kept where they are kept here:
/// in the daemon's own workspace service, answered at the socket the runtime asks, as its daemon
/// answers in production.
fn served(root: &Path) -> (Arc<Daemon>, tilo_api::session::Provider, Caller) {
    let daemon = Arc::new(Daemon::start_reporting(root, &mut |_| {}).expect("the daemon starts"));
    let (tree, caller) = daemon
        .connection_tree_in(None)
        .expect("the person's own connection");
    let workspace = caller
        .workspace()
        .expect("the connection is in a workspace")
        .to_owned();
    let store = ush::store::Store::at(root.join("ush"));
    keep_records(&daemon, store.records_root());
    let records = ush::records::Records::of(&store.for_workspace(
        &ush::workspace::WorkspaceId::parse(Some(&workspace)).expect("it is a workspace"),
    ));
    let mut default = Environment::new(
        "Default",
        "2026.10",
        host_arch(),
        &PackageId::from_bytes([1; 32]),
    );
    default.tools.clear();
    records
        .create(DEFAULT_RECORD, &default)
        .expect("a default environment");
    let socket = root.join("ush.sock");
    {
        let serving = socket.clone();
        std::thread::spawn(move || {
            let _ = ush::supervisor::serve(&serving, &store, Path::new("/"));
        });
    }
    let deadline = Instant::now() + hang_bound();
    while !socket.exists() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(socket.exists(), "the shell runtime serves at its socket");
    (daemon, tree, caller)
}

/// Answer the runtime's Terminal records at `socket` from this device's workspace service: the
/// route its daemon answers in production, kept here so the records a window reads are the ones
/// its calls wrote.
fn keep_records(daemon: &Daemon, socket: &Path) {
    let workspaces = daemon.workspaces().clone();
    // The environments' kind, as the Terminal package that keeps them declares it.
    let surface = serde_json::json!({
        "format": 2,
        "resources": [<tilo_environment::Environment as tilo_resource::Resource>::surface()],
    });
    workspaces.declare_package_surface(
        tilo_app_id::apps::TERMINAL,
        collab_types::surface::canonical(&surface).as_bytes(),
    );
    if let Some(parent) = socket.parent() {
        std::fs::create_dir_all(parent).expect("the records socket's directory");
    }
    let listener = tilo_files::native::socket::bind(socket).expect("the records socket");
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(stream) = stream else { continue };
            // One asker that says nothing holds up no other for long.
            let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
            let mut line = String::new();
            if std::io::BufReader::new(&stream)
                .read_line(&mut line)
                .unwrap_or(0)
                == 0
            {
                continue;
            }
            let answer = answer_records(&workspaces, &line);
            let _ = writeln!(&stream, "{answer}");
        }
    });
}

/// The daemon's answer to one Terminal records call: the command carried out where the workspace
/// keeps its records, and the person it writes as.
fn answer_records(workspaces: &Workspaces, line: &str) -> Value {
    let call: Value = serde_json::from_str(line).unwrap_or_default();
    let args = call
        .pointer("/params/arguments/args")
        .cloned()
        .unwrap_or_default();
    let structured = match carried_records(workspaces, &args) {
        // The daemon names the person it writes as, as every answer of the device's does.
        Ok(reply) => json!({
            "status": "ok",
            "result": {"reply": reply, "person": hex::encode(workspaces.device_person())},
        }),
        Err(message) => json!({
            "status": "failed",
            "error": {"code": "shell-runtime", "message": message},
        }),
    };
    json!({"jsonrpc": "2.0", "id": call.get("id"), "result": {
        "content": [{"type": "text", "text": ""}],
        "structuredContent": structured,
    }})
}

/// `args`' record command carried out in `workspace`, where the workspace keeps it.
fn carried_records(workspaces: &Workspaces, args: &Value) -> Result<Value, String> {
    let workspace = args
        .get("workspace")
        .and_then(Value::as_str)
        .filter(|workspace| !workspace.is_empty())
        .ok_or("Terminal's environments are a workspace's, and this names none")?;
    let command: Command = serde_json::from_value(args.get("command").cloned().unwrap_or_default())
        .map_err(|error| error.to_string())?;
    let reply = tilo_rt::app()
        .handle()
        .block_on(workspaces.own_kind_command(
            &tilo_broker_core::services::DeviceSelf::of_the_device_key(
                ed25519_dalek::SigningKey::from_bytes(&[0; 32]),
            ),
            workspace,
            (tilo_app_id::apps::TERMINAL, Some(ENVIRONMENT)),
            command,
            Vec::new(),
        ))?;
    serde_json::to_value(&reply).map_err(|error| error.to_string())
}

/// One ordinary action call of the workspace's environments, as an app's goes.
fn call(
    tree: &tilo_api::session::Provider,
    caller: &Caller,
    action: &str,
    arguments: Value,
) -> Result<Value, ActionCallError> {
    let arguments: Map<String, Value> = match arguments {
        Value::Object(arguments) => arguments,
        _ => Map::new(),
    };
    let request = InvokeRequest::plain(
        RemoteActionTarget {
            provider: environment_directory::PROVIDER.to_owned(),
            address: ActionAddress::new(environment_directory::RESOURCE, action),
        },
        arguments,
    );
    let receipt = answered(tree.invoke(caller, request))?;
    match settled(tree, caller, receipt) {
        ReceiptStatus::Completed { output } => Ok(output.value.unwrap_or(Value::Null)),
        // A refusal the provider answered reaches a caller as a failed receipt; its words are the
        // refusal.
        ReceiptStatus::Failed { error } => Err(ActionCallError::Refused {
            reason: error.message,
        }),
        other => panic!("the call completed: {other:?}"),
    }
}

/// What `receipt` comes to, following it where the device took the call to answer it: the
/// answer a caller of any language reads, whichever way the dispatch carried it.
fn settled(
    tree: &tilo_api::session::Provider,
    caller: &Caller,
    receipt: tilo_actions::remote::InvocationReceipt,
) -> ReceiptStatus {
    let mut status = receipt.status;
    let deadline = Instant::now() + hang_bound();
    while matches!(status, ReceiptStatus::Accepted) && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
        if let Some(state) = tree.observe(caller, &receipt.invocation) {
            status = state.receipt().status;
        }
    }
    status
}

/// What `pending` answered, within the hang bound.
fn answered<T>(pending: Pending<Result<T, ActionCallError>>) -> Result<T, ActionCallError> {
    pending
        .wait_timeout(hang_bound())
        .ok()
        .flatten()
        .expect("the daemon answered")
}

/// The environments an answer carries.
fn environments(answer: &Value) -> Vec<Value> {
    answer["environments"]
        .as_array()
        .cloned()
        .unwrap_or_default()
}

/// The environment the reading `reading` names `name`, entry by entry.
fn entry_named<'a>(reading: &'a Value, name: &str) -> Option<&'a Value> {
    reading["environments"]
        .as_array()?
        .iter()
        .find(|entry| entry["name"] == json!(name))
}

/// What the provider answers `caller` now, as JSON.
fn published(readings: &Readings, caller: &AppCaller) -> Value {
    let (_, reading) = readings
        .snapshot(caller, environment_commands::ENVIRONMENTS)
        .blocking_recv()
        .expect("the provider answers")
        .expect("the reading is published");
    let bytes = reading.expect("the environments are published");
    serde_json::from_slice(&bytes).expect("the reading reads")
}

/// The next reading the watch delivers: the environments as they stand after a change.
fn next_reading(
    events: &mut tokio::sync::mpsc::UnboundedReceiver<runtime_collab::wire::Event>,
) -> Value {
    let app = tilo_rt::app();
    let event = app
        .handle()
        .block_on(async { tokio::time::timeout(hang_bound(), events.recv()).await })
        .unwrap_or_else(|_| panic!("a reading arrives"));
    match event {
        Some(runtime_collab::wire::Event::Reading {
            reading: Some(bytes),
            ..
        }) => serde_json::from_slice(&bytes).expect("the reading reads"),
        other => panic!("a reading arrives: {other:?}"),
    }
}

/// The next reading that names the environment `name`, past any a change made before it.
fn next_reading_matching(
    events: &mut tokio::sync::mpsc::UnboundedReceiver<runtime_collab::wire::Event>,
    name: &str,
) -> Value {
    next_reading_until(events, |reading| entry_named(reading, name).is_some())
}

/// The next reading `matches`, past the ones a change made before it left.
fn next_reading_until(
    events: &mut tokio::sync::mpsc::UnboundedReceiver<runtime_collab::wire::Event>,
    matches: impl Fn(&Value) -> bool,
) -> Value {
    for _ in 0..32 {
        let reading = next_reading(events);
        if matches(&reading) {
            return reading;
        }
    }
    panic!("a reading the change made");
}
