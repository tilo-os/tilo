//! One migration, two hands on it: the person's agent calls the device's migrations
//! (`devices/<device>/migrate`) through `tilo_do`, and the person works the Migrations window
//! (`apps/tl/migrate`), whose controls call the same actions through the app. The device's engine
//! writes the migration's record as it goes, and the window shows what that record says: what
//! the agent chose and what the window changed of it, a start the device refused and why, a run
//! and what it brought, and the run taken back.
//!
//! Nothing here stands in for a part: the daemon serves its own migrations over a Thunderbird
//! profile in the test's home, the run lands in the Contacts app, and the window is the app's
//! page as a person's browser opens it.

#![cfg(target_os = "linux")]

use std::path::PathBuf;
use std::time::Duration;

use serde_json::{Value, json};
use tilo_action_services::workspace_invocations::{Invocation, InvocationStatus};
use tilo_actions::InvocationUpdate;
use tilo_actions::remote::{
    CatalogueQuery, InvocationState, ResourceAddress, ResourceCopy, application_action_target,
};
use tilo_server_protocol::page::{PageAction, PageAddress};
use tilo_workspace_service::app_serving::PageAct;

use crate::language::host;

/// A browser's key and the certificate its person gave it.
type Browser = (ed25519_dalek::SigningKey, tilo_user_identity::DeviceCert);

/// The Migrations app.
const MIGRATE: &str = "so.tilo.migrate";
/// The type of the Migrations app's records of one source each.
const MIGRATION: &str = "tl.so.tilo.migrate.Migration";
/// The package a device's migrations are published as.
const ENGINE: &str = "so.tilo.migrate.engine";

/// Where this device's migrations answer: the address of the package the device registered them
/// as, read from the registry the device hands its tilolang apps to compile their calls against,
/// as the Migrations window's own calls are.
pub(crate) fn engine(host: &host::Host) -> String {
    let packages = host.daemon().workspaces().providers().packages();
    packages
        .iter()
        .find(|package| package.app == ENGINE)
        .and_then(|package| package.resources.first())
        .map_or_else(
            || {
                let registered: Vec<&str> = packages
                    .iter()
                    .map(|package| package.app.as_str())
                    .collect();
                panic!("the device registers no migrations: {registered:?}")
            },
            |resource| resource.address.clone(),
        )
}

/// What the agent's `tilo_do` of `action` on `path` answered: its value, or what it said when
/// it did not run.
pub(crate) async fn agent_does(
    agent: &host::Agent,
    path: &str,
    action: &str,
    args: &Value,
) -> Result<Value, String> {
    let result = agent
        .tool_structured(
            "tilo_do",
            &json!({"path": format!("{path}#{action}"), "args": args}),
        )
        .await;
    let typed = &result["structuredContent"];
    if typed["status"] == "ok" {
        Ok(typed["result"].clone())
    } else {
        Err(result.to_string())
    }
}

/// What the agent's `action` on `path` answered, approving each step the device asks its person
/// about as they answer it in their shell: a step of the agent's outside the workspace waits in
/// its asked record until they say yes.
async fn agent_does_approved(
    host: &host::Host,
    agent: &host::Agent,
    path: &str,
    action: &str,
    args: &Value,
) -> Result<Value, String> {
    let invocation = uuid::Uuid::new_v4().to_string();
    let mut answer = agent
        .tool_structured(
            "tilo_do",
            &json!({"path": format!("{path}#{action}"), "args": args,
                    "invocation_id": invocation, "wait_ms": 5_000}),
        )
        .await;
    let deadline = tilo_test_env::hang_deadline();
    loop {
        let typed = answer["structuredContent"].clone();
        match typed["status"].as_str() {
            Some("ok") => return Ok(typed["result"].clone()),
            Some("asked") => {
                let record = typed["record"].as_str().unwrap_or_default().to_owned();
                approve(host, &record).await;
            }
            Some("pending") => {}
            _ => return Err(answer.to_string()),
        }
        assert!(
            std::time::Instant::now() < deadline,
            "the agent's {action} never ended: {answer}"
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
        answer = agent
            .tool_structured("tilo_status", &json!({"invocation_id": invocation}))
            .await;
    }
}

/// Approve the invocation waiting in the asked `record` as the person does.
async fn approve(host: &host::Host, record: &str) {
    answer(host, record, "approve").await;
}

/// Answer `resolution` to the invocation waiting in the asked `record` as the person does: in
/// their shell, where Tilo asks them, which a program of theirs may not answer for.
pub(crate) async fn answer(host: &host::Host, record: &str, resolution: &str) {
    let (workspace, record) = record
        .split_once('/')
        .unwrap_or_else(|| panic!("an asked record is <workspace>/<record>: {record:?}"));
    let request = host::call(
        tilo_actions::remote::WORKSPACE_INVOCATIONS_PROVIDER,
        tilo_actions::ActionAddress::new(record.to_owned(), tilo_actions::remote::asked::RESOLVE),
        &json!({ "resolution": resolution }),
    );
    let (own, person) = host
        .daemon()
        .own_shell_in(workspace)
        .expect("the person's shell reaches the workspace");
    own.invoke(&person, request)
        .await
        .expect("the dispatch answers")
        .unwrap_or_else(|error| panic!("the person's answer is taken: {error:?}"));
}

/// The person lets Migrate drive this device, as Settings › Access does: a page is shown on
/// another of her devices, so what its presses ask of this device's engine through the app goes
/// as far as the workspace's grant naming the app here, as from any other device of hers.
async fn lets_migrate_drive_this_device(host: &host::Host) {
    // The engine's resource is this device's: `devices/<key>/migrate`.
    let engine = engine(host);
    let device = engine
        .split('/')
        .nth(1)
        .and_then(|key| hex::decode(key).ok())
        .and_then(|key| <[u8; 32]>::try_from(key).ok())
        .unwrap_or_else(|| panic!("the engine is a device's: {engine}"));
    let grant = tilo_action_policy::roles::drive_grant(
        host.workspace(),
        MIGRATE,
        &device,
        tilo_action_types::KindSet::ALL,
        tilo_action_policy::Grantee::person(host.person().to_owned()),
    );
    tilo_workspace_service::workspaces::fixtures::answer_grant(
        host.daemon().workspaces(),
        host.workspace(),
        grant,
    )
    .await
    .expect("the person lets Migrate drive this device");
}

/// The invocations the workspace's list holds, as its record reads them.
async fn listed(host: &host::Host) -> Vec<Invocation> {
    let dispatch = host.dispatch();
    let caller = host.caller();
    let reads = dispatch
        .resource_reads()
        .expect("the dispatch reads records");
    let address = ResourceAddress {
        workspace: host.workspace().to_owned(),
        app: tilo_actions::remote::WORKSPACE_INVOCATIONS_PROVIDER.to_owned(),
        record: String::new(),
    };
    let reading = reads
        .read(&caller, &address)
        .await
        .expect("the workspace's invocations read");
    let whole = match reading {
        ResourceCopy::Reading { value, .. } => value,
        other => panic!("the invocations are a reading, not {other:?}"),
    };
    serde_json::from_value(whole["items"].clone()).expect("the items read as invocations")
}

/// Approve the first invocation of the workspace's that waits for its person, as they answer it
/// on their screen; whether one was waiting.
pub(crate) async fn approve_waiting(host: &host::Host) -> bool {
    let Some(id) = listed(host)
        .await
        .into_iter()
        .find(|invocation| invocation.status == InvocationStatus::Waiting)
        .and_then(|invocation| invocation.id)
    else {
        return false;
    };
    approve(host, &format!("{}/{id}", host.workspace())).await;
    true
}

/// The key the review lists the item of `kind` under, and its title.
fn item_of(review: &Value, kind: &str) -> (String, String) {
    let item = review["items"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|item| item["kind"] == kind)
        .unwrap_or_else(|| panic!("no {kind} in {review:#}"));
    (
        item["key"].as_str().expect("a key").to_owned(),
        item["title"].as_str().expect("a title").to_owned(),
    )
}

/// The migration of `source` the Migrations app keeps: the resource its `start` is published
/// on, as the catalogue lists it once the device wrote it.
async fn migration(host: &host::Host) -> String {
    let deadline = tilo_test_env::hang_deadline();
    loop {
        let page = host
            .dispatch()
            .query(
                &host.caller(),
                CatalogueQuery {
                    app_id: Some(MIGRATE.to_owned()),
                    action: Some("start".to_owned()),
                    ..CatalogueQuery::default()
                },
            )
            .await
            .expect("the catalogue answers")
            .expect("the catalogue lists the app");
        // A migration's own record: the device's engine, which the app calls, lists its `start`
        // too, on the device's migrations (`devices/<device>/migrate`).
        let found = page.rows.iter().find_map(|row| {
            let action = row.action.as_ref()?;
            (action.address.action == "start" && row.resource.kind == MIGRATION)
                .then(|| action.address.resource.clone())
        });
        if let Some(resource) = found {
            return resource;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "the device never wrote the migration: {:?}",
            page.rows
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

/// The Migrations window on one migration, as the person's browser opens its page.
struct Window {
    host: std::sync::Arc<host::Host>,
    /// The migration it shows, or none for the list of them.
    migration: Option<String>,
}

impl Window {
    /// The page as it stands now, opened afresh.
    async fn body(&self) -> String {
        let (daemon, (caller, cert), workspace, migration) = (
            self.host.daemon(),
            self.host.browser(),
            self.host.workspace().to_owned(),
            self.migration.clone(),
        );
        tokio::task::spawn_blocking(move || {
            let pages = daemon
                .pages()
                .expect("the daemon serves its workspace's pages");
            let id = tilo_desktop_model::WorkspaceId::parse(&workspace).expect("a workspace id");
            let opened = settled(pages.open(
                id,
                (&caller, &cert),
                PageAddress {
                    workspace,
                    app: "migrate".to_owned(),
                    show: migration,
                },
            ))
            .expect("the migration's page opens");
            pages.close(id, opened.page);
            opened.body
        })
        .await
        .unwrap()
    }

    /// Wait until the page shows `words`.
    async fn shows(&self, words: &str) -> String {
        let deadline = std::time::Instant::now() + STEP;
        loop {
            let body = self.body().await;
            if body.contains(words) {
                return body;
            }
            if std::time::Instant::now() >= deadline {
                // What the workspace ran on the way says why the window did not change.
                let ran = listed(&self.host).await;
                panic!("the window never shows {words:?}: {body}\nthe workspace ran: {ran:#?}");
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    }

    /// Act on the control `find` picks on the page, as a click, Space or a screen reader does,
    /// signed by the browser `signer` holds as its page script signs each act, or unsigned:
    /// whether the page took it.
    async fn act(
        &self,
        what: &str,
        action: PageAction,
        find: fn(&str, &str) -> Option<u32>,
        signer: Option<Browser>,
    ) -> Result<(), String> {
        self.act_for(what, action, find, signer, None).await
    }

    /// [`Self::act`], signing the press for the call `call` hashes in place of the one the page
    /// says the control runs, when it is given.
    async fn act_for(
        &self,
        what: &str,
        action: PageAction,
        find: fn(&str, &str) -> Option<u32>,
        signer: Option<Browser>,
        call: Option<String>,
    ) -> Result<(), String> {
        let (daemon, (caller, cert), workspace, migration, what) = (
            self.host.daemon(),
            self.host.browser(),
            self.host.workspace().to_owned(),
            self.migration.clone(),
            what.to_owned(),
        );
        let host = std::sync::Arc::clone(&self.host);
        tokio::task::spawn_blocking(move || {
            let pages = daemon
                .pages()
                .expect("the daemon serves its workspace's pages");
            let id = tilo_desktop_model::WorkspaceId::parse(&workspace).expect("a workspace id");
            let opened = settled(pages.open(
                id,
                (&caller, &cert),
                PageAddress {
                    workspace,
                    app: "migrate".to_owned(),
                    show: migration,
                },
            ))
            // A browser the person revoked opens no page to act on.
            .map_err(|refused| format!("{refused:?}"))?;
            let control = find(&opened.body, &what)
                .unwrap_or_else(|| panic!("the window has no {what:?}: {}", opened.body));
            // The call the control runs, as the page says it (`data-c`), is signed with a press,
            // as the page script signs it.
            let mut act = json!({"id": control, "target": null, "action": action});
            let call = call.or_else(|| {
                elements(&opened.body)
                    .find(|(number, _, _)| *number == control)
                    .and_then(|(_, tag, _)| attribute(tag, "data-c"))
                    .map(str::to_owned)
            });
            if let Some(call) = call {
                act["call"] = json!(call);
            }
            let signed = signer.map(|browser| Box::new(host.signs(&browser, &opened.app, &act)));
            let act = PageAct {
                id: control,
                target: None,
                action,
                signed,
            };
            let acted = settled(pages.act(id, opened.page, Some(act)));
            pages.close(id, opened.page);
            acted.map(drop).map_err(|refused| format!("{refused:?}"))
        })
        .await
        .expect("the act ends")
    }

    /// Press the button labelled `label`.
    async fn press(&self, label: &str) {
        let signer = Some(self.host.browser_key());
        let pressed = self.act(label, PageAction::Activate, button_labelled, signer);
        pressed
            .await
            .unwrap_or_else(|refused| panic!("{label:?} is taken: {refused}"));
    }

    /// Mark or clear the box of the item `title`.
    async fn check(&self, title: &str) {
        let signer = Some(self.host.browser_key());
        let checked = self.act(title, PageAction::Toggle, box_of, signer);
        checked
            .await
            .unwrap_or_else(|refused| panic!("{title:?} is taken: {refused}"));
    }
}

#[test]
fn an_agent_and_the_window_drive_one_migration_on_the_device() {
    host::run_with(&["migrate", "contacts"], |host| async move {
        // Installed in the workspace as a member installs them: an app keeps its own records
        // there, and the Migrations app writes its root as it opens.
        for app in [MIGRATE, "so.tilo.contacts"] {
            tilo_workspace_service::workspaces::fixtures::install_app(
                host.daemon().workspaces(),
                host.workspace(),
                app,
            )
            .await
            .unwrap_or_else(|error| panic!("the member installs {app}: {error}"));
        }
        let home = PathBuf::from(std::env::var_os("HOME").expect("the test's home"));
        tilo_migrate::thunderbird::fixture::write_sample_profile(&home);
        host.daemon().serve_migrations();
        lets_migrate_drive_this_device(host.as_ref()).await;
        let engine = engine(host.as_ref());
        let agent = host.agent();

        // The agent reviews Thunderbird: the device writes the migration, and the window shows
        // what the review found, nothing of it chosen yet.
        let review = agent_does_approved(
            host.as_ref(),
            &agent,
            &engine,
            "review",
            &json!({"source": "thunderbird"}),
        )
        .await
        .expect("the agent reviews Thunderbird");
        let (book, book_title) = item_of(&review, "contacts");
        let (calendar, calendar_title) = item_of(&review, "calendar");
        let resource = migration(host.as_ref()).await;
        let window = Window {
            migration: Some(resource.clone()),
            host: std::sync::Arc::clone(&host),
        };
        let body = window.shows(&book_title).await;
        assert_eq!(checked(&body, &book_title), Some(false), "{body}");
        assert!(
            button_labelled(&body, "Bring in").is_none(),
            "nothing chosen, nothing to bring in: {body}"
        );

        // A start with nothing chosen, asked of the migration as any caller asks it, is refused
        // by the device, and the window says why.
        let target = application_action_target(host.workspace(), MIGRATE, &resource, "start");
        // The person's connection stays while their run goes: what the run asks in turn is
        // theirs only while it does.
        let dispatch = host.dispatch();
        let started = dispatch
            .invoke(
                &host.caller(),
                host::call(&target.provider, target.address, &json!({})),
            )
            .await
            .expect("the dispatch answers")
            .expect("the start is admitted");
        let refused = ended(host.as_ref(), started.invocation).await;
        assert!(
            matches!(refused, InvocationUpdate::Failed { .. }),
            "nothing chosen is nothing to bring in: {refused:?}"
        );
        window.shows("Nothing of thunderbird is chosen").await;
        drop(dispatch);

        // The agent chooses the address book and the calendar; the window shows both chosen,
        // and the refusal is gone.
        agent_does_approved(
            host.as_ref(),
            &agent,
            &engine,
            "choose",
            &json!({"source": "thunderbird", "items": [&book, &calendar], "only": true}),
        )
        .await
        .expect("the agent chooses");
        let body = window.shows("Bring in").await;
        assert_eq!(checked(&body, &book_title), Some(true), "{body}");
        assert_eq!(checked(&body, &calendar_title), Some(true), "{body}");
        assert!(!body.contains("Nothing of thunderbird is chosen"), "{body}");

        // The person leaves the calendar out in the window: the device keeps that, and the agent
        // reads the address book alone chosen.
        window.check(&calendar_title).await;
        let deadline = tilo_test_env::hang_deadline();
        loop {
            let status = agent_does_approved(
                host.as_ref(),
                &agent,
                &engine,
                "status",
                &json!({"source": "thunderbird"}),
            )
            .await
            .expect("the agent reads the migration");
            if chosen(&status) == [book.clone()] {
                break;
            }
            if std::time::Instant::now() >= deadline {
                let ran = listed(&host).await;
                panic!(
                    "the window's choice never reaches the device: {status:#}\nthe workspace ran: {ran:#?}"
                );
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        let body = window.body().await;
        assert_eq!(checked(&body, &calendar_title), Some(false), "{body}");

        // The window brings the address book in: the run lands its contacts, and the window shows
        // the run complete and what it brought.
        window.press("Bring in").await;
        let body = window.shows("Complete").await;
        assert!(body.contains("2 contacts"), "{body}");
        let status = agent_does_approved(
            host.as_ref(),
            &agent,
            &engine,
            "status",
            &json!({"source": "thunderbird"}),
        )
        .await
        .expect("the agent reads the migration");
        assert_eq!(status["state"], "complete", "{status:#}");

        // The window takes the run back: what it brought leaves, and the migration stands
        // reviewed again, for the agent too.
        window.press("Undo").await;
        let body = window.shows("Reviewed").await;
        assert!(!body.contains("2 contacts"), "{body}");
        let status = agent_does_approved(
            host.as_ref(),
            &agent,
            &engine,
            "status",
            &json!({"source": "thunderbird"}),
        )
        .await
        .expect("the agent reads the migration");
        assert_eq!(status["state"], "reviewed", "{status:#}");
        drop(agent);
    });
}

/// The migration of the source whose title starts with `title` that the device offered: the
/// resource its `review` is published on, once the catalogue lists it.
async fn offered(host: &host::Host, title: &str) -> String {
    let deadline = tilo_test_env::hang_deadline();
    loop {
        let page = host
            .dispatch()
            .query(
                &host.caller(),
                CatalogueQuery {
                    app_id: Some(MIGRATE.to_owned()),
                    action: Some("review".to_owned()),
                    ..CatalogueQuery::default()
                },
            )
            .await
            .expect("the catalogue answers")
            .expect("the catalogue lists the app");
        let found = page.rows.iter().find_map(|row| {
            let action = row.action.as_ref()?;
            (action.address.action == "review" && row.resource.label.starts_with(title))
                .then(|| action.address.resource.clone())
        });
        if let Some(resource) = found {
            return resource;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "the device never offered {title:?}: {:?}",
            page.rows
                .iter()
                .map(|row| row.resource.label.as_str())
                .collect::<Vec<_>>()
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

// A person with nothing brought in yet opens Migrations, asks what this computer can bring, picks
// Thunderbird from the list, looks at what it holds, chooses the address book and brings it in:
// the run's result is on the page, and a notice tells them it finished. A mail account offered
// beside it asks for its server and password before anything is read, and connecting without the
// password says what it needs on the account's own page.
#[test]
fn a_person_picks_a_source_from_the_list_and_brings_it_in() {
    host::run_with(&["migrate", "contacts"], |host| async move {
        // The apps are installed in the workspace as a person installs them there: Migrate keeps
        // its own state where it is installed, and Contacts keeps the address book the run lands
        // in the workspace that installed it.
        for app in [MIGRATE, "so.tilo.contacts"] {
            host.install_app(app).await;
        }
        let home = PathBuf::from(std::env::var_os("HOME").expect("the test's home"));
        tilo_migrate::thunderbird::fixture::write_sample_profile(&home);
        host.daemon().serve_migrations();
        lets_migrate_drive_this_device(host.as_ref()).await;

        let list = Window {
            migration: None,
            host: std::sync::Arc::clone(&host),
        };
        list.shows("Bring something in").await;
        list.press("Bring something in").await;
        let body = list.shows("Thunderbird on this computer").await;
        assert!(body.contains("A mail account on its server"), "{body}");

        // The list is the engine's answer, read through the app's own action, not one the app
        // keeps beside it: the same sources the device names, each a migration of its own.
        let agent = host.agent();
        let listed = agent_does_approved(
            host.as_ref(),
            &agent,
            &engine(host.as_ref()),
            "sources",
            &json!({}),
        )
        .await
        .expect("the device lists its sources");
        // The device answers the sources as JSON text, which the app decodes.
        let listed: Value =
            serde_json::from_str(listed.as_str().expect("the sources are JSON text"))
                .expect("the sources are JSON");
        let sources = listed["sources"].as_array().cloned().unwrap_or_default();
        assert!(
            !sources.is_empty(),
            "the device names its sources: {listed:#}"
        );
        for source in &sources {
            let title = source["title"].as_str().unwrap_or_default();
            assert!(!title.is_empty(), "{listed:#}");
            offered(host.as_ref(), title).await;
        }

        // The mail account asks what connecting needs, and says what is missing on its page.
        let mail = Window {
            migration: Some(offered(host.as_ref(), "A mail account").await),
            host: std::sync::Arc::clone(&host),
        };
        let body = mail.shows("Connect").await;
        assert!(
            body.contains("you@example.com"),
            "the sign-in name is asked for: {body}"
        );
        assert!(body.contains("Password or key"), "{body}");

        // Thunderbird needs no connecting: looking at it lists what it holds, nothing chosen.
        let window = Window {
            migration: Some(offered(host.as_ref(), "Thunderbird").await),
            host: std::sync::Arc::clone(&host),
        };
        window.press("Look at what it holds").await;
        let book = "Personal address book";
        let body = window.shows(book).await;
        assert_eq!(checked(&body, book), Some(false), "{body}");
        assert!(button_labelled(&body, "Bring in").is_none(), "{body}");

        window.check(book).await;
        window.shows("Bring in").await;
        window.press("Bring in").await;
        let body = window.shows("Complete").await;
        assert!(body.contains("2 contacts"), "{body}");

        // The person who started it is told it finished, wherever they are.
        let daemon = host.daemon();
        let workspaces = daemon.workspaces();
        let own = tilo_workspace_service::workspaces::person_workspace::found_named_by_the_fixture(
            workspaces,
        )
        .await
        .expect("the person's own workspace");
        let deadline = tilo_test_env::hang_deadline();
        loop {
            let record = tilo_workspace_service::workspaces::person_workspace::read_on::<
                tilo_workspace_service::workspaces::person_workspace::devices::Devices,
            >(
                workspaces,
                &own,
                tilo_workspace_service::workspaces::person_workspace::devices::DEVICES,
            )
            .await
            .expect("the record of their devices reads");
            let told = record
                .notices
                .values()
                .find(|notice| notice.app_id == MIGRATE && notice.title.starts_with("Thunderbird"));
            if let Some(notice) = told {
                assert!(notice.body.contains("2 contacts"), "{notice:?}");
                break;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "nobody was told the run finished: {:?}",
                record.notices
            );
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    });
}

/// A press on the page is decided as whoever signed it, on the device they signed it on: the
/// person's own signed act from her browser chooses at once, asking nothing; another member's is
/// decided as that member; an unsigned act from the same browser is the app's own call, which
/// waits for the person; one she signed for another call than the control runs is refused; and
/// one whose signature does not check, or whose device the person revoked, is refused.
#[test]
fn a_press_on_the_page_is_decided_as_whoever_signed_it() {
    host::run_with(&["migrate"], |host| async move {
        host.install_app(MIGRATE).await;
        let home = PathBuf::from(std::env::var_os("HOME").expect("the test's home"));
        tilo_migrate::thunderbird::fixture::write_sample_profile(&home);
        host.daemon().serve_migrations();
        lets_migrate_drive_this_device(host.as_ref()).await;
        let (engine, agent) = (engine(host.as_ref()), host.agent());
        let review = json!({"source": "thunderbird"});
        let found = agent_does_approved(host.as_ref(), &agent, &engine, "review", &review).await;
        let (calendar, title) = item_of(&found.expect("the agent reviews"), "calendar");
        let window = Window {
            migration: Some(migration(host.as_ref()).await),
            host: std::sync::Arc::clone(&host),
        };
        window.shows(&title).await;
        let status = || agent_does_approved(host.as_ref(), &agent, &engine, "status", &review);

        // Unsigned, the act is the app reaching out by itself: it waits for her, and nothing
        // is chosen.
        let asked = waiting(&host).await;
        let acted = window.act(&title, PageAction::Toggle, box_of, None).await;
        assert!(acted.is_ok(), "{acted:?}");
        eventually(&host, "the unsigned act waits for her", async || {
            waiting(&host).await != asked
        })
        .await;
        assert!(chosen(&status().await.expect("it reads")).is_empty());

        // A signature that does not check is refused at the page.
        let mut forged = host.browser_key();
        forged.1.device_label = "Not Ada's browser".to_owned();
        let acted = window
            .act(&title, PageAction::Toggle, box_of, Some(forged))
            .await;
        assert!(acted.is_err(), "a forged act is refused: {acted:?}");

        // Her own signed press from her browser chooses at once: nothing more waits for her.
        let asked = waiting(&host).await;
        window.check(&title).await;
        eventually(&host, "her press chooses the calendar", async || {
            chosen(&status().await.expect("the agent reads it")) == [calendar.clone()]
        })
        .await;
        assert_eq!(
            waiting(&host).await,
            asked,
            "her own press asks her nothing"
        );

        // A press she signed for another call than the one the box runs is spent on that call,
        // which the device refuses: it neither runs as her nor waits for her. Her next press of
        // the box, signed for the call it runs, clears it, so the refused one changed nothing.
        let elsewhere = tilo_actions::remote::press_call(
            &tilo_actions::ActionAddress::new(&engine, "review"),
            &tilo_actions::remote::InvokeArgument::None,
        );
        let signer = Some(host.browser_key());
        let acted = window.act_for(&title, PageAction::Toggle, box_of, signer, Some(elsewhere));
        assert!(
            acted.await.is_ok(),
            "the page takes the act, signed as it is"
        );
        window.check(&title).await;
        eventually(&host, "her press clears the calendar", async || {
            chosen(&status().await.expect("the agent reads it")).is_empty()
        })
        .await;
        assert_eq!(
            waiting(&host).await,
            asked,
            "the refused press asks her nothing"
        );
        window.check(&title).await;
        eventually(&host, "her press chooses the calendar", async || {
            chosen(&status().await.expect("the agent reads it")) == [calendar.clone()]
        })
        .await;

        // Bo's signed press is decided as Bo, on his browser: Migrations drives this computer on
        // her grant, not his, so what his press asks of it waits for his yes, never hers.
        let member = tilo_workspace_join::Role::Editor;
        let (_, bo, bo_root) = host.other_member("Bo", host.workspace(), member).await;
        let capabilities = tilo_user_identity::DeviceCapabilities::member();
        let bos = host::certified(&bo_root, bo.user_public_key, "Bo's browser", capabilities);
        let bo_id = hex::encode(bo.user_public_key);
        let acted = window
            .act(&title, PageAction::Toggle, box_of, Some(bos))
            .await;
        assert!(acted.is_ok(), "{acted:?}");
        eventually(&host, "Bo's press asks Bo", async || {
            listed(&host).await.iter().any(|invocation| {
                invocation.status == InvocationStatus::Waiting
                    && invocation.person.as_deref() == Some(bo_id.as_str())
            })
        })
        .await;

        // Once she revokes her browser, its signed acts are refused.
        host.revoke(host.browser_key().1.device_public_key).await;
        let acted = window
            .act(&title, PageAction::Toggle, box_of, Some(host.browser_key()))
            .await;
        assert!(
            acted.is_err(),
            "a revoked device's act is refused: {acted:?}"
        );
    });
}

/// Wait until `done` answers true, as one step of a test waits: one that never does fails saying
/// what never happened and what the workspace ran meanwhile.
async fn eventually(host: &host::Host, what: &str, mut done: impl AsyncFnMut() -> bool) {
    let deadline = std::time::Instant::now() + STEP;
    while !done().await {
        if std::time::Instant::now() >= deadline {
            let ran = listed(host).await;
            panic!("{what} never happened: the workspace ran {ran:#?}");
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

/// How long one step of a test waits for what it did to show: long past what a step takes, and
/// short enough that a step that never ends says so before the test's own time runs out.
const STEP: Duration = Duration::from_secs(120);

/// How many calls wait for the person.
async fn waiting(host: &host::Host) -> usize {
    let listed = listed(host).await.into_iter();
    listed
        .filter(|invocation| invocation.status == InvocationStatus::Waiting)
        .count()
}

/// One app, two windows: a window opened after the app's process runs asks the device's engine
/// as the first did. The process starts with the first window; the second is an instance handed
/// to it, and what that instance's first call asks of the device must arrive there too.
#[test]
fn a_second_window_of_a_started_app_reaches_the_devices_engine() {
    host::run_with(&["migrate", "contacts"], |host| async move {
        host.install_app(MIGRATE).await;
        let home = PathBuf::from(std::env::var_os("HOME").expect("the test's home"));
        tilo_migrate::thunderbird::fixture::write_sample_profile(&home);
        host.daemon().serve_migrations();
        lets_migrate_drive_this_device(host.as_ref()).await;

        for window in 1..=2 {
            let list = Window {
                migration: None,
                host: std::sync::Arc::clone(&host),
            };
            list.shows("Bring something in").await;
            list.press("Bring something in").await;
            // The engine was asked: what it found is offered on the page it answers.
            let body = list.shows("Thunderbird on this computer").await;
            assert!(
                body.contains("A mail account on its server"),
                "window {window} shows what the device found: {body}"
            );
        }
    });
}

/// A page of an app this computer has, but the workspace was never told of, says the app could
/// not be opened, rather than refusing the page or waiting for a window that never comes: a
/// person on another device is offered only the apps the workspace runs.
#[test]
fn a_page_of_an_app_the_workspace_does_not_have_says_why() {
    host::run_with(&["migrate"], |host| async move {
        let list = Window {
            migration: None,
            host: std::sync::Arc::clone(&host),
        };
        list.shows("could not be opened").await;
    });
}

/// The keys a status says are chosen.
fn chosen(status: &Value) -> Vec<String> {
    status["chosen"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|key| key.as_str().map(str::to_owned))
        .collect()
}

/// How invocation `id` ended, asked of the dispatch until it has.
async fn ended(host: &host::Host, id: tilo_actions::InvocationId) -> InvocationUpdate {
    let deadline = tilo_test_env::hang_deadline();
    loop {
        let state = host.dispatch().observe(&host.caller(), &id);
        if let Some(state) = state.filter(InvocationState::is_terminal) {
            return state.update;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "invocation {id:?} never ends"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// What `answer` settles to, waited for as a page's session waits.
fn settled<T>(answer: tilo_actions::remote::Pending<T>) -> T {
    answer
        .wait_timeout(Duration::from_secs(60))
        .ok()
        .flatten()
        .expect("the page answers")
}

/// Each element on `body` the page acts on: its number (`data-p`), its opening tag, and the
/// words up to the next tag.
fn elements(body: &str) -> impl Iterator<Item = (u32, &str, &str)> {
    body.split('<').filter_map(|part| {
        let (tag, words) = part.split_once('>')?;
        let (_, number) = tag.split_once("data-p=\"")?;
        let number = number.split('"').next()?.parse().ok()?;
        Some((number, tag, words.trim()))
    })
}

/// The value of `name` in the opening tag `tag`.
fn attribute<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let (_, value) = tag.split_once(&format!(" {name}=\""))?;
    value.split('"').next()
}

/// The number of the button on `body` labelled `label`.
fn button_labelled(body: &str, label: &str) -> Option<u32> {
    let start = body
        .find(&format!(">{label}<"))
        .or_else(|| body.find(&format!("aria-label=\"{label}\"")))?;
    let before = &body[..start];
    let opening = before.rfind("<button")?;
    elements(&body[opening..])
        .next()
        .filter(|(_, tag, _)| tag.starts_with("button"))
        .map(|(number, _, _)| number)
}

/// The box of the item titled `title` on `body`: the checkbox named so, or the first one after
/// the title.
fn box_of(body: &str, title: &str) -> Option<u32> {
    checkbox(body, title).map(|(number, _)| number)
}

/// Whether the box of the item titled `title` is marked, when the page shows one.
fn checked(body: &str, title: &str) -> Option<bool> {
    checkbox(body, title).map(|(_, marked)| marked)
}

/// The box of the item titled `title` on `body`, and whether it is marked.
fn checkbox(body: &str, title: &str) -> Option<(u32, bool)> {
    if let Some((number, tag, _)) = elements(body)
        .find(|(_, tag, _)| is_box(tag) && attribute(tag, "aria-label") == Some(title))
    {
        return Some((number, marked(tag)));
    }
    // A row named by the title holds its box.
    if let Some(row) = body.find(&format!("aria-label=\"{title}\"")) {
        let (number, tag, _) = elements(&body[row..]).find(|(_, tag, _)| is_box(tag))?;
        return Some((number, marked(tag)));
    }
    // A box whose row the title names: the nearest before the title, else after it.
    let at = body.find(title)?;
    let before = elements(&body[..at])
        .filter(|(_, tag, _)| is_box(tag))
        .last();
    let after = || elements(&body[at..]).find(|(_, tag, _)| is_box(tag));
    let (number, tag, _) = before.or_else(after)?;
    Some((number, marked(tag)))
}

/// Whether the opening tag `tag` is a checkbox's.
fn is_box(tag: &str) -> bool {
    tag.contains("type=\"checkbox\"") || attribute(tag, "role") == Some("checkbox")
}

/// Whether the checkbox whose opening tag is `tag` is marked.
fn marked(tag: &str) -> bool {
    attribute(tag, "aria-checked") == Some("true") || tag.contains(" checked")
}
