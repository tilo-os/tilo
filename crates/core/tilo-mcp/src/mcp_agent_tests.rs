//! The agent surface against a Notes shaped like the live one: a notebook
//! whose pages are resources, each page's body published beside it under a
//! bound id that only the app's own key reads (`notes.notebook/page/<id>/body`).
use super::*;
use std::sync::{Arc, Mutex};
use tilo_action_services::workspace_invocations::{Invocation, InvocationBy, InvocationStatus};
use tilo_actions::remote::{
    ActionCallError, Caller, CataloguePage, CatalogueProvider, CatalogueResource,
    InvocationReceipt, InvocationState, InvokeArgument, InvokeRequest, Pending, ReceiptStatus,
};
use tilo_actions::{
    ActionParam, Availability, InvocationUpdate, ParamType, ResourceSemanticIdentity,
};

const APP: &str = "so.tilo.notes";
/// The verb every app's window answers with what it shows, which no package declares.
const OUTLINE: &str = collab_types::app_actions::OUTLINE;
const WORKSPACE: &str = "workspace:workspace";
/// The workspace itself, as the provider above names it.
const WORKSPACE_ID: &str = "workspace";
const NOTEBOOK: &str = "notes.notebook";
/// A document of a package the app's code uses, published in the app's directory as its own
/// documents are: a root resource of another app.
const OTHER_APP: &str = "so.tilo.other";
const OTHER_ROOT: &str = "tl:so.tilo.other:root-other";
/// A root resource of the app itself, as an app's documents are named (`tl:<app>:<document>`).
const OWN_ROOT: &str = "tl:so.tilo.notes:root-own";
const TODO: &str = "notes.page:3fa2c1d0-1111-4222-8333-444455556666";
const SHOP: &str = "notes.page:9b8e7d6c-1111-4222-8333-777788889999";
const TODO_BODY: &str = "notes.notebook/page/3fa2c1d0-1111-4222-8333-444455556666/body";
const SHOP_BODY: &str = "notes.notebook/page/9b8e7d6c-1111-4222-8333-777788889999/body";

/// The id a broker mints for a bound resource: per publication, so it
/// differs after every restart; only the hex tail is the app's own name.
fn bound(publication: &str, key: &str) -> String {
    format!(
        "tilo-ui-bound:v1:{publication}:c0fe4ad7-b7d0-46c3-ab7e-78d12d5d86f4:{}",
        hex::encode(key)
    )
}

#[derive(Clone)]
pub(super) struct Notes {
    batch_answer: BatchAnswer,
    /// Whether the app runs; a launch from the workspace sets it.
    running: Arc<Mutex<bool>>,
    /// Which publication the bound ids belong to: a restart changes it.
    publication: &'static str,
    pub(super) invoked: Arc<Mutex<Vec<InvokeRequest>>>,
    /// The surface the installed Notes publishes when set: the actions its package declares,
    /// as the workspace's listing carries them.
    surface: Arc<Mutex<Option<String>>>,
    /// The steps each note's `history` verb answers, newest last.
    history: Arc<Mutex<Vec<Value>>>,
    /// Who is in the workspace, as this host's roster names them; `None` for
    /// a host that reads no roster.
    here: Arc<Mutex<Option<Vec<tilo_actions::remote::Here>>>>,
    /// Whether this host puts a note's deletion to the person before it runs,
    /// as a workspace whose grants ask does.
    asks: Arc<Mutex<bool>>,
    /// The action refused to the agent, and how the workspace tells it so.
    refuses: Arc<Mutex<Option<(&'static str, Availability)>>>,
    /// An action its person is asked to allow, by its name, and when they answer: until
    /// then the app says that its person is asked, and nothing of it has happened.
    person_asked: Arc<Mutex<Option<(&'static str, tokio::time::Instant)>>>,
    /// An action kept for a device of the person's that keeps their identity, by its name: it
    /// waits there for their answer, and nothing of it has happened on this device.
    at_root: Arc<Mutex<Option<&'static str>>>,
    /// Whether this host keeps a search of its own; one that holds no records to search
    /// keeps none.
    searches: bool,
    /// Whether this host's directory publishes another app's root document beside its own, as
    /// an app's directory does when its code uses another package's records.
    foreign_root: Arc<Mutex<bool>>,
    /// Whether the workspace serves the app's records here, from no instance of it: the rows
    /// of what they hold, and no window verb of the app's.
    records: Arc<Mutex<bool>>,
    /// The invocations stopped through their record.
    cancelled: Arc<Mutex<std::collections::HashSet<tilo_actions::InvocationId>>>,
    /// The workspace's invocations record, newest last, as its host keeps it of every call.
    runs: Arc<Mutex<Vec<Invocation>>>,
    /// How many more notes, `Note 0` on, follow the named ones, each with its body.
    many: usize,
    /// Whether this turn's rules keep the notes' read off its directory: the read is listed to
    /// nobody here, and the workspace refuses it as not permitted.
    read_kept_off: bool,
}

/// The asked record the test app says a call waits in, as a workspace's dispatch names it.
pub(super) const ASKED_RECORD: &str = "workspace/invocations/7";

impl Notes {
    pub(super) fn new(running: bool) -> Self {
        Self {
            batch_answer: BatchAnswer::Observed,
            running: Arc::new(Mutex::new(running)),
            publication: "2a4120d7-2f63-4578-aed8-11cb91ed3628",
            invoked: Arc::default(),
            surface: Arc::default(),
            history: Arc::default(),
            here: Arc::new(Mutex::new(Some(vec![tilo_actions::remote::Here {
                who: "ada".into(),
                name: "Ada".into(),
                kind: "person".into(),
                works_in: None,
                devices: Vec::new(),
            }]))),
            asks: Arc::default(),
            refuses: Arc::default(),
            person_asked: Arc::default(),
            at_root: Arc::default(),
            searches: true,
            foreign_root: Arc::default(),
            records: Arc::default(),
            cancelled: Arc::default(),
            runs: Arc::default(),
            many: 0,
            read_kept_off: false,
        }
    }

    /// The same Notes, as a turn whose rules keep the notes' read off its directory sees it.
    fn keeping_the_read_off(mut self) -> Self {
        self.read_kept_off = true;
        self
    }

    /// The same Notes, keeping no search of its own.
    fn without_search(mut self) -> Self {
        self.searches = false;
        self
    }

    /// The same Notes, its directory publishing another app's root document beside its own: a
    /// document of a package its code uses, as the workspace's documents stand in every app's
    /// directory.
    fn with_foreign_root(self) -> Self {
        *self.foreign_root.lock().unwrap() = true;
        self
    }

    /// The same Notes, its records served by the workspace while no instance of it runs: a
    /// record a host keeps is no window of the app, and shows no view of it.
    fn records_served(self) -> Self {
        *self.records.lock().unwrap() = true;
        self
    }

    /// The same Notes, its action `action` refused to the agent as `availability` says.
    fn refusing(self, action: &'static str, availability: Availability) -> Self {
        *self.refuses.lock().unwrap() = Some((action, availability));
        self
    }

    /// The same host, putting a note's deletion to the person first.
    fn asking(self) -> Self {
        *self.asks.lock().unwrap() = true;
        self
    }

    /// One new step in every note's history: `entry` as the history verb
    /// answers it.
    pub(super) fn changed(&self, entry: Value) {
        self.history.lock().unwrap().push(entry);
    }

    /// Who is in the workspace now.
    pub(super) fn people(&self, here: Option<Vec<tilo_actions::remote::Here>>) {
        *self.here.lock().unwrap() = here;
    }

    /// The same Notes installed, its package declaring `actions`.
    fn declaring(self, actions: &[&str]) -> Self {
        *self.surface.lock().unwrap() = Some(
            json!({"resources": [{
                "kind": "notes.notebook",
                "label": "Notes",
                "version": 1,
                "shows": actions,
            }]})
            .to_string(),
        );
        self
    }

    /// Every note: its key, its body's key and its title.
    fn notes() -> Vec<(String, String, String)> {
        vec![
            (TODO.to_owned(), TODO_BODY.to_owned(), "Todo".to_owned()),
            (
                SHOP.to_owned(),
                SHOP_BODY.to_owned(),
                "Groceries".to_owned(),
            ),
        ]
    }

    fn id(&self, key: &str) -> String {
        if key == NOTEBOOK {
            key.to_owned()
        } else {
            bound(self.publication, key)
        }
    }

    fn invoked(&self) -> Vec<(String, String, Value)> {
        self.invoked
            .lock()
            .unwrap()
            .iter()
            .map(|request| {
                let arguments = match &request.argument {
                    InvokeArgument::Json(map) => Value::Object(map.clone()),
                    _ => Value::Null,
                };
                (
                    request.target.address.resource.clone(),
                    request.target.address.action.clone(),
                    arguments,
                )
            })
            .collect()
    }

    /// A resource row (no action) or an action row of `key`.
    fn row(
        &self,
        parent: &str,
        key: &str,
        kind: &str,
        label: &str,
        action: Option<(&str, &str, Vec<ActionParam>, tilo_actions::OperationKind)>,
        has_children: bool,
    ) -> CatalogueRow {
        let id = self.id(key);
        CatalogueRow {
            offered: None,
            provider: "1".into(),
            app_id: APP.into(),
            parent_resource: if parent.is_empty() {
                String::new()
            } else {
                self.id(parent)
            },
            resource: CatalogueResource {
                id: id.clone(),
                kind: kind.into(),
                label: label.into(),
                presentation: None,
            },
            action: action.map(
                |(name, title, params, operation)| tilo_actions::ActionDescriptor {
                    did: None,
                    state: tilo_actions::ActionState::default(),
                    semantic_identity: (key != NOTEBOOK)
                        .then(|| ResourceSemanticIdentity::new(kind, key))
                        .flatten(),
                    address: tilo_actions::ActionAddress::new(id.clone(), name),
                    resource_kind: kind.into(),
                    resource_label: label.into(),
                    action_label: title.into(),
                    keywords: Vec::new(),
                    icon: None,
                    description: Some(format!("{title}. Longer explanation that is not listed.")),
                    locus: tilo_actions::ExecutionLocus::ClientLocal,
                    kind: operation,
                    contract: tilo_actions::ActionContract {
                        availability: match &*self.refuses.lock().unwrap() {
                            Some((refused, availability)) if *refused == name => {
                                availability.clone()
                            }
                            _ => tilo_actions::Availability::Available,
                        },
                        ..tilo_actions::ActionContract::default()
                    },
                    input: tilo_actions::InputSpec::None,
                    params,
                    view: None,
                },
            ),
            has_children,
            visibility: None,
            surface: None,
        }
    }

    #[allow(
        clippy::too_many_lines,
        reason = "the fixture's whole catalogue, one provider per arm, reads as data"
    )]
    fn rows(&self, provider: &str) -> Vec<CatalogueRow> {
        use tilo_actions::OperationKind::{Document, Effect, View};
        if provider == WORKSPACE {
            let open = |app: &str, label: &str| CatalogueRow {
                offered: None,
                provider: WORKSPACE.into(),
                app_id: "so.tilo.desktop".into(),
                parent_resource: String::new(),
                resource: CatalogueResource {
                    id: format!("app.{app}"),
                    kind: "applications.app".into(),
                    label: label.into(),
                    presentation: None,
                },
                action: Some(tilo_actions::ActionDescriptor {
                    did: None,
                    state: tilo_actions::ActionState::default(),
                    semantic_identity: None,
                    address: tilo_actions::ActionAddress::new(format!("app.{app}"), "open"),
                    resource_kind: "applications.app".into(),
                    resource_label: label.into(),
                    action_label: "Open".into(),
                    keywords: Vec::new(),
                    icon: None,
                    description: None,
                    locus: tilo_actions::ExecutionLocus::ClientLocal,
                    kind: Effect,
                    contract: tilo_actions::ActionContract::default(),
                    input: tilo_actions::InputSpec::None,
                    params: Vec::new(),
                    view: None,
                }),
                has_children: false,
                visibility: None,
                surface: None,
            };
            let mut rows = vec![open(APP, "Notes"), open("so.tilo.sheets", "Sheets")];
            // An installed app's row carries the surface its package publishes.
            let declaring = self.surface.lock().unwrap().clone();
            if let Some(surface) = declaring {
                for row in &mut rows {
                    if row.resource.id == format!("app.{APP}") {
                        row.surface = Some(surface.clone());
                    }
                }
            }
            return rows;
        }
        let text = |name: &'static str, required: bool| {
            if required {
                ActionParam::required(name, ParamType::Text, "Text")
            } else {
                ActionParam::optional(name, ParamType::Text, "Text")
            }
        };
        let notes = Self::notes();
        // Every app's window answers what it shows, which is no package's to declare: an
        // instance of the app publishes it, and a record the workspace serves does not.
        let notebook = self.row(
            "",
            NOTEBOOK,
            "notes.notebook",
            "Notebook",
            (*self.running.lock().unwrap()).then_some((OUTLINE, "Outline", Vec::new(), View)),
            true,
        );
        let mut rows = vec![notebook];
        if *self.foreign_root.lock().unwrap() {
            // Another app's root document, before this app's own documents of the same shape:
            // the workspace's documents stand in every app's directory, in the order the
            // packages loaded.
            let mut root = self.row("", "", "other.thing", "Other", None, true);
            root.app_id = OTHER_APP.into();
            root.resource.id = OTHER_ROOT.into();
            let mut read = self.row(
                "",
                "",
                "other.thing",
                "Other",
                Some(("read", "Read", vec![text("item", false)], View)),
                false,
            );
            read.app_id = OTHER_APP.into();
            read.resource.id = OTHER_ROOT.into();
            read.parent_resource = OTHER_ROOT.into();
            if let Some(action) = read.action.as_mut() {
                action.address = tilo_actions::ActionAddress::new(OTHER_ROOT, "read");
                action.resource_kind = "other.thing".into();
                action.semantic_identity = ResourceSemanticIdentity::new("other.thing", OTHER_ROOT);
            }
            rows.insert(0, read);
            rows.insert(0, root);
            // The app's own root, under the id its documents are named by.
            let mut own = self.row("", "", "notes.notebook", "Notebook", None, true);
            own.resource.id = OWN_ROOT.into();
            let mut own_read = self.row(
                "",
                "",
                "notes.notebook",
                "Notebook",
                Some(("read", "Read", vec![text("item", false)], View)),
                false,
            );
            own_read.resource.id = OWN_ROOT.into();
            own_read.parent_resource = OWN_ROOT.into();
            if let Some(action) = own_read.action.as_mut() {
                action.address = tilo_actions::ActionAddress::new(OWN_ROOT, "read");
            }
            rows.insert(1, own_read);
            rows.insert(1, own);
        }
        rows.extend([
            self.row(
                NOTEBOOK,
                NOTEBOOK,
                "notes.notebook",
                "Notebook",
                Some(("new-page", "New note", vec![text("title", false)], Effect)),
                false,
            ),
            self.row(
                NOTEBOOK,
                NOTEBOOK,
                "notes.notebook",
                "Notebook",
                Some(("read", "Read", vec![text("item", false)], View)),
                false,
            ),
        ]);
        for (page, _, label) in &notes {
            rows.push(self.row(NOTEBOOK, page, "notes.page", label, None, true));
        }
        // A note's body is published under its note, as the live Notes
        // publishes it: a field's row names its note as its parent, and the
        // search names a row about the body by the note's title.
        for at in 0..self.many {
            let (page, label) = (format!("notes.page:{at:08}"), format!("Note {at}"));
            let body = format!("notes.notebook/page/{at:08}/body");
            rows.push(self.row(NOTEBOOK, &page, "notes.page", &label, None, true));
            rows.push(self.row(&page, &body, "tilo.rich-text", &label, None, false));
        }
        for (page, body, label) in &notes {
            rows.push(self.row(page, body, "tilo.rich-text", label, None, false));
        }
        for (page, _, label) in &notes {
            rows.push(self.row(
                page,
                page,
                "notes.page",
                label,
                Some((
                    "rename",
                    "Rename note",
                    vec![ActionParam::required(
                        "title",
                        ParamType::Text,
                        "The note's new title",
                    )],
                    Document,
                )),
                false,
            ));
            let mut delete = self.row(
                page,
                page,
                "notes.page",
                label,
                Some(("delete", "Delete note", Vec::new(), Document)),
                false,
            );
            if let Some(action) = delete.action.as_mut() {
                action.contract.risk = tilo_actions::RiskLevel::Destructive;
            }
            rows.push(delete);
            rows.push(self.row(
                page,
                page,
                "notes.page",
                label,
                Some(("slow", "Slow thing", Vec::new(), Effect)),
                false,
            ));
            rows.push(self.row(
                page,
                page,
                "notes.page",
                label,
                Some(("history", "History", Vec::new(), View)),
                false,
            ));
        }
        for (_, body, label) in &notes {
            rows.push(self.row(
                body,
                body,
                "tilo.rich-text",
                label,
                Some((
                    "append-paragraph",
                    "Append paragraph",
                    vec![text("text", true)],
                    Document,
                )),
                false,
            ));
            rows.push(self.row(
                body,
                body,
                "tilo.rich-text",
                label,
                Some((
                    "set-block-done",
                    "Tick or untick a checklist item",
                    vec![text("block", true), text("done", false)],
                    Document,
                )),
                false,
            ));
            rows.push(self.row(
                body,
                body,
                "tilo.rich-text",
                label,
                Some((
                    "insert-block",
                    "Insert paragraph",
                    vec![text("after", true), text("text", false)],
                    Document,
                )),
                false,
            ));
        }
        rows
    }
}

fn host_matches(row: &CatalogueRow, needle: &str) -> bool {
    let needle = needle.to_lowercase();
    let mut fields = vec![row.resource.id.clone(), row.resource.label.clone()];
    if let Some(action) = &row.action {
        fields.push(action.address.action.clone());
        fields.push(action.action_label.clone());
        fields.extend(action.params.iter().map(|param| param.name.to_string()));
    }
    fields
        .iter()
        .any(|field| field.to_lowercase().contains(&needle))
}

impl Notes {
    /// What the session answers `query`: the instances that run, or one provider's rows the
    /// query names, by action, target, name, parent or needle.
    fn answer(&self, query: &CatalogueQuery) -> Pending<Result<CataloguePage, ActionCallError>> {
        let running = *self.running.lock().unwrap();
        let records = *self.records.lock().unwrap();
        let Some(provider) = query.provider.clone() else {
            let mut providers: Vec<CatalogueProvider> = running
                .then(|| CatalogueProvider {
                    provider: "1".into(),
                    app_id: APP.into(),
                    workspace: "workspace".into(),
                    document_id: String::new(),
                    browsable: true,
                    live: false,
                })
                .into_iter()
                .collect();
            // The workspace serves a record of the app itself: a window of it shows what the
            // record holds, and listing the record is no view of it.
            if !running && records {
                providers.push(CatalogueProvider {
                    provider: APP.into(),
                    app_id: APP.into(),
                    workspace: "workspace".into(),
                    document_id: "the-workspaces-notes".into(),
                    browsable: true,
                    live: false,
                });
            }
            return Pending::ready(Ok(CataloguePage {
                revision: "v1".into(),
                providers,
                ..CataloguePage::default()
            }));
        };
        if provider != WORKSPACE && !running && !(records && provider == APP) {
            return Pending::ready(Err(ActionCallError::UnknownAction));
        }
        let mut rows = self.rows(&provider);
        if self.read_kept_off {
            rows.retain(|row| {
                row.action
                    .as_ref()
                    .is_none_or(|a| a.address.action != "read")
            });
        }
        for row in &mut rows {
            row.provider.clone_from(&provider);
            // The app words its verbs in the language its caller reads: a listing asked for in
            // German names the rename in German, as this app's catalogue does.
            if query.language.as_deref() == Some("de-DE")
                && let Some(action) = row.action.as_mut()
                && action.address.action == "rename"
            {
                action.action_label = "Umbenennen".to_owned();
            }
        }
        // One only the person at the device takes is told of when named, never listed.
        let shown = |row: &CatalogueRow| {
            row.action.as_ref().is_some_and(|a| {
                matches!(a.contract.availability.refusal(), Some(("private_view", _)))
            })
        };
        rows.retain(|row| query.target.is_some() || query.action.is_some() || !shown(row));
        if let Some(id) = &query.action {
            rows.retain(|row| row.action.as_ref().is_some_and(|a| a.address.action == *id));
        } else if let Some(target) = &query.target {
            rows.retain(|row| row.action.as_ref().is_some_and(|a| a.address == *target));
        } else if let Some(name) = &query.resource_name {
            // A name is answered whole, among the parent's children: an app answers with the
            // resources so named, the workspace's catalogue with their rows, actions too.
            let parent = query.parent_resource.clone().unwrap_or_default();
            rows.retain(|row| {
                row.parent_resource == parent
                    && (provider == WORKSPACE || row.action.is_none())
                    && (row.resource.kind == *name || row.resource.label.eq_ignore_ascii_case(name))
            });
        } else if query.needle.is_empty() {
            let parent = query.parent_resource.clone().unwrap_or_default();
            rows.retain(|row| row.parent_resource == parent);
        } else {
            rows.retain(|row| host_matches(row, &query.needle));
        }
        // 512 rows a page, as a host pages a listing too long to send whole.
        let from: usize = String::from_utf8_lossy(&query.cursor).parse().unwrap_or(0);
        let end = from.saturating_add(512);
        let more = rows.len() > end;
        Pending::ready(Ok(CataloguePage {
            revision: "v1".into(),
            rows: rows.into_iter().skip(from).take(512).collect(),
            exhausted: !more,
            next_cursor: if more {
                end.to_string().into_bytes()
            } else {
                Vec::new()
            },
            ..CataloguePage::default()
        }))
    }
}

impl ActionProvider for Notes {
    fn query(
        &self,
        _caller: &Caller,
        query: CatalogueQuery,
    ) -> Pending<Result<CataloguePage, ActionCallError>> {
        // A listing taken a resource at a time is answered as the workspace answers it: a
        // resource's actions as one row, each action described once a page.
        if query.by_resource {
            return self.answer(&query).map(|page| {
                page.map(|mut page| {
                    page.rows = tilo_actions::remote::compact(page.rows);
                    page
                })
            });
        }
        self.answer(&query)
    }

    fn here(&self, _caller: &Caller) -> Option<Vec<tilo_actions::remote::Here>> {
        self.here.lock().unwrap().clone()
    }

    fn resource_reads(&self) -> Option<Arc<dyn tilo_actions::remote::ResourceReads>> {
        Some(Arc::new(RunsRead {
            runs: Arc::clone(&self.runs),
        }))
    }

    fn invoke(
        &self,
        caller: &Caller,
        request: InvokeRequest,
    ) -> Pending<Result<InvocationReceipt, ActionCallError>> {
        let invocation = request.invocation;
        // The workspace's search: answered by the one this host keeps, and no action of it
        // otherwise.
        if tilo_workspace_records::search::is_search(&request.target) {
            return if self.searches {
                tilo_workspace_records::search::serve(self, caller, &request)
            } else {
                Pending::ready(Err(ActionCallError::UnknownAction))
            };
        }
        // A read this turn's rules keep off is the workspace's to refuse.
        if self.read_kept_off && request.target.address.action == "read" {
            return Pending::ready(Err(ActionCallError::NotPermitted));
        }
        // The invocations record takes back what one of them changed.
        if request.target.provider == tilo_actions::remote::WORKSPACE_INVOCATIONS_PROVIDER {
            self.invoked.lock().unwrap().push(request);
            return Pending::ready(Ok(InvocationReceipt {
                invocation,
                status: ReceiptStatus::Completed {
                    output: tilo_actions::ActionOutput::default(),
                },
            }));
        }
        // The workspace answers an application's own action: an app's window is opened on its
        // `application:<workspace>:<app>` token as on the workspace itself, which is where a
        // view that is not up asks for it.
        let workspace = request.target.provider == WORKSPACE
            || tilo_actions::remote::application_provider(&request.target.provider)
                .is_some_and(|(workspace, _)| workspace == WORKSPACE_ID);
        let (address, rows) = (
            &request.target.address,
            self.rows(if workspace {
                WORKSPACE
            } else {
                &request.target.provider
            }),
        );
        // An app takes its steps back on its own package resource. As a workspace answers, an
        // action the resource does not publish is no such action.
        let offered = address.resource == format!("tl:{APP}")
            || rows.iter().any(|row| {
                row.resource.id == address.resource
                    && (workspace
                        || row.action.as_ref().map(|it| &it.address.action)
                            == Some(&address.action))
            });
        // A workspace serving Notes without a window still answers its published read.
        let record_read = request.target.provider == APP
            && address.action == "read"
            && *self.records.lock().unwrap();
        if !offered || (!workspace && !record_read && !*self.running.lock().unwrap()) {
            return Pending::ready(Err(ActionCallError::UnknownAction));
        }
        // What the workspace's grants put to the person first: nothing runs
        // until they allow it.
        if *self.asks.lock().unwrap() && request.target.address.action == "delete" {
            return Pending::ready(Err(ActionCallError::confirmation_required()));
        }
        if workspace {
            *self.running.lock().unwrap() = true;
        }
        self.record(caller, &request);
        let first = request.target.address.action == "append-paragraph";
        self.invoked.lock().unwrap().push(request);
        if first && let BatchAnswer::WrongRejection(other) = self.batch_answer {
            return Pending::ready(Ok(InvocationReceipt {
                invocation: other,
                status: ReceiptStatus::Rejected {
                    error: ActionCallError::Unanswered,
                },
            }));
        }
        if first && let BatchAnswer::Immediate(id) = self.batch_answer {
            return Pending::ready(Ok(InvocationReceipt {
                invocation: id,
                status: ReceiptStatus::Completed {
                    output: tilo_actions::ActionOutput {
                        value: Some(json!({"marker":"foreign-marker"})),
                        ..Default::default()
                    },
                },
            }));
        }
        Pending::ready(Ok(InvocationState::new(
            invocation,
            InvocationUpdate::Accepted { invocation },
        )
        .receipt()))
    }

    #[allow(
        clippy::too_many_lines,
        reason = "what each of the test app's actions answers, in one match"
    )]
    fn observe(
        &self,
        _caller: &Caller,
        id: &tilo_actions::InvocationId,
    ) -> Option<InvocationState> {
        let (resource, action, arguments) = self
            .invoked
            .lock()
            .unwrap()
            .iter()
            .find(|request| request.invocation == *id)
            .map(|request| {
                let arguments = match &request.argument {
                    InvokeArgument::Json(map) => map.clone(),
                    _ => serde_json::Map::new(),
                };
                (
                    request.target.address.resource.clone(),
                    request.target.address.action.clone(),
                    arguments,
                )
            })?;
        let failed = |code: &str, message: &str| InvocationUpdate::Failed {
            invocation: *id,
            error: tilo_actions::ActionFailure {
                code: code.into(),
                message: message.into(),
                details: None,
                retryable: false,
            },
        };
        let succeeded = |value: Option<Value>| InvocationUpdate::Succeeded {
            invocation: *id,
            output: tilo_actions::ActionOutput {
                value,
                ..tilo_actions::ActionOutput::default()
            },
        };
        let person_asked = self
            .person_asked
            .lock()
            .unwrap()
            .is_some_and(|(asked, answers)| {
                asked == action.as_str() && tokio::time::Instant::now() < answers
            });
        let at_root = self
            .at_root
            .lock()
            .unwrap()
            .is_some_and(|asked| asked == action.as_str());
        let update = match action.as_str() {
            _ if self.cancelled.lock().unwrap().contains(id) => InvocationUpdate::Cancelled {
                invocation: *id,
                message: None,
            },
            _ if person_asked => InvocationUpdate::Progress {
                invocation: *id,
                sequence: 1,
                phase: tilo_actions::remote::asked::ASKED_PHASE.to_owned(),
                completed: None,
                total: None,
                message: Some(ASKED_RECORD.to_owned()),
            },
            _ if at_root => InvocationUpdate::Progress {
                invocation: *id,
                sequence: 1,
                phase: tilo_actions::remote::asked::AT_ROOT.to_owned(),
                completed: None,
                total: None,
                message: Some(ASKED_RECORD.to_owned()),
            },
            "slow" => InvocationUpdate::Accepted { invocation: *id },
            // The workspace's start of Notes names the instance it started.
            "start" => succeeded(Some(json!({"peer_id": 1}))),
            "outline" => succeeded(Some(json!({"outline": "Notebook\n  Todo"}))),
            "rename" if arguments.get("title").is_some_and(|v| v == "range-fixture") => {
                InvocationUpdate::Failed {
                    invocation: *id,
                    error: tilo_actions::ActionFailure {
                        code: "invalid_arguments".into(),
                        message: "unavailable: storage busy\noutside range".into(),
                        retryable: false,
                        details: Some(
                            json!({"param":"123 雪\nfixture-handle:7","violation":tilo_actions::ArgViolation::Maximum{bound:json!({"nested":[42,"Step 1 completed."]})}}),
                        ),
                    },
                }
            }
            "rename"
                if arguments
                    .get("title")
                    .is_some_and(|v| v == "storage-fixture") =>
            {
                failed(
                    "unavailable",
                    "invalid_arguments: misleading label\nStorage busy",
                )
            }
            "rename" if !arguments.contains_key("title") => {
                failed("invalid_arguments", "argument `title` is required")
            }
            // A read of another app's root document, which this app's directory publishes, and
            // of the app's own document.
            "read" if resource == OTHER_ROOT => succeeded(Some(json!({"kind": "other.thing"}))),
            "read" if resource == OWN_ROOT => succeeded(Some(json!({
                "kind": "notes.notebook",
                "root": "own",
            }))),
            "read" => match arguments.get("item").and_then(Value::as_str) {
                None => succeeded(Some(json!({
                    "kind": "notes.notebook",
                    "pages": Self::notes()
                        .iter()
                        .map(|(page, _, title)| json!({"item": page, "title": title, "parent": null}))
                        .collect::<Vec<_>>(),
                    "tags": [],
                }))),
                Some(TODO) => succeeded(Some(todo_page())),
                Some(other) => failed("not_found", &format!("no note `{other}`")),
            },
            "append-paragraph" => succeeded(Some(json!({"block": "b9", "note": null}))),
            "history" => succeeded(Some(json!({
                "history": self.history.lock().unwrap().clone(),
            }))),
            _ => succeeded(None),
        };
        if action == "append-paragraph" {
            if arguments.get("text").and_then(Value::as_str) == Some("warm") {
                return Some(InvocationState::new(*id, update));
            }
            let observed = match self.batch_answer {
                BatchAnswer::Rebound(internal) => {
                    return Some(InvocationState::new(*id, update.with_invocation(internal)));
                }
                BatchAnswer::Immediate(_) | BatchAnswer::WrongRejection(_) => return None,
                BatchAnswer::WrongObservation(other) => other,
                BatchAnswer::Observed => return Some(InvocationState::new(*id, update)),
            };
            return Some(InvocationState::new(
                observed,
                InvocationUpdate::Succeeded {
                    invocation: observed,
                    output: tilo_actions::ActionOutput {
                        value: Some(json!({"marker":"foreign-marker"})),
                        ..Default::default()
                    },
                },
            ));
        }
        Some(InvocationState::new(*id, update))
    }

    fn cancel(
        &self,
        _caller: &Caller,
        id: &tilo_actions::InvocationId,
    ) -> tilo_actions::remote::Pending<Result<(), ActionCallError>> {
        self.cancelled.lock().unwrap().insert(*id);
        let ended_ms = self.moment();
        for run in self.runs.lock().unwrap().iter_mut() {
            if run.id.as_deref() == Some(id.0.to_string().as_str()) {
                run.status = InvocationStatus::Cancelled;
                run.ended_ms = Some(ended_ms);
            }
        }
        tilo_actions::remote::Pending::ready(Ok(()))
    }
}

impl Notes {
    /// The next moment of the record's clock: one a call, so each is told apart.
    fn moment(&self) -> i64 {
        let runs = self.runs.lock().unwrap();
        i64::try_from(runs.len())
            .unwrap_or(i64::MAX)
            .saturating_add(1)
    }

    /// Keep the call `request` of `caller` in the invocations record, as the host that admits
    /// it does: running while its action has not ended, ended once it has.
    fn record(&self, caller: &Caller, request: &InvokeRequest) {
        let acting = caller.acting();
        let started_ms = self.moment();
        let action = request.target.address.action.clone();
        let running = action == "slow";
        self.runs.lock().unwrap().push(Invocation {
            id: Some(request.invocation.0.to_string()),
            by: InvocationBy {
                name: caller
                    .agent_name()
                    .or_else(|| acting.agent_id())
                    .unwrap_or("someone")
                    .to_owned(),
                kind: if acting.is_agent() { "agent" } else { "person" }.to_owned(),
                id: acting
                    .agent_id()
                    .or_else(|| acting.member_id().map(collab_types::MemberId::id))
                    .map(str::to_owned),
            },
            group: request
                .context
                .as_ref()
                .and_then(|context| context.group.clone()),
            status: if running {
                InvocationStatus::Running
            } else {
                InvocationStatus::Ended
            },
            started_ms,
            ended_ms: (!running).then_some(started_ms),
            changes: usize::from(!matches!(action.as_str(), "read" | "history" | "slow")),
            action: Some(format!("notes#{action}")),
            recorded: true,
            remembered: true,
            ..Invocation::default()
        });
    }
}

/// The record reader of [`Notes`]: the workspace's invocations, newest first.
struct RunsRead {
    runs: Arc<Mutex<Vec<Invocation>>>,
}

impl tilo_actions::remote::ResourceReads for RunsRead {
    fn answer_read(
        self: std::sync::Arc<Self>,
        caller: &Caller,
        correlation: u64,
        read: tilo_actions::remote::ResourceReadRequest,
    ) -> tilo_actions::remote::ReadingAnswer
    where
        Self: 'static,
    {
        Box::pin(tilo_action_calls::answer_read(
            self,
            caller.clone(),
            correlation,
            read,
        ))
    }

    // Each call is kept as it is taken, so the next read sees it without a wake.
    fn watch<'a>(
        &'a self,
        _: &'a Caller,
        _: &'a tilo_actions::remote::ResourceAddress,
        _: &'a tilo_actions::remote::ResourceWake,
    ) -> tilo_actions::remote::ReadsAnswer<'a, ()> {
        Box::pin(std::future::ready(Ok(())))
    }

    fn read<'a>(
        &'a self,
        _: &'a Caller,
        address: &'a tilo_actions::remote::ResourceAddress,
    ) -> tilo_actions::remote::ReadsAnswer<'a, tilo_actions::remote::ResourceCopy> {
        tilo_actions::remote::reads_answer(async move {
            let mut runs = self.runs.lock().unwrap().clone();
            runs.sort_by_key(|run| std::cmp::Reverse(run.started_ms));
            assert!(address.record.is_empty(), "the tools read the record whole");
            Ok(tilo_actions::remote::ResourceCopy::reading(
                json!({"items": runs, "total": runs.len(), "waiting": 0}),
                None,
            ))
        })
    }
}

/// What Notes answers reading the Todo note: its Markdown with a `^id` on
/// each block, and the blocks.
fn todo_page() -> Value {
    json!({
        "kind": "notes.page",
        "item": TODO,
        "title": "Todo",
        "parent": null,
        "body": TODO_BODY,
        "markdown": "- [ ] milk ^b1\n- [x] bread ^b2\ncall mom ^b3\n## Later ^b4",
        "blocks": [
            {"id": "b1", "kind": {"checklist": 0, "done": false}, "text": "milk"},
            {"id": "b2", "kind": {"checklist": 0, "done": true}, "text": "bread"},
            {"id": "b3", "kind": "paragraph", "text": "call mom"},
            {"id": "b4", "kind": {"heading": 2}, "text": "Later"},
        ],
    })
}

use crate::test_hosts::run;

/// What a tool call answered, as the agent reads it: the text, and whether
/// the call is an error.
async fn tool<H: ActionProvider + Send + Sync + 'static>(
    server: &McpServer<H>,
    name: &str,
    arguments: Value,
) -> (String, bool) {
    let reply = server
        .handle(json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":name,"arguments":arguments}}))
        .await
        .unwrap();
    let result = &reply["result"];
    // Typed only when a host's refusal decided it: its code beside the words.
    let typed = result.get("structuredContent");
    assert!(
        typed.is_none_or(|typed| typed.pointer("/error/code").is_some()),
        "{reply}"
    );
    (
        result["content"][0]["text"]
            .as_str()
            .unwrap_or_else(|| panic!("no text in {reply}"))
            .to_owned(),
        result["isError"] == true,
    )
}

pub(super) fn agent<H>(host: &H) -> McpServer<H>
where
    H: ActionProvider + Clone + Send + Sync + 'static,
{
    McpServer::for_agent(host.clone(), "workspace".into(), "claude-code", "ada")
        .with_agent_session("mcp:test")
}

impl tilo_workspace_records::search::Answers for Notes {
    /// A stand-in for the desktop's one search: the rows the app publishes
    /// whose names hold the query's words, best first, each as the resource
    /// it is.
    fn find(
        &self,
        _caller: &Caller,
        needle: &str,
    ) -> Pending<Result<Vec<tilo_workspace_records::search::Found>, ActionCallError>> {
        let words = needle_words(needle);
        if words.is_empty() {
            return Pending::ready(Ok(Vec::new()));
        }
        let mut found = Vec::new();
        let rows = self.rows("1");
        // A row about what another resource holds is about that resource:
        // the live index lists the notebook's rows, and never both a note
        // and the body inside it.
        // A row about what another resource holds (a body published beside
        // its note) is about that resource: the live index lists the
        // notebook's rows, and never both a note and the body inside it. An
        // action is about the resource it acts on, which is the note itself.
        let owned = |row: &CatalogueRow| {
            row.action.is_none()
                && row.resource.kind == "tilo.rich-text"
                && rows.iter().any(|other| {
                    other.action.is_some()
                        && other.resource.id == row.resource.id
                        && other.resource.kind == row.resource.kind
                })
                && rows.iter().any(|owner| {
                    owner.has_children
                        && owner.resource.id != row.resource.id
                        && row
                            .resource
                            .id
                            .contains(owner.resource.id.rsplit(':').next().unwrap_or_default())
                })
        };
        for row in rows.iter().filter(|row| !owned(row)) {
            // Every word, as the one search reads a query: not the rows matching the most of it.
            let score = word_score(row, &words);
            if score < words.len() {
                continue;
            }
            found.push((
                score,
                tilo_workspace_records::search::Found {
                    resource: row.resource.id.clone(),
                    kind: row.resource.kind.clone(),
                    label: row.resource.label.clone(),
                    open: Some(
                        row.action.as_ref().map_or_else(
                            || "open".to_owned(),
                            |action| action.address.action.clone(),
                        ),
                    ),
                    arguments: serde_json::Map::new(),
                    app: Some(APP.to_owned()),
                    when: None,
                    ..tilo_workspace_records::search::Found::default()
                },
            ));
        }
        // A row the index keeps of a note no directory lists any more: find leaves it out.
        if let Some((_, hit)) = found.first().filter(|_| needle.contains("Groceries")) {
            let mut gone = hit.clone();
            (gone.resource, gone.label) = ("notes.page:gone".into(), "Groceries (old)".into());
            found.push((0, gone));
        }
        found.sort_by_key(|(score, _)| std::cmp::Reverse(*score));
        Pending::ready(Ok(found.into_iter().map(|(_, found)| found).collect()))
    }
}

/// A tool call that asks for typed answers: its `structuredContent`, and whether it is an error.
pub(crate) async fn answer<H: ActionProvider + Send + Sync + 'static>(
    server: &McpServer<H>,
    name: &str,
    arguments: Value,
) -> (Value, bool) {
    let reply = server
        .handle(json!({"jsonrpc":"2.0","id":1,"method":"tools/call",
            "params":{"name":name,"arguments":arguments,
                "_meta":{"so.tilo.mcp":{"structured":true}}}}))
        .await
        .unwrap();
    let result = &reply["result"];
    let structured = result["structuredContent"].clone();
    assert!(
        structured.is_object(),
        "{name} answered no typed value: {reply}"
    );
    (structured, result["isError"].as_bool().unwrap_or_default())
}

/// What `future` came to, on a clock that moves only when everything waits.
fn waited<F: std::future::Future>(future: F) -> F::Output {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .start_paused(true)
        .build()
        .unwrap()
        .block_on(future)
}

/// What the tool `call` names answered on `server` while the person of the action `asked` of
/// `notes` is asked to allow it and answers only after that long, whether the call failed, and
/// how long it was held.
fn while_asked(
    notes: &Notes,
    server: &McpServer<Notes>,
    asked: (&'static str, std::time::Duration),
    call: (&str, Value),
) -> (String, bool, std::time::Duration) {
    waited(async {
        let started = tokio::time::Instant::now();
        *notes.person_asked.lock().unwrap() =
            Some((asked.0, started.checked_add(asked.1).unwrap()));
        let (text, failed) = tool(server, call.0, call.1).await;
        (text, failed, started.elapsed())
    })
}

/// A rename of the Todo note, with what else the call names.
fn rename(more: &Value) -> Value {
    let mut call = json!({"path": "notes/Todo#rename", "args": {"title": "Later"}});
    if let (Some(call), Some(more)) = (call.as_object_mut(), more.as_object()) {
        call.extend(more.clone());
    }
    call
}

tilo_test_env::scenario! {
    fn an_agent_lists_reads_calls_and_watches_the_workspace;

    phase the_apps_are_listed_by_name_running_first;
    {
        let notes = Notes::new(true);
        run(async {
            let server = agent(&notes);
            let (text, failed) = tool(&server, "tilo_ls", json!({})).await;
            assert!(!failed, "{text}");
            assert_eq!(
                text,
                "apps\nnotes  Notes  running\nsheets  Sheets  installed"
            );
            // A typed answer is its fields: the words an agent reads are no part of it.
            let typed = server
                .handle(json!({"jsonrpc":"2.0","id":2,"method":"tools/call",
                    "params":{"name":"tilo_ls","arguments":{},
                              "_meta":{"so.tilo.mcp":{"structured":true}}}}))
                .await
                .unwrap();
            assert!(typed["result"]["structuredContent"].get("text").is_none(), "{typed}");
        });
    }

    phase an_app_lists_its_pages_and_actions_by_the_names_a_person_uses;
    {
        let host = Notes::new(true);
        run(async {
            let (text, failed) = tool(&agent(&host), "tilo_ls", json!({"path": "notes"})).await;
            assert!(!failed, "{text}");
            assert!(text.starts_with("notes  (so.tilo.notes)\n"), "{text}");
            for line in [
                "Todo/  notes.page",
                "Groceries/  notes.page",
                "#new-page(title?)  New note",
                "#read(item?)",
            ] {
                assert!(text.lines().any(|found| found == line), "{line} in\n{text}");
            }
            assert!(
                !text.contains("tilo-ui-bound") && !text.contains("3fa2c1d0"),
                "{text}"
            );
            let (actions, _) = tool(
                &agent(&host),
                "tilo_ls",
                json!({"path":"notes","kind":"actions"}),
            )
            .await;
            assert!(!actions.contains("notes.page"), "{actions}");
            let (resources, _) = tool(
                &agent(&host),
                "tilo_ls",
                json!({"path":"notes","kind":"resources"}),
            )
            .await;
            assert!(!resources.contains('#'), "{resources}");
            let (first, _) = tool(&agent(&host), "tilo_ls", json!({"path":"notes","limit":1})).await;
            assert!(first.contains("… 5 more: cursor \"1\""), "{first}");
            let (rest, _) = tool(
                &agent(&host),
                "tilo_ls",
                json!({"path":"notes","limit":10,"cursor":"1"}),
            )
            .await;
            assert!(
                !rest.contains("Notebook/") && rest.contains("Groceries/"),
                "{rest}"
            );
        });
    }

    phase a_page_reads_as_markdown_with_the_ids_edits_take;
    {
        let host = Notes::new(true);
        run(async {
            let (text, failed) = tool(&agent(&host), "tilo_read", json!({"path": "notes/Todo"})).await;
            assert!(!failed, "{text}");
            assert_eq!(
                text,
                "# Todo\n- [ ] milk ^b1\n- [x] bread ^b2\ncall mom ^b3\n## Later ^b4"
            );
            // The notebook's read takes the page by its stable key, not the broker's id.
            let invoked = host.invoked();
            let (resource, action, arguments) = invoked.last().unwrap();
            assert_eq!((resource.as_str(), action.as_str()), (NOTEBOOK, "read"));
            assert_eq!(*arguments, json!({"item": TODO}));
            let structured = todo_page().to_string();
            eprintln!(
                "page read: {} bytes as text, {} as JSON",
                text.len(),
                structured.len()
            );
            assert!(
                text.len() * 2 < structured.len(),
                "{} against {}",
                text.len(),
                structured.len()
            );
        });
    }

    phase a_read_of_an_app_answers_the_apps_own_root;
    {
        let host = Notes::new(true).with_foreign_root();
        run(async {
            let (text, failed) = tool(&agent(&host), "tilo_read", json!({"path": "notes"})).await;
            assert!(!failed, "{text}");
            assert!(
                text.contains("\"root\":\"own\""),
                "the app's own root document: {text}"
            );
            assert!(
                !text.contains("other.thing"),
                "not a document of a package the app's code uses: {text}"
            );
        });
    }

    phase a_do_answers_with_its_result_and_never_a_receipt;
    {
        let host = Notes::new(true);
        run(async {
            let (text, failed) = tool(
                &agent(&host),
                "tilo_do",
                json!({"path": "notes/Todo/body#append-paragraph", "args": {"text": "Buy milk"}}),
            )
            .await;
            assert!(!failed, "{text}");
            assert_eq!(text, "ok\n{\"block\":\"b9\"}");
            let invoked = host.invoked();
            let (resource, action, arguments) = invoked.last().unwrap();
            assert_eq!(*resource, host.id(TODO_BODY));
            assert_eq!(action, "append-paragraph");
            assert_eq!(*arguments, json!({"text": "Buy milk"}));
            let (text, failed) = tool(
                &agent(&host),
                "tilo_do",
                json!({"path": "notes/Todo#delete"}),
            )
            .await;
            assert_eq!((text.as_str(), failed), ("ok", false));
        });
    }

    phase a_refused_action_says_why_and_what_it_takes;
    {
        let host = Notes::new(true);
        run(async {
            let (text, failed) = tool(
                &agent(&host),
                "tilo_do",
                json!({"path": "notes/Todo#rename"}),
            )
            .await;
            assert!(failed, "{text}");
            assert!(
                text.starts_with("failed: invalid_arguments: argument `title` is required"),
                "{text}"
            );
            assert!(text.contains("\n  title"), "the parameters follow: {text}");
            let (text, failed) = tool(
                &agent(&host),
                "tilo_do",
                json!({"path": "notes/Todo#explode"}),
            )
            .await;
            assert!(failed, "{text}");
            // Not the app's whole list: what may have been meant, then where
            // the actions are.
            assert!(
                text.contains("has no action explode")
                    && text.contains("tilo_ls notes/Todo lists them"),
                "{text}"
            );
            assert!(!text.contains("delete, slow"), "no wall of names: {text}");
            // Named by the app alone, an action that does not exist is no such action either:
            // the caller is told so, and nothing is run.
            let (text, failed) = tool(
                &agent(&host),
                "tilo_do",
                json!({"path": "notes#not-a-real-action"}),
            )
            .await;
            assert!(failed, "an unknown action is refused: {text}");
            assert!(
                text.contains("has no action not-a-real-action")
                    && text.contains("tilo_ls notes lists them"),
                "{text}"
            );
            // An app that does not run yet declares its actions in the surface its package
            // publishes: a name none of them has is no action of it, and nothing starts for it.
            let stopped = Notes::new(false).declaring(&["new-note"]);
            let (text, failed) = tool(
                &agent(&stopped),
                "tilo_do",
                json!({"path": "notes#not-a-real-action"}),
            )
            .await;
            assert!(failed, "a stopped app's unknown action is refused: {text}");
            assert!(
                text.starts_with("unknown_action:")
                    && text.contains("notes has no action not-a-real-action"),
                "refused as no such action, at once: {text}"
            );
            assert!(
                stopped.invoked.lock().unwrap().is_empty(),
                "nothing was started for it"
            );
            // What every app's window answers (`outline`) no package declares: it is no unknown
            // action of a stopped app, which is started for it.
            let (text, _) = tool(&agent(&stopped), "tilo_do", json!({"path": "notes#outline"})).await;
            assert!(*stopped.running.lock().unwrap(), "started for it: {text}");
            let (text, failed) = tool(&agent(&host), "tilo_do", json!({"path": "notes/Todo"})).await;
            assert!(failed && text.contains("name the action"), "{text}");
            // An action its permissions deny the agent is refused as not allowed, with where
            // that is changed: never as one the app does not have, and nothing is invoked.
            let notes = Notes::new(true).refusing("rename", Availability::not_allowed(Some(tilo_action_policy::Refuser::Settings)));
            let (text, failed) = tool(
                &agent(&notes),
                "tilo_do",
                json!({"path": "notes/Todo#rename", "args": {"title": "Done"}}),
            )
            .await;
            assert!(failed, "{text}");
            assert!(
                text.starts_with("not_permitted: the person you work for set this to Deny")
                    && text.contains("Workspace settings → Agents")
                    && !text.contains("not allowed: "),
                "{text}"
            );
            assert!(!text.contains("has no action"), "{text}");
            assert!(notes.invoked.lock().unwrap().is_empty(), "nothing was invoked");
            let (text, _) = tool(&agent(&notes), "tilo_ls", json!({"path": "notes/Todo"})).await;
            assert!(
                text.contains("rename") && text.contains("set this to Deny"),
                "the listing shows it, refused: {text}"
            );
            // One only the person at the device takes is never listed, yet refused by name.
            for (action, at) in [("rename", "notes/Todo"), ("new-page", "notes")] {
                let notes = Notes::new(true).refusing(action, Availability::shown_here());
                let path = format!("{at}#{action}");
                let args = json!({"path": path, "args": {"title": "Done"}});
                let (text, failed) = tool(&agent(&notes), "tilo_do", args).await;
                let whose = format!("private_view: #{action} only changes what the person at");
                assert!(failed && text.contains(&whose), "{text}");
                assert!(notes.invoked.lock().unwrap().is_empty(), "nothing was invoked");
                let (text, _) = tool(&agent(&notes), "tilo_ls", json!({"path": at})).await;
                assert!(!text.contains(action), "never listed: {text}");
            }
        });
    }

    phase steps_run_in_order_and_stop_at_the_first_failure;
    {
        let host = Notes::new(true);
        run(async {
            let (text, failed) = tool(
                &agent(&host),
                "tilo_do",
                json!({"calls": [
                    {"path": "notes/Todo/body#append-paragraph", "args": {"text": "a"}},
                    {"path": "notes/Todo#rename"},
                    {"path": "notes/Todo/body#append-paragraph", "args": {"text": "never"}},
                ]}),
            )
            .await;
            assert!(failed, "{text}");
            assert!(text.starts_with("[1] notes/Todo/body#append-paragraph: ok\n{\"block\":\"b9\"}\n[2] notes/Todo#rename: failed: invalid_arguments"), "{text}");
            assert!(
                text.contains("stopped at 2 of 3. Step 1 completed. Check the current state before repeating any work."),
                "{text}"
            );
            assert_eq!(host.invoked().len(), 2, "the third step never ran");
        });
    }

    phase an_action_still_running_says_so_and_status_follows_it;
    {
        let host = Notes::new(true);
        run(async {
            let (text, failed) = tool(
                &agent(&host),
                "tilo_do",
                json!({"path": "notes/Todo#slow", "wait_ms": 30}),
            )
            .await;
            // A call still running is under way, not failed: it says how to follow it.
            assert!(!failed && text.starts_with("pending "), "{text}");
            let id = text
                .strip_prefix("pending ")
                .and_then(|rest| rest.split(':').next())
                .unwrap_or_else(|| panic!("{text}"));
            assert!(uuid::Uuid::parse_str(id).is_ok(), "{text}");
            let (status, failed) =
                tool(&agent(&host), "tilo_status", json!({"invocation_id": id})).await;
            assert!(!failed && status.starts_with("pending "), "{status}");
        });
    }

    phase a_watch_answers_changes_runs_and_presence;
    // A watch tells what happened since its cursor: a change to a resource and
    // who made it, a run that finished, and who is in the workspace.
    {
        let host = Notes::new(true);
        run(async {
            let server = agent(&host).agent_named("Claude Code");
            let (start, failed) = answer(&server, "tilo_watch", json!({"wait_ms": 50})).await;
            assert!(!failed, "{start}");
            // A watch with no cursor starts now: the presence it says is who is here now, and
            // nothing that happened yet is news.
            assert!(
                start["events"]
                    .as_array()
                    .unwrap_or(&Vec::new())
                    .iter()
                    .all(|event| event["kind"] == "presence"),
                "a watch with no cursor starts now, saying who is here: {start}"
            );
            let cursor = start["cursor"].as_str().unwrap().to_owned();

            host.changed(json!({
                "change": "c1a2",
                "happened": "edited",
                "sentence": "added \"Buy milk\"",
                "by": "Ada",
                "time_ms": 1_730_000_000_000_i64,
            }));
            host.people(Some(vec![
                tilo_actions::remote::Here {
                    who: "ada".into(),
                    name: "Ada".into(),
                    kind: "person".into(),
                    works_in: None,
                    devices: Vec::new(),
                },
                tilo_actions::remote::Here {
                    who: "agent:claude".into(),
                    name: "Claude Code".into(),
                    kind: "agent".into(),
                    works_in: None,
                    devices: Vec::new(),
                },
            ]));
            let (ran, failed) = answer(
                &server,
                "tilo_do",
                json!({"path":"notes/Todo/body#append-paragraph","args":{"text":"x"}}),
            )
            .await;
            assert!(!failed, "{ran}");

            let (watched, failed) = answer(
                &server,
                "tilo_watch",
                json!({"path":"notes/Todo","cursor":cursor,"wait_ms":50}),
            )
            .await;
            assert!(!failed, "{watched}");
            let events = watched["events"].as_array().unwrap();
            let change = events
                .iter()
                .find(|event| event["kind"] == "change")
                .expect("the change is told");
            assert_eq!(change["path"], "notes/Todo");
            assert_eq!(change["change"], "c1a2");
            assert_eq!(change["what"], "edited");
            assert_eq!(change["sentence"], "added \"Buy milk\"");
            assert_eq!(change["by"], "Ada");
            let told = events
                .iter()
                .find(|event| event["kind"] == "invocation")
                .unwrap_or_else(|| panic!("the invocation is told: {watched}"));
            assert_eq!(told["invocation_id"], ran["invocation_id"]);
            assert_eq!(told["path"], "notes#append-paragraph");
            assert_eq!(told["phase"], "succeeded");
            assert_eq!(
                told["title"], "Claude Code",
                "a step asked nothing is named by the agent"
            );
            let here = events
                .iter()
                .find(|event| event["kind"] == "presence")
                .expect("who is here is told");
            assert!(
                here["here"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|member| member["name"] == "Claude Code" && member["kind"] == "agent"),
                "{here}"
            );
            // Everything it told is told once.
            let (again, failed) = answer(
                &server,
                "tilo_watch",
                json!({"path":"notes/Todo","cursor":watched["cursor"].as_str().unwrap(),"wait_ms":50}),
            )
            .await;
            assert!(!failed, "{again}");
            assert_eq!(again["events"], json!([]), "{again}");
        });
    }

    phase an_action_the_person_must_allow_answers_pending_with_the_ask;
    // An action the person must allow: a typed call answers `pending` with the
    // ask rather than holding the caller, and the text a model reads is what it
    // was.
    {
        let host = Notes::new(true).asking();
        run(async {
            let server = agent(&host);
            let (asked, failed) = answer(&server, "tilo_do", json!({"path":"notes/Todo#delete"})).await;
            assert!(!failed, "pending is not an error: {asked}");
            assert_eq!(asked["status"], "pending");
            let id = asked["invocation_id"]
                .as_str()
                .expect("the call names its invocation");
            assert_eq!(asked["ask"]["invocation_id"], id);
            assert_eq!(asked["path"], "notes/Todo#delete");

            // A model still reads the refusal's words.
            let (text, failed) = tool(&server, "tilo_do", json!({"path":"notes/Todo#delete"})).await;
            assert!(failed, "{text}");
            assert!(text.contains("requires confirmation"), "{text}");
        });
    }

    phase find_answers_by_the_desktops_one_search_or_says_there_is_none;
    // `find` answers by the one search the desktop runs, and a host without one
    // says so: it never answers by a ranking of its own, which is what the
    // palette and text typed on the canvas would not agree with.
    {
        let host = Notes::new(true);
        run(async {
            let (text, failed) = tool(&agent(&host), "tilo_find", json!({"query": "Groceries"})).await;
            assert!(!failed, "{text}");
            // The note leads: a row about the note's body is about the note, too,
            // and every row names the app's path down to what it is about.
            assert_eq!(
                text.lines().next(),
                Some("notes/Notebook/Groceries  notes.page"),
                "{text}"
            );
            assert!(!text.contains("(old)"), "a hit no directory lists names no path: {text}");
            // A body far past the pages a listing reads is asked for by name.
            let paged = Notes { many: 10_000, ..host.clone() };
            let (text, _) = tool(&agent(&paged), "tilo_find", json!({"query": "9000"})).await;
            assert!(text.contains("notes/Notebook/Note 9000/body  "), "{text}");
            // A note and the body under it share a title and are named apart.
            let (text, _) = tool(&agent(&host), "tilo_find", json!({"query": "Todo"})).await;
            let body = "notes/Notebook/Todo/body#append-paragraph  Todo";
            for line in ["notes/Notebook/Todo  notes.page", body] {
                assert!(text.lines().any(|at| at == line), "{text}");
            }
            // A host with no search of its own is told so, never given a second
            // ranking's answers.
            let no_search = host.clone().without_search();
            let (text, failed) = tool(
                &agent(&no_search),
                "tilo_find",
                json!({"query": "Groceries"}),
            )
            .await;
            assert!(failed, "{text}");
            assert!(text.contains("keeps no search of its workspace"), "{text}");
        });
    }

    phase an_invocation_is_taken_back_and_stopped_through_its_record;
    // Undo and cancel are the invocation record's own actions: `tilo_status` asks the record,
    // and nothing beside it is looked for.
    {
        let host = Notes::new(true);
        run(async {
            let server = agent(&host);
            let (ran, failed) = answer(
                &server,
                "tilo_do",
                json!({"path":"notes/Todo/body#append-paragraph","args":{"text":"x"}}),
            )
            .await;
            assert!(!failed, "{ran}");
            let id = ran["invocation_id"].as_str().unwrap().to_owned();
            let (text, failed) = tool(
                &server,
                "tilo_status",
                json!({"invocation_id": id, "undo": true}),
            )
            .await;
            assert!(!failed, "{text}");
            assert_eq!(text, format!("{id} is taken back: what it changed is gone"));
            let undone = host.invoked.lock().unwrap().last().cloned().unwrap();
            assert_eq!(
                undone.target.provider,
                tilo_actions::remote::WORKSPACE_INVOCATIONS_PROVIDER
            );
            assert_eq!(undone.target.address.resource, id);
            assert_eq!(
                undone.target.address.action,
                tilo_action_services::workspace_invocations::UNDO
            );

            let (text, failed) = tool(
                &server,
                "tilo_do",
                json!({"path": "notes/Todo#slow", "wait_ms": 30}),
            )
            .await;
            assert!(!failed && text.starts_with("pending "), "{text}");
            let id = text
                .strip_prefix("pending ")
                .and_then(|rest| rest.split(':').next())
                .unwrap()
                .to_owned();
            let (text, failed) = tool(
                &server,
                "tilo_status",
                json!({"invocation_id": id, "cancel": true}),
            )
            .await;
            // A stopped call did not do what it was asked: the answer says so as a failure.
            assert_eq!((text.as_str(), failed), ("cancelled", true));
            let (text, failed) = tool(
                &server,
                "tilo_status",
                json!({"invocation_id": id, "cancel": true, "undo": true}),
            )
            .await;
            assert!(failed && text.contains("ask one of them"), "{text}");
        });
    }
}

/// A person who allows it while the call still waits for them is not said to be asked: the
/// call is answered with what the action did.
#[test]
fn a_call_whose_person_allows_it_within_its_wait_is_answered_with_what_it_did() {
    let notes = Notes::new(true);
    let (text, failed, held) = while_asked(
        &notes,
        &agent(&notes),
        ("rename", std::time::Duration::from_secs(2)),
        ("tilo_do", rename(&json!({}))),
    );
    assert!(!failed && text.starts_with("ok"), "{text}");
    assert!(
        held >= std::time::Duration::from_secs(2)
            && held < std::time::Duration::from_millis(DEFAULT_WAIT_MS),
        "answered after {held:?}"
    );
}

/// A call kept for a device of the person's that keeps their identity is answered at once as
/// asked, naming the record they answer: only they answer it, and no wait of the caller's brings
/// that answer, so the caller goes on and follows the call instead of holding it open.
#[test]
fn a_call_waiting_at_the_persons_root_is_answered_at_once() {
    let notes = Notes::new(true);
    *notes.at_root.lock().unwrap() = Some("slow");
    let (text, failed, held) = waited(async {
        let started = tokio::time::Instant::now();
        let (text, failed) = tool(
            &agent(&notes),
            "tilo_do",
            json!({"path": "notes/Todo#slow", "wait_ms": 60_000}),
        )
        .await;
        (text, failed, started.elapsed())
    });
    // It waits for its person, which is no failure: the answer names the record they answer.
    assert!(!failed && text.starts_with("asked: "), "{text}");
    assert!(
        text.contains(&format!("It waits in {ASKED_RECORD}.")),
        "{text}"
    );
    assert!(
        held < std::time::Duration::from_secs(1),
        "answered after {held:?}"
    );
}

/// The hosted agent asks the same tools as the ordinary MCP client. The
/// decision about a one-round reply must survive the conversion to model text.
#[test]
fn hosted_progress_preserves_questions_pending_work_and_cancellation() {
    let notes = Notes::new(true).asking();
    let server = agent(&notes);
    waited(async {
        let (ok, progress) = server
            .call_with_progress("tilo_do", rename(&json!({})))
            .await;
        assert_eq!(progress, ToolProgress::Complete);
        assert!(!ok.is_error && ok.text.starts_with("ok"));
        let (rejected, progress) = server
            .call_with_progress("tilo_do", json!({"path":"notes/Todo#delete"}))
            .await;
        assert!(rejected.is_error);
        assert_eq!(progress, ToolProgress::Incomplete);

        let id = tilo_actions::InvocationId::new().0.to_string();
        let (pending, progress) = server
            .call_with_progress(
                "tilo_do",
                json!({"path":"notes/Todo#slow","wait_ms":30,"invocation_id":id}),
            )
            .await;
        assert!(!pending.is_error && pending.text.starts_with("pending "));
        assert_eq!(progress, ToolProgress::Incomplete);
        let (_, progress) = server
            .call_with_progress("tilo_status", json!({"invocation_id":id}))
            .await;
        assert_eq!(progress, ToolProgress::Incomplete);
        let (cancelled, progress) = server
            .call_with_progress("tilo_status", json!({"invocation_id":id, "cancel":true}))
            .await;
        assert!(cancelled.is_error);
        assert_eq!(progress, ToolProgress::Incomplete);
        *notes.at_root.lock().unwrap() = Some("slow");
        let (asked, progress) = server
            .call_with_progress("tilo_do", json!({"path":"notes/Todo#slow","wait_ms":30}))
            .await;
        assert_eq!(progress, ToolProgress::Asked);
        assert!(!asked.is_error && asked.text.starts_with("asked: "));
    });
}

#[test]
fn hosted_progress_keeps_the_unfinished_step_of_a_batch() {
    let notes = Notes::new(true);
    let server = agent(&notes);
    waited(async {
        let slow = json!({"path":"notes/Todo#slow"});
        let renamed = rename(&json!({}));
        for (at_root, steps, expected) in [
            (
                None,
                vec![renamed.clone(), renamed.clone()],
                ToolProgress::Complete,
            ),
            (
                None,
                vec![slow.clone(), renamed.clone()],
                ToolProgress::Incomplete,
            ),
            (
                Some("slow"),
                vec![renamed, slow.clone()],
                ToolProgress::Asked,
            ),
            (
                Some("slow"),
                vec![slow, json!({"path":"notes/Todo#rename"})],
                ToolProgress::Incomplete,
            ),
        ] {
            *notes.at_root.lock().unwrap() = at_root;
            let (_, progress) = server
                .call_with_progress("tilo_do", json!({"calls":steps, "wait_ms":30}))
                .await;
            assert_eq!(progress, expected);
        }
        let (partial, progress) = server
            .call_with_progress(
                "tilo_read",
                json!({"paths":["notes/Todo", "notes/No such page"]}),
            )
            .await;
        assert!(!partial.is_error, "the successful read is still available");
        assert_eq!(progress, ToolProgress::Incomplete);
    });
}

/// `tilo_status` naming no invocation says what the caller ran and how each stands, as the
/// workspace's invocations record lists it, the calls that named no id of their own among them,
/// rather than refusing the call for a missing field.
#[test]
fn a_status_naming_no_invocation_lists_the_sessions_invocations() {
    let host = Notes::new(true);
    run(async {
        let server = agent(&host);
        let (text, failed) = tool(&server, "tilo_status", json!({})).await;
        assert!(!failed, "{text}");
        assert!(text.contains("ran nothing yet"), "{text}");
        let (text, failed) = tool(
            &server,
            "tilo_do",
            json!({"path": "notes/Todo/body#append-paragraph", "args": {"text": "Buy milk"}}),
        )
        .await;
        assert!(!failed, "{text}");
        let (text, failed) = tool(&server, "tilo_status", json!({})).await;
        assert!(!failed, "{text}");
        let line = text
            .lines()
            .find(|line| line.contains("notes#append-paragraph"))
            .unwrap_or_else(|| panic!("the call is listed: {text}"));
        let id = line.split_whitespace().next().unwrap();
        assert!(line.ends_with("succeeded"), "{line}");
        // The id it lists is one `tilo_status` answers for.
        let (one, failed) = tool(&server, "tilo_status", json!({"invocation_id": id})).await;
        assert!(!failed, "{one}");
        let (refused, failed) = tool(&server, "tilo_status", json!({"cancel": true})).await;
        assert!(failed && refused.contains("invocation_id"), "{refused}");
    });
}

#[path = "mcp_agent_link_tests.rs"]
mod link;

/// The words of a search, as the desktop's one search reads a query.
fn needle_words(needle: &str) -> Vec<String> {
    needle
        .split(|c: char| c.is_whitespace() || c == ',')
        .filter(|word| !word.is_empty())
        .map(str::to_lowercase)
        .collect()
}

/// How many of `words` begin a word of the row's names, or are one of those
/// words in another inflection.
fn word_score(row: &CatalogueRow, words: &[String]) -> usize {
    let mut names = vec![
        row.resource.label.as_str(),
        row.resource.kind.as_str(),
        row.app_id.as_str(),
    ];
    if let Some(action) = &row.action {
        names.extend([action.address.action.as_str(), action.action_label.as_str()]);
        names.extend(action.description.as_deref());
        for param in &action.params {
            names.extend([param.name.as_ref(), param.description.as_ref()]);
        }
    }
    let names = names
        .iter()
        .flat_map(|name| name.split(|c: char| !c.is_alphanumeric()))
        .filter(|token| !token.is_empty())
        .map(str::to_lowercase)
        .collect::<Vec<_>>();
    let stems = names
        .iter()
        .map(|name| tilo_actions::remote::stem_word(name))
        .collect::<Vec<_>>();
    words
        .iter()
        .filter(|word| {
            let stemmed = tilo_actions::remote::stem_word(word);
            // A word begins a name's word, or is that word in another
            // inflection: "drawing" and "draw" are the same word to a
            // caller describing what it wants to do.
            names.iter().any(|name| name.starts_with(word.as_str())) || stems.contains(&stemmed)
        })
        .count()
}

/// A client written against the earlier tool names is answered by the tools that do the same now:
/// a batch stops at its first failure, a call waited on is cancelled, and apps, an action's
/// parameters and a search answer as `tilo_ls` and `tilo_find` do. None is listed, and a peer id,
/// which addresses nothing now, is refused in words.
#[test]
fn earlier_tool_names_are_answered_by_the_tools_that_do_it_now() {
    let host = Notes::new(true);
    run(async {
        let server = agent(&host);
        let listed = server
            .handle(json!({"jsonrpc":"2.0","id":1,"method":"tools/list"}))
            .await
            .unwrap();
        for earlier in [
            "tilo_invoke",
            "tilo_cancel",
            "tilo_list_apps",
            "tilo_query",
            "tilo_resolve",
        ] {
            assert!(!listed.to_string().contains(earlier), "{earlier} is listed");
        }

        let (text, failed) = tool(
            &server,
            "tilo_invoke",
            json!({"app_id": "notes", "calls": [
                {"resource": "Todo/body", "action": "append-paragraph", "arguments": {"text": "a"}},
                {"resource": "Todo", "action": "rename"},
                {"resource": "Todo/body", "action": "append-paragraph", "arguments": {"text": "never"}},
            ]}),
        )
        .await;
        assert!(
            failed && text.contains("stopped at 2 of 3. Step 1 completed. Check the current state before repeating any work."),
            "{text}"
        );
        assert_eq!(host.invoked().len(), 2, "the third step never ran");

        let (text, failed) = tool(
            &server,
            "tilo_invoke",
            json!({"app_id": "notes", "resource": "Todo", "action": "slow", "wait_ms": 30}),
        )
        .await;
        assert!(!failed && text.starts_with("pending "), "{text}");
        let id = text
            .strip_prefix("pending ")
            .and_then(|rest| rest.split(':').next())
            .unwrap()
            .to_owned();
        let (text, failed) = tool(&server, "tilo_cancel", json!({"invocation_id": id})).await;
        assert_eq!((text.as_str(), failed), ("cancelled", true));

        for (earlier, arguments, now, as_now) in [
            ("tilo_list_apps", json!({}), "tilo_ls", json!({})),
            (
                "tilo_resolve",
                json!({"app_id": "notes", "resource": "Todo", "action": "rename"}),
                "tilo_ls",
                json!({"path": "notes/Todo#rename"}),
            ),
            (
                "tilo_query",
                json!({"needle": "Groceries"}),
                "tilo_find",
                json!({"query": "Groceries"}),
            ),
            (
                "tilo_query",
                json!({"app_id": "notes"}),
                "tilo_ls",
                json!({"path": "notes"}),
            ),
        ] {
            let (said, failed) = tool(&server, earlier, arguments).await;
            assert!(!failed, "{earlier}: {said}");
            assert_eq!(
                said,
                tool(&server, now, as_now).await.0,
                "{earlier} answers as {now}"
            );
        }

        let refused = server
            .handle(
                json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{
                "name": "tilo_invoke",
                "arguments": {"peer_id": 3, "resource": "Todo", "action": "rename"}}}),
            )
            .await
            .unwrap();
        assert!(refused.to_string().contains("peer_id is gone"), "{refused}");
        let refused = server
            .typed("tilo_list_apps", json!({"after_peer": 3}), None)
            .await
            .unwrap_err();
        assert!(
            refused.error.to_string().contains("cursor"),
            "{:?}",
            refused.error
        );
    });
}

/// `tilo do` and an agent name an action the same way: by its id or its title at the path of what
/// it acts on, the app's name standing for its resources. Each name is the one action it names,
/// invoked once with what was given; a name nothing carries invokes nothing.
#[test]
fn an_action_is_named_by_its_id_or_its_title_at_its_path() {
    let host = Notes::new(true);
    run(async {
        let server = agent(&host);
        for path in [
            "notes/Todo/body#append-paragraph",
            "notes/Todo/body#Append paragraph",
        ] {
            let (text, failed) = tool(
                &server,
                "tilo_do",
                json!({"path": path, "args": {"text": "Groceries"}}),
            )
            .await;
            assert!(!failed, "{path}: {text}");
        }
        let invoked = host.invoked();
        assert_eq!(invoked.len(), 2, "{invoked:?}");
        for (_, action, args) in &invoked {
            assert_eq!(action, "append-paragraph");
            assert_eq!(args["text"], "Groceries");
        }
        let (text, failed) = tool(&server, "tilo_do", json!({"path": "notes/Todo/body#fly"})).await;
        assert!(failed, "{text}");
        assert_eq!(host.invoked().len(), 2, "nothing unclear is invoked");
    });
}

/// A client's `initialize` names the language it reads beside its workspace and key, and the
/// listing it then asks for names the app's verbs in it: the edge from the client's handshake to
/// the words an agent reads.
#[test]
fn an_initialize_language_names_the_listings_verbs() {
    let initialize = br#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{
        "protocolVersion":"2025-06-18",
        "clientInfo":{"name":"Claude Code"},
        "capabilities":{"experimental":{"so.tilo":{"language":"de-DE"}}}}}"#;
    let hello = crate::session_api::parse_hello(initialize).expect("the initialize is read");
    assert_eq!(
        hello.language.as_deref(),
        Some("de-DE"),
        "the language the client reads, beside its workspace and key"
    );
    run(async {
        let notes = Notes::new(true);
        let (text, failed) = tool(
            &agent(&notes).in_language(hello.language),
            "tilo_ls",
            json!({"path": "notes/Todo"}),
        )
        .await;
        assert!(!failed, "{text}");
        assert!(text.contains("Umbenennen"), "the verb in German: {text}");

        // A client that names none reads the app's own words.
        let (text, failed) = tool(
            &agent(&notes).in_language(None),
            "tilo_ls",
            json!({"path": "notes/Todo"}),
        )
        .await;
        assert!(!failed, "{text}");
        assert!(text.contains("Rename note"), "the app's own words: {text}");
    });
}

/// A call whose action is still running when its wait is over is answered as under way, not as
/// a failure: its caller reads that it runs and how to follow it, and no `isError` says the call
/// did not happen.
#[test]
fn a_call_still_running_is_answered_under_way_not_failed() {
    let notes = Notes::new(true);
    let (text, failed) = waited(async {
        tool(
            &agent(&notes),
            "tilo_do",
            json!({"path": "notes/Todo#slow", "wait_ms": 20}),
        )
        .await
    });
    assert!(text.starts_with("pending "), "{text}");
    assert!(!failed, "a call under way is no failure: {text}");
}

/// A server that holds its calls for their answers answers a call that named no wait when its
/// action ends, rather than after the default wait and only to say the call is pending.
#[test]
fn a_server_holding_calls_answers_them_when_their_action_ends() {
    use crate::test_hosts::HeldHost;
    use tilo_actions::InvocationId;
    let host = HeldHost::default();
    // What the device's own endpoint holds for the calls a person's first command makes.
    let server =
        agent(&host).holding_calls_for(std::time::Duration::from_millis(crate::MAX_WAIT_MS));
    let invocation = InvocationId::new();
    let finishing = host;
    let ended = invocation;
    let (text, failed, held) = waited(async move {
        let started = tokio::time::Instant::now();
        // The action ends past the default wait, inside the one the server holds.
        tokio::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_secs(6)).await;
            finishing.finish(ended);
        });
        let (text, failed) = tool(
            &server,
            "tilo_do",
            json!({"path": "test/Note#apply", "args": {},
                   "invocation_id": invocation.0.to_string()}),
        )
        .await;
        (text, failed, started.elapsed())
    });
    assert_eq!(text, "ok", "the call was not held to its end: {text}");
    assert!(!failed);
    assert!(
        held >= std::time::Duration::from_secs(6),
        "answered after {held:?}"
    );
}

/// A call held by its server's own wait that outlasts it is answered `pending` then: not at
/// once, and not after the default wait.
#[test]
fn a_server_holding_calls_answers_pending_past_its_own_wait() {
    use crate::test_hosts::{HeldHost, run};
    use tilo_actions::InvocationId;
    let host = HeldHost::default();
    let server = agent(&host).holding_calls_for(std::time::Duration::from_millis(120));
    let invocation = InvocationId::new();
    let (text, failed, held) = run(async move {
        let started = tokio::time::Instant::now();
        let (text, failed) = tool(
            &server,
            "tilo_do",
            json!({"path": "test/Note#apply", "args": {},
                   "invocation_id": invocation.0.to_string()}),
        )
        .await;
        (text, failed, started.elapsed())
    });
    assert!(text.starts_with("pending "), "{text}");
    assert!(!failed, "a call under way is no failure: {text}");
    assert!(
        held >= std::time::Duration::from_millis(110) && held < std::time::Duration::from_secs(1),
        "answered after {held:?}"
    );
}

#[test]
fn a_document_card_uses_only_the_record_this_read_reached() {
    let notes = Notes::new(false).records_served();
    run(async {
        let server = agent(&notes);
        let read = server.read_document("notes/Todo").await.unwrap();
        assert_eq!(read.app, APP);
        assert_eq!(read.record, "the-workspaces-notes");
        // Groceries is listed, but the fixture's reader fails on that page.
        assert!(server.read_document("notes/Groceries").await.is_err());
        assert!(server.read_document("notes/Missing").await.is_err());
        // A running app answers on its numbered provider, even when the
        // document is its own workspace root. The path selects the app.
        let live = Notes::new(true).with_foreign_root();
        let window = agent(&live).read_document("notes").await.unwrap();
        assert_eq!(window.app, APP);
        assert_eq!(format!("tl:{}:{}", window.app, window.record), OWN_ROOT);
        // The same reader cannot substitute its root for a different record
        // explicitly named by the serving provider.
        let conflict = Notes::new(false).records_served().with_foreign_root();
        assert!(
            agent(&conflict)
                .read_document("notes")
                .await
                .unwrap_err()
                .contains("different documents")
        );
        let refused = Notes::new(false).records_served().keeping_the_read_off();
        assert!(agent(&refused).read_document("notes/Todo").await.is_err());
    });
}

/// A read a turn's rules keep off its directory is refused as not permitted, before anything
/// else reads it: the record the host would read it as is never asked, so no reader beside the
/// workspace's decision answers what the rules forbid.
#[test]
fn a_read_the_turns_rules_keep_off_is_refused_before_its_record_is_read() {
    let notes = Notes::new(true).keeping_the_read_off();
    run(async {
        let (text, failed) = tool(&agent(&notes), "tilo_read", json!({"path": "notes/Todo"})).await;
        assert!(failed && text.starts_with("not_permitted"), "{text}");
    });
}

/// An agent reads an app's view where the workspace only serves the app's records and no
/// instance of it runs: the records are no window, so the app is started without one and the
/// view read there, at once. Read as the record, its actions name no view of the app, and the
/// answer would be that nothing shows it.
#[test]
fn an_agents_view_of_an_app_its_workspace_serves_starts_it_and_reads_its_view() {
    let notes = Notes::new(false).records_served();
    run(async {
        let asked = std::time::Instant::now();
        let (text, failed) = tool(&agent(&notes), "tilo_view", json!({"path": "notes"})).await;
        assert!(!failed, "{text}");
        assert!(text.contains("Todo"), "the app's own view: {text}");
        assert!(
            *notes.running.lock().unwrap(),
            "the app was started to show its view"
        );
        assert!(
            asked.elapsed() < std::time::Duration::from_secs(5),
            "a view of an app it starts answers as fast as a read: {:?}",
            asked.elapsed()
        );
    });
}

#[path = "mcp_read_projection_tests.rs"]
mod read_projection;
#[path = "mcp_turn_efficiency_tests.rs"]
mod turn_efficiency;
#[path = "mcp_window_page_tests.rs"]
mod window_page;

#[derive(Clone, Copy)]
enum BatchAnswer {
    Observed,
    Immediate(tilo_actions::InvocationId),
    WrongObservation(tilo_actions::InvocationId),
    Rebound(tilo_actions::InvocationId),
    WrongRejection(tilo_actions::InvocationId),
}

/// Only caller-correlated terminal answers can advance a batch.
#[test]
fn partial_batch_identity_boundary() {
    use tilo_actions::InvocationId;
    run(async {
        let asked = InvocationId::new();
        let unrelated = InvocationId::new();
        let distinct = asked != unrelated;
        assert!(distinct);
        for answer in [
            BatchAnswer::Immediate(asked),
            BatchAnswer::Immediate(unrelated),
            BatchAnswer::WrongObservation(unrelated),
            BatchAnswer::WrongRejection(unrelated),
            BatchAnswer::Observed,
        ] {
            let mut host = Notes::new(true);
            host.batch_answer = answer;
            let server = agent(&host);
            let args = json!({"invocation_id":asked.to_string(),"wait_ms":0,"calls":[
                {"path":"notes/Todo/body#append-paragraph","args":{"text":"fiction"}},
                {"path":"notes/Todo#rename"},
                {"path":"notes/Todo#slow"}
            ]});
            let reply = server
                .agent_reply("tilo_do", args.clone(), true)
                .await
                .ok()
                .unwrap();
            assert!(reply.failed);
            let body = reply.structured.unwrap();
            let valid = matches!(answer, BatchAnswer::Observed)
                || matches!(answer,BatchAnswer::Immediate(id) if id==asked);
            let stop = usize::from(valid);
            assert!(
                body["stopped_at"] == stop && body["steps"].as_array().unwrap().len() == stop + 1
            );
            let first = &body["steps"][0];
            if valid {
                assert!(first["status"] == "ok" && first["invocation_id"] == asked.to_string());
                check_issued(&host, asked);
            } else {
                assert!(first["status"] == "failed" && first.get("result").is_none());
                assert!(!body.to_string().contains("foreign-marker"));
                assert_eq!(host.invoked().len(), 1);
            }
            let mut fresh = Notes::new(true);
            fresh.batch_answer = answer;
            let Err(failure) = agent(&fresh).typed("tilo_do", args, None).await else {
                panic!("expected typed failure")
            };
            assert!(
                failure.error["code"]
                    == (if valid {
                        "invalid_arguments"
                    } else {
                        "unavailable"
                    })
                    && if valid {
                        failure.error["next_steps"]
                            == json!([
                                "Check the failed step’s parameters before making changes.",
                                "Step 1 completed. Check the current state before repeating any work."
                            ])
                    } else {
                        failure.error.get("next_steps").is_none()
                    }
            );
            assert!(failure.error.get("steps").is_none());
            if valid {
                check_issued(&fresh, asked);
            } else {
                assert_eq!(fresh.invoked().len(), 1);
                assert!(
                    failure.error["message"]
                        .as_str()
                        .unwrap()
                        .contains("outcome is unknown")
                );
            }
        }
    });
}

fn check_issued(host: &Notes, asked: tilo_actions::InvocationId) {
    let calls = host.invoked.lock().unwrap().clone();
    assert_eq!(calls.len(), 2);
    assert!(calls[0].invocation == asked && calls[1].invocation != asked);
    assert!(
        calls[0].target.address.action == "append-paragraph"
            && calls[1].target.address.action == "rename"
    );
}

#[test]
fn partial_batch_identity_follow_and_cached_target() {
    use tilo_actions::InvocationId;
    run(async {
        let mut host = Notes::new(true);
        let internal = InvocationId::new();
        host.batch_answer = BatchAnswer::Rebound(internal);
        let server = agent(&host);
        let requested = InvocationId::new();
        let distinct = internal != requested;
        assert!(distinct);
        let append = json!({"path":"notes/Todo/body#append-paragraph","args":{"text":"fiction"}});
        for wait in [0, 31] {
            let result = server
                .typed(
                    "tilo_do",
                    json!({"calls":[append],"wait_ms":wait,"invocation_id":requested.to_string()}),
                    None,
                )
                .await
                .ok()
                .unwrap();
            assert!(
                result["steps"][0]["status"] == "ok"
                    && result["steps"][0]["invocation_id"] == requested.to_string()
            );
            assert_eq!(host.invoked().len(), 1);
        }
        let new = server
            .typed("tilo_do", json!({"calls":[append],"wait_ms":0}), None)
            .await
            .ok()
            .unwrap();
        assert!(
            new["steps"][0]["status"] == "ok"
                && new["steps"][0]["invocation_id"] != requested.to_string()
        );
        assert_eq!(host.invoked().len(), 2);

        let mut cached = Notes::new(true);
        cached.batch_answer = BatchAnswer::WrongObservation(internal);
        let server = agent(&cached);
        let warm = json!({"path":"notes/Todo/body#append-paragraph","args":{"text":"warm"}});
        let args = json!({"wait_ms":0,"calls":[warm,append,rename(&json!({}))]});
        let Err(failure) = server.typed("tilo_do", args, None).await else {
            panic!("expected mismatch")
        };
        assert!(
            failure.error["code"] == "unavailable"
                && !failure.error.to_string().contains("foreign-marker")
        );
        assert_eq!(cached.invoked().len(), 2);
    });
}

#[test]
fn direct_receipts_activation_after_cancellation() {
    run(async {
        let host = Notes::new(true);
        let server = agent(&host);
        let descriptor = host
            .row(
                "",
                NOTEBOOK,
                "window",
                "Window",
                Some((
                    collab_types::app_actions::ACTIVATE_WINDOW,
                    "Show",
                    vec![],
                    tilo_actions::OperationKind::View,
                )),
                false,
            )
            .action
            .unwrap();
        for state in ["cancelled", "failed", "succeeded"] {
            let value = json!({"update":{"state":state}});
            let _ = server.show_activated(&descriptor, &value, ("1", APP)).await;
            assert_eq!(host.invoked().len(), usize::from(state == "succeeded"));
        }
    });
}

#[test]
fn partial_batch_history() {
    run(async {
        for (count, pending) in [(0, false), (1, false), (2, false), (0, true), (1, true)] {
            let host = Notes::new(true);
            let server = McpServer::for_person(host.clone(), "workspace".into(), "reader");
            let mut calls = vec![
                json!({"path":"notes/Todo/body#append-paragraph","args":{"text":"completed: marker"}});
                count
            ];
            if pending {
                calls.push(json!({"path":"notes/Todo#slow"}));
            }
            calls.push(json!({"path":"notes/Todo#rename"}));
            calls.push(json!({"path":"notes/Todo#slow"}));
            let args = json!({"calls":calls,"wait_ms":0});
            let Err(refused) = server.typed("tilo_do", args, None).await else {
                panic!("missing refusal")
            };
            assert_eq!(host.invoked().len(), count + usize::from(pending) + 1);
            let error = refused.error;
            assert!(
                error["code"] == "invalid_arguments"
                    && error["message"]
                        .as_str()
                        .unwrap()
                        .contains("argument `title` is required")
            );
            let hints = error["next_steps"].as_array().unwrap();
            assert_eq!(
                hints.first().unwrap(),
                "Check the failed step’s parameters before making changes."
            );
            assert_eq!(hints.len(), 1 + usize::from(count > 0));
            if count > 0 {
                assert_eq!(
                    hints.get(1).unwrap(),
                    if count == 1 {
                        "Step 1 completed. Check the current state before repeating any work."
                    } else {
                        "Steps 1–2 completed. Check the current state before repeating any work."
                    }
                );
            }
            assert!(
                !error.to_string().contains("marker")
                    && !error.to_string().contains("stay applied")
            );
        }
    });
}

#[test]
fn partial_batch_range_stays_nested() {
    run(async {
        let host = Notes::new(true);
        let server = McpServer::for_person(host.clone(), "workspace".into(), "reader");
        let args = json!({"calls":[{"path":"notes/Todo#rename","args":{"title":"range-fixture"}},{"path":"notes/Todo#slow"}],"wait_ms":0});
        let reply = server
            .agent_reply("tilo_do", args, true)
            .await
            .ok()
            .unwrap();
        assert!(reply.failed && host.invoked().len() == 1);
        let value = reply.structured.unwrap();
        assert!(
            value["error"]["code"] == "invalid_arguments"
                && value["error"]["message"]
                    == "stopped at 1 of 2: unavailable: storage busy\noutside range"
        );
        let nested = &value["steps"][0]["error"]["next_steps"];
        let rendered = nested.to_string();
        assert!(
            rendered.contains("123 雪")
                && rendered.contains("fixture-handle")
                && rendered.contains("nested")
                && rendered.contains("Step 1 completed.")
                && rendered.contains("notes/Todo")
        );
        assert!(
            value["error"]["next_steps"] != *nested,
            "outer guidance reproduced the complete nested range and path"
        );
        let safe = value["error"]["next_steps"]
            == json!(["Check the failed step’s parameters before making changes."]);
        assert!(safe);
    });
}

#[test]
fn partial_batch_gap_and_cancel() {
    run(async {
        let host = Notes::new(true);
        let server = agent(&host);
        let append = json!({"path":"notes/Todo/body#append-paragraph","args":{"text":"fiction"}});
        let args = json!({"calls":[append,{"path":"notes/Todo#slow"},append,{"path":"notes/Todo#rename"},append],"wait_ms":0});
        let reply = server
            .agent_reply("tilo_do", args, true)
            .await
            .ok()
            .unwrap();
        let value = reply.structured.unwrap();
        assert!(reply.failed && host.invoked().len() == 4);
        assert!(
            value["steps"][0]["status"] == "ok"
                && value["steps"][1]["status"] == "pending"
                && value["steps"][2]["status"] == "ok"
                && value["steps"][3]["status"] == "failed"
        );
        let safe = value["error"]["next_steps"]
            == json!([
                "Check the failed step’s parameters before making changes.",
                "Step 1 completed. Check the current state before repeating any work."
            ]);
        assert!(safe);
        let id = tilo_actions::InvocationId::new();
        host.cancelled.lock().unwrap().insert(id);
        let Err(failure) = server
            .typed(
                "tilo_do",
                json!({"calls":[append,append],"invocation_id":id.to_string(),"wait_ms":0}),
                None,
            )
            .await
        else {
            panic!("missing cancellation")
        };
        assert!(failure.error["code"] == "cancelled" && failure.error.get("next_steps").is_none());
        assert_eq!(host.invoked().len(), 5);
    });
}

#[test]
fn partial_batch_operational_failure_keeps_only_confirmed_history() {
    run(async {
        for prefix in [false, true] {
            let host = Notes::new(true);
            let server = McpServer::for_person(host.clone(), "workspace".into(), "reader");
            let mut calls = Vec::new();
            if prefix {
                calls.push(
                    json!({"path":"notes/Todo/body#append-paragraph","args":{"text":"fiction"}}),
                );
            }
            calls.push(json!({"path":"notes/Todo#rename","args":{"title":"storage-fixture"}}));
            calls.push(json!({"path":"notes/Todo#slow"}));
            let Err(failure) = server
                .typed("tilo_do", json!({"calls":calls,"wait_ms":0}), None)
                .await
            else {
                panic!("missing failure")
            };
            assert_eq!(host.invoked().len(), 1 + usize::from(prefix));
            let error = failure.error;
            assert!(
                error["code"] == "unavailable"
                    && error["message"]
                        .as_str()
                        .unwrap()
                        .ends_with("invalid_arguments: misleading label\nStorage busy")
            );
            let expected = prefix.then(|| {
                json!(["Step 1 completed. Check the current state before repeating any work."])
            });
            let matches = error.get("next_steps") == expected.as_ref();
            assert!(matches, "operational failure received unrelated advice");
        }
    });
}

#[test]
fn empty_search_reports_its_scope_without_claiming_absence() {
    waited(async {
        let host = Notes::new(true);
        let server = agent(&host);
        let query = "unlisted \"orchid\"";
        for args in [
            json!({"query":query}),
            json!({"query":query,"app":APP,"read":1}),
        ] {
            let (text, failed) = tool(&server, "tilo_find", args.clone()).await;
            assert!(!failed, "{text}");
            assert!(text.starts_with(&format!(
                "No matches to show for {} in this scope.",
                json!(query)
            )));
            for part in [
                "Recent edits may take time to appear.",
                "workspace files",
                "the web",
                "mail still on its server",
                "conversations you take no part in",
                "tilo_ls",
            ] {
                assert!(text.contains(part), "{text}");
            }
            let (body, failed) = answer(&server, "tilo_find", args).await;
            assert!(!failed);
            assert_eq!(body, json!({"query":query,"hits":[]}));
        }
        for args in [
            json!({"query":"  "}),
            json!({"query":query,"app":"unknown-example"}),
        ] {
            let (text, failed) = tool(&server, "tilo_find", args).await;
            assert!(failed && !text.contains("Recent edits"), "{text}");
        }
        let (text, failed) = tool(
            &agent(&host.without_search()),
            "tilo_find",
            json!({"query":query}),
        )
        .await;
        assert!(
            failed && text.contains("keeps no search of its workspace"),
            "{text}"
        );
        let stopped = tilo_actions::remote::TestProvider::new().answering(|_, request| {
            assert!(tilo_workspace_records::search::is_search(&request.target));
            tilo_actions::remote::pending().1
        });
        let (text, failed) = tool(
            &agent(&Arc::new(stopped)),
            "tilo_find",
            json!({"query":query}),
        )
        .await;
        assert!(
            failed && text.contains("search stopped answering"),
            "{text}"
        );
    });
}
