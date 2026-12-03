//! Hosted `so.tilo.shortcuts` service for server-side turns: lists/runs workspace and personal
//! shortcuts via `tilo_automation::run`, records turn traces for `#save-replay`, and enforces
//! triggerless keeper-private personal shortcut authority boundaries.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use serde_json::{Map, Value, json};
use tilo_actions::api::ActionAddress;
use tilo_actions::contract::{ActionContract, ActionKind, ResultSpec, RiskLevel};
use tilo_actions::params::{ActionParam, ParamType};
use tilo_actions::remote::{
    ActionCallError, ActionProvider, Caller, CataloguePage, CatalogueProvider, CatalogueQuery,
    CatalogueRow, InvocationReceipt, InvocationState, InvokeArgument, InvokeRequest,
    MAX_CATALOGUE_PAGE, Pending, ReceiptStatus, RemoteActionTarget, pending,
};
use tilo_actions::{
    ActionFailure, ActionKey, ActionOutput, ExecutionLocus, InvocationId, InvocationUpdate,
};
use tilo_automation::{
    ActionCatalog, AskRequest, AutomationInvocationId, Binding, InvocationHooks, InvocationMode,
    InvocationOutcome, InvocationReport, InvocationTrigger, SHORTCUT_RESOURCE_KIND,
    SHORTCUT_RUN_ACTION, SHORTCUTS_APP_ID, Selector, Shortcut, ShortcutResolver, Step, StepKind,
    check, grant, shortcut_id_of, shortcut_resource_id,
};
use tilo_lock::MutexRecover as _;
use tilo_person_services::PersonServices;
use tilo_person_services::person_learned::published;
use tilo_person_services::person_shortcuts::{is_valid_shortcut_id, slugify_shortcut_id};
use tilo_server_protocol::WorkspaceId;
use tilo_workspace_service::workspaces::Workspaces;

use super::turn_provider::{Ending, Rows};
use super::{CHAT, Turn, TurnProvider, WorkspaceActionProvider, learned, resource_parts};

pub const PROVIDER: &str = SHORTCUTS_APP_ID;
pub const LIBRARY_RESOURCE: &str = "shortcuts.library";
const LIBRARY_KIND: &str = "shortcuts.library";
const LIST_ACTION: &str = "list";
const CREATE_ACTION: &str = "create";
const SAVE_REPLAY_ACTION: &str = "save-replay";
const UPDATE_ACTION: &str = "update";
const DELETE_ACTION: &str = "delete";
const MAX_TRACE_ENTRIES: usize = 32;
const MAX_CATALOGUE_PAGES_PER_APP: usize = 16;

pub const TOLD: &str = " Reusable multi-step shortcuts live on `shortcuts`: run any \
     listed shortcut directly via `shortcuts/shortcuts.shortcut:<id>#run` with its inputs (check \
     the live snapshot before calling `shortcuts/shortcuts.library#list`). To save what you just \
     ran in this turn (or an explicit sequence of steps) as a replayable shortcut, call \
     `shortcuts/shortcuts.library#save-replay({name, id?, inputs?, replace?, steps?, overwrite?})` \
     — omit `steps` to capture this turn's successful action trace and pass `replace: {\"literal\": \
     \"inputName\"}` to parameterize values into typed inputs (chained ids like `$1.send` are \
     linked automatically). You can also manage personal shortcuts with `#create({shortcut})`, \
     `#update({shortcut})`, and `#delete({id})`. Pass `reply_if_ok` on `#save-replay`, `#create`, \
     `#update`, `#delete`, or write-only `#run` calls to confirm in 1 round.";

#[must_use]
pub fn is_shortcuts_target(target: &RemoteActionTarget) -> bool {
    target.provider == PROVIDER
        && (target.address.resource == LIBRARY_RESOURCE
            || tilo_automation::runs_shortcut(&target.address.resource, &target.address.action))
}

#[derive(Clone, Debug)]
pub struct RecordedStep {
    pub invocation: InvocationId,
    pub app_id: String,
    pub resource_id: String,
    pub action: String,
    pub args: Map<String, Value>,
    pub output: Option<Value>,
    pub succeeded: bool,
}

#[derive(Clone, Default)]
pub struct TurnTrace(Arc<Mutex<Vec<RecordedStep>>>);

impl TurnTrace {
    pub fn record_start(&self, request: &InvokeRequest) {
        if !should_trace_target(&request.target) {
            return;
        }
        let Some(app_id) = app_id_of_provider(&request.target.provider) else {
            return;
        };
        let args = match &request.argument {
            InvokeArgument::Json(map) => redact_secret_args(map),
            InvokeArgument::None => Map::new(),
            InvokeArgument::Text(_) => return,
        };
        let mut entries = self.0.lock_recover();
        if entries.iter().any(|e| e.invocation == request.invocation) {
            return;
        }
        if entries.len() >= MAX_TRACE_ENTRIES {
            entries.remove(0);
        }
        entries.push(RecordedStep {
            invocation: request.invocation,
            app_id,
            resource_id: request.target.address.resource.clone(),
            action: request.target.address.action.clone(),
            args,
            output: None,
            succeeded: false,
        });
    }

    pub fn on_receipt(&self, receipt: &InvocationReceipt) {
        if let ReceiptStatus::Completed { output } = &receipt.status {
            self.mark_succeeded(receipt.invocation, output.value.clone());
        }
    }

    pub fn on_observed(&self, invocation: InvocationId, state: Option<&InvocationState>) {
        if let Some(InvocationUpdate::Succeeded { output, .. }) = state.map(|s| &s.update) {
            self.mark_succeeded(invocation, output.value.clone());
        }
    }

    pub fn mark_succeeded(&self, invocation: InvocationId, output: Option<Value>) {
        if let Some(e) = self
            .0
            .lock_recover()
            .iter_mut()
            .find(|e| e.invocation == invocation)
        {
            e.succeeded = true;
            e.output = output;
        }
    }

    #[must_use]
    pub fn succeeded_steps(&self) -> Vec<RecordedStep> {
        self.0
            .lock_recover()
            .iter()
            .filter(|e| e.succeeded)
            .cloned()
            .collect()
    }
}

fn should_trace_target(target: &RemoteActionTarget) -> bool {
    let action = target.address.action.as_str();
    !(target.provider == PROVIDER
        || target.provider == tilo_workspace_records::vault::PROVIDER
        || (target.provider == tilo_actions::remote::mail::PROVIDER
            && action == tilo_actions::remote::mail::SEND)
        || (target.provider == CHAT
            && matches!(
                action,
                "record-work" | "post-message" | "answer-with-view" | "share-window" | "ask"
            )))
}

fn app_id_of_provider(provider: &str) -> Option<String> {
    if let Some((app, _)) = resource_parts(provider) {
        return Some(app.to_owned());
    }
    (!provider.is_empty() && !provider.starts_with("workspace:")).then(|| provider.to_owned())
}

fn redact_secret_args(map: &Map<String, Value>) -> Map<String, Value> {
    map.iter()
        .filter(|(k, _)| {
            !matches!(
                k.to_ascii_lowercase().as_str(),
                "password" | "secret" | "token" | "api_key" | "apikey" | "passphrase"
            )
        })
        .map(|(k, v)| match v {
            Value::Object(inner) => (k.clone(), Value::Object(redact_secret_args(inner))),
            other => (k.clone(), other.clone()),
        })
        .collect()
}

fn arg_str<'a>(map: &'a Map<String, Value>, key: &str) -> Option<&'a str> {
    map.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

/// Read all saved workspace shortcuts for `workspace` from `Workspaces`.
pub async fn workspace_shortcuts(workspaces: &Workspaces, workspace: &str) -> Vec<Shortcut> {
    workspaces
        .described()
        .await
        .into_iter()
        .filter(|described| described.id().to_string() == workspace)
        .flat_map(|described| tilo_automation::decode_saved(&described.shortcuts))
        .collect()
}

/// Turn-scoped [`TurnProvider`] exposing workspace + personal shortcuts and `#save-replay`.
#[derive(Clone)]
pub struct TurnShortcuts {
    workspaces: Workspaces,
    provider: WorkspaceActionProvider,
    workspace: String,
    workspace_id: WorkspaceId,
    keeper: Option<[u8; 32]>,
    can_manage: bool,
    trace: TurnTrace,
}

impl TurnShortcuts {
    #[must_use]
    pub fn for_turn(
        workspaces: &Workspaces,
        provider: WorkspaceActionProvider,
        workspace: &str,
        workspace_id: WorkspaceId,
        turn: &Turn,
        trace: TurnTrace,
    ) -> Arc<Self> {
        let keeper = learned::keeps(turn);
        let can_manage = keeper.is_some();
        Arc::new(Self {
            workspaces: workspaces.clone(),
            provider,
            workspace: workspace.to_owned(),
            workspace_id,
            keeper,
            can_manage,
            trace,
        })
    }

    pub async fn visible_shortcuts(&self) -> Vec<(&'static str, Shortcut)> {
        let workspace_list = workspace_shortcuts(&self.workspaces, &self.workspace).await;
        let mut seen: BTreeSet<String> = workspace_list.iter().map(|s| s.id.clone()).collect();
        let mut out: Vec<_> = workspace_list
            .into_iter()
            .map(|s| ("workspace", s))
            .collect();
        if let Some(keeper) = self.keeper {
            let svc = PersonServices::of(&self.workspaces);
            for s in svc.person_shortcuts(&keeper, &self.workspace) {
                if seen.insert(s.id.clone()) {
                    out.push(("personal", s));
                }
            }
        }
        out
    }

    async fn take(
        &self,
        caller: &Caller,
        request: &InvokeRequest,
    ) -> Result<InvocationUpdate, ActionCallError> {
        let _asked = PersonServices::of(&self.workspaces)
            .asked_turn_of(self.workspace_id, caller)
            .await?;
        let (invocation, resource, action) = (
            request.invocation,
            request.target.address.resource.as_str(),
            request.target.address.action.as_str(),
        );
        if resource == LIBRARY_RESOURCE {
            let update = match action {
                LIST_ACTION => self.invoke_list(invocation).await,
                CREATE_ACTION => self.invoke_create_or_update(caller, request, false).await,
                UPDATE_ACTION => self.invoke_create_or_update(caller, request, true).await,
                SAVE_REPLAY_ACTION => self.invoke_save_replay(caller, request).await,
                DELETE_ACTION => self.invoke_delete(request).await,
                _ => return Err(ActionCallError::UnknownAction),
            };
            return Ok(update);
        }
        if action == SHORTCUT_RUN_ACTION
            && let Some(id) = shortcut_id_of(resource)
        {
            return self.invoke_run(caller, request, id).await;
        }
        Err(ActionCallError::UnknownAction)
    }

    async fn invoke_list(&self, invocation: InvocationId) -> InvocationUpdate {
        let items: Vec<Value> = self
            .visible_shortcuts()
            .await
            .into_iter()
            .map(|(scope, s)| shortcut_summary_json(scope, &s))
            .collect();
        update_ok(invocation, json!({ "shortcuts": items }))
    }

    fn require_owner(
        &self,
        invocation: InvocationId,
        verb: &str,
    ) -> Result<[u8; 32], Box<InvocationUpdate>> {
        self.keeper.filter(|_| self.can_manage).ok_or_else(|| {
            Box::new(update_err(
                invocation,
                "refused",
                format!(
                    "personal shortcuts can only be {verb} in your keeper's own private conversation"
                ),
            ))
        })
    }

    async fn invoke_create_or_update(
        &self,
        caller: &Caller,
        request: &InvokeRequest,
        replace: bool,
    ) -> InvocationUpdate {
        let invocation = request.invocation;
        let keeper = match self.require_owner(invocation, "saved") {
            Ok(k) => k,
            Err(u) => return *u,
        };
        let InvokeArgument::Json(args) = &request.argument else {
            return invalid(invocation, "pass a `shortcut` object");
        };
        let Some(raw) = args.get("shortcut") else {
            return invalid(invocation, "pass a `shortcut` JSON object");
        };
        let Some(mut obj) = raw.as_object().cloned() else {
            return invalid(invocation, "`shortcut` must be a JSON object");
        };
        if has_triggers(&obj) {
            return update_err(
                invocation,
                "refused",
                "personal shortcuts cannot arm background triggers; save triggers from your own device in the Shortcuts app",
            );
        }
        for field in ["grant", "triggers", "saved_by", "saved_proof"] {
            obj.remove(field);
        }
        if arg_str(&obj, "id").is_none() {
            let name = obj
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or("shortcut");
            obj.insert("id".into(), Value::String(slugify_shortcut_id(name)));
        }
        let shortcut: Shortcut = match serde_json::from_value(Value::Object(obj)) {
            Ok(s) => s,
            Err(e) => return invalid(invocation, format!("shortcut does not decode: {e}")),
        };
        self.validate_and_save(caller, invocation, keeper, shortcut, replace)
            .await
    }

    async fn invoke_save_replay(
        &self,
        caller: &Caller,
        request: &InvokeRequest,
    ) -> InvocationUpdate {
        let invocation = request.invocation;
        let keeper = match self.require_owner(invocation, "saved") {
            Ok(k) => k,
            Err(u) => return *u,
        };
        let InvokeArgument::Json(args) = &request.argument else {
            return invalid(invocation, "pass `{name, ...}` to save a replay shortcut");
        };
        if has_triggers(args) {
            return update_err(
                invocation,
                "refused",
                "personal shortcuts cannot arm background triggers",
            );
        }
        let Some(name) = arg_str(args, "name") else {
            return invalid(invocation, "`name` is required");
        };
        let id =
            arg_str(args, "id").map_or_else(|| slugify_shortcut_id(name), str::to_ascii_lowercase);
        let overwrite = args
            .get("overwrite")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let replace_map = parse_replace_map(args.get("replace"));
        let mut inputs = match parse_replay_inputs(args.get("inputs")) {
            Ok(i) => i,
            Err(reason) => return invalid(invocation, reason),
        };
        for input_name in replace_map.values() {
            ensure_text_input(&mut inputs, input_name);
        }
        let steps_res = if let Some(raw_steps) = args.get("steps").and_then(Value::as_array) {
            if raw_steps.is_empty() {
                Err("`steps` must not be empty when provided".to_owned())
            } else {
                build_explicit_replay_steps(&self.provider, caller, raw_steps, &mut inputs).await
            }
        } else {
            let recorded = self.trace.succeeded_steps();
            if recorded.is_empty() {
                Err("no completed action steps were recorded in this turn to replay; pass `steps` explicitly or run the workflow first".to_owned())
            } else {
                build_trace_replay_steps(&self.provider, caller, &recorded, &replace_map).await
            }
        };
        let steps = match steps_res {
            Ok(s) => s,
            Err(reason) => return invalid(invocation, reason),
        };
        let shortcut = Shortcut {
            id,
            name: name.to_owned(),
            inputs,
            steps,
            step_timeout_secs: None,
            output: None,
            grant: Vec::new(),
            triggers: Vec::new(),
            paused: false,
            saved_by: None,
            saved_proof: None,
        };
        self.validate_and_save(caller, invocation, keeper, shortcut, overwrite)
            .await
    }

    async fn invoke_delete(&self, request: &InvokeRequest) -> InvocationUpdate {
        let invocation = request.invocation;
        let keeper = match self.require_owner(invocation, "deleted") {
            Ok(k) => k,
            Err(u) => return *u,
        };
        let Some(id) = (match &request.argument {
            InvokeArgument::Json(map) => arg_str(map, "id"),
            _ => None,
        }) else {
            return invalid(invocation, "`id` is required");
        };
        if workspace_shortcuts(&self.workspaces, &self.workspace)
            .await
            .iter()
            .any(|s| s.id == id)
        {
            return update_err(
                invocation,
                "refused",
                "workspace shortcuts are managed from a person's own device in the Shortcuts app",
            );
        }
        let svc = PersonServices::of(&self.workspaces);
        match svc.delete_person_shortcut(&keeper, &self.workspace, id) {
            Ok(true) => update_ok(invocation, json!({ "deleted": true, "id": id })),
            Ok(false) => invalid(invocation, format!("no personal shortcut with id `{id}`")),
            Err(reason) => update_err(invocation, "refused", reason),
        }
    }

    async fn validate_and_save(
        &self,
        caller: &Caller,
        invocation: InvocationId,
        keeper: [u8; 32],
        mut shortcut: Shortcut,
        replace: bool,
    ) -> InvocationUpdate {
        shortcut.id = shortcut.id.trim().to_ascii_lowercase();
        if !is_valid_shortcut_id(&shortcut.id) {
            return invalid(
                invocation,
                format!("shortcut id `{}` is invalid", shortcut.id),
            );
        }
        let mut all_saved = workspace_shortcuts(&self.workspaces, &self.workspace).await;
        if all_saved.iter().any(|s| s.id == shortcut.id) {
            return update_err(
                invocation,
                "refused",
                format!(
                    "id `{}` belongs to a workspace shortcut; pick a different id",
                    shortcut.id
                ),
            );
        }
        let catalog =
            collect_catalog(&self.provider, caller, &referenced_apps(&shortcut.steps)).await;
        shortcut.grant = grant::rules(&grant::least_privilege(&shortcut.steps, &catalog));
        let svc = PersonServices::of(&self.workspaces);
        all_saved.extend(svc.person_shortcuts(&keeper, &self.workspace));
        if let Err(errors) = check(&shortcut, &catalog, &SavedResolver(&all_saved)) {
            let summary = errors
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join("; ");
            return invalid(invocation, format!("shortcut failed validation: {summary}"));
        }
        match svc.save_person_shortcut(&keeper, &self.workspace, shortcut, replace) {
            Ok(saved) => update_ok(invocation, shortcut_summary_json("personal", &saved)),
            Err(reason) => invalid(invocation, reason),
        }
    }

    async fn invoke_run(
        &self,
        caller: &Caller,
        request: &InvokeRequest,
        shortcut_id: &str,
    ) -> Result<InvocationUpdate, ActionCallError> {
        let Some((_, shortcut)) = self
            .visible_shortcuts()
            .await
            .into_iter()
            .find(|(_, s)| s.id == shortcut_id)
        else {
            return Err(ActionCallError::UnknownAction);
        };
        let inputs = match &request.argument {
            InvokeArgument::None => Map::new(),
            InvokeArgument::Json(map) => map.clone(),
            InvokeArgument::Text(_) => {
                return Err(ActionCallError::InvalidRequest {
                    reason: "a shortcut takes its inputs as JSON arguments".into(),
                });
            }
        };
        let untrusted = Arc::new(AtomicBool::new(false));
        let runtime = tokio::runtime::Handle::current();
        let report = tilo_automation::run(
            &ShortcutRunProvider {
                inner: self.provider.clone(),
                untrusted,
            },
            &HostedShortcutHooks { runtime },
            tilo_automation::InvocationRequest {
                shortcut: &shortcut,
                invocation: AutomationInvocationId(request.invocation.0),
                caller: caller.clone(),
                mode: InvocationMode::Unattended,
                trigger: InvocationTrigger::Manual,
                inputs,
                caused_by: None,
                resume: None,
                from: None,
                parent: request
                    .context
                    .as_ref()
                    .and_then(|ctx| ctx.group.clone())
                    .filter(|g| g.kind != "shortcut"),
                chain: vec![shortcut.id.clone()],
                approval: None,
            },
        )
        .await;
        Ok(report_to_update(request.invocation, &report))
    }
}

impl TurnProvider for TurnShortcuts {
    fn providers(&self, _caller: &Caller) -> Vec<CatalogueProvider> {
        vec![CatalogueProvider {
            provider: PROVIDER.to_owned(),
            app_id: PROVIDER.to_owned(),
            workspace: self.workspace.clone(),
            document_id: String::new(),
            browsable: true,
            live: false,
        }]
    }

    fn rows(&self, _caller: &Caller, query: &CatalogueQuery) -> Option<Rows> {
        if query.provider.as_deref() != Some(PROVIDER) {
            return None;
        }
        // Asked on whatever thread its caller answers on, which may drive no runtime.
        let Ok(runtime) = tilo_rt::asked_runtime() else {
            return Some(Pending::ready(Ok(library_rows(self.can_manage))));
        };
        let (completer, answer) = pending();
        let this = self.clone();
        runtime.spawn(async move {
            let mut rows = library_rows(this.can_manage);
            rows.extend(
                this.visible_shortcuts()
                    .await
                    .iter()
                    .map(|(_, s)| run_row(s)),
            );
            completer.complete(Ok(rows));
        });
        Some(answer)
    }

    fn takes(&self, target: &RemoteActionTarget) -> bool {
        is_shortcuts_target(target)
    }

    fn invoke(self: Arc<Self>, caller: Caller, request: InvokeRequest) -> Ending {
        Box::pin(async move { self.take(&caller, &request).await })
    }
}

fn has_triggers(map: &Map<String, Value>) -> bool {
    map.get("triggers")
        .and_then(Value::as_array)
        .is_some_and(|a| !a.is_empty())
}

#[must_use]
pub fn format_snapshot_line(shortcuts: &[Shortcut]) -> Option<String> {
    const MAX_SHOWN: usize = 12;
    if shortcuts.is_empty() {
        return None;
    }
    let items: Vec<String> = shortcuts
        .iter()
        .take(MAX_SHOWN)
        .map(|s| {
            let params: Vec<String> = s
                .inputs
                .iter()
                .map(|p| {
                    if p.required {
                        p.name.to_string()
                    } else {
                        format!("{}?", p.name)
                    }
                })
                .collect();
            format!(
                "{} (shortcuts/{}#run({}))",
                s.name,
                shortcut_resource_id(&s.id),
                params.join(", ")
            )
        })
        .collect();
    let more = shortcuts.len().saturating_sub(MAX_SHOWN);
    let suffix = if more > 0 {
        format!(" (+{more} more via shortcuts/shortcuts.library#list)")
    } else {
        String::new()
    };
    Some(format!("- Saved shortcuts: {}{suffix}", items.join("; ")))
}

struct SavedResolver<'a>(&'a [Shortcut]);
impl ShortcutResolver for SavedResolver<'_> {
    fn shortcut(&self, id: &str) -> Option<Shortcut> {
        self.0.iter().find(|s| s.id == id).cloned()
    }
}

#[derive(Clone)]
struct ShortcutRunProvider {
    inner: WorkspaceActionProvider,
    untrusted: Arc<AtomicBool>,
}

impl ActionProvider for ShortcutRunProvider {
    fn query(
        &self,
        caller: &Caller,
        query: CatalogueQuery,
    ) -> Pending<Result<CataloguePage, ActionCallError>> {
        self.inner.query(caller, query)
    }

    fn invoke(
        &self,
        caller: &Caller,
        request: InvokeRequest,
    ) -> Pending<Result<InvocationReceipt, ActionCallError>> {
        let (untrusted, inner, caller_clone) = (
            Arc::clone(&self.untrusted),
            self.inner.clone(),
            caller.clone(),
        );
        self.inner.invoke(caller, request).map(move |res| {
            if let Ok(r) = &res
                && matches!(r.status, ReceiptStatus::Completed { .. })
                && inner
                    .observe(&caller_clone, &r.invocation)
                    .is_some_and(|s| s.untrusted)
            {
                untrusted.store(true, Ordering::Relaxed);
            }
            res
        })
    }

    fn observe(&self, caller: &Caller, id: &InvocationId) -> Option<InvocationState> {
        let state = self.inner.observe(caller, id);
        if state.as_ref().is_some_and(|s| s.untrusted) {
            self.untrusted.store(true, Ordering::Relaxed);
        }
        state
    }

    fn cancel(&self, caller: &Caller, id: &InvocationId) -> Pending<Result<(), ActionCallError>> {
        self.inner.cancel(caller, id)
    }

    fn resource_reads(&self) -> Option<Arc<dyn tilo_actions::remote::ResourceReads>> {
        self.inner.resource_reads()
    }
}

struct HostedShortcutHooks {
    runtime: tokio::runtime::Handle,
}

impl InvocationHooks for HostedShortcutHooks {
    fn ask(&self, _: AskRequest) -> Pending<Option<Value>> {
        Pending::ready(None)
    }
    fn settle(&self, _: InvocationId) -> Pending<()> {
        let (completer, answer) = pending();
        self.runtime.spawn(async move {
            tokio::time::sleep(std::time::Duration::from_millis(25)).await;
            completer.complete(());
        });
        answer
    }
}

fn update_ok(invocation: InvocationId, value: Value) -> InvocationUpdate {
    InvocationUpdate::Succeeded {
        invocation,
        output: ActionOutput {
            value: Some(value),
            resources: Vec::new(),
        },
    }
}

fn update_err(
    invocation: InvocationId,
    code: &str,
    message: impl Into<String>,
) -> InvocationUpdate {
    InvocationUpdate::Failed {
        invocation,
        error: ActionFailure {
            code: code.to_owned(),
            message: message.into(),
            details: None,
            retryable: false,
        },
    }
}

fn report_to_update(invocation: InvocationId, report: &InvocationReport) -> InvocationUpdate {
    match &report.outcome {
        InvocationOutcome::Completed | InvocationOutcome::Cancelled { .. } => {
            let value = report.output.clone().unwrap_or_else(|| {
                let last_output = report.steps.iter().rev().find_map(|e| match &e.status {
                    tilo_automation::StepStatus::Succeeded { output } => output.clone(),
                    tilo_automation::StepStatus::Failed { .. } => None,
                });
                json!({
                    "shortcut": report.shortcut,
                    "steps": report.steps.len(),
                    "output": last_output
                })
            });
            update_ok(invocation, value)
        }
        InvocationOutcome::Failed { path, failure } => InvocationUpdate::Failed {
            invocation,
            error: ActionFailure {
                code: "shortcut_step_failed".to_owned(),
                message: format!("step {path}: {failure}"),
                details: serde_json::to_value(report).ok(),
                retryable: false,
            },
        },
    }
}

fn library_rows(can_manage: bool) -> Vec<CatalogueRow> {
    let mut rows = vec![library_row(
        LIST_ACTION,
        "List shortcuts",
        "List workspace and personal shortcuts available on this turn.",
        ActionKind::Read,
        Vec::new(),
    )];
    if can_manage {
        rows.extend([
            library_row(
                SAVE_REPLAY_ACTION,
                "Save replay shortcut",
                "Save this turn's completed action trace (or explicit steps) as a parameterized, replayable shortcut.",
                ActionKind::Undoable,
                vec![
                    ActionParam::required("name", ParamType::Text, "Human name for the shortcut"),
                    ActionParam::optional("id", ParamType::Text, "Optional slug id"),
                    ActionParam::optional(
                        "inputs",
                        ParamType::Array,
                        "Optional typed inputs [{name, type?, required?, description?}]",
                    ),
                    ActionParam::optional(
                        "replace",
                        ParamType::Object,
                        "Map of literal values used in this turn to input names, e.g. {\"bo@x\": \"to\"}",
                    ),
                    ActionParam::optional(
                        "steps",
                        ParamType::Array,
                        "Optional explicit steps [{path | app/resource/action, args?}]",
                    ),
                    ActionParam::optional(
                        "overwrite",
                        ParamType::Boolean,
                        "Replace an existing personal shortcut of the same id",
                    ),
                ],
            ),
            library_row(
                CREATE_ACTION,
                "New shortcut",
                "Save a triggerless personal shortcut from a full Shortcut JSON object.",
                ActionKind::Undoable,
                vec![ActionParam::required(
                    "shortcut",
                    ParamType::Object,
                    "Shortcut JSON object ({id?, name, inputs?, steps, output?})",
                )],
            ),
            library_row(
                UPDATE_ACTION,
                "Update shortcut",
                "Replace an existing personal shortcut from a full Shortcut JSON object.",
                ActionKind::Undoable,
                vec![ActionParam::required(
                    "shortcut",
                    ParamType::Object,
                    "Updated Shortcut JSON object ({id, name, inputs?, steps, output?})",
                )],
            ),
            library_row(
                DELETE_ACTION,
                "Delete shortcut",
                "Delete a personal shortcut by id.",
                ActionKind::Undoable,
                vec![ActionParam::required(
                    "id",
                    ParamType::Text,
                    "Id of the personal shortcut to delete",
                )],
            ),
        ]);
    }
    rows
}

fn library_row(
    action: &str,
    label: &str,
    description: &str,
    kind: ActionKind,
    params: Vec<ActionParam>,
) -> CatalogueRow {
    let mut desc = published(
        ActionAddress::new(LIBRARY_RESOURCE, action),
        (LIBRARY_KIND, "Shortcuts"),
        label,
        description,
        kind,
        params,
    );
    desc.contract = ActionContract {
        kind,
        risk: if action == DELETE_ACTION {
            RiskLevel::Destructive
        } else {
            RiskLevel::Low
        },
        result: ResultSpec::Json {
            schema: json!({"type": "object"}),
        },
        ..ActionContract::default()
    };
    CatalogueRow::for_action(PROVIDER, PROVIDER, desc)
}

fn run_row(shortcut: &Shortcut) -> CatalogueRow {
    let mut desc = published(
        shortcut.action_address(),
        (SHORTCUT_RESOURCE_KIND, &shortcut.name),
        &format!("Run {}", shortcut.name),
        &format!(
            "Run saved shortcut '{}' ({} steps).",
            shortcut.name,
            shortcut.steps.len()
        ),
        ActionKind::Read,
        shortcut.inputs.clone(),
    );
    desc.contract = ActionContract {
        kind: ActionKind::Read,
        result: ResultSpec::Json {
            schema: json!({"type": "object"}),
        },
        ..ActionContract::default()
    };
    desc.keywords = shortcut.inputs.iter().map(|i| i.name.to_string()).collect();
    desc.locus = ExecutionLocus::default();
    CatalogueRow::for_action(PROVIDER, PROVIDER, desc)
}

fn shortcut_summary_json(scope: &str, shortcut: &Shortcut) -> Value {
    let inputs: Vec<Value> = shortcut
        .inputs
        .iter()
        .map(|p| {
            json!({
                "name": p.name,
                "type": format!("{:?}", p.ty).to_ascii_lowercase(),
                "required": p.required,
                "description": p.description,
            })
        })
        .collect();
    json!({
        "id": shortcut.id,
        "name": shortcut.name,
        "scope": scope,
        "runPath": format!("shortcuts/{}#{SHORTCUT_RUN_ACTION}", shortcut_resource_id(&shortcut.id)),
        "inputs": inputs,
        "steps": shortcut.steps.len(),
    })
}

fn referenced_apps(steps: &[Step]) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for step in steps {
        match &step.kind {
            StepKind::Invoke { action, .. } => {
                out.insert(action.app.clone());
            }
            StepKind::If {
                then, otherwise, ..
            } => {
                out.extend(referenced_apps(then));
                out.extend(referenced_apps(otherwise));
            }
            StepKind::ForEach { body, .. } => out.extend(referenced_apps(body)),
            StepKind::Read { app, .. } => {
                out.insert(app.clone());
            }
            StepKind::Ai { .. } | StepKind::Task { .. } => {
                out.insert(tilo_automation::AGENT_APP_ID.to_owned());
            }
            StepKind::SetVar { .. } | StepKind::Ask { .. } => {}
        }
        if let tilo_automation::StepPolicy::Fallback { steps } = &step.on_error {
            out.extend(referenced_apps(steps));
        }
    }
    out
}

async fn collect_catalog(
    provider: &WorkspaceActionProvider,
    caller: &Caller,
    apps: &BTreeSet<String>,
) -> ActionCatalog {
    let mut rows = Vec::new();
    for app in apps {
        rows.extend(collect_app_rows(provider, caller, app).await);
    }
    ActionCatalog::new(rows)
}

async fn collect_app_rows(
    provider: &WorkspaceActionProvider,
    caller: &Caller,
    app_id: &str,
) -> Vec<CatalogueRow> {
    let (mut out, mut queue, mut seen_parents, mut pages) = (
        Vec::new(),
        VecDeque::from([None::<String>]),
        BTreeSet::new(),
        0usize,
    );
    while let Some(parent) = queue.pop_front() {
        let mut cursor = Vec::new();
        loop {
            if pages >= MAX_CATALOGUE_PAGES_PER_APP {
                return out;
            }
            pages = pages.saturating_add(1);
            let query = CatalogueQuery {
                app_id: Some(app_id.to_owned()),
                parent_resource: parent.clone(),
                cursor: cursor.clone(),
                max_results: MAX_CATALOGUE_PAGE,
                ..CatalogueQuery::default()
            };
            let Some(Ok(page)) = provider.query(caller, query).await else {
                break;
            };
            for row in &page.rows {
                if row.has_children && seen_parents.insert(row.resource.id.clone()) {
                    queue.push_back(Some(row.resource.id.clone()));
                }
            }
            out.extend(page.rows);
            if page.exhausted || page.next_cursor.is_empty() {
                break;
            }
            cursor = page.next_cursor;
        }
    }
    out
}

fn parse_replace_map(value: Option<&Value>) -> BTreeMap<String, String> {
    value
        .and_then(Value::as_object)
        .map(|obj| {
            obj.iter()
                .filter_map(|(k, v)| {
                    (!k.is_empty())
                        .then(|| v.as_str().map(str::trim).filter(|s| !s.is_empty()))
                        .flatten()
                        .map(|n| (k.clone(), n.to_owned()))
                })
                .collect()
        })
        .unwrap_or_default()
}

fn parse_replay_inputs(value: Option<&Value>) -> Result<Vec<ActionParam>, String> {
    let Some(arr) = value.and_then(Value::as_array) else {
        return Ok(Vec::new());
    };
    arr.iter()
        .map(|item| {
            let obj = item
                .as_object()
                .ok_or_else(|| "each entry in `inputs` must be an object".to_owned())?;
            let name = arg_str(obj, "name")
                .ok_or_else(|| "each input needs a non-empty `name`".to_owned())?;
            let ty = match obj
                .get("type")
                .and_then(Value::as_str)
                .unwrap_or("text")
                .to_ascii_lowercase()
                .as_str()
            {
                "text" | "string" => ParamType::Text,
                "integer" | "int" => ParamType::Integer,
                "number" | "float" => ParamType::Number,
                "boolean" | "bool" => ParamType::Boolean,
                "object" => ParamType::Object,
                "array" => ParamType::Array,
                other => return Err(format!("unsupported input type `{other}`")),
            };
            let desc = obj
                .get("description")
                .and_then(Value::as_str)
                .unwrap_or(name);
            Ok(
                if obj.get("required").and_then(Value::as_bool).unwrap_or(true) {
                    ActionParam::required_owned(name.to_owned(), ty, desc.to_owned())
                } else {
                    ActionParam::optional_owned(name.to_owned(), ty, desc.to_owned())
                },
            )
        })
        .collect()
}

fn ensure_text_input(inputs: &mut Vec<ActionParam>, name: &str) {
    if !inputs.iter().any(|p| p.name.as_ref() == name) {
        inputs.push(ActionParam::required_owned(
            name.to_owned(),
            ParamType::Text,
            name.to_owned(),
        ));
    }
}

fn invoke_step(
    step_id: String,
    row: &CatalogueRow,
    action: &str,
    args: BTreeMap<String, Binding>,
) -> Step {
    Step::new(
        step_id,
        StepKind::Invoke {
            action: ActionKey::new(row.app_id.as_str(), row.resource.kind.as_str(), action),
            resource: Selector::Fixed(row.resource.id.clone()),
            args,
            appearance: None,
        },
    )
}

fn map_binding<E>(
    value: &Value,
    on_str: &mut impl FnMut(&str) -> Result<Binding, E>,
    on_obj: &mut impl FnMut(&Map<String, Value>, &Value) -> Result<Option<Binding>, E>,
) -> Result<Binding, E> {
    match value {
        Value::String(text) => on_str(text),
        Value::Object(map) => {
            if let Some(b) = on_obj(map, value)? {
                return Ok(b);
            }
            let mut members = BTreeMap::new();
            for (k, v) in map {
                members.insert(k.clone(), map_binding(v, on_str, on_obj)?);
            }
            Ok(
                if members.values().all(|b| matches!(b, Binding::Literal(_))) {
                    Binding::Literal(value.clone())
                } else {
                    Binding::Object(members)
                },
            )
        }
        Value::Array(items) => {
            let list: Vec<Binding> = items
                .iter()
                .map(|item| map_binding(item, on_str, on_obj))
                .collect::<Result<_, _>>()?;
            Ok(if list.iter().all(|b| matches!(b, Binding::Literal(_))) {
                Binding::Literal(value.clone())
            } else {
                Binding::List(list)
            })
        }
        other => Ok(Binding::Literal(other.clone())),
    }
}

async fn build_trace_replay_steps(
    provider: &WorkspaceActionProvider,
    caller: &Caller,
    recorded: &[RecordedStep],
    replace_map: &BTreeMap<String, String>,
) -> Result<Vec<Step>, String> {
    let apps: BTreeSet<String> = recorded.iter().map(|s| s.app_id.clone()).collect();
    let catalog = collect_catalog(provider, caller, &apps).await;
    let (mut steps, mut produced) = (Vec::with_capacity(recorded.len()), BTreeMap::new());
    for (idx, rec) in recorded.iter().enumerate() {
        let row = find_action_row(&catalog, &rec.app_id, &rec.resource_id, &rec.action)
            .ok_or_else(|| {
                format!(
                    "recorded action `{}/{}#{}` is no longer offered in the catalogue",
                    rec.app_id, rec.resource_id, rec.action
                )
            })?;
        let step_id = unique_step_id(&steps, &rec.action, idx.saturating_add(1));
        let args = rec
            .args
            .iter()
            .map(|(k, v)| (k.clone(), value_to_trace_binding(v, replace_map, &produced)))
            .collect();
        steps.push(invoke_step(step_id.clone(), row, &rec.action, args));
        if let Some(output) = &rec.output {
            collect_produced_strings(output, &step_id, "", &mut produced);
        }
    }
    Ok(steps)
}

fn collect_produced_strings(
    value: &Value,
    step_id: &str,
    pointer: &str,
    out: &mut BTreeMap<String, (String, String)>,
) {
    match value {
        Value::String(s) if s.len() >= 6 && !pointer.is_empty() => {
            out.entry(s.clone())
                .or_insert_with(|| (step_id.to_owned(), pointer.to_owned()));
        }
        Value::Object(map) => {
            for (k, v) in map {
                collect_produced_strings(
                    v,
                    step_id,
                    &format!("{pointer}/{}", k.replace('~', "~0").replace('/', "~1")),
                    out,
                );
            }
        }
        _ => {}
    }
}

fn value_to_trace_binding(
    value: &Value,
    replace_map: &BTreeMap<String, String>,
    produced: &BTreeMap<String, (String, String)>,
) -> Binding {
    let Ok(binding) = map_binding::<std::convert::Infallible>(
        value,
        &mut |text| {
            if let Some(input_name) = replace_map.get(text) {
                return Ok(Binding::Input(input_name.clone()));
            }
            if let Some((step, pointer)) = produced.get(text) {
                return Ok(Binding::StepOutput {
                    step: step.clone(),
                    pointer: pointer.clone(),
                });
            }
            if !replace_map.is_empty() {
                let (mut replaced, mut changed) = (text.to_owned(), false);
                let mut needles: Vec<_> = replace_map.iter().collect();
                needles.sort_by_key(|(a, _)| std::cmp::Reverse(a.len()));
                for (needle, input_name) in needles {
                    if replaced.contains(needle.as_str()) {
                        replaced = replaced
                            .replace(needle.as_str(), &format!("{{{{input.{input_name}}}}}"));
                        changed = true;
                    }
                }
                if changed {
                    return Ok(Binding::Template(replaced));
                }
            }
            Ok(Binding::Literal(Value::String(text.to_owned())))
        },
        &mut |_, _| Ok(None),
    );
    binding
}

async fn build_explicit_replay_steps(
    provider: &WorkspaceActionProvider,
    caller: &Caller,
    raw_steps: &[Value],
    inputs: &mut Vec<ActionParam>,
) -> Result<Vec<Step>, String> {
    let (mut parsed, mut apps) = (Vec::with_capacity(raw_steps.len()), BTreeSet::new());
    for (idx, raw) in raw_steps.iter().enumerate() {
        let step_num = idx.saturating_add(1);
        let obj = raw
            .as_object()
            .ok_or_else(|| format!("step {step_num} must be a JSON object"))?;
        let (app_hint, resource, action) = if let Some(p) = obj.get("path").and_then(Value::as_str)
        {
            parse_step_path(p)?
        } else {
            let app = obj
                .get("app")
                .and_then(Value::as_str)
                .ok_or_else(|| format!("step {step_num} needs `path` or `app`"))?;
            let res = obj
                .get("resource")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let act = obj
                .get("action")
                .and_then(Value::as_str)
                .ok_or_else(|| format!("step {step_num} needs `action`"))?;
            (app.to_owned(), res.to_owned(), act.to_owned())
        };
        let app_id = normalize_app_id(&app_hint);
        apps.insert(app_id.clone());
        let args = obj
            .get("args")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        parsed.push((
            arg_str(obj, "id").map(str::to_owned),
            app_id,
            resource,
            action,
            args,
        ));
    }
    let catalog = collect_catalog(provider, caller, &apps).await;
    let (mut steps, mut step_ids) = (
        Vec::with_capacity(parsed.len()),
        Vec::with_capacity(parsed.len()),
    );
    for (idx, (id, app_id, resource, action, args)) in parsed.into_iter().enumerate() {
        let step_num = idx.saturating_add(1);
        let row = find_action_row(&catalog, &app_id, &resource, &action).ok_or_else(|| {
            format!(
                "step {step_num}: action `{app_id}/{resource}#{action}` was not found in the live catalogue"
            )
        })?;
        let step_id = id.unwrap_or_else(|| unique_step_id(&steps, &action, step_num));
        let mut bound = BTreeMap::new();
        for (k, v) in &args {
            bound.insert(k.clone(), value_to_explicit_binding(v, &step_ids, inputs)?);
        }
        step_ids.push(step_id.clone());
        steps.push(invoke_step(step_id, row, &action, bound));
    }
    Ok(steps)
}

fn parse_step_path(path: &str) -> Result<(String, String, String), String> {
    let (target, action) = path
        .trim()
        .rsplit_once('#')
        .ok_or_else(|| format!("step path `{path}` must include `#<action>`"))?;
    let action = action.trim();
    if action.is_empty() {
        return Err(format!("step path `{path}` has an empty action"));
    }
    let (app, res) = target
        .split_once('/')
        .map_or_else(|| (target.trim(), ""), |(a, r)| (a.trim(), r.trim()));
    if app.is_empty() {
        return Err(format!("step path `{path}` has an empty app"));
    }
    Ok((app.to_owned(), res.to_owned(), action.to_owned()))
}

fn normalize_app_id(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.contains('.') {
        return trimmed.to_owned();
    }
    match trimmed.to_ascii_lowercase().as_str() {
        "mail" => tilo_app_id::apps::MAIL.to_owned(),
        "calendar" => tilo_app_id::apps::CALENDAR.to_owned(),
        "chat" => CHAT.to_owned(),
        "shortcuts" => PROVIDER.to_owned(),
        "events" => tilo_actions::remote::person_events::PROVIDER.to_owned(),
        "web" => tilo_actions::remote::web::PROVIDER.to_owned(),
        other => format!("so.tilo.{other}"),
    }
}

fn find_action_row<'a>(
    catalog: &'a ActionCatalog,
    app_id: &str,
    resource: &str,
    action: &str,
) -> Option<&'a CatalogueRow> {
    let candidates: Vec<&'a CatalogueRow> = catalog
        .rows()
        .iter()
        .filter(|r| {
            r.app_id == app_id
                && r.action
                    .as_ref()
                    .is_some_and(|d| d.address.action == action)
        })
        .collect();
    if !resource.is_empty()
        && let Some(exact) = candidates.iter().copied().find(|r| {
            r.resource.id == resource
                || r.resource.kind == resource
                || r.resource.label.eq_ignore_ascii_case(resource)
        })
    {
        return Some(exact);
    }
    candidates.into_iter().next()
}

fn value_to_explicit_binding(
    value: &Value,
    prior_steps: &[String],
    inputs: &mut Vec<ActionParam>,
) -> Result<Binding, String> {
    let mut from_strings = Vec::new();
    let mut from_maps = Vec::new();
    let binding = map_binding(
        value,
        &mut |text| -> Result<Binding, String> {
            let trimmed = text.trim();
            if let Some(inner) = trimmed
                .strip_prefix("{{input.")
                .and_then(|s| s.strip_suffix("}}"))
                && !inner.contains("{{")
                && !inner.contains('}')
            {
                from_strings.push(inner.split('/').next().unwrap_or(inner).to_owned());
                return Ok(Binding::Input(inner.to_owned()));
            }
            if let Some(step_ref) = parse_dollar_step_ref(trimmed, prior_steps)? {
                return Ok(step_ref);
            }
            if text.contains("{{") {
                for part in text.split("{{input.").skip(1) {
                    if let Some((name, _)) = part.split_once("}}") {
                        let base = name.split('/').next().unwrap_or(name).trim();
                        if !base.is_empty() {
                            from_strings.push(base.to_owned());
                        }
                    }
                }
                return Ok(Binding::Template(text.to_owned()));
            }
            Ok(Binding::Literal(Value::String(text.to_owned())))
        },
        &mut |map, raw| {
            if map.len() == 1
                && matches!(
                    map.keys().next().map(String::as_str),
                    Some("literal" | "input" | "var" | "step_output" | "template")
                )
                && let Ok(binding) = serde_json::from_value::<Binding>(raw.clone())
            {
                if let Binding::Input(name) = &binding {
                    from_maps.push(name.split('/').next().unwrap_or(name).to_owned());
                }
                return Ok(Some(binding));
            }
            Ok(None)
        },
    )?;
    for name in from_strings.into_iter().chain(from_maps) {
        ensure_text_input(inputs, &name);
    }
    Ok(binding)
}

fn parse_dollar_step_ref(text: &str, prior_steps: &[String]) -> Result<Option<Binding>, String> {
    let Some((head, field)) = text.strip_prefix('$').and_then(|r| r.split_once('.')) else {
        return Ok(None);
    };
    if field.is_empty()
        || !field
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
    {
        return Ok(None);
    }
    let step = if head == "prev" {
        prior_steps
            .last()
            .ok_or_else(|| "`$prev` has no earlier step".to_owned())?
            .clone()
    } else if let Ok(n) = head.parse::<usize>()
        && n >= 1
    {
        prior_steps
            .get(n.saturating_sub(1))
            .ok_or_else(|| {
                format!(
                    "`${n}` refers past earlier steps (only {})",
                    prior_steps.len()
                )
            })?
            .clone()
    } else {
        return Ok(None);
    };
    Ok(Some(Binding::StepOutput {
        step,
        pointer: format!("/{}", field.replace('.', "/")),
    }))
}

fn unique_step_id(existing: &[Step], action: &str, index: usize) -> String {
    let base: String = action
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect();
    let base = if base.is_empty() {
        format!("step-{index}")
    } else {
        base
    };
    if !existing.iter().any(|s| s.id == base) {
        return base;
    }
    (2usize..=existing.len().saturating_add(2))
        .map(|n| format!("{base}-{n}"))
        .find(|c| !existing.iter().any(|s| s.id == *c))
        .unwrap_or(base)
}

fn invalid(invocation: InvocationId, message: impl Into<String>) -> InvocationUpdate {
    update_err(invocation, "invalid_arguments", message)
}

#[cfg(test)]
mod tests {
    #![allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        reason = "test assertions"
    )]

    use super::*;
    use crate::agents::invocation_of;

    #[test]
    fn bindings_snapshot_and_trace_redaction() {
        let replace = BTreeMap::from([
            ("bo@example.test".into(), "to".into()),
            ("Friday works!".into(), "body".into()),
        ]);
        let produced =
            BTreeMap::from([("send-id-999".into(), ("begin-send".into(), "/send".into()))]);
        let Binding::Object(m) = value_to_trace_binding(
            &json!({"to": "bo@example.test", "body": "Hi: Friday works!", "send": "send-id-999"}),
            &replace,
            &produced,
        ) else {
            panic!("expected object binding")
        };
        assert_eq!(m.get("to"), Some(&Binding::Input("to".into())));
        assert_eq!(
            m.get("body"),
            Some(&Binding::Template("Hi: {{input.body}}".into()))
        );
        assert_eq!(
            m.get("send"),
            Some(&Binding::StepOutput {
                step: "begin-send".into(),
                pointer: "/send".into()
            })
        );

        let prior = vec!["begin-send".to_owned()];
        let mut inputs = Vec::new();
        assert_eq!(
            value_to_explicit_binding(&json!("{{input.recipient}}"), &prior, &mut inputs).unwrap(),
            Binding::Input("recipient".into())
        );
        let b2 = value_to_explicit_binding(&json!("$1.send"), &prior, &mut inputs).unwrap();
        assert_eq!(
            value_to_explicit_binding(&json!("$prev.send"), &prior, &mut inputs).unwrap(),
            b2
        );

        let shortcut = Shortcut {
            id: "quick-draft".into(),
            name: "Quick Draft".into(),
            inputs: vec![
                ActionParam::required("to", ParamType::Text, "Recipient"),
                ActionParam::optional("note", ParamType::Text, "Optional"),
            ],
            steps: Vec::new(),
            step_timeout_secs: None,
            output: None,
            grant: Vec::new(),
            triggers: Vec::new(),
            paused: false,
            saved_by: None,
            saved_proof: None,
        };
        assert_eq!(
            format_snapshot_line(&[shortcut]).unwrap(),
            "- Saved shortcuts: Quick Draft (shortcuts/shortcuts.shortcut:quick-draft#run(to, note?))"
        );

        let trace = TurnTrace::default();
        let req = invocation_of(
            RemoteActionTarget {
                provider: tilo_actions::remote::mail::PROVIDER.into(),
                address: ActionAddress::new(
                    tilo_actions::remote::mail::RESOURCE,
                    tilo_actions::remote::mail::SEND,
                ),
            },
            InvokeArgument::Json(json!({"send": "s1"}).as_object().unwrap().clone()),
        );
        trace.record_start(&req);
        trace.mark_succeeded(req.invocation, None);
        assert!(trace.succeeded_steps().is_empty());

        let redacted = redact_secret_args(
            json!({"to": "bo@x", "password": "s", "nested": {"token": "a", "x": 1}})
                .as_object()
                .unwrap(),
        );
        assert!(
            !redacted.contains_key("password")
                && !redacted["nested"]
                    .as_object()
                    .unwrap()
                    .contains_key("token")
                && redacted["nested"]["x"] == 1
        );
    }
}
