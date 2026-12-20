//! The records of the tilolang apps built into this build, served on this device to whoever the
//! device's dispatch admits: a hosted agent's tools, a person's `tilo do`, a view's button.
//!
//! Such an app (tl Chat, Tasks) is no catalogue app and no installed package, so no window of it
//! answers for its record where nobody has it open. Each is registered under its app id, the
//! provider a call on its record names, with the application whose grants decide its
//! actions ([`register`]). The dispatch admits a call against the workspace's policy, asks the
//! person where the action's contract says so, and hands it here; this decides each page and
//! call again by search's read decision ([`Workspaces::may_read_record`]), lists what the record
//! publishes, as the person the caller acts for reads it, and runs the published action through
//! the app's own package: a read answers the core read as that person reads it (a direct
//! conversation's messages only for its people), and a write lands stamped with the caller as its
//! invoker ([`Workspaces::apply_record_action`]).

use std::sync::{Arc, OnceLock};

use serde_json::Map;
use tilo_actions::remote::admitted::settled;
use tilo_actions::remote::{
    ActionCallError, ActionProvider, Admitted, Caller, CataloguePage, CatalogueQuery,
    InvocationReceipt, InvocationState, InvokeArgument, InvokeRequest, Outcome, Pending, pending,
};
use tilo_actions::{ActionContext, ActionFailure, ActionInvoker, OperationKind};

use super::{RecordCall, built_in_apps, member};
use tilo_workspace_service::workspaces::DocumentRoute;
use tilo_workspace_service::workspaces::Workspaces;
use tilo_workspace_service::workspaces::providers::Reach;

/// One built-in app's records, as this device serves them.
#[derive(Clone)]
pub(crate) struct BuiltInRecords {
    workspaces: Workspaces,
    /// The app, as its package and its records name it.
    app: &'static str,
    /// Where a write waits for the workspace to take it.
    runtime: tokio::runtime::Handle,
}

/// The built-in apps, each the provider its records are called by, named once: a registration
/// keeps them for as long as the process runs.
fn names() -> &'static [&'static str] {
    static NAMES: OnceLock<Vec<&'static str>> = OnceLock::new();
    NAMES.get_or_init(|| {
        built_in_apps()
            .into_iter()
            .map(|app| &*Box::leak(app.into_boxed_str()))
            .collect()
    })
}

/// Serve the records of every app built into this build on this device from now on, each
/// decided by the grants of its own app.
///
/// # Panics
/// Called outside a reactor: a record's writes wait on the one it was registered on.
pub fn register(workspaces: &Workspaces) {
    let runtime = tokio::runtime::Handle::current();
    let providers = workspaces.providers();
    for app in names() {
        providers.provide(
            app,
            app,
            Reach::Devices,
            Arc::new(BuiltInRecords {
                workspaces: workspaces.clone(),
                app,
                runtime: runtime.clone(),
            }),
        );
    }
}

impl BuiltInRecords {
    /// The app's record of `workspace`.
    fn route(&self, workspace: &str) -> DocumentRoute {
        DocumentRoute {
            app_id: self.app.to_owned(),
            cluster_id: workspace.to_owned(),
            document: String::new(),
        }
    }

    /// What the record publishes, as the person `caller` acts for reads it: an agent's person,
    /// or the person themselves.
    fn rows(&self, caller: &Caller) -> Vec<tilo_actions::remote::CatalogueRow> {
        let (Some(workspace), Some(person)) = (caller.workspace(), person_of(caller)) else {
            return Vec::new();
        };
        self.workspaces
            .record_rows(workspace, &self.route(workspace), &person)
            .unwrap_or_default()
    }

    /// Run `request`, which the dispatch admitted for `caller`, through the app's package.
    fn start(&self, caller: &Caller, request: &InvokeRequest) -> Result<Pending<Outcome>, String> {
        let workspace = caller
            .workspace()
            .ok_or("a record is changed in a workspace")?
            .to_owned();
        let person = person_of(caller).ok_or("a record is read as a person")?;
        let address = request.target.address.clone();
        let arguments = match &request.argument {
            InvokeArgument::Json(arguments) => arguments.clone(),
            InvokeArgument::None => Map::new(),
            InvokeArgument::Text(_) => return Err("a record's action takes named arguments".into()),
        };
        let mut invoker =
            ActionInvoker::admitted(caller.acting()).named(caller.agent_name().map(str::to_owned));
        // The program this device's daemon launched for the person who holds this app's
        // connection: the broker verified its attestation before the call reached here, so the
        // record's code may tell it apart from that person pressing in the app's window.
        invoker.holds_connection = caller.launched_for_holder(self.app);
        // Correlate every admitted call with its own writes, including calls
        // made locally. Only the actual signature can attest who requested it.
        let mut context: ActionContext = request.context.clone().unwrap_or_default();
        context.source_invocation = Some(request.invocation);
        context.signed = tilo_actions::remote::SignedCall::of(request).map(Box::new);
        let (records, caller) = (self.clone(), caller.clone());
        let (done, outcome) = pending();
        self.runtime.spawn(async move {
            let applied = records
                .apply(
                    &workspace,
                    &person,
                    &caller,
                    (&address, &arguments),
                    (&invoker, &context),
                )
                .await;
            done.complete(applied.map_err(|message| {
                Box::new(ActionFailure {
                    code: "record_action_failed".into(),
                    message,
                    details: None,
                    retryable: false,
                })
            }));
        });
        Ok(outcome)
    }

    /// Run the action at `address` with `arguments` as `caller`, who acts for `person`: what the
    /// record publishes is decided by the app's package.
    async fn apply(
        &self,
        workspace: &str,
        person: &str,
        caller: &Caller,
        (address, arguments): (
            &tilo_actions::ActionAddress,
            &Map<String, serde_json::Value>,
        ),
        (invoker, context): (&ActionInvoker, &ActionContext),
    ) -> Result<tilo_actions::ActionOutput, String> {
        self.workspaces
            .may_read_record(caller, workspace, self.app, "")
            .await
            .map_err(|refused| refused.to_string())?;
        // The action is read where its address says, by running the app's program as a page is
        // read ([`Self::query`]): never every row of the record.
        let offered = {
            let (records, workspace, person) =
                (self.clone(), workspace.to_owned(), person.to_owned());
            let query = tilo_actions::remote::CatalogueQuery {
                target: Some(address.clone()),
                max_results: 1,
                ..tilo_actions::remote::CatalogueQuery::default()
            };
            tokio::task::spawn_blocking(move || {
                records.workspaces.record_page(
                    &workspace,
                    &records.route(&workspace),
                    &person,
                    &query,
                )
            })
            .await
            .map_err(|error| error.to_string())?
        };
        let descriptor = offered
            .into_iter()
            .flat_map(|page| page.rows)
            .filter_map(|row| row.action)
            .find(|action| &action.address == address)
            .ok_or_else(|| format!("{} publishes no {}", self.app, address.encode()))?;
        let read = descriptor.kind == OperationKind::View
            || descriptor.contract.kind == tilo_actions::ActionKind::Read;
        self.workspaces
            .apply_record_action(
                workspace,
                RecordCall {
                    app: self.app,
                    viewer: member(tilo_actions::MemberId::person(person.to_owned())),
                    invoker,
                    caller,
                    context,
                    address: &descriptor.address,
                    arguments,
                    read,
                },
            )
            .await
            .map_err(|error| error.to_string())
    }
}

/// The person `caller` acts for: the person an agent works for, or the person calling.
fn person_of(caller: &Caller) -> Option<String> {
    let acting = caller.acting();
    acting
        .acted_for_person()
        .or_else(|| acting.person_id())
        .map(str::to_owned)
}

// Missing scope and a stopped reader reveal the same thing. Return an error even
// for an exact lookup, whose caller may otherwise treat no rows as no such item.
fn unavailable() -> ActionCallError {
    ActionCallError::unavailable("The record could not be listed.")
}

fn page_scope(caller: &Caller) -> Result<(String, String), ActionCallError> {
    caller
        .workspace()
        .map(str::to_owned)
        .zip(person_of(caller))
        .ok_or_else(unavailable)
}

pub(super) fn provider_page(
    app: &str,
    page: Option<CataloguePage>,
) -> Result<CataloguePage, ActionCallError> {
    // A record knows its package, but only its registered provider
    // owns the route. Certified dispatches discard anonymous rows.
    let mut page = page.ok_or_else(unavailable)?;
    for row in &mut page.rows {
        if row.provider.is_empty() && row.app_id == app {
            app.clone_into(&mut row.provider);
        }
    }
    Ok(page)
}

impl ActionProvider for BuiltInRecords {
    fn query(
        &self,
        caller: &Caller,
        query: CatalogueQuery,
    ) -> Pending<Result<CataloguePage, ActionCallError>> {
        // A page of what the record publishes, as the person the caller acts for reads it: the
        // rows the query admits from its cursor on, never every row of the record at once. The
        // record's root is made by installing the app, never by reading it.
        let (workspace, person) = match page_scope(caller) {
            Ok(scope) => scope,
            Err(error) => return Pending::ready(Err(error)),
        };
        let (records, caller) = (self.clone(), caller.clone());
        let (done, page) = pending();
        self.runtime.spawn(async move {
            if let Err(refused) = records
                .workspaces
                .may_read_record(&caller, &workspace, records.app, "")
                .await
            {
                done.complete(Err(refused));
                return;
            }
            // The page is read by running the app's program, whose reads can wait for the
            // workspace: on a thread of the blocking pool, never on the runtime's own thread,
            // where a task waiting for the same workspace could then never run.
            let app = records.app;
            let page = tokio::task::spawn_blocking(move || {
                records.workspaces.record_page(
                    &workspace,
                    &records.route(&workspace),
                    &person,
                    &query,
                )
            })
            .await
            .unwrap_or_else(|stopped| {
                if stopped.is_panic() {
                    std::panic::resume_unwind(stopped.into_panic());
                }
                None
            });
            done.complete(provider_page(app, page));
        });
        page
    }

    fn invoke(
        &self,
        caller: &Caller,
        request: InvokeRequest,
    ) -> Pending<Result<InvocationReceipt, ActionCallError>> {
        self.run(caller, request, Admitted::default())
    }

    fn run(
        &self,
        caller: &Caller,
        request: InvokeRequest,
        _admitted: Admitted,
    ) -> Pending<Result<InvocationReceipt, ActionCallError>> {
        settled(request.invocation, self.start(caller, &request))
    }

    fn observe(
        &self,
        _caller: &Caller,
        _id: &tilo_actions::InvocationId,
    ) -> Option<InvocationState> {
        None
    }

    fn cancel(
        &self,
        _caller: &Caller,
        _id: &tilo_actions::InvocationId,
    ) -> Pending<Result<(), ActionCallError>> {
        Pending::ready(Err(ActionCallError::UnknownInvocation))
    }
}

/// Calling a built-in app's actions the way a person's `tilo do` or an agent's turn does, for
/// the tests of what reads the record afterwards.
pub mod calls {
    #![allow(clippy::expect_used, reason = "a fixture failing is its test failing")]

    use super::{Admitted, BuiltInRecords, Caller, InvokeArgument, InvokeRequest, Workspaces};

    /// Run the first `action` `app`'s record offers `caller`, with `arguments`, through the
    /// provider the dispatch hands the app's calls to: what it answered, or why not.
    ///
    /// # Errors
    /// The record offers `caller` no such action, or `arguments` is not an object.
    pub async fn call(
        workspaces: &Workspaces,
        caller: &Caller,
        app: &'static str,
        action: &str,
        arguments: serde_json::Value,
    ) -> Result<tilo_actions::ActionOutput, String> {
        let records = BuiltInRecords {
            workspaces: workspaces.clone(),
            app,
            runtime: tokio::runtime::Handle::current(),
        };
        let workspace = caller.workspace().expect("a caller in a workspace");
        workspaces.root_app(workspace, app, None).await?;
        let offered: Vec<_> = records
            .rows(caller)
            .into_iter()
            .filter_map(|row| row.action)
            .collect();
        let Some(address) = offered
            .iter()
            .find(|offered| offered.address.action == action)
            .map(|offered| offered.address.clone())
        else {
            return Err(format!(
                "{app} offers {action}: {:?}",
                offered.iter().map(|o| &o.address).collect::<Vec<_>>()
            ));
        };
        let serde_json::Value::Object(arguments) = arguments else {
            return Err("arguments are an object".to_owned());
        };
        let request = InvokeRequest {
            asks: false,
            invocation: tilo_actions::InvocationId::new(),
            target: tilo_actions::remote::RemoteActionTarget {
                provider: app.to_owned(),
                address,
            },
            argument: InvokeArgument::Json(arguments),
            context: None,
            confirmation: None,
            revision: None,
            on_behalf_of: None,
            wait_ms: None,
            appearance: None,
            signed: None,
        };
        let served = workspaces
            .providers()
            .get(app)
            .expect("the app's records are served on this device");
        let receipt = served
            .answers
            .run(caller, request, Admitted::default())
            .await
            .ok_or("the call was dropped")?
            .map_err(|error| error.to_string())?;
        match receipt.status {
            tilo_actions::remote::ReceiptStatus::Completed { output } => Ok(output),
            other => Err(format!("{other:?}")),
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        reason = "in a test these are the assertion, not a hazard"
    )]

    use super::*;
    use crate::records::{Package, built_in, with_tl_record};
    use tilo_action_policy::{Answer, Grant, Grantee, TreePath};
    use tilo_action_types::KindSet;
    use tilo_actions::remote::ReceiptStatus;
    use tilo_workspace_service::workspaces::fixtures::{
        guest_device, hosting_device, record_grants, release, revoke_grants, signed_by, test_host,
    };

    #[test]
    fn record_page_missing_scope_and_interruption_give_the_same_answer() {
        let missing = provider_page("so.tilo.tasks", None).unwrap_err();
        assert!(matches!(missing, ActionCallError::Unavailable { .. }));
        let caller = Caller::local_person("ada");
        assert_eq!(page_scope(&caller).unwrap_err(), missing);
        assert_eq!(
            page_scope(&Caller::local_app("so.tilo.notes").in_workspace("harbour")).unwrap_err(),
            missing
        );
        assert_eq!(
            page_scope(&caller.in_workspace("harbour")).unwrap(),
            ("harbour".to_owned(), "ada".to_owned())
        );
    }

    const CHAT: &str = "so.tilo.chat";
    const DISCUSSION: &str = "so.tilo.lang.discussion";
    const TASKS: &str = "so.tilo.tasks";
    /// Chat's root — its conversations — by the id its declaration keeps.
    /// Discussion's root — its comments — by the id its declaration keeps, and the first action
    /// it offers on the whole of its record.
    const DISCUSSION_ROOT: &str = "tl:so.tilo.lang.discussion:root-d6k3e7fz";
    const DISCUSSION_FIRST: &str = "comment";

    /// `app`'s surface, declared as the device that runs the app names it, so a write to its
    /// record is judged by the types this build carries.
    fn declare(workspaces: &Workspaces, app: &str) {
        let packages = built_in(app).unwrap().expect("the app is built in");
        workspaces.declare_package_surface(
            app,
            &packages.surface(app).expect("the app declares its surface"),
        );
    }

    /// Chat's surface, declared as the device that runs the app names it, so a write to its
    /// record is judged by the types this build carries.
    fn declare_chat(workspaces: &Workspaces) {
        declare(workspaces, CHAT);
    }

    fn records(workspaces: &Workspaces) -> BuiltInRecords {
        BuiltInRecords {
            workspaces: workspaces.clone(),
            app: CHAT,
            runtime: tokio::runtime::Handle::current(),
        }
    }

    /// The `write_to` tl Chat offers `caller`, asked to tell `who` the words `body`.
    async fn write_to(
        records: &BuiltInRecords,
        caller: &Caller,
        who: &tilo_actions::MemberId,
        body: &str,
    ) -> InvokeRequest {
        // What a caller is offered is read once the record has its root, as a query reads it.
        records
            .workspaces
            .root_app(caller.workspace().unwrap(), CHAT, None)
            .await
            .expect("Chat's root is made");
        let offered: Vec<_> = records
            .rows(caller)
            .into_iter()
            .filter_map(|row| row.action)
            .collect();
        let write_to = offered
            .iter()
            .find(|action| action.address.action == "write_to")
            .unwrap_or_else(|| {
                panic!(
                    "Chat's actions are offered: {:?}",
                    offered.iter().map(|a| &a.address).collect::<Vec<_>>()
                )
            });
        let Ok(serde_json::Value::Object(arguments)) =
            serde_json::to_value(serde_json::json!({ "who": who, "body": body }))
        else {
            panic!("arguments are an object");
        };
        InvokeRequest {
            asks: false,
            invocation: tilo_actions::InvocationId::new(),
            target: tilo_actions::remote::RemoteActionTarget {
                provider: CHAT.to_owned(),
                address: write_to.address.clone(),
            },
            argument: InvokeArgument::Json(arguments),
            context: None,
            confirmation: None,
            revision: None,
            on_behalf_of: None,
            wait_ms: None,
            appearance: None,
            signed: None,
        }
    }

    /// Run `request` as `caller` through the provider the dispatch hands tl Chat's calls to.
    async fn run(
        workspaces: &Workspaces,
        caller: &Caller,
        request: InvokeRequest,
    ) -> Result<tilo_actions::ActionOutput, String> {
        run_app(workspaces, caller, CHAT, request).await
    }

    /// [`run`] at the provider the dispatch hands `app`'s calls to.
    async fn run_app(
        workspaces: &Workspaces,
        caller: &Caller,
        app: &str,
        request: InvokeRequest,
    ) -> Result<tilo_actions::ActionOutput, String> {
        let provider = workspaces
            .providers()
            .get(app)
            .expect("the app's records are served on this device");
        let receipt = provider
            .answers
            .run(caller, request, Admitted::default())
            .await
            .ok_or("the call was dropped")?
            .map_err(|error| error.to_string())?;
        match receipt.status {
            ReceiptStatus::Completed { output } => Ok(output),
            other => Err(format!("{other:?}")),
        }
    }

    /// The versions of the record's resources `write_to` made that `person` may read, as its
    /// history lists them.
    fn written(workspaces: &Workspaces, workspace: &str, person: &str) -> Vec<serde_json::Value> {
        let route = DocumentRoute {
            app_id: CHAT.to_owned(),
            cluster_id: workspace.to_owned(),
            document: String::new(),
        };
        // History keeps the id Chat's declaration gives each action that wrote, which a rename
        // leaves alone: `write_to` writes through the actions it runs, finding the conversation
        // with the person and sending to it.
        let chat = built_in(CHAT).unwrap().expect("Chat is built in");
        workspaces
            .record_changes(workspace, &route, person)
            .unwrap_or_default()
            .into_iter()
            .filter(|version| {
                version["action"]
                    .as_str()
                    .and_then(|id| chat.action_name(id))
                    .is_some_and(|name| {
                        ["write_to", "message_person", "send"].contains(&name.as_str())
                    })
            })
            .collect()
    }

    /// Everything `caller` is offered of tl Chat's record, as text to look for words in.
    fn seen(records: &BuiltInRecords, caller: &Caller) -> String {
        serde_json::to_string(&records.rows(caller)).unwrap()
    }

    /// The workspace denies `person`'s agent `scout` everything in it.
    async fn deny_the_agent(workspaces: &Workspaces, workspace: &str, person: &str) {
        tilo_workspace_service::workspaces::fixtures::record_grants(
            workspaces,
            workspace,
            &[tilo_action_policy::Grant::new(
                "scout-denied",
                tilo_action_policy::Grantee::agent("scout", person.to_owned()),
                TreePath::workspace(workspace).rest(),
                KindSet::ALL,
                Answer::Deny,
                tilo_action_policy::Grantee::person(person.to_owned()),
            )],
        )
        .await;
    }

    /// The workspace grants `person`'s agent `scout` their undoable writes in it.
    async fn grant_the_agent(workspaces: &Workspaces, workspace: &str, person: &str) {
        tilo_workspace_service::workspaces::fixtures::record_grants(
            workspaces,
            workspace,
            &[tilo_action_policy::Grant::new(
                "scout-delegated",
                tilo_action_policy::Grantee::agent("scout", person.to_owned()),
                TreePath::workspace(workspace),
                KindSet::READ_UNDOABLE,
                Answer::Allow,
                tilo_action_policy::Grantee::person(person.to_owned()),
            )],
        )
        .await;
    }

    /// Every app built in is served under its own provider, the ones compiled before another of
    /// their group (Discussion, Notes and Contacts, before Tasks) as much as the last; and
    /// installing one in a fresh workspace makes its root, empty, so what it offers on its whole
    /// is offered before anyone opened it: Discussion's `comment` at
    /// `so.tilo.lang.discussion`, where a first comment made from a task lands.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn an_installed_apps_root_actions_are_offered_and_a_first_comment_on_a_task_lands() {
        let dir = tempfile::tempdir().unwrap();
        let (key, owner) = hosting_device();
        let server = test_host(dir.path(), &key, &owner).await;
        let workspaces = server.workspaces().clone();
        workspaces
            .provide_tilolang(crate::host())
            .expect("the build's tilolang apps declare their surfaces");
        tilo_app_host::test_support::decide_record_reads(&workspaces);
        let workspace = workspaces.create("Team").await.unwrap().workspace;
        register(&workspaces);
        for app in [
            "so.tilo.chat",
            "so.tilo.discord",
            "so.tilo.clocks",
            DISCUSSION,
            "so.tilo.notes",
            "so.tilo.contacts",
            TASKS,
        ] {
            assert!(
                workspaces.providers().get(app).is_some(),
                "{app}'s records are served on this device"
            );
        }

        // The person installs Discussion in the workspace, through its governance.
        let caller = Caller::authenticated(owner.user_public_key, owner.device_public_key)
            .in_workspace(workspace.clone());
        install(
            &workspaces,
            &tilo_workspace_service::service::local_caller(&owner).in_workspace(workspace.clone()),
            DISCUSSION,
        )
        .await;

        // Its root is there from the install on: what it publishes is read without making one.
        let discussion = BuiltInRecords {
            workspaces: workspaces.clone(),
            app: DISCUSSION,
            runtime: tokio::runtime::Handle::current(),
        };
        let offered = {
            let caller = caller.clone();
            tokio::task::spawn_blocking(move || discussion.rows(&caller))
                .await
                .unwrap()
        };
        assert!(
            offered
                .iter()
                .filter_map(|row| row.action.as_ref())
                .any(|action| action.address.action == "comment"),
            "Discussion offers comment on its whole from its install: {offered:?}"
        );

        // A first comment, made from a task, goes through Discussion's own provider.
        a_comment_on_a_new_task_lands(&workspaces, &caller).await;
        server.shutdown().await;
    }

    /// An app installed through the workspace's own install has its root from that install: the
    /// page a call asks for the action on its whole finds it where its address says, and the
    /// call runs. Discussion is no fleet app, so nothing roots it before the install.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    #[allow(
        clippy::too_many_lines,
        reason = "one scenario, end to end, reads as one test"
    )]
    async fn an_install_makes_the_root_a_page_of_one_action_finds() {
        let dir = tempfile::tempdir().unwrap();
        let (key, owner) = hosting_device();
        let server = test_host(dir.path(), &key, &owner).await;
        let workspaces = server.workspaces().clone();
        workspaces
            .provide_tilolang(crate::host())
            .expect("the build's tilolang apps declare their surfaces");
        tilo_app_host::test_support::decide_record_reads(&workspaces);
        let workspace = workspaces.create("Team").await.unwrap().workspace;
        register(&workspaces);
        let caller = Caller::authenticated(owner.user_public_key, owner.device_public_key)
            .in_workspace(workspace.clone());
        let person = hex::encode(owner.user_public_key);
        install(&workspaces, &caller, DISCUSSION).await;
        let address = tilo_actions::ActionAddress::new(DISCUSSION_ROOT, DISCUSSION_FIRST);
        let route = DocumentRoute {
            app_id: DISCUSSION.to_owned(),
            cluster_id: workspace.clone(),
            document: String::new(),
        };
        let discussion = || BuiltInRecords {
            workspaces: workspaces.clone(),
            app: DISCUSSION,
            runtime: tokio::runtime::Handle::current(),
        };
        let offered = {
            let (records, caller) = (discussion(), caller.clone());
            tokio::task::spawn_blocking(move || records.rows(&caller))
                .await
                .unwrap()
        };
        assert!(
            offered
                .iter()
                .filter_map(|row| row.action.as_ref())
                .any(|action| action.address == address),
            "the whole record offers the action the install made the root for: {offered:?}"
        );
        let page = |query: &tilo_actions::remote::CatalogueQuery| {
            workspaces
                .record_page(&workspace, &route, &person, query)
                .expect("the record reads")
        };
        let offers = |page: tilo_actions::remote::CataloguePage| {
            page.rows
                .into_iter()
                .filter_map(|row| row.action)
                .any(|action| action.address == address)
        };
        let target_page = page(&tilo_actions::remote::CatalogueQuery {
            target: Some(address.clone()),
            max_results: 1,
            ..tilo_actions::remote::CatalogueQuery::default()
        });
        assert!(
            offers(target_page.clone()),
            "the install leaves the root the action stands on: {target_page:?}, the whole \
             record offering {:?}",
            offered
                .iter()
                .filter_map(|row| row.action.as_ref())
                .map(|action| action.address.encode())
                .collect::<Vec<_>>()
        );

        // The call the lookup answers runs, and the comment it made stands in the record.
        let request = InvokeRequest {
            asks: false,
            invocation: tilo_actions::InvocationId::new(),
            target: tilo_actions::remote::RemoteActionTarget {
                provider: DISCUSSION.to_owned(),
                address,
            },
            argument: InvokeArgument::Json(
                serde_json::json!({ "text": "The standup notes are ready." })
                    .as_object()
                    .unwrap()
                    .clone(),
            ),
            context: None,
            confirmation: None,
            revision: None,
            on_behalf_of: None,
            wait_ms: None,
            appearance: None,
            signed: None,
        };
        run_app(&workspaces, &caller, DISCUSSION, request)
            .await
            .expect("the call finds Discussion's comment on its root");
        let discussed = {
            let records = BuiltInRecords {
                workspaces: workspaces.clone(),
                app: DISCUSSION,
                runtime: tokio::runtime::Handle::current(),
            };
            let caller = caller.clone();
            tokio::task::spawn_blocking(move || records.rows(&caller))
                .await
                .unwrap()
        };
        assert!(
            serde_json::to_string(&discussed)
                .unwrap()
                .contains("The standup notes are ready."),
            "the comment the call made stands in the record: {discussed:?}"
        );
        server.shutdown().await;
    }

    /// The person at `caller` installs `app` in the workspace `caller` is in, through its
    /// governance, naming the surface this build's package of it carries: what the install makes
    /// of the app's whole is there from the install on, its writes judged by that surface.
    async fn install(workspaces: &Workspaces, caller: &Caller, app: &str) {
        let package = release(app).expect("a release of the built-in app");
        assert!(!package.surface.is_empty(), "the app's surface is declared");
        let installed = workspaces
            .device_actions()
            .invoke(
                caller,
                InvokeRequest {
                    asks: false,
                    invocation: tilo_actions::InvocationId::new(),
                    target: tilo_actions::remote::RemoteActionTarget::workspace_governance(
                        caller.workspace().unwrap(),
                        "install-app",
                    ),
                    argument: InvokeArgument::Json(
                        serde_json::to_value(package)
                            .unwrap()
                            .as_object()
                            .unwrap()
                            .clone(),
                    ),
                    context: None,
                    confirmation: None,
                    revision: None,
                    on_behalf_of: None,
                    wait_ms: None,
                    appearance: None,
                    signed: None,
                },
            )
            .await
            .expect("the install is answered")
            .expect("the workspace installs the app");
        assert!(
            matches!(installed.status, ReceiptStatus::Completed { .. }),
            "the workspace runs {app}: {installed:?}"
        );
    }

    /// The person at `caller` makes a task, and a first comment on it: the comment goes through
    /// Discussion's own provider, and it names the comment it made.
    async fn a_comment_on_a_new_task_lands(workspaces: &Workspaces, caller: &Caller) {
        let made = calls::call(
            workspaces,
            caller,
            TASKS,
            "new_task",
            serde_json::json!({ "title": "Water the plants" }),
        )
        .await
        .expect("a task is made");
        let task = made
            .resources
            .iter()
            .find_map(|made| made.strip_prefix(&format!("tl:{TASKS}:")))
            .unwrap_or_else(|| panic!("the task made is named: {made:?}"))
            .to_owned();
        let about = tilo_actions::params::MadeFrom {
            resource: task,
            kind: "tl.so.tilo.tasks.Task".to_owned(),
        };
        let comment = calls::call(
            workspaces,
            caller,
            DISCUSSION,
            "comment",
            serde_json::json!({
                "text": "Looks good",
                (tilo_actions::params::FROM_ARGUMENT): about.to_json(),
            }),
        )
        .await
        .expect("the first comment on the task lands");
        assert!(
            comment
                .resources
                .iter()
                .any(|made| made.starts_with(&format!("tl:{DISCUSSION}:"))),
            "the comment it made is named: {comment:?}"
        );
    }

    /// tl Chat's record, which no window holds open on a server, is offered to its person and
    /// written as theirs through the provider the dispatch hands a call to: what an agent's
    /// reply and a person's `tilo do` reach.
    #[tokio::test]
    async fn a_built_in_apps_record_is_offered_and_written_with_no_window_open() {
        let dir = tempfile::tempdir().unwrap();
        let (key, owner) = hosting_device();
        let server = test_host(dir.path(), &key, &owner).await;
        let workspaces = server.workspaces().clone();
        workspaces
            .provide_tilolang(crate::host())
            .expect("the build's tilolang apps declare their surfaces");
        tilo_app_host::test_support::decide_record_reads(&workspaces);
        declare_chat(&workspaces);
        let workspace = workspaces.create("Team").await.unwrap().workspace;
        register(&workspaces);

        let chat = workspaces
            .providers()
            .get(CHAT)
            .expect("tl Chat's records are served on this device");
        assert_eq!(
            &*chat.app, "so.tilo.chat",
            "decided by tl Chat's own grants"
        );
        assert_eq!(chat.reach, Reach::Devices);

        let caller = Caller::authenticated(owner.user_public_key, owner.device_public_key)
            .in_workspace(workspace.clone());
        let person = hex::encode(owner.user_public_key);
        grant_the_agent(&workspaces, &workspace, &person).await;
        let agent = tilo_actions::MemberId::agent("scout", person);
        let request = write_to(&records(&workspaces), &caller, &agent, "The plan is ready").await;
        let output = run(&workspaces, &caller, request)
            .await
            .expect("the write lands");
        assert!(
            !output.resources.is_empty(),
            "the conversation it wrote in is named: {output:?}"
        );

        // The recipient was valid when the caller prepared this request.
        let records = records(&workspaces);
        let pending = write_to(&records, &caller, &agent, "After revocation").await;
        revoke_grants(
            &workspaces,
            &workspace,
            &[tilo_action_policy::GrantId::new("scout-delegated")],
        )
        .await;
        let refusal = run(&workspaces, &caller, pending)
            .await
            .expect_err("the provider rechecks agent membership at delivery");
        assert!(refusal.contains("not in this workspace"), "{refusal}");
        assert!(!seen(&records, &caller).contains("After revocation"));
        server.shutdown().await;
    }

    /// A device that keeps `app`'s long-lived connection, as the daemon's apps do: installed,
    /// given what it needs, on power, its program's starts counted. `package` is the package of
    /// it this device installed, `None` for an app the build carries.
    struct Connected {
        app: &'static str,
        package: Option<Package>,
        started: std::sync::Mutex<Vec<String>>,
    }

    impl tilo_workspace_service::work::HostConnections for Connected {
        fn connections(&self) -> Vec<(String, Vec<String>)> {
            vec![(self.app.to_owned(), Vec::new())]
        }
        fn installed(&self, app: &str) -> bool {
            app == self.app
        }
        fn gives(&self, _: &str, _: &str, _: &str) -> bool {
            true
        }
        fn on_power(&self) -> bool {
            true
        }
        fn start<'a>(
            &'a self,
            workspace: &'a str,
            _: &'a str,
            _: &'a str,
        ) -> std::pin::Pin<
            Box<
                dyn std::future::Future<
                        Output = Result<(), tilo_workspace_service::work::StartRefusal>,
                    > + Send
                    + 'a,
            >,
        > {
            self.started.lock().unwrap().push(workspace.to_owned());
            Box::pin(async { Ok(()) })
        }
        fn runs(&self, workspace: &str, _: &str) -> bool {
            self.started.lock().unwrap().iter().any(|w| w == workspace)
        }
        fn stop(&self, _: &str, _: &str) {}
        fn package(&self, _: &str, app: &str) -> Option<Package> {
            self.package.clone().filter(|_| app == self.app)
        }
    }

    /// A built-in app whose program keeps a connection reaches its own record from its first
    /// moment, before any window of it opened or anyone installed it in the workspace: the
    /// device that takes the connection's turn makes the record's root as it takes it, so what
    /// the app publishes on its whole is offered, and the record's change is there to be read.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn the_device_taking_an_apps_connection_makes_its_record_before_the_program_starts() {
        let dir = tempfile::tempdir().unwrap();
        let (key, owner) = hosting_device();
        let server = test_host(dir.path(), &key, &owner).await;
        let workspaces = server.workspaces().clone();
        workspaces
            .provide_tilolang(crate::host())
            .expect("the build's tilolang apps declare their surfaces");
        tilo_app_host::test_support::decide_record_reads(&workspaces);
        declare_chat(&workspaces);
        let workspace = workspaces.create("Team").await.unwrap().workspace;
        register(&workspaces);
        workspaces.run_connections(Arc::new(Connected {
            app: CHAT,
            package: None,
            started: std::sync::Mutex::default(),
        }));
        let caller = Caller::authenticated(owner.user_public_key, owner.device_public_key)
            .in_workspace(workspace.clone());
        let route = DocumentRoute {
            app_id: CHAT.to_owned(),
            cluster_id: workspace.clone(),
            document: String::new(),
        };
        let person = hex::encode(owner.user_public_key);
        assert!(
            workspaces
                .record_changes(&workspace, &route, &person)
                .unwrap_or_default()
                .is_empty(),
            "nothing made Chat's record yet"
        );

        tilo_workspace_service::work::hold_connection(&workspaces, &workspace, CHAT, true)
            .await
            .expect("the person holds the app's connection");
        let turn = tilo_workspace_service::work::Turn::connection(CHAT.to_owned(), Vec::new());
        let order = tilo_workspace_service::work::Order {
            server_grace: std::time::Duration::ZERO,
            other_grace: std::time::Duration::ZERO,
        };
        let claim =
            tilo_workspace_service::work::takes_turn_in(&workspaces, &workspace, &turn, order)
                .await
                .unwrap_or_else(|not| panic!("this device takes Chat's connection: {not:?}"));

        assert!(
            !workspaces
                .record_changes(&workspace, &route, &person)
                .unwrap_or_default()
                .is_empty(),
            "the record's root is there for the program to read and watch"
        );
        let offered = records(&workspaces)
            .query(&caller, tilo_actions::remote::CatalogueQuery::default())
            .await
            .expect("the page is answered")
            .expect("the record reads");
        assert!(
            offered
                .rows
                .iter()
                .filter_map(|row| row.action.as_ref())
                .any(|action| action.address.action == "write_to"),
            "Chat offers write_to on its whole: {:?}",
            offered.rows
        );
        claim.release().await;
        server.shutdown().await;
    }

    /// The program of an app's connection, which the daemon launched with no window open, reads
    /// and writes its record as the person who holds the connection: the person of the device
    /// whose claim took the turn. A second member holding it reads only what that member may,
    /// and the app with nobody behind it reads nothing.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn a_connections_program_reads_and_writes_as_the_person_who_holds_it() {
        let dir = tempfile::tempdir().unwrap();
        let (key, owner) = hosting_device();
        let server = test_host(dir.path(), &key, &owner).await;
        let workspaces = server.workspaces().clone();
        workspaces
            .provide_tilolang(crate::host())
            .expect("the build's tilolang apps declare their surfaces");
        tilo_app_host::test_support::decide_record_reads(&workspaces);
        declare_chat(&workspaces);
        let workspace = workspaces.create("Team").await.unwrap().workspace;
        register(&workspaces);
        let records = records(&workspaces);
        let cy_root = ed25519_dalek::SigningKey::from_bytes(&[3; 32]);
        workspaces
            .add_member(
                &workspace,
                &owner,
                tilo_workspace_service::workspaces::AddMemberRequest {
                    request_id: [9; 32],
                    user_public_key: cy_root.verifying_key().to_bytes(),
                    place: tilo_workspace_service::workspaces::MemberPlace::Role(
                        tilo_action_policy::Role::Viewer,
                    ),
                    name: Some("Cy".into()),
                },
            )
            .await
            .expect("the owner adds Cy");
        workspaces.run_connections(Arc::new(Connected {
            app: CHAT,
            package: None,
            started: std::sync::Mutex::default(),
        }));

        tilo_workspace_service::work::hold_connection(&workspaces, &workspace, CHAT, true)
            .await
            .expect("the person holds the app's connection");
        let turn = tilo_workspace_service::work::Turn::connection(CHAT.to_owned(), Vec::new());
        let order = tilo_workspace_service::work::Order {
            server_grace: std::time::Duration::ZERO,
            other_grace: std::time::Duration::ZERO,
        };
        let claim =
            tilo_workspace_service::work::takes_turn_in(&workspaces, &workspace, &turn, order)
                .await
                .unwrap_or_else(|not| panic!("this device takes Chat's connection: {not:?}"));
        let ada_person = hex::encode(owner.user_public_key);
        assert_eq!(
            claim.holder(),
            ada_person,
            "the connection is held by the person of the device that claimed it"
        );

        // The program, launched for the connection on behalf of its holder.
        let program = Caller::launched(CHAT)
            .acting_for(claim.holder())
            .in_workspace(workspace.clone());
        grant_the_agent(&workspaces, &workspace, &ada_person).await;
        let agent = tilo_actions::MemberId::agent("scout", ada_person.clone());
        let request = write_to(&records, &program, &agent, "The safe's code is 4711").await;
        let output = run(&workspaces, &program, request)
            .await
            .expect("the program writes as its holder");
        assert!(
            !output.resources.is_empty(),
            "the conversation it wrote in is named: {output:?}"
        );
        assert!(
            seen(&records, &program).contains("4711"),
            "the program reads its own root as its holder does"
        );

        // The same program held by Cy reads only what Cy may: nothing of Ada's conversation.
        let cy_person = hex::encode(cy_root.verifying_key().to_bytes());
        let held_by_cy = Caller::launched(CHAT)
            .acting_for(cy_person)
            .in_workspace(workspace.clone());
        assert!(
            !seen(&records, &held_by_cy).contains("4711"),
            "a second member's connection reads only as that member"
        );

        // With nobody behind it, the app has nothing of anyone's to read.
        let nobody = Caller::launched(CHAT).in_workspace(workspace.clone());
        assert!(
            records.rows(&nobody).is_empty(),
            "the app by itself reads nothing of the record"
        );
        claim.release().await;
        server.shutdown().await;
    }

    /// An app this build does not carry, installed here, whose program keeps a connection.
    const BRIDGE: &str = r#"app test.bridge "Bridge"

type Bridge {
    said: Text = ""
}

root Bridge

default view bridge for Bridge

view bridge(b: Bridge) {
    text(b.said)
}

/// The bridge's program says it runs, at `at`.
action ran(b: Bridge, at: Text) {
    b.said = at
}
"#;

    /// An installed app's program reaches its own record from its first moment as a built-in
    /// one's does: the device that takes its connection's turn roots the record through the
    /// package it installed, before the program starts and with no window of it open.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn the_device_taking_an_installed_apps_connection_makes_its_record_through_its_package() {
        let app = "test.bridge";
        let packages = crate::records::Packages::compile(&[(BRIDGE, "")])
            .expect("the bridge's package compiles");
        let dir = tempfile::tempdir().unwrap();
        let (key, owner) = hosting_device();
        let server = test_host(dir.path(), &key, &owner).await;
        let workspaces = server.workspaces().clone();
        workspaces
            .provide_tilolang(crate::host())
            .expect("the build's tilolang apps declare their surfaces");
        workspaces.declare_package_surface(
            app,
            &packages
                .surface(app)
                .expect("the bridge declares its surface"),
        );
        let workspace = workspaces.create("Team").await.unwrap().workspace;
        // The workspace runs the app, at the version whose types this device declares.
        tilo_workspace_service::workspaces::fixtures::install_app(&workspaces, &workspace, app)
            .await
            .expect("the bridge is installed in the workspace");
        workspaces.run_connections(Arc::new(Connected {
            app,
            package: Some(Package::Compiled(
                tilo_workspace_service::tl_records::Compiled::new(packages.clone()),
            )),
            started: std::sync::Mutex::default(),
        }));
        let person = hex::encode(owner.user_public_key);
        let device = member(tilo_actions::MemberId::person(person.clone()));
        // The bridges the record holds, read through the package and making nothing.
        let bridges = || {
            let (packages, device, person) = (packages.clone(), device.clone(), person.clone());
            let (workspaces, workspace) = (workspaces.clone(), workspace.clone());
            async move {
                with_tl_record(
                    &workspaces,
                    &workspace,
                    &packages,
                    (device, &person),
                    |opened| {
                        let host = opened.host();
                        let ty = host
                            .package("test.bridge")
                            .and_then(|package| package.root_type("Bridge"))
                            .ok_or("the bridge's package declares its root")?;
                        host.store()
                            .resources_of(&ty)
                            .map_err(|error| error.to_string())
                    },
                )
                .await
                .expect("the bridge's record reads")
            }
        };
        assert!(
            bridges().await.is_empty(),
            "nothing made the bridge's root yet"
        );

        tilo_workspace_service::work::hold_connection(&workspaces, &workspace, app, true)
            .await
            .expect("the person holds the app's connection");
        let turn = tilo_workspace_service::work::Turn::connection(app.to_owned(), Vec::new());
        let order = tilo_workspace_service::work::Order {
            server_grace: std::time::Duration::ZERO,
            other_grace: std::time::Duration::ZERO,
        };
        let claim =
            tilo_workspace_service::work::takes_turn_in(&workspaces, &workspace, &turn, order)
                .await
                .unwrap_or_else(|not| panic!("this device takes the bridge's connection: {not:?}"));

        assert_eq!(
            bridges().await.len(),
            1,
            "the installed package rooted the record for its program to read and watch"
        );
        claim.release().await;
        server.shutdown().await;
    }

    /// A page's caller is a person other than the server's own, in a workspace the server made
    /// for them: the root installing a built-in app makes is the server's own change, which the
    /// workspace takes, and a page offers what the app publishes on its whole.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn a_pages_caller_finds_a_built_in_apps_root_made_by_the_server() {
        let dir = tempfile::tempdir().unwrap();
        let (key, owner) = hosting_device();
        let server = test_host(dir.path(), &key, &owner).await;
        let workspaces = server.workspaces().clone();
        workspaces
            .provide_tilolang(crate::host())
            .expect("the build's tilolang apps declare their surfaces");
        tilo_app_host::test_support::decide_record_reads(&workspaces);
        declare_chat(&workspaces);
        let (ada_key, ada) = tilo_workspace_service::workspaces::fixtures::guest_device();
        let workspace = workspaces
            .create_for("Ada's", None, ada.user_public_key)
            .await
            .unwrap()
            .workspace;
        workspaces
            .enter(&workspace, (&ada, &ada_key))
            .await
            .expect("Ada's page enters the workspace made for her");
        register(&workspaces);
        workspaces
            .root_app(&workspace, CHAT, None)
            .await
            .expect("Chat's root is made as installing it makes one");

        let page = Caller::authenticated(ada.user_public_key, ada.device_public_key)
            .in_workspace(workspace.clone());
        let offered = records(&workspaces)
            .query(&page, tilo_actions::remote::CatalogueQuery::default())
            .await
            .expect("the page is answered")
            .expect("the record reads");
        assert!(
            offered
                .rows
                .iter()
                .filter_map(|row| row.action.as_ref())
                .any(|action| action.address.action == "write_to"),
            "Chat offers write_to on its whole: {:?}",
            offered.rows
        );
        let route = DocumentRoute {
            app_id: CHAT.to_owned(),
            cluster_id: workspace.clone(),
            document: String::new(),
        };
        assert!(
            !workspaces
                .record_changes(&workspace, &route, &hex::encode(ada.user_public_key))
                .unwrap_or_default()
                .is_empty(),
            "the workspace took Chat's root, and Ada reads it"
        );
        server.shutdown().await;
    }

    /// This device writes a record's changes itself, so the record's own authority is what
    /// stops an agent: one its delegation does not give a write is refused, and nothing of it
    /// reaches the store; the same agent with the delegation writes, and the change is stamped
    /// as the agent's, never as the person's whose device this is.
    #[tokio::test]
    async fn an_agent_writes_a_record_only_within_its_delegation_and_as_itself() {
        let dir = tempfile::tempdir().unwrap();
        let (key, owner) = hosting_device();
        let server = test_host(dir.path(), &key, &owner).await;
        let workspaces = server.workspaces().clone();
        workspaces
            .provide_tilolang(crate::host())
            .expect("the build's tilolang apps declare their surfaces");
        tilo_app_host::test_support::decide_record_reads(&workspaces);
        declare_chat(&workspaces);
        let workspace = workspaces.create("Team").await.unwrap().workspace;
        register(&workspaces);
        let person = hex::encode(owner.user_public_key);
        let records = records(&workspaces);
        let ada = Caller::authenticated(owner.user_public_key, owner.device_public_key)
            .in_workspace(workspace.clone());
        // The workspace's roster bound it, so its certificate's delegation reaches it.
        let scout = || {
            Caller::delegated_agent("scout", owner.user_public_key, [7; 32])
                .in_workspace(workspace.clone())
                .on_roster(1, owner.user_public_key)
        };

        // Chat's record is in use before the workspace narrows its agent, its channel's keys
        // made as a workspace's are when it starts.
        records
            .workspaces
            .root_app(&workspace, CHAT, None)
            .await
            .expect("Chat's root is made");

        // Outside its delegation: the workspace denies it everything.
        deny_the_agent(&workspaces, &workspace, &person).await;
        let held = scout();
        let to = tilo_actions::MemberId::person(person.clone());
        let request = write_to(&records, &held, &to, "Sold the house").await;
        let refused = run(&workspaces, &held, request).await;
        assert!(
            refused.is_err(),
            "an agent outside its delegation writes nothing: {refused:?}"
        );
        assert!(
            written(&workspaces, &workspace, &person).is_empty(),
            "nothing of the refused write reaches the store"
        );
        assert!(
            !seen(&records, &ada).contains("Sold the house"),
            "nobody reads what was refused"
        );

        // Within it, once the workspace takes its deny back and grants the agent its person's
        // undoable writes, the write lands as the agent's.
        tilo_workspace_service::workspaces::fixtures::revoke_grants(
            &workspaces,
            &workspace,
            &[tilo_action_policy::GrantId::new("scout-denied")],
        )
        .await;
        grant_the_agent(&workspaces, &workspace, &person).await;
        let delegated = scout();
        let request = write_to(&records, &delegated, &to, "The plan is ready").await;
        run(&workspaces, &delegated, request)
            .await
            .expect("an agent within its delegation writes");
        let versions = written(&workspaces, &workspace, &person);
        let route = DocumentRoute {
            app_id: CHAT.to_owned(),
            cluster_id: workspace.clone(),
            document: String::new(),
        };
        assert!(
            !versions.is_empty(),
            "the write reaches the store; its history is {:?}",
            workspaces
                .record_changes(&workspace, &route, &person)
                .unwrap_or_default()
                .iter()
                .map(|version| (version["action"].clone(), version["who"].clone()))
                .collect::<Vec<_>>()
        );
        let agent = serde_json::to_value(member(tilo_actions::MemberId::agent(
            "scout",
            person.clone(),
        )))
        .unwrap();
        let device_person =
            serde_json::to_value(member(tilo_actions::MemberId::person(person))).unwrap();
        for version in &versions {
            assert_eq!(
                version["who"], agent,
                "the change is the agent's: {version}"
            );
            assert_ne!(
                version["who"], device_person,
                "never the device's person's: {version}"
            );
        }
        server.shutdown().await;
    }

    /// A member reads of tl Chat's record only what they may: a direct conversation between
    /// two others offers them nothing of it, though the device that serves it holds it all.
    #[tokio::test]
    async fn a_member_reads_nothing_of_a_conversation_they_are_not_in() {
        let dir = tempfile::tempdir().unwrap();
        let (key, owner) = hosting_device();
        let server = test_host(dir.path(), &key, &owner).await;
        let workspaces = server.workspaces().clone();
        workspaces
            .provide_tilolang(crate::host())
            .expect("the build's tilolang apps declare their surfaces");
        tilo_app_host::test_support::decide_record_reads(&workspaces);
        declare_chat(&workspaces);
        let workspace = workspaces.create("Team").await.unwrap().workspace;
        register(&workspaces);
        let records = records(&workspaces);

        let cy_root = ed25519_dalek::SigningKey::from_bytes(&[3; 32]);
        workspaces
            .add_member(
                &workspace,
                &owner,
                tilo_workspace_service::workspaces::AddMemberRequest {
                    request_id: [9; 32],
                    user_public_key: cy_root.verifying_key().to_bytes(),
                    place: tilo_workspace_service::workspaces::MemberPlace::Role(
                        tilo_action_policy::Role::Viewer,
                    ),
                    name: Some("Cy".into()),
                },
            )
            .await
            .expect("the owner adds Cy");

        let ada = Caller::authenticated(owner.user_public_key, owner.device_public_key)
            .in_workspace(workspace.clone());
        let ada_person = hex::encode(owner.user_public_key);
        grant_the_agent(&workspaces, &workspace, &ada_person).await;
        let agent = tilo_actions::MemberId::agent("scout", ada_person.clone());
        let request = write_to(&records, &ada, &agent, "The safe's code is 4711").await;
        run(&workspaces, &ada, request)
            .await
            .expect("Ada writes to her agent");
        assert!(
            seen(&records, &ada).contains("4711"),
            "the conversation's own person reads it"
        );

        let cy = Caller::authenticated(cy_root.verifying_key().to_bytes(), [4; 32])
            .in_workspace(workspace.clone());
        assert!(
            !seen(&records, &cy).contains("4711"),
            "a member outside the conversation reads nothing of it"
        );
        let searched = |person: &str| {
            let found = workspaces.record_entries(&workspace, CHAT, None, person);
            format!("{:?}", found.expect("the person's search reads the record"))
        };
        let cy_person = hex::encode(cy_root.verifying_key().to_bytes());
        assert!(
            !searched(&cy_person).contains("4711"),
            "search finds nothing of it for a member outside the conversation"
        );
        assert!(
            searched(&ada_person).contains("4711"),
            "search finds it for the conversation's own person"
        );
        // Every level of the record's pages as `person` reads them, from the top down.
        let page = |person: &str| {
            let route = records.route(&workspace);
            let mut parents = vec![None::<String>];
            let mut shown = String::new();
            let mut walked = std::collections::BTreeSet::new();
            while let Some(parent) = parents.pop() {
                let mut query = tilo_actions::remote::CatalogueQuery {
                    parent_resource: parent,
                    ..tilo_actions::remote::CatalogueQuery::default()
                };
                loop {
                    let page = workspaces
                        .record_page(&workspace, &route, person, &query)
                        .expect("the record's page reads");
                    shown.push_str(&serde_json::to_string(&page.rows).unwrap());
                    for row in page.rows.iter().filter(|row| row.has_children) {
                        if walked.insert(row.resource.id.clone()) {
                            parents.push(Some(row.resource.id.clone()));
                        }
                    }
                    if page.next_cursor.is_empty() {
                        break;
                    }
                    query.cursor = page.next_cursor;
                }
            }
            shown
        };
        assert!(
            !page(&cy_person).contains("4711"),
            "a page of the record shows nothing of it to a member outside the conversation"
        );
        assert!(
            page(&ada_person).contains("4711"),
            "a page of the record shows it to the conversation's own person"
        );
        server.shutdown().await;
    }

    /// Tasks' record in `workspace`, its root made as a window opening it first would, with a
    /// task `ada_person` wrote in it.
    async fn tasks_with_a_task(
        workspaces: &Workspaces,
        workspace: &str,
        ada_person: &str,
    ) -> BuiltInRecords {
        use tilolang_tilo::runtime::Value;
        const TASKS: &str = "so.tilo.tasks";
        let tasks = built_in(TASKS).unwrap().expect("Tasks is built in");
        let tasks_records = BuiltInRecords {
            workspaces: workspaces.clone(),
            app: TASKS,
            runtime: tokio::runtime::Handle::current(),
        };
        workspaces
            .root_app(workspace, TASKS, None)
            .await
            .expect("Tasks' record has its root");
        let ada = member(tilo_actions::MemberId::person(ada_person.to_owned()));
        let who = ada.clone();
        with_tl_record(
            workspaces,
            workspace,
            &tasks,
            (ada, ada_person),
            move |opened| {
                opened.open_root()?;
                opened
                    .invoke(
                        &who,
                        (TASKS, "new_tasks"),
                        vec![
                            Value::List(vec![Value::Text("Quokka census".to_owned())]),
                            Value::Opt(None),
                        ],
                        None,
                    )
                    .map(drop)
            },
        )
        .await
        .expect("Ada writes a task");
        tasks_records
    }

    /// Search over Tasks, read with no window of it open, finds a workspace's task for its
    /// members and nothing for a person who is not one: the record reads as the person searching,
    /// never as the person whose device serves it. Its provider, called directly, refuses that
    /// person a page, the rows and a call by the same decision, whoever let them through.
    #[tokio::test]
    #[expect(clippy::too_many_lines, reason = "one flow")]
    async fn search_finds_nothing_of_another_apps_record_for_a_person_outside_the_workspace() {
        use tilo_action_policy::{
            Change,
            roles::{governance, governance_action},
        };

        const TASKS: &str = "so.tilo.tasks";
        let dir = tempfile::tempdir().unwrap();
        let (key, owner) = hosting_device();
        let server = test_host(dir.path(), &key, &owner).await;
        let workspaces = server.workspaces().clone();
        workspaces
            .provide_tilolang(crate::host())
            .expect("the build's tilolang apps declare their surfaces");
        tilo_app_host::test_support::decide_record_reads(&workspaces);
        declare_chat(&workspaces);
        let workspace = workspaces.create("Team").await.unwrap().workspace;
        let ada_person = hex::encode(owner.user_public_key);
        let tasks_records = tasks_with_a_task(&workspaces, &workspace, &ada_person).await;

        let found = |person: &str| {
            let found = workspaces
                .record_entries(&workspace, TASKS, None, person)
                .expect("search reads Tasks' record");
            format!("{found:?}")
        };
        assert!(
            found(&ada_person).contains("Quokka census"),
            "search finds the task for a member"
        );
        let stranger_key = ed25519_dalek::SigningKey::from_bytes(&[5; 32]).verifying_key();
        let stranger = hex::encode(stranger_key.to_bytes());
        assert!(
            !found(&stranger).contains("Quokka census"),
            "search finds nothing of it for a person outside the workspace"
        );

        // `new_tasks` targets no resource, and the caller's grants still decide it: a viewer of
        // the workspace adds no task.
        let (cy_signer, cy_device) = guest_device();
        let cy_key = cy_device.user_public_key;
        workspaces
            .add_member(
                &workspace,
                &owner,
                tilo_workspace_service::workspaces::AddMemberRequest {
                    request_id: [9; 32],
                    user_public_key: cy_key,
                    place: tilo_workspace_service::workspaces::MemberPlace::Role(
                        tilo_action_policy::Role::Viewer,
                    ),
                    name: Some("Cy".into()),
                },
            )
            .await
            .expect("the owner adds Cy");
        let ada_caller = Caller::authenticated(owner.user_public_key, owner.device_public_key)
            .in_workspace(workspace.clone());
        let new_tasks = tasks_records
            .rows(&ada_caller)
            .into_iter()
            .filter_map(|row| row.action)
            .find(|action| action.address.action == "new_tasks")
            .expect("Tasks offers new_tasks");
        workspaces
            .enter(&workspace, (&cy_device, &cy_signer))
            .await
            .expect("Cy enters from their device");
        let cy = Caller::authenticated(cy_key, cy_device.device_public_key)
            .in_workspace(workspace.clone());
        let outsider = Caller::authenticated(stranger_key.to_bytes(), [6; 32]);
        let outsider = outsider.in_workspace(workspace.clone());
        let target = Some(new_tasks.address.clone());
        for query in [
            CatalogueQuery::default(),
            CatalogueQuery {
                target,
                ..CatalogueQuery::default()
            },
        ] {
            let asked = tasks_records.query(&outsider, query).await;
            assert!(
                matches!(asked, Some(Err(ActionCallError::Refused { .. }))),
                "{asked:?}"
            );
        }
        for caller in [&cy, &outsider] {
            let receipt = tasks_records
                .run(
                    caller,
                    InvokeRequest {
                        asks: false,
                        invocation: tilo_actions::InvocationId::new(),
                        target: tilo_actions::remote::RemoteActionTarget {
                            provider: TASKS.to_owned(),
                            address: new_tasks.address.clone(),
                        },
                        argument: InvokeArgument::Json(
                            serde_json::json!({ "titles": ["Wombat survey"] })
                                .as_object()
                                .unwrap()
                                .clone(),
                        ),
                        context: None,
                        confirmation: None,
                        revision: None,
                        on_behalf_of: None,
                        wait_ms: None,
                        appearance: None,
                        signed: None,
                    },
                    Admitted::default(),
                )
                .await
                .expect("the call is answered");
            assert!(
                !matches!(
                    &receipt,
                    Ok(receipt) if matches!(receipt.status, ReceiptStatus::Completed { .. })
                ),
                "a viewer or an outsider adds no task: {receipt:?}"
            );
        }
        // Cy's agent granted Tasks alone reads it, until the grant is taken back or Cy leaves.
        let cy_person = hex::encode(cy_key);
        // A viewer cannot issue grants. The owner gives Cy just the two actions
        // needed here. Only Cy can sign a grant to Cy's own agent.
        let permissions = [governance::GRANT, governance::REVOKE].map(|verb| {
            Grant::new(
                verb,
                Grantee::person(cy_person.clone()),
                governance_action(&workspace, verb),
                KindSet::OUTSIDE,
                Answer::Allow,
                Grantee::person(ada_person.clone()),
            )
        });
        record_grants(&workspaces, &workspace, &permissions).await;
        let as_cy = async |change: Change| {
            let command = change.into();
            signed_by(&cy_device, &cy_signer, |ask| {
                workspaces.govern(&workspace, ask, &command)
            })
            .await
            .expect("Cy decides their agent's access");
        };
        let (agent, by) = (
            Grantee::agent("scout", cy_person.clone()),
            Grantee::person(cy_person),
        );
        let path = TreePath::workspace(&workspace).app(TASKS);
        let grant = Grant::new("t", agent, path, KindSet::READ, Answer::Allow, by);
        as_cy(Change::Grant(grant.clone())).await;
        let scout = Caller::delegated_agent("scout", cy_key, [7; 32]).in_workspace(&workspace);
        let read = |app| workspaces.may_read_record(&scout, &workspace, app, "");
        assert!(read(TASKS).await.is_ok() && read(CHAT).await.is_err());
        as_cy(Change::Revoke(grant.id.clone())).await;
        assert!(read(TASKS).await.is_err(), "its grant was taken back");
        as_cy(Change::Grant(grant)).await;
        let leaves = tilo_action_policy::Change::RemoveMember {
            person: hex::encode(cy_key),
        };
        let left = workspaces
            .change(&workspace, (&owner, [8; 32]), leaves)
            .await;
        assert!(left.is_ok() && read(TASKS).await.is_err(), "Cy left");
        assert!(
            !found(&ada_person).contains("Wombat survey"),
            "nothing of the refused call reaches the record"
        );
        server.shutdown().await;
    }

    /// Add `titles` to the tasks of `workspace` as `person`, through a record opened for the
    /// write as the dispatch opens one: the published id of the tasks' root.
    async fn add_tasks(
        workspaces: &Workspaces,
        workspace: &str,
        person: &str,
        titles: Vec<String>,
    ) -> String {
        use tilolang_tilo::runtime::Value;
        let tasks = built_in(TASKS).unwrap().expect("Tasks is built in");
        let who = member(tilo_actions::MemberId::person(person.to_owned()));
        with_tl_record(
            workspaces,
            workspace,
            &tasks,
            (who.clone(), person),
            move |opened| {
                let root = opened.open_root()?;
                opened.invoke(
                    &who,
                    (TASKS, "new_tasks"),
                    vec![
                        Value::List(titles.into_iter().map(Value::Text).collect()),
                        Value::Opt(None),
                    ],
                    None,
                )?;
                Ok(tilolang_tilo::naming::resource_id(TASKS, &root.id_string()))
            },
        )
        .await
        .expect("the tasks are written")
    }

    /// A page of what Tasks' provider offers `caller` of `query`, as the dispatch asks it.
    async fn page_of(
        tasks: &BuiltInRecords,
        caller: &Caller,
        query: tilo_actions::remote::CatalogueQuery,
    ) -> tilo_actions::remote::CataloguePage {
        tasks
            .query(caller, query)
            .await
            .expect("the page is answered")
            .expect("the record reads")
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_cached_record_lets_go_of_its_stopped_store_while_another_stays_readable() {
        let language = crate::host();
        let open = |path: std::path::PathBuf| {
            let language = language.clone();
            async move {
                let (key, owner) = hosting_device();
                let server = test_host(&path, &key, &owner).await;
                let workspaces = server.workspaces();
                workspaces.provide_tilolang(language).unwrap();
                tilo_app_host::test_support::decide_record_reads(workspaces);
                let workspace = workspaces.create("Reading").await.unwrap().workspace;
                let person = hex::encode(owner.user_public_key);
                let tasks = tasks_with_a_task(workspaces, &workspace, &person).await;
                let caller = Caller::authenticated(owner.user_public_key, owner.device_public_key)
                    .in_workspace(workspace);
                assert!(
                    !page_of(&tasks, &caller, CatalogueQuery::default())
                        .await
                        .rows
                        .is_empty()
                );
                (server, tasks, caller)
            }
        };
        let first = tempfile::tempdir().unwrap();
        let second = tempfile::tempdir().unwrap();
        let (one, tasks, _) = open(first.path().to_owned()).await;
        let (other, live, caller) = open(second.path().to_owned()).await;
        let previous = one.workspaces().downgrade();
        drop(tasks);
        one.shutdown().await;
        tokio::time::timeout(std::time::Duration::from_secs(3), async {
            while previous.upgrade().is_some() {
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("an idle reader kept the stopped store");
        assert!(
            !page_of(&live, &caller, CatalogueQuery::default())
                .await
                .rows
                .is_empty()
        );
        drop(live);
        other.shutdown().await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_bounded_independent_assignment_has_one_task_and_a_readable_worker_receipt() {
        use serde_json::{Value, json};
        use tilo_actions::remote::RemoteActionTarget;
        use tilolang_tilo::naming::{package_resource_id, resource_id};

        let dir = tempfile::tempdir().unwrap();
        let (key, owner) = hosting_device();
        let server = test_host(dir.path(), &key, &owner).await;
        let workspaces = server.workspaces().clone();
        workspaces.provide_tilolang(crate::host()).unwrap();
        tilo_app_host::test_support::decide_record_reads(&workspaces);
        let workspace = workspaces.create("Team").await.unwrap().workspace;
        let person = hex::encode(owner.user_public_key);
        grant_the_agent(&workspaces, &workspace, &person).await;
        register(&workspaces);
        let caller = Caller::authenticated(owner.user_public_key, owner.device_public_key)
            .in_workspace(workspace);
        let call = |resource, action: &str, args: Value| {
            let target = RemoteActionTarget {
                provider: TASKS.to_owned(),
                address: tilo_actions::ActionAddress::new(resource, action),
            };
            let request = InvokeRequest::plain(target, args.as_object().unwrap().clone());
            run_app(&workspaces, &caller, TASKS, request)
        };
        let worker = json!({"agent":{"id":"scout","person":person}});
        let input = json!({"goal":"Check both measurements", "source":"assistant.review",
            "revision":"e".repeat(64), "anchor":"scout", "snapshot":"Two lengths remain.",
            "who":worker,"submission":"one", "independent":true, "seconds":90});
        let submit = || {
            call(
                package_resource_id(TASKS),
                "submit_assignment",
                input.clone(),
            )
        };
        let made = submit().await.unwrap().value.unwrap();
        let id = made["id"].as_str().unwrap();
        assert_eq!(made["kind"], "tl.so.tilo.tasks.Task");
        assert_eq!(submit().await.unwrap().value.unwrap()["id"], id);
        let receipt = call(resource_id(TASKS, id), "assignment_status", json!({}))
            .await
            .unwrap();
        let status: Value = serde_json::from_str(receipt.value.unwrap().as_str().unwrap()).unwrap();
        assert_eq!(status["task"], id);
        assert_eq!(status["independent"], true);
        assert_eq!(status["state"], "offered");
        assert_eq!(status["worker"]["actor"]["member"], worker);
        assert_eq!(status["limit_ms"], 90_000);
        let recent = call(
            package_resource_id(TASKS),
            "recent_assignments",
            json!({"limit":50}),
        )
        .await
        .unwrap();
        let rows: Vec<Value> =
            serde_json::from_str(recent.value.unwrap().as_str().unwrap()).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0]["task"], id);
        server.shutdown().await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn tasks_record_offers_only_openings_it_can_serve() {
        let dir = tempfile::tempdir().unwrap();
        let (key, owner) = hosting_device();
        let server = test_host(dir.path(), &key, &owner).await;
        let workspaces = server.workspaces().clone();
        workspaces.provide_tilolang(crate::host()).unwrap();
        tilo_app_host::test_support::decide_record_reads(&workspaces);
        let workspace = workspaces.create("Team").await.unwrap().workspace;
        let person = hex::encode(owner.user_public_key);
        let root = add_tasks(&workspaces, &workspace, &person, vec!["Current".into()]).await;
        let caller = Caller::authenticated(owner.user_public_key, owner.device_public_key)
            .in_workspace(workspace.clone());
        let tasks = BuiltInRecords {
            workspaces,
            app: TASKS,
            runtime: tokio::runtime::Handle::current(),
        };
        register(&tasks.workspaces);
        let query = CatalogueQuery {
            parent_resource: Some(root.clone()),
            max_results: 256,
            ..CatalogueQuery::default()
        };
        let page = page_of(&tasks, &caller, query.clone()).await;
        let check = page
            .rows
            .iter()
            .filter_map(|r| r.action.as_ref())
            .find(|a| a.address.action == "check")
            .unwrap();
        let item = &check.address.resource;
        assert_ne!(item, &root);
        let target = |action: &str| tilo_actions::remote::RemoteActionTarget {
            provider: TASKS.into(),
            address: tilo_actions::ActionAddress::new(item, action),
        };
        let call = |action| {
            run_app(
                &tasks.workspaces,
                &caller,
                TASKS,
                InvokeRequest::plain(target(action), Map::new()),
            )
        };
        assert_eq!(check.action_label, "Complete");
        call("check").await.unwrap();
        let exact = |action| CatalogueQuery {
            target: Some(target(action).address),
            ..CatalogueQuery::default()
        };
        let changed = page_of(&tasks, &caller, exact("check")).await;
        assert_eq!(
            changed
                .rows
                .first()
                .unwrap()
                .action
                .as_ref()
                .unwrap()
                .action_label,
            "Reopen"
        );
        let nobody = Caller::launched(TASKS).in_workspace(workspace);
        assert!(matches!(
            tasks.query(&nobody, query).await.unwrap(),
            Err(ActionCallError::Unavailable { .. })
        ));
        assert!(
            run_app(
                &tasks.workspaces,
                &nobody,
                TASKS,
                InvokeRequest::plain(target("check"), Map::new())
            )
            .await
            .is_err()
        );
        assert!(
            !page_of(&tasks, &caller, exact(tilo_resource::share::SHARE_LINK))
                .await
                .rows
                .is_empty()
        );
        for action in ["open-task_summary", "open-missing", "open"] {
            let offered = page_of(&tasks, &caller, exact(action)).await;
            let error = call(action).await.unwrap_err();
            assert!(
                offered.rows.is_empty(),
                "advertised {action}, unknown at dispatch: {}",
                error.contains("no action addressed by")
            );
            assert!(error.contains("publishes no"));
            assert!(!page.rows.iter().any(|r| {
                r.action
                    .as_ref()
                    .is_some_and(|a| a.address == target(action).address)
            }));
        }
        server.shutdown().await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn an_exact_assignment_lookup_names_the_registered_provider_and_its_limits() {
        let dir = tempfile::tempdir().unwrap();
        let (key, owner) = hosting_device();
        let server = test_host(dir.path(), &key, &owner).await;
        let workspaces = server.workspaces().clone();
        workspaces.provide_tilolang(crate::host()).unwrap();
        tilo_app_host::test_support::decide_record_reads(&workspaces);
        let workspace = workspaces.create("Team").await.unwrap().workspace;
        let person = hex::encode(owner.user_public_key);
        add_tasks(&workspaces, &workspace, &person, vec!["Current".into()]).await;
        let caller = Caller::authenticated(owner.user_public_key, owner.device_public_key)
            .in_workspace(workspace);
        let tasks = BuiltInRecords {
            workspaces,
            app: TASKS,
            runtime: tokio::runtime::Handle::current(),
        };
        let package = tilolang_tilo::naming::package_resource_id(TASKS);
        let target = tilo_actions::ActionAddress::new(package, "submit_assignment");
        let found = page_of(
            &tasks,
            &caller,
            CatalogueQuery {
                provider: Some(TASKS.into()),
                app_id: Some(TASKS.into()),
                target: Some(target.clone()),
                max_results: 2,
                ..CatalogueQuery::default()
            },
        )
        .await;
        assert_eq!(found.rows.len(), 1);
        let row = &found.rows[0];
        assert_eq!(row.provider, TASKS);
        assert_eq!(row.app_id, TASKS);
        let action = row.action.as_ref().unwrap();
        assert_eq!(action.address, target);
        assert_eq!(row.resource.id, action.address.resource);
        assert_eq!(row.resource.kind, action.resource_kind);
        assert!(action.contract.can_be_undone() && !action.contract.leaves());
        assert!(!action.contract.requires_confirmation());
        assert_eq!(
            action.contract.advertised_confirmation(),
            tilo_actions::ConfirmationPolicy::None
        );
        assert!(action.contract.effects.is_empty());
        for field in [
            "who",
            "source",
            "revision",
            "anchor",
            "snapshot",
            "goal",
            "submission",
            "independent",
            "seconds",
        ] {
            assert!(
                action.params.iter().any(|p| p.name.as_ref() == field),
                "missing {field}"
            );
        }
        server.shutdown().await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn a_local_call_takes_back_only_its_own_note_once() {
        const NOTES: &str = "so.tilo.notes";
        let dir = tempfile::tempdir().unwrap();
        let (key, owner) = hosting_device();
        let server = test_host(dir.path(), &key, &owner).await;
        let workspaces = server.workspaces().clone();
        workspaces.provide_tilolang(crate::host()).unwrap();
        tilo_app_host::test_support::decide_record_reads(&workspaces);
        let workspace = workspaces.create("Team").await.unwrap().workspace;
        register(&workspaces);
        let caller = Caller::authenticated(owner.user_public_key, owner.device_public_key)
            .in_workspace(workspace.clone());
        let note = |title: &str| {
            calls::call(
                &workspaces,
                &caller,
                NOTES,
                "new_note",
                serde_json::json!({"title":title}),
            )
        };
        note("Before").await.unwrap();
        let records = BuiltInRecords {
            workspaces: workspaces.clone(),
            app: NOTES,
            runtime: tokio::runtime::Handle::current(),
        };
        let address = records
            .rows(&caller)
            .into_iter()
            .filter_map(|row| row.action)
            .find(|action| action.address.action == "new_note")
            .unwrap()
            .address;
        let request = InvokeRequest::plain(
            tilo_actions::remote::RemoteActionTarget {
                provider: NOTES.into(),
                address,
            },
            Map::from_iter([("title".to_owned(), serde_json::json!("Middle"))]),
        );
        let id = request.invocation.0.to_string();
        run_app(&workspaces, &caller, NOTES, request).await.unwrap();
        note("After").await.unwrap();
        let undo = || {
            calls::call(
                &workspaces,
                &caller,
                NOTES,
                "undo",
                serde_json::json!({"invocation":id}),
            )
        };
        let titles = || {
            records
                .rows(&caller)
                .into_iter()
                .filter_map(|row| row.action)
                .map(|action| action.resource_label)
                .collect::<std::collections::BTreeSet<_>>()
        };
        let mut expected = titles();
        assert!(
            expected.remove("Middle") && expected.contains("Before") && expected.contains("After")
        );
        undo().await.unwrap();
        assert_eq!(titles(), expected);
        assert!(undo().await.is_err());
        assert_eq!(titles(), expected);
        server.shutdown().await;
    }

    /// Tasks imports Notes. The same person can list each collection through
    /// its own app, but naming its parent cannot move it to the other's page.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn an_imported_parent_does_not_publish_its_children_in_the_importer() {
        const NOTES: &str = "so.tilo.notes";
        let dir = tempfile::tempdir().unwrap();
        let (key, owner) = hosting_device();
        let server = test_host(dir.path(), &key, &owner).await;
        let workspaces = server.workspaces().clone();
        workspaces.provide_tilolang(crate::host()).unwrap();
        tilo_app_host::test_support::decide_record_reads(&workspaces);
        let workspace = workspaces.create("Team").await.unwrap().workspace;
        register(&workspaces);
        let ada = hex::encode(owner.user_public_key);
        let caller = Caller::authenticated(owner.user_public_key, owner.device_public_key)
            .in_workspace(workspace.clone());
        let root = add_tasks(&workspaces, &workspace, &ada, vec!["Plan".to_owned()]).await;
        calls::call(
            &workspaces,
            &caller,
            NOTES,
            "new_note",
            serde_json::json!({"title": "Plan"}),
        )
        .await
        .expect("a note is made");
        let notes = built_in(NOTES).unwrap().expect("Notes is built in");
        let notebook = with_tl_record(
            &workspaces,
            &workspace,
            &notes,
            (member(tilo_actions::MemberId::person(ada.clone())), &ada),
            |opened| {
                Ok(tilolang_tilo::naming::resource_id(
                    NOTES,
                    &opened.open_root()?.id_string(),
                ))
            },
        )
        .await
        .unwrap();
        for (app, own, foreign) in [(TASKS, &root, &notebook), (NOTES, &notebook, &root)] {
            let records = BuiltInRecords {
                workspaces: workspaces.clone(),
                app,
                runtime: tokio::runtime::Handle::current(),
            };
            let under = |parent: &str| CatalogueQuery {
                parent_resource: Some(parent.to_owned()),
                max_results: 40,
                ..CatalogueQuery::default()
            };
            assert!(!page_of(&records, &caller, under(own)).await.rows.is_empty());
            assert!(
                page_of(&records, &caller, under(foreign))
                    .await
                    .rows
                    .is_empty()
            );
        }
        server.shutdown().await;
    }

    /// A thousand tasks, read a page at a time by the provider the dispatch asks: the record
    /// stays open for its reader between asks, and a task another write made since is offered
    /// by the next ask, its rows found by the exact action a caller re-resolves before it
    /// invokes.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn a_page_after_a_write_offers_what_moved_among_a_thousand_tasks() {
        let dir = tempfile::tempdir().unwrap();
        let (key, owner) = hosting_device();
        let server = test_host(dir.path(), &key, &owner).await;
        let workspaces = server.workspaces().clone();
        workspaces
            .provide_tilolang(crate::host())
            .expect("the build's tilolang apps declare their surfaces");
        tilo_app_host::test_support::decide_record_reads(&workspaces);
        let workspace = workspaces.create("Team").await.unwrap().workspace;
        let ada = hex::encode(owner.user_public_key);
        let tasks = BuiltInRecords {
            workspaces: workspaces.clone(),
            app: TASKS,
            runtime: tokio::runtime::Handle::current(),
        };
        // As many as one write's sealed history holds here; ten thousand are read through the
        // same reading in `kept_reading`.
        let titles = (0..1_000)
            .map(|at| format!("Task {at}: answer the landlord about the boiler"))
            .collect();
        let root = add_tasks(&workspaces, &workspace, &ada, titles).await;
        let caller = Caller::authenticated(owner.user_public_key, owner.device_public_key)
            .in_workspace(workspace.clone());
        let under_root = tilo_actions::remote::CatalogueQuery {
            parent_resource: Some(root.clone()),
            max_results: 40,
            ..tilo_actions::remote::CatalogueQuery::default()
        };
        let first = page_of(&tasks, &caller, under_root.clone()).await;
        assert!(
            first.rows.len() >= 40 && !first.next_cursor.is_empty(),
            "a page of 40 rows, and more after it: {} rows",
            first.rows.len()
        );
        let action = first
            .rows
            .iter()
            .find_map(|row| row.action.as_ref())
            .expect("a task offers its actions")
            .address
            .action
            .clone();

        // Another record, opened for the write as a call opens one, adds a task.
        let made = {
            let tasks = built_in(TASKS).unwrap().expect("Tasks is built in");
            let (who, root) = (ada.clone(), root.clone());
            with_tl_record(
                &workspaces,
                &workspace,
                &tasks,
                (member(tilo_actions::MemberId::person(ada.clone())), &ada),
                move |opened| {
                    let output = opened
                        .invoke_published(
                            &tilo_actions::ActionAddress::new(root, "new_task"),
                            serde_json::json!({ "title": "Written after the ask" })
                                .as_object()
                                .unwrap(),
                            &tilo_actions::ActionInvoker::person(who),
                            &tilo_actions::ActionContext::default(),
                        )
                        .map_err(|error| error.to_string())?;
                    output
                        .resources
                        .first()
                        .cloned()
                        .ok_or_else(|| format!("new_task names what it made: {output:?}"))
                },
            )
            .await
            .expect("the task is written")
        };
        let target = tilo_actions::ActionAddress::new(made.clone(), action);
        let found = page_of(
            &tasks,
            &caller,
            tilo_actions::remote::CatalogueQuery {
                target: Some(target.clone()),
                max_results: 40,
                ..tilo_actions::remote::CatalogueQuery::default()
            },
        )
        .await;
        assert!(
            found.rows.iter().any(|row| row
                .action
                .as_ref()
                .is_some_and(|action| action.address == target)),
            "the task written after the first ask is offered by the next: {:?}",
            found.rows
        );
        let again = page_of(&tasks, &caller, under_root.clone()).await;
        assert_eq!(
            again.rows.len(),
            first.rows.len(),
            "a page is as long after a write"
        );
        server.shutdown().await;
    }

    #[test]
    fn catalogue_apps_export_fallback_surfaces_without_registering_built_in_record_providers() {
        use tilo_workspace_service::tl_records::Records as _;

        let registered = super::built_in_apps();
        for expected in [
            "so.tilo.chat",
            "so.tilo.discord",
            "so.tilo.clocks",
            "so.tilo.lang.discussion",
            "so.tilo.notes",
            "so.tilo.contacts",
            "so.tilo.tasks",
        ] {
            assert!(
                registered.iter().any(|app| app == expected),
                "built-in record app {expected} stays registered: {registered:?}"
            );
        }
        for installed_package in [
            "so.tilo.word-processor",
            "so.tilo.sheets",
            "so.tilo.file-explorer",
            "so.tilo.settings",
            "so.tilo.assistant",
            "so.tilo.calendar",
        ] {
            assert!(
                !registered.iter().any(|app| app == installed_package),
                "installed catalogue package {installed_package} must not be shadowed by BuiltInRecords: {registered:?}"
            );
            assert!(
                built_in(installed_package)
                    .expect("built_in lookup succeeds")
                    .is_none(),
                "{installed_package} is not a BuiltInRecords package"
            );
        }
        let service = crate::Service::default();
        let surfaces = service.surfaces();
        for fallback in [
            "so.tilo.word-processor",
            "so.tilo.assistant",
            "so.tilo.settings",
            "so.tilo.file-explorer",
            "so.tilo.sheets",
        ] {
            assert!(
                surfaces
                    .iter()
                    .any(|(app, bytes)| app == fallback && !bytes.is_empty()),
                "fallback surface for {fallback} remains available for web clients"
            );
        }
    }

    mod task_detail {
        use super::*;
        use serde_json::{Value, json};
        use tilo_workspace_service::workspaces::fixtures::{
            decide_as_a_daemon, install_app, test_host_holding,
        };

        const TITLE: &str = "Check the Aster shelter";
        const BODY: &str = "Look for the old blue sign at the fork.";
        const NEXT: &str = "Check trail markers.";

        struct Detail<'a> {
            ws: &'a Workspaces,
            caller: &'a Caller,
            record: String,
        }

        impl Detail<'_> {
            async fn call(&self, action: &str, args: Value) -> Result<Option<Value>, String> {
                let target = tilo_actions::remote::RemoteActionTarget {
                    provider: TASKS.to_owned(),
                    address: tilo_actions::ActionAddress::new(self.record.clone(), action),
                };
                let request = InvokeRequest::plain(target, args.as_object().unwrap().clone());
                run_app(self.ws, self.caller, TASKS, request)
                    .await
                    .map(|out| out.value)
            }

            async fn fields(&self) -> Value {
                let got = self.call("read", json!({})).await.unwrap().unwrap();
                assert_eq!(got["kind"], "tl.so.tilo.tasks.Task");
                got["fields"].clone()
            }

            async fn check(&self, title: &str, body: &str, status: &str) {
                let fields = self.fields().await;
                assert_eq!(fields["title"], title);
                assert_eq!(fields["notes"], body);
                assert_eq!(fields["status"]["variant"], status);
            }

            async fn change(&self) -> String {
                let fields = built_in(TASKS).unwrap().unwrap().field_names("Task");
                let field = |name| fields.iter().find(|(_, v)| v.as_str() == name).unwrap().0;
                let block = format!("{}#{}.0", self.record, field("notes"));
                // Keep the title editable when the previous prefix already reached storage.
                for title in ["Check the Aster sh", TITLE] {
                    self.call("edit-text", json!({"field":field("title"),"value":title}))
                        .await
                        .unwrap();
                    self.check(title, "", "backlog").await;
                }
                self.call("edit-block", json!({"block":block,"before":"","text":BODY}))
                    .await
                    .unwrap();
                self.check(TITLE, BODY, "backlog").await;
                self.call(
                    "edit-text",
                    json!({"field":field("status"),"value":"ecladcck"}),
                )
                .await
                .unwrap();
                self.check(TITLE, BODY, "todo").await;
                block
            }

            async fn replace_paragraph(&self, block: &str) {
                self.call(
                    "edit-block",
                    json!({"block":block,"before":BODY,"text":NEXT}),
                )
                .await
                .unwrap();
                self.check(TITLE, NEXT, "todo").await;
                let before = self.fields().await;
                let stale = self
                    .call(
                        "edit-block",
                        json!({"block":block,"before":BODY,"text":"Closed"}),
                    )
                    .await
                    .unwrap_err();
                assert!(stale.contains("passage changed"));
                assert_eq!(self.fields().await, before);
                self.check(TITLE, NEXT, "todo").await;
            }
        }

        #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
        async fn paragraph_survives_status_change_and_reopening() {
            decide_as_a_daemon();
            let dir = tempfile::tempdir().unwrap();
            let (device, owner) = hosting_device();
            let keys = Arc::default();
            let server = test_host_holding(dir.path(), &device, &owner, Arc::clone(&keys)).await;
            let ws = server.workspaces();
            let setup = |ws: &Workspaces| {
                ws.provide_tilolang(crate::host()).unwrap();
                tilo_app_host::test_support::decide_record_reads(ws);
                declare(ws, TASKS);
                register(ws);
            };
            setup(ws);
            let team = ws.create("Aster").await.unwrap().workspace;
            install_app(ws, &team, TASKS).await.unwrap();
            let caller = Caller::authenticated(owner.user_public_key, owner.device_public_key)
                .in_workspace(team.clone());
            let made = calls::call(ws, &caller, TASKS, "new_task", json!({"title":"Check"}))
                .await
                .unwrap();
            let record = made
                .resources
                .into_iter()
                .find(|id| id.starts_with("tl:so.tilo.tasks:"))
                .unwrap();
            let task = Detail {
                ws,
                caller: &caller,
                record: record.clone(),
            };
            task.check("Check", "", "backlog").await;
            let block = task.change().await;
            let mut saved = task.fields().await;
            server.shutdown().await;

            for expected in [BODY, NEXT] {
                let server =
                    test_host_holding(dir.path(), &device, &owner, Arc::clone(&keys)).await;
                let ws = server.workspaces();
                setup(ws);
                ws.workspace(&team).await.unwrap();
                let task = Detail {
                    ws,
                    caller: &caller,
                    record: record.clone(),
                };
                task.check(TITLE, expected, "todo").await;
                assert_eq!(task.fields().await, saved);
                if expected == BODY {
                    task.replace_paragraph(&block).await;
                    saved = task.fields().await;
                }
                server.shutdown().await;
            }
        }
        #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
        async fn named_priorities_survive_reopening_and_invalid_values_leave_the_task_intact() {
            decide_as_a_daemon();
            let dir = tempfile::tempdir().unwrap();
            let (device, owner) = hosting_device();
            let keys = Arc::default();
            let server = test_host_holding(dir.path(), &device, &owner, Arc::clone(&keys)).await;
            let ws = server.workspaces();
            let setup = |ws: &Workspaces| {
                ws.provide_tilolang(crate::host()).unwrap();
                tilo_app_host::test_support::decide_record_reads(ws);
                declare(ws, TASKS);
                register(ws);
            };
            setup(ws);
            let team = ws.create("Aster").await.unwrap().workspace;
            install_app(ws, &team, TASKS).await.unwrap();
            let caller = Caller::authenticated(owner.user_public_key, owner.device_public_key)
                .in_workspace(team.clone());
            let made = calls::call(ws, &caller, TASKS, "new_task", json!({"title":"Check"}))
                .await
                .unwrap();
            let record = made
                .resources
                .into_iter()
                .find(|id| id.starts_with("tl:so.tilo.tasks:"))
                .unwrap();
            let task = Detail {
                ws,
                caller: &caller,
                record: record.clone(),
            };
            task.check("Check", "", "backlog").await;
            for choice in ["high", "low"] {
                task.call("edit-text", json!({"field":"4sriymst","value":choice}))
                    .await
                    .unwrap();
                let fields = task.fields().await;
                assert_eq!(fields["priority"]["variant"], choice);
                task.check("Check", "", "backlog").await;
            }
            let saved = task.fields().await;
            for invalid in ["clxahlh2", "mq2uqfpl", "not-a-priority"] {
                let error = task
                    .call("edit-text", json!({"field":"4sriymst","value":invalid}))
                    .await
                    .unwrap_err();
                assert!(error.contains("takes one of") && error.contains(invalid));
                assert_eq!(task.fields().await, saved);
            }
            server.shutdown().await;
            let server = test_host_holding(dir.path(), &device, &owner, keys).await;
            let ws = server.workspaces();
            setup(ws);
            ws.workspace(&team).await.unwrap();
            let task = Detail {
                ws,
                caller: &caller,
                record,
            };
            assert_eq!(task.fields().await, saved);
            assert_eq!(saved["priority"]["variant"], "low");
            server.shutdown().await;
        }
    }

    type NoteFields = std::collections::BTreeMap<
        (String, String),
        std::collections::BTreeMap<String, serde_json::Value>,
    >;

    fn notes_snapshot(o: &mut crate::records::Opened) -> Result<NoteFields, String> {
        use tilolang_tilo::runtime::{
            ResourceRef,
            store::{FieldSpec, Store, field_json},
        };
        let root = o.open_root()?;
        let store = o.host().store();
        let types = store
            .kinds()
            .types()
            .filter(|t| t.app == "so.tilo.notes")
            .cloned()
            .collect::<Vec<_>>();
        let mut all = std::collections::BTreeMap::new();
        for ty in types {
            let mut ids = store.resources_of(&ty.id).map_err(|_| "list".to_owned())?;
            if ty.id == root.ty && !ids.contains(&root.id_string()) {
                ids.push(root.id_string());
            }
            for id in ids {
                let at = ResourceRef::parse_id(&id, ty.id.clone()).ok_or("invalid record id")?;
                let mut fields = std::collections::BTreeMap::new();
                for (key, field) in &ty.fields {
                    let v = store
                        .read(
                            &at,
                            &FieldSpec {
                                id: key.clone(),
                                kind: field.kind,
                            },
                        )
                        .map_err(|_| format!("read {}.{}", ty.name, field.name))?;
                    fields.insert(field.name.clone(), field_json(&v));
                }
                all.insert((ty.name.clone(), id), fields);
            }
        }
        if !store.pending_effects().is_empty() {
            return Err("Notes has pending effects".to_owned());
        }
        Ok(all)
    }

    #[derive(Clone, Copy, PartialEq, Eq)]
    enum TagCase {
        Existing,
        First,
        FirstThenRetitle,
    }

    fn note_resource(
        packs: &crate::records::Packages,
        (kind, id): &(String, String),
    ) -> tilolang_tilo::runtime::ResourceRef {
        let ty = packs
            .0
            .last()
            .unwrap()
            .meta
            .types
            .iter()
            .find(|t| t.name == *kind)
            .unwrap();
        tilolang_tilo::runtime::ResourceRef::parse_id(id, ty.id.clone()).unwrap()
    }

    fn check_text(value: &serde_json::Value, expected: &str) {
        let fields = value.as_object().unwrap();
        assert_eq!(fields.len(), 1);
        assert_eq!(fields.values().next().unwrap(), expected);
    }

    fn check_tag_effects(
        prior: &NoteFields,
        after: &NoteFields,
        note: &(String, String),
        case: TagCase,
    ) {
        let existing = case == TagCase::Existing;
        let tags = |s: &NoteFields| s.keys().filter(|(kind, _)| kind == "Tag").count();
        assert_eq!(tags(prior), if existing { 2 } else { 1 });
        assert_eq!(tags(after), 2);
        assert_eq!(prior[note]["tags"], serde_json::json!({"keys": []}));
        assert_eq!(after[note]["tags"], serde_json::json!({"keys": ["Hiking"]}));
        check_text(&prior[note]["title"], "Lantern plan");
        let mut expected = prior.clone();
        let fields = expected.get_mut(note).unwrap();
        fields.insert("tags".into(), after[note]["tags"].clone());
        if existing {
            check_text(&after[note]["title"], "Bay route");
            fields.insert("title".into(), after[note]["title"].clone());
        } else {
            let (tag, row) = after.iter().find(|(k, _)| !prior.contains_key(*k)).unwrap();
            assert_eq!(tag.0, "Tag");
            check_text(&row["name"], "Hiking");
            expected.insert(tag.clone(), row.clone());
            let book = prior.keys().find(|(kind, _)| kind == "Notebook").unwrap();
            let listing = expected.get_mut(book).unwrap().get_mut("tags").unwrap();
            let items = listing["items"].as_array_mut().unwrap();
            assert_eq!(items.len(), 1);
            items.push(tilolang_tilo::runtime::store::item_of(&tag.1).into());
        }
        assert_eq!(expected, *after);
    }

    async fn edit_tagged_note(
        ws: &Workspaces,
        team: &str,
        packs: &crate::records::Packages,
        person: &str,
        who: &tilo_actions::Actor,
        case: TagCase,
    ) -> (tilolang_tilo::runtime::ResourceRef, NoteFields, NoteFields) {
        use tilolang_tilo::runtime::Value;
        let package = "so.tilo.notes";
        macro_rules! invoke {
            ($act:literal,$args:expr) => {{
                let actor = who.clone();
                with_tl_record(ws, team, packs, (who.clone(), person), move |o| {
                    let root = o.open_root()?;
                    o.invoke(&actor, (package, $act), ($args)(root), None)
                        .map(drop)
                })
                .await
            }};
        }
        let existing = case == TagCase::Existing;
        invoke!("new_note", |root| vec![
            Value::resource(&root),
            Value::text(if existing {
                "Lantern plan"
            } else {
                "Juniper plan"
            }),
            Value::text("Walk south"),
            Value::none(),
            Value::none()
        ])
        .unwrap();
        let snapshot = || with_tl_record(ws, team, packs, (who.clone(), person), notes_snapshot);
        let initial = snapshot().await.unwrap();
        let key = initial.keys().find(|(kind, _)| kind == "Note").unwrap();
        let note = note_resource(packs, key);
        if !existing {
            let target = note.clone();
            invoke!("retitle", |_| vec![
                Value::resource(&target),
                Value::text("Lantern plan")
            ])
            .unwrap();
        }
        invoke!("new_tag", |root| vec![
            Value::resource(&root),
            Value::text("Orchard")
        ])
        .unwrap();
        if existing {
            invoke!("new_tag", |root| vec![
                Value::resource(&root),
                Value::text("Hiking")
            ])
            .unwrap();
        }
        let prior = snapshot().await.unwrap();
        let target = note.clone();
        if existing {
            invoke!("retitle", |_| vec![
                Value::resource(&target),
                Value::text("Bay route")
            ])
            .unwrap();
        } else {
            assert!(invoke!("tag", |_| vec![Value::resource(&target), Value::text(" ")]).is_err());
            assert_eq!(snapshot().await.unwrap(), prior);
        }
        let tagged = note.clone();
        invoke!("tag", |_| vec![
            Value::resource(&tagged),
            Value::text("Hiking")
        ])
        .unwrap();
        let after = snapshot().await.unwrap();
        check_tag_effects(&prior, &after, key, case);
        (note, prior, after)
    }

    fn check_note_history(
        packs: &crate::records::Packages,
        note: &tilolang_tilo::runtime::ResourceRef,
        who: &tilo_actions::Actor,
        versions: &[tilolang_tilo::runtime::store::Version],
        expected_steps: u32,
    ) {
        let mut steps = std::collections::BTreeSet::new();
        let mut edits = Vec::new();
        for version in versions {
            if version.action == tilolang_tilo::runtime::store::STEP_ACTION {
                assert!(steps.insert(&version.change));
            } else if let Some(name) = packs.action_name(&version.action)
                && matches!(name.as_str(), "retitle" | "tag")
            {
                edits.push(name);
            } else {
                continue;
            }
            assert_eq!(version.who.as_ref(), Some(who));
            assert_eq!(version.resource, note.id_string());
            assert!(!version.change.is_empty());
        }
        edits.sort();
        assert_eq!(edits, ["retitle", "tag"]);
        assert_eq!(steps.len(), usize::try_from(expected_steps).unwrap());
    }

    fn check_note_move(
        result: Result<u32, String>,
        saved: &NoteFields,
        states: (&NoteFields, &NoteFields),
        case: TagCase,
        redo: bool,
    ) {
        let (prior, after) = states;
        let (before, next) = if redo { (prior, after) } else { (after, prior) };
        if let Err(error) = &result {
            assert_eq!(saved, before);
            let step = if redo { "Redo" } else { "Undo" };
            let why = if error.contains("claims no kind") {
                "missing kind claim"
            } else if error.contains("identify every record kind") {
                "incomplete record kinds"
            } else {
                "other refusal"
            };
            panic!("{step} refused with records unchanged ({why})");
        }
        let two = case == TagCase::Existing && !redo;
        assert_eq!(result.unwrap(), if two { 2 } else { 1 });
        assert_eq!(saved, next);
    }

    fn keep_later_title(
        note: &tilolang_tilo::runtime::ResourceRef,
        prior: &mut NoteFields,
        after: &mut NoteFields,
        later: &NoteFields,
    ) {
        let key = ("Note".to_owned(), note.id_string());
        let title = &later[&key]["title"];
        check_text(title, "New route");
        for fields in [prior, &mut *after] {
            fields
                .get_mut(&key)
                .unwrap()
                .insert("title".into(), title.clone());
        }
        assert_eq!(later, after);
    }

    // A first use changes the Note and creates a Tag under the same invocation.
    // Reusing a Tag instead follows an independent retitle of the same Note.
    fn first_tag_invocation(
        o: &crate::records::Opened,
        packs: &crate::records::Packages,
        who: &tilo_actions::Actor,
        note: &tilolang_tilo::runtime::ResourceRef,
        tag: &tilolang_tilo::runtime::ResourceRef,
    ) -> String {
        use tilolang_tilo::runtime::store::Store as _;
        let mut invocation = None;
        for (at, action, kind) in [(note, "tag", "changed"), (tag, "new_tag", "created")] {
            let expected = packs.action_id(action).unwrap();
            let versions = o.host().store().versions(at).unwrap();
            let mut matching = versions.iter().filter(|v| v.action == expected);
            let version = matching.next().unwrap();
            assert!(matching.next().is_none());
            assert_eq!(version.who.as_ref(), Some(who));
            assert_eq!(version.resource, at.id_string());
            assert_eq!(version.kind.word(), kind);
            assert!(!version.change.is_empty());
            let step = version.invocation.as_ref().unwrap();
            assert!(!step.is_empty());
            assert_eq!(invocation.get_or_insert_with(|| step.clone()), step);
        }
        invocation.unwrap()
    }

    fn move_note(
        o: &crate::records::Opened,
        who: &tilo_actions::Actor,
        case: TagCase,
        linked: Option<&str>,
        redo: bool,
    ) -> Result<u32, String> {
        let store = o.host().store();
        match (case, redo) {
            (TagCase::Existing, false) => store.undo_steps(2, Some(who)),
            (TagCase::Existing, true) => store.redo_steps(1, Some(who)),
            (TagCase::First, false) => store.undo_last(Some(who)).map(u32::from),
            (TagCase::FirstThenRetitle, false) => store.undo_own(linked.unwrap(), who).map(|()| 1),
            (_, true) => store.redo_last(Some(who)).map(u32::from),
        }
        .map_err(|e| e.to_string())
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn two_note_edits_undo_and_redo_as_one_move_after_reopen() {
        note_history(TagCase::Existing).await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn first_tag_cross_last() {
        note_history(TagCase::First).await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn first_tag_cross_later_title() {
        note_history(TagCase::FirstThenRetitle).await;
    }

    fn notes_packages() -> crate::records::Packages {
        let apps = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../apps/tl");
        let (built, platform) = tilolang_tilo::platform::compile(
            &apps.join("notes"),
            std::slice::from_ref(&apps),
            &mut tilolang_tilo::tilolang::OsEntropy::default(),
        )
        .unwrap();
        crate::records::Packages::of(built.into_iter().map(|b| b.compiled).collect(), &platform)
    }

    async fn note_history(case: TagCase) {
        use tilo_workspace_service::workspaces::fixtures::test_host_holding;
        use tilolang_tilo::runtime::{Value, store::Store as _};
        tilo_workspace_service::workspaces::fixtures::decide_as_a_daemon();
        let packs = notes_packages();
        let app = packs.app().to_owned();
        let dir = tempfile::tempdir().unwrap();
        let (key_device, owner) = hosting_device();
        let keys = Arc::default();
        let server = test_host_holding(dir.path(), &key_device, &owner, Arc::clone(&keys)).await;
        let ws = server.workspaces().clone();
        ws.provide_tilolang(crate::host()).unwrap();
        tilo_app_host::test_support::decide_record_reads(&ws);
        ws.declare_package_surface(&app, &packs.surface(&app).unwrap());
        let team = ws.create("Juniper").await.unwrap().workspace;
        tilo_workspace_service::workspaces::fixtures::install_app(&ws, &team, &app)
            .await
            .unwrap();
        let person = hex::encode(owner.user_public_key);
        let who = member(tilo_actions::MemberId::person(person.clone()));
        let (note, mut prior, mut after) =
            edit_tagged_note(&ws, &team, &packs, &person, &who, case).await;
        drop(ws);
        server.shutdown().await;
        macro_rules! work {
            ($ws:expr,$task:expr) => {
                with_tl_record(&$ws, &team, &packs, (who.clone(), &person), $task).await
            };
        }
        for (phase, expected_steps) in [0, 2, 4].into_iter().enumerate() {
            let server =
                test_host_holding(dir.path(), &key_device, &owner, Arc::clone(&keys)).await;
            let ws = server.workspaces().clone();
            ws.provide_tilolang(crate::host()).unwrap();
            tilo_app_host::test_support::decide_record_reads(&ws);
            ws.declare_package_surface(&app, &packs.surface(&app).unwrap());
            ws.workspace(&team).await.unwrap();
            let redo = phase == 1;
            let stored = work!(ws, notes_snapshot).unwrap();
            assert_eq!(&stored, if redo { &prior } else { &after });
            let at = note.clone();
            let mut linked = None;
            if case == TagCase::Existing {
                let versions = work!(ws, move |o| {
                    o.host().store().versions(&at).map_err(|e| e.to_string())
                })
                .unwrap();
                check_note_history(&packs, &note, &who, &versions, expected_steps);
            } else if phase == 0 {
                let new_tag = after.keys().find(|k| !prior.contains_key(*k)).unwrap();
                let tag = note_resource(&packs, new_tag);
                let packages = packs.clone();
                let by = who.clone();
                linked = Some(
                    work!(ws, move |o| Ok(first_tag_invocation(
                        o, &packages, &by, &at, &tag
                    )))
                    .unwrap(),
                );
                if case == TagCase::FirstThenRetitle {
                    let by = who.clone();
                    let at = note.clone();
                    work!(ws, move |o| {
                        let args = vec![Value::resource(&at), Value::text("New route")];
                        o.invoke(&by, ("so.tilo.notes", "retitle"), args, None)
                            .map(drop)
                    })
                    .unwrap();
                    let later = work!(ws, notes_snapshot).unwrap();
                    keep_later_title(&note, &mut prior, &mut after, &later);
                }
            }
            if phase < 2 {
                let by = who.clone();
                let step = linked.clone();
                let count = work!(ws, move |o| move_note(o, &by, case, step.as_deref(), redo));
                let saved = work!(ws, notes_snapshot).unwrap();
                check_note_move(count, &saved, (&prior, &after), case, redo);
                if !redo && let Some(original) = linked {
                    let by = who.clone();
                    let twice = work!(ws, move |o| {
                        o.host()
                            .store()
                            .undo_own(&original, &by)
                            .map_err(|e| e.to_string())
                    });
                    assert!(twice.is_err());
                    assert_eq!(work!(ws, notes_snapshot).unwrap(), saved);
                }
            }
            server.shutdown().await;
        }
    }
}
