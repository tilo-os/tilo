//! A freshly founded workspace takes the first write of each default app, on a device that runs
//! those apps from their signed packages and decides its own writes as the daemon's program
//! does: against the surfaces the installed packages ship, beside the records the system keeps
//! for them. A write the workspace does not take says why in the words the daemon logs.

use serde_json::json;

use std::time::Duration;

use tilo_actions::ActionAddress;
use tilo_actions::remote::RemoteActionTarget;
use tilo_workspace_service::workspaces::fixtures::install_app;

use crate::language::files_support::person_files;
use crate::language::host;

/// The default apps a computer's image installs, by their directories under `apps/tl`.
const INSTALLED: &[&str] = &[
    "passwords",
    "files",
    "chat",
    "tasks",
    "clocks",
    "contacts",
    "settings",
];

/// The built-in default apps whose roots the founding makes, as installing one makes it: what each
/// offers on its whole is offered before anyone opened it.
const ROOTED: &[&str] = &[
    "so.tilo.chat",
    "so.tilo.tasks",
    "so.tilo.clocks",
    "so.tilo.contacts",
];

/// Clocks and Contacts: the two apps whose whole an agent's first action reaches, refused while
/// the record has no root (`add_world_clock`, `new_contact`).
const CLOCKS: &str = "so.tilo.clocks";
const CONTACTS: &str = "so.tilo.contacts";

/// The action `app` offers on its whole, with the arguments it takes.
fn first_action(app: &str) -> (&'static str, serde_json::Value) {
    match app {
        CLOCKS => (
            "add_world_clock",
            json!({"city": "Kyiv", "zone": "Europe/Kyiv"}),
        ),
        CONTACTS => ("new_contact", json!({"name": "Ada Lovelace"})),
        other => panic!("{other} offers no first action here"),
    }
}

/// The address `app`'s first action is offered at on a root of `workspace`'s record of it, as
/// the record with a root offers it and the record without one does not.
fn rooted_address(
    workspaces: &tilo_workspace_service::workspaces::Workspaces,
    workspace: &str,
    app: &str,
    person: &str,
) -> Option<ActionAddress> {
    let (action, _) = first_action(app);
    let root = format!("tl:{app}:root-");
    let route = collab_types::DocumentRoute {
        app_id: app.to_owned(),
        cluster_id: workspace.to_owned(),
        document: String::new(),
    };
    let query = tilo_actions::remote::CatalogueQuery {
        app_id: Some(app.to_owned()),
        max_results: 64,
        ..tilo_actions::remote::CatalogueQuery::default()
    };
    workspaces
        .record_page(workspace, &route, person, &query)?
        .rows
        .iter()
        .filter_map(|row| row.action.as_ref())
        .map(|offered| offered.address.clone())
        .find(|address| address.action == action && address.resource.starts_with(&root))
}

/// Whether the workspace's record of `app` offers its first action on a root.
fn rooted(
    workspaces: &tilo_workspace_service::workspaces::Workspaces,
    workspace: &str,
    app: &str,
    person: &str,
) -> bool {
    rooted_address(workspaces, workspace, app, person).is_some()
}

/// The address `app` offers its first action at on the person's own dispatch now, or `None` while
/// the record offers none there.
async fn first_offered(host: &host::Host, app: &str) -> Option<ActionAddress> {
    let (action, _) = first_action(app);
    host::listed(host, app)
        .await
        .ok()?
        .rows
        .into_iter()
        .filter_map(|row| row.action)
        .map(|offered| offered.address)
        .find(|address| address.action == action)
}

#[test]
fn a_founded_workspace_takes_the_first_write_of_each_installed_default_app() {
    host::run_deciding(INSTALLED, |host| async move {
        let workspace = host.workspace().to_owned();
        let daemon = host.daemon();
        let workspaces = daemon.workspaces();
        let mut refused = Vec::new();

        let opened = workspaces.open_vault(&workspace).await.unwrap();
        let entry = accounts::SecretItem::login("Example", "ada", "correct horse battery staple");
        if let Err(error) = workspaces
            .write_vault(
                &opened,
                vec![accounts::vault_items::VaultChange::Keep(entry)],
                None,
                None,
            )
            .await
        {
            refused.push(format!("the vault: {error}"));
        }
        if let Err(error) = person_files(
            &host,
            &workspace,
            "new-folder",
            json!({"parent": "", "name": "First"}),
        )
        .await
        {
            refused.push(format!("the Files tree: {error}"));
        }
        for app in ROOTED {
            let route = collab_types::DocumentRoute {
                app_id: (*app).to_owned(),
                cluster_id: workspace.clone(),
                document: String::new(),
            };
            let rows = workspaces.record_rows(&workspace, &route, host.person());
            if !rows.is_some_and(|rows| rows.iter().any(|row| row.action.is_some())) {
                refused.push(format!("{app} has no root from the founding"));
            }
        }
        assert!(
            refused.is_empty(),
            "a founded workspace refused its default apps' first writes:\n{}",
            refused.join("\n")
        );
    });
}

/// The person signs in on a computer whose daemon already runs with nobody on it, as a dev
/// image's profile has it: the daemon founds them then, and the shell that starts after asks it
/// to make the workspace it started with.
#[cfg(target_os = "linux")]
#[test]
fn the_workspace_a_shell_starts_with_after_the_first_sign_in_answers_at_once() {
    host::in_own_unclaimed_process(|profile| {
        tilo_runtime::cli::decide_against_installed_surfaces();
        let running = tilo_runtime::daemon::Running::start(profile).unwrap();
        let native = running.native_socket().to_owned();
        tilo_api::daemon::DaemonPlace::at(native.parent().unwrap(), profile)
            .found(&tilo_api::daemon::Founding {
                name: Some("plan cycle owner".to_owned()),
                tickets: Vec::new(),
            })
            .expect("the computer founds its person")
            .expect("a fresh computer has no person yet");
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap();
        let link = std::os::unix::net::UnixStream::from(
            running
                .link_shell(Duration::from_secs(30))
                .expect("the daemon makes the shell's link"),
        );
        link.set_nonblocking(true).unwrap();
        let shell = {
            let _inside = runtime.enter();
            runtime_collab::ShellClient::open(
                tokio::net::UnixStream::from_std(link).unwrap(),
                tilo_action_calls::serve,
            )
            .0
        };
        founds_and_answers(&runtime, &shell);
        drop(shell);
        drop(runtime);
        running.stop().unwrap();
    });
}

/// The shell `shell` asks its daemon to make the workspace it started with, and then asks
/// something in it: each answered within 30 s.
#[cfg(target_os = "linux")]
fn founds_and_answers(runtime: &tokio::runtime::Runtime, shell: &runtime_collab::ShellClient) {
    let seed = uuid::Uuid::new_v4().to_string();
    let mut first = serde_json::Map::new();
    first.insert("name".into(), json!("Workspace"));
    first.insert("id".into(), json!(seed));
    let dispatch = shell.dispatch();
    let founding = dispatch.settled(
        None,
        tilo_session_client::workspace_view::request(
            tilo_actions::remote::RemoteActionTarget {
                provider: tilo_action_policy::agent_answers::ACCOUNT_APP.into(),
                address: tilo_actions::ActionAddress::new(
                    runtime_collab::wire::shell::LIST,
                    runtime_collab::wire::shell::CREATE,
                ),
            },
            first,
        ),
    );
    let founded = runtime
        .block_on(async { tokio::time::timeout(Duration::from_secs(30), founding).await })
        .expect("the daemon makes the shell's first workspace within 30 s");
    assert!(
        founded.is_ok(),
        "the shell's first workspace was not made: {founded:?}"
    );

    let trust = dispatch.settled(
        Some(seed.clone()),
        tilo_session_client::workspace_view::request(
            tilo_actions::remote::RemoteActionTarget::workspace_governance(&seed, "trust.list"),
            serde_json::Map::new(),
        ),
    );
    let trust = runtime
        .block_on(async { tokio::time::timeout(Duration::from_secs(30), trust).await })
        .expect("the workspace answers within 30 s");
    assert!(
        trust.is_ok(),
        "the shell's first workspace does not answer what is asked in it: {trust:?}"
    );
}

/// An app that runs as a process of its own makes its own root when it starts, written over its
/// connection and decided by the device as every other write: Terminal's `Here`, the record that
/// says where its sessions run, is in the workspace once Terminal has started.
#[test]
fn an_app_started_as_its_own_process_makes_its_root() {
    host::run_deciding(&["terminal"], |host| async move {
        host::start_app(&host, "so.tilo.terminal")
            .await
            .expect("the workspace starts Terminal");
        let deadline = std::time::Instant::now() + Duration::from_secs(30);
        let mut read = Ok(serde_json::Value::Null);
        while std::time::Instant::now() < deadline {
            read = host::record(&host, "so.tilo.terminal", "tl.so.tilo.terminal.Here").await;
            if read.as_ref().is_ok_and(|record| !record.is_null()) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
        panic!("Terminal's root never stood in the workspace: {read:?}");
    });
}

/// A workspace that runs Clocks and Contacts with no first record of either, as one whose apps
/// were installed before a build made a root at their install has it: the device that keeps it
/// makes each root as it reads the workspace's app list, so an agent's or a call's first action
/// in either app runs again without anyone opening a window of it.
#[test]
fn a_workspace_whose_apps_have_no_root_heals_as_the_keeping_device_reads_its_app_list() {
    host::run_deciding(&[], |host| async move {
        let workspace = host.workspace().to_owned();
        let daemon = host.daemon();
        let workspaces = daemon.workspaces();
        // Both apps are installed as the workspace's install action records them: a release the
        // workspace runs, with no first record, as a workspace founded before roots were made
        // at install has them.
        for app in [CLOCKS, CONTACTS] {
            install_app(workspaces, &workspace, app)
                .await
                .expect("the workspace runs the app");
        }
        // The device reads the workspaces it keeps again when one of them is held that was not:
        // founding another here is that change, and the read covers this workspace's apps.
        workspaces
            .create("Another")
            .await
            .expect("another workspace is founded");
        // The daemon's dispatch answers a built-in app's record through the provider the agent
        // side registers, as it does on a computer serving its person's agent: served here, so
        // the person's own dispatch answers the first action below.
        if let Some(tilolang) = workspaces.tilolang() {
            tilolang.records.serve(workspaces);
        }
        // Installing it is a change of the workspace's apps, and the device reads them again
        // then: the roots stand without a window of either app having opened.
        let deadline = std::time::Instant::now() + Duration::from_secs(30);
        for app in [CLOCKS, CONTACTS] {
            while !rooted(workspaces, &workspace, app, host.person()) {
                assert!(
                    std::time::Instant::now() < deadline,
                    "{app}'s root was never made as the app list was read"
                );
                tokio::time::sleep(Duration::from_millis(200)).await;
            }
        }
        // The first action in each app runs through the person's own dispatch: what an agent or
        // the API asks, on a root nobody opened a window of the app to make.
        for app in [CLOCKS, CONTACTS] {
            let address = first_offered(&host, app)
                .await
                .or_else(|| rooted_address(workspaces, &workspace, app, host.person()))
                .expect("the app offers its first action");
            let target = RemoteActionTarget {
                provider: app.to_owned(),
                address,
            };
            host::output(&host, target, first_action(app).1)
                .await
                .unwrap_or_else(|error| panic!("{app}'s first action did not run: {error:?}"));
        }
    });
}
