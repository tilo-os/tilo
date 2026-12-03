//! The typed actions of the workspace resources this device keeps for the person's own shell,
//! applied here as each resource's owner declares them.
//!
//! A resource is named as every caller names one: its app, and its path in the caller's workspace
//! (`so.tilo.devices` `devices#name-device`). Its type is the one its owner declares for it ([`Declared`]): the list of a workspace's
//! agents and emoji (the workspace's), its contact directory (Contacts'), the person's
//! settings, their list of workspaces and the record of their devices in the workspace whose only
//! member is them (the settings', the identity's and the devices'). Any app's record also moves
//! to another workspace by the system's `move` ([`Workspaces::move_record`]). The workspace's
//! grants on the owner's node decide the call, as a window of the app decides a click. What the
//! action changed is this device's write of the record in the workspace's store, so every app of
//! the workspace and the person's other devices take it as any other.
//!
//! Each is registered on every device's providers ([`register`]) for its app, publishing the tree
//! its record has when founded, so a call naming the app and a path in that tree reaches it beside
//! whatever else answers for the app ([`crate::workspaces::providers::Providers::answering`]): a
//! call made on this device ([`crate::workspaces::providers::Providers::invoke`]),
//! and so does a call a device of the workspace makes here, a person's server included, decided
//! by the workspace's grants for that device and the record's app as every other device call is.

use std::sync::Arc;

use serde_json::Map;
use tilo_actions::api::{self, InvocationProvenance};
use tilo_actions::remote::{
    ActionCallError, ActionProvider, Caller, CataloguePage, CatalogueQuery, InvocationReceipt,
    InvocationState, InvokeArgument, InvokeRequest, Pending, ReceiptStatus,
};
use tilo_actions::{ActionFailure, ActionOutput, InvocationId, LocalTransport};
use tilo_server_protocol::WorkspaceId;

use crate::workspaces::WeakWorkspaces;
use crate::workspaces::Workspaces;
use crate::workspaces::person_workspace;
use crate::workspaces::providers::{RECORD_MOVES, Reach};

/// The action that reads what a record holds ([`tilo_resource::read::spec`]).
const READ: &str = "read";

/// Publish the records [`Declared`] names on this device from now on, for its own callers and
/// the devices of the workspaces it keeps: each read as every read of it is decided, and the
/// typed actions of those this device answers applied; and the keys each workspace admitted.
pub fn register(workspaces: &Workspaces) {
    let taken_up = TakenUp::default();
    for declared in Declared::all() {
        let (provider, app) = (declared.provider().to_owned(), declared.app);
        workspaces.providers().provide(
            &provider,
            app,
            Reach::Devices,
            Arc::new(ResourceActions {
                workspaces: workspaces.downgrade(),
                declared: Some(Arc::new(declared)),
                taken_up: taken_up.clone(),
            }),
        );
    }
    workspaces.providers().provide(
        RECORD_MOVES,
        RECORD_MOVES,
        Reach::Devices,
        Arc::new(ResourceActions {
            workspaces: workspaces.downgrade(),
            declared: None,
            taken_up,
        }),
    );
    // The keys each workspace admitted, a record per key, listed for whoever may read them.
    crate::key_grants::register(workspaces);
}

/// The resources of the workspaces a device keeps, as their owners' actions change them.
#[derive(Clone)]
struct ResourceActions {
    /// Held without keeping them alive: this answers from a provider they keep.
    workspaces: WeakWorkspaces,
    /// The record whose actions this applies; `None` for the provider moving any app's record
    /// ([`RECORD_MOVES`]).
    declared: Option<Arc<Declared>>,
    taken_up: TakenUp,
}

/// The person's writes to their own workspace this device answered as taken up before it held
/// the workspace, by invocation: who asked, and how each stands, so following one hears it was
/// made or why not.
#[derive(Clone, Default)]
struct TakenUp {
    states:
        Arc<std::sync::Mutex<std::collections::HashMap<InvocationId, (Caller, InvocationState)>>>,
    /// Moves each time one of them settles.
    settled: Arc<tokio::sync::watch::Sender<u64>>,
}

impl TakenUp {
    fn keep(
        &self,
        caller: &Caller,
        invocation: InvocationId,
        update: tilo_actions::InvocationUpdate,
    ) {
        self.states
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(
                invocation,
                (caller.clone(), InvocationState::new(invocation, update)),
            );
        self.settled
            .send_modify(|moves| *moves = moves.wrapping_add(1));
    }

    fn state(&self, caller: &Caller, invocation: &InvocationId) -> Option<InvocationState> {
        self.states
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(invocation)
            .filter(|(owner, _)| caller.continues(owner))
            .map(|(_, state)| state.clone())
    }
}

/// How an invocation that ran stands, by its receipt's `status`.
fn settled_update(
    invocation: InvocationId,
    status: ReceiptStatus,
) -> tilo_actions::InvocationUpdate {
    use tilo_actions::InvocationUpdate;
    match status {
        ReceiptStatus::Completed { output } => InvocationUpdate::Succeeded { invocation, output },
        ReceiptStatus::Failed { error } => InvocationUpdate::Failed { invocation, error },
        ReceiptStatus::Rejected { error } => InvocationUpdate::Failed {
            invocation,
            error: ActionFailure {
                code: "refused".to_owned(),
                message: error.to_string(),
                details: None,
                retryable: false,
            },
        },
        ReceiptStatus::Cancelled { message } => InvocationUpdate::Cancelled {
            invocation,
            message,
        },
        ReceiptStatus::Accepted => InvocationUpdate::Accepted { invocation },
    }
}

/// A resource its owner declares by the app it is of and its id, with the type its actions are:
/// a kind every device declares, so the record is the workspace store's.
struct Declared {
    /// The app it is of.
    app: &'static str,
    id: String,
    kind: tilo_resource::ResourceKind,
    /// Whether only the workspace's owner and its administrators act on it.
    governed: bool,
    /// Whether this device applies its typed actions; a record whose app answers them is only
    /// read here.
    answers: bool,
    /// Cached founded resource spec (computed once at registration instead of rebuilding an
    /// `automerge::AutoCommit` on every catalogue query).
    founded: Option<tilo_actions::ResourceSpec>,
}

/// Whether `record` is the workspace's files, which Files reads.
#[cfg(all(feature = "files", not(target_arch = "wasm32")))]
fn is_tree(record: &crate::workspaces::system_records::SystemRecord) -> bool {
    record.tree
}

/// Whether `record` is the workspace's files: a build without Files keeps none.
#[cfg(not(all(feature = "files", not(target_arch = "wasm32"))))]
fn is_tree(_record: &crate::workspaces::system_records::SystemRecord) -> bool {
    false
}

fn compute_founded(
    kind: &tilo_resource::ResourceKind,
    answers: bool,
) -> Option<tilo_actions::ResourceSpec> {
    let read = tilo_resource::read::spec(None);
    let name = kind.kind();
    if !answers {
        return Some(kind.unread(name).with_action(read));
    }
    let mut doc = automerge::AutoCommit::new();
    kind.initialize(&mut doc).ok()?;
    Some(kind.publish(name, &doc).ok()?.with_action(read))
}

impl Declared {
    /// The records the system keeps, from the one declaration of them
    /// ([`crate::workspaces::system_records`]), but the workspace's files.
    fn all() -> Vec<Self> {
        crate::workspaces::system_records::records()
            .iter()
            .filter(|record| !is_tree(record))
            .map(|record| {
                let kind = (record.kind)();
                let kind = kind.hosted_by(record.app, kind.label());
                let founded = compute_founded(&kind, record.answers);
                Self {
                    answers: record.answers,
                    app: record.app,
                    id: record.fixed.map_or_else(
                        || collab_types::workspace_document_id(kind.kind()),
                        str::to_owned,
                    ),
                    kind,
                    governed: record.governed,
                    founded,
                }
            })
            .collect()
    }

    /// The provider it is registered as: its kind, or its id where its app answers its actions,
    /// since the kind may name that app's own provider.
    fn provider(&self) -> &str {
        if self.answers {
            self.kind.kind()
        } else {
            &self.id
        }
    }

    /// The tree the record publishes when founded: its resource and the actions on it, which a
    /// call names before the record is read, with the read of what it holds. A record whose app
    /// answers its actions publishes its read alone here.
    fn founded(&self) -> Option<&tilo_actions::ResourceSpec> {
        self.founded.as_ref()
    }

    /// What the record holds in `caller`'s workspace, read by the workspace's record reader as
    /// every read of it is decided.
    async fn read(
        &self,
        workspaces: &Workspaces,
        caller: &Caller,
    ) -> Result<serde_json::Value, ActionCallError> {
        let address = tilo_actions::remote::ResourceAddress {
            workspace: caller
                .workspace()
                .ok_or(ActionCallError::NotPermitted)?
                .to_owned(),
            app: self.app.to_owned(),
            record: self.id.clone(),
        };
        let workspace = address.workspace.clone();
        let mut value =
            tilo_actions::remote::record_value(workspaces.resource_reads(), caller, address)
                .await?;
        // The person's devices read as every read of them in the daemon does: with what this
        // host saw revoked held in them, so a list a person reads (`tilo device ls`) shows a
        // revoked device revoked though a raw write took its revocation out of the record.
        if (self.app, self.id.as_str()) == crate::workspaces::person_workspace::devices::DEVICES {
            use crate::workspaces::person_workspace::{self, devices};
            match person_workspace::read_on::<devices::Devices>(
                workspaces,
                &workspace,
                devices::DEVICES,
            )
            .await
            {
                Ok(record) => record.held_into(&mut value),
                Err(error) => {
                    tracing::warn!(%error, "the devices record read without what this host saw revoked");
                }
            }
        }
        Ok(value)
    }
}

/// Who a call of a resource's action is decided as, in the workspace where `person` is the
/// caller's person: the caller as its transport admitted it (an agent bounded by its person's
/// answers, software by its own grants), or, where the person's own shell names an agent of
/// theirs as the one asking ([`tilo_actions::ActionContext::invoker`], what the change is
/// attributed to), that agent, handed the person's session as the shell hands it. An invoker that
/// is neither the person nor an agent of theirs is no one here, and asks for nothing.
/// An agent its person narrowed with their answers here takes only what those answers name
/// ([`tilo_action_policy::WorkspacePolicy::answers_narrow`]): the delegation it was handed adds
/// nothing.
fn deciding_actor(
    caller: &Caller,
    context: Option<&tilo_actions::ActionContext>,
    (person, policy, now): (&str, &tilo_action_policy::WorkspacePolicy, u64),
) -> Option<tilo_broker_core::BrokerActor> {
    let someone_else = context
        .and_then(|context| context.invoker.as_ref())
        .map(|invoker| &invoker.acting)
        .filter(|acting| {
            acting
                .member_id()
                .and_then(tilo_actions::MemberId::person_id)
                != Some(person)
        });
    let asking = match someone_else {
        None => caller.clone(),
        Some(acting) => match acting
            .member_id()
            .and_then(tilo_actions::MemberId::as_agent)
        {
            Some((agent, of)) if of.as_str() == person && caller.acting().is_person() => {
                caller.clone().delegated_to(agent)
            }
            _ => return None,
        },
    };
    let narrowed = asking
        .acting()
        .member_id()
        .and_then(tilo_actions::MemberId::as_agent)
        .filter(|(agent, of)| {
            policy.answers_narrow(
                agent,
                of.as_str(),
                &tilo_action_policy::Context::at_secs(now),
            )
        });
    Some(match narrowed {
        Some((agent, of)) => {
            tilo_broker_core::BrokerActor::agent(agent, of.as_str()).for_person(of.as_str())
        }
        None => tilo_broker_core::BrokerActor::for_caller(&asking),
    })
}

/// `workspace` under its policy `policy`, for deciding a call there: without the grants
/// that last one use, which a call decided here never spends.
fn under_policy(
    workspace: &str,
    policy: &tilo_action_policy::WorkspacePolicy,
) -> Option<tilo_desktop_model::Workspace> {
    let mut scoped = tilo_desktop_model::Workspace::new(
        tilo_desktop_model::WorkspaceId::parse(workspace)?,
        String::new(),
    );
    scoped.policy = policy.clone();
    scoped
        .policy
        .grants
        .retain(|grant| grant.lifetime != tilo_action_types::Lifetime::Once);
    Some(scoped)
}

/// A call refused for `error`.
fn rejected(error: ActionCallError) -> ReceiptStatus {
    ReceiptStatus::Rejected { error }
}

/// A failure that ran nothing to its end, with why.
fn failed(code: &str, message: String) -> ReceiptStatus {
    ReceiptStatus::Failed {
        error: ActionFailure {
            code: code.to_owned(),
            message,
            details: None,
            retryable: false,
        },
    }
}

/// The named arguments a resource's action takes, or the refusal that it took something else.
fn named_arguments(
    argument: &InvokeArgument,
) -> Result<Map<String, serde_json::Value>, Box<ReceiptStatus>> {
    match argument {
        InvokeArgument::Json(arguments) => Ok(arguments.clone()),
        InvokeArgument::None => Ok(Map::new()),
        InvokeArgument::Text(_) => Err(Box::new(ReceiptStatus::Rejected {
            error: ActionCallError::InvalidRequest {
                reason: "a resource's action takes named arguments".to_owned(),
            },
        })),
    }
}

/// A resource's action, decided by the workspace's grants on the record's app and this device's,
/// applied to the record as it stands.
struct Asked<'a> {
    declared: &'a Declared,
    request: &'a InvokeRequest,
    arguments: &'a Map<String, serde_json::Value>,
    workspace_policy: &'a tilo_desktop_model::Workspace,
    decider: &'a tilo_broker_core::BrokerActor,
    /// What this device itself may do in the workspace: it bounds every call it carries.
    device: &'a tilo_action_policy::MemberAccess,
    unix_time: u64,
    ambient: &'a tilo_actions::ActionContext,
    registry: &'a tilo_actions::ActionRegistry,
}

impl Asked<'_> {
    /// The action on `doc` as it stands, or the refusal decided against it.
    fn on(&self, doc: &mut automerge::AutoCommit) -> Result<(), Box<ReceiptStatus>> {
        let declared = self.declared;
        let tree = declared
            .kind
            .publish(declared.kind.kind(), doc)
            .map_err(|error| failed("unreadable", error.to_string()))
            .map_err(Box::new)?;
        let address = &self.request.target.address;
        let (resource, action) = api::locate(std::slice::from_ref(&tree), address)
            .ok_or_else(|| rejected(ActionCallError::UnknownAction))
            .map_err(Box::new)?;
        let app = declared.kind.declaring_app();
        let need = action.need_for(Some(self.arguments), None);
        let (verdict, _) = self.decider.action_verdict_in(
            self.workspace_policy,
            app,
            (&resource.kind, resource.id.as_str(), &action.id),
            &need,
            self.unix_time,
        );
        let node = tilo_actions::action_node(
            &tilo_action_policy::TreePath::root(),
            app,
            &resource.kind,
            resource.id.as_str(),
            need.field.as_deref(),
            &action.id,
        );
        let (device, _) = tilo_action_policy::answer_at(
            &self.device.authority(),
            (&self.device.node(&node), need.kind, need.privileged),
            None,
            &tilo_action_policy::Context::at_secs(self.unix_time),
        );
        match verdict.min(device) {
            tilo_action_policy::Answer::Deny => {
                return Err(Box::new(rejected(ActionCallError::NotPermitted)));
            }
            // Only the person's approve of the asked record this call was kept as answers an ask:
            // a confirmation the call writes itself is none.
            tilo_action_policy::Answer::Ask if self.request.approval().is_none() => {
                return Err(Box::new(rejected(ActionCallError::confirmation_required())));
            }
            _ => {}
        }
        // The change is this device's own, as every write of the store is, while its history names
        // whoever asked: two of the person's devices writing as the person would each number a
        // first change of one sequence, and neither could take the other's in.
        let actor = doc.get_actor().to_bytes().to_vec();
        api::invoke_json(
            doc,
            std::slice::from_ref(&tree),
            address,
            self.arguments,
            (
                InvocationProvenance::caller(&actor).within(self.ambient),
                self.request.approval().is_some(),
            ),
            self.registry,
            &mut LocalTransport::new(),
        )
        .map(drop)
        .map_err(|error| tilo_agent_session::record_actions::api_status(&error))
        .map_err(Box::new)
    }
}

impl ResourceActions {
    /// The workspaces this answers for, while the device still keeps them.
    fn here(&self) -> Option<Workspaces> {
        self.workspaces.upgrade()
    }

    /// Whether `caller` is this device's person asking in their own workspace of `workspaces`.
    fn own_workspace_of(workspaces: &Workspaces, caller: &Caller) -> bool {
        caller.workspace() == Some(person_workspace::workspace_id(workspaces).as_str())
            && caller.user_public_key() == Some(&workspaces.device_cert().user_public_key)
    }

    async fn applied(
        &self,
        caller: &Caller,
        request: &InvokeRequest,
    ) -> Result<ActionOutput, ReceiptStatus> {
        let invalid = |reason: &str| {
            rejected(ActionCallError::InvalidRequest {
                reason: reason.to_owned(),
            })
        };
        let app = request.target.provider.as_str();
        let workspace = caller
            .workspace()
            .ok_or_else(|| invalid("a resource's action is asked in the workspace that keeps it"))?
            .to_owned();
        // Any app's record moves to another workspace of the caller's: the store judges each
        // side of it as the caller's write there.
        if tilo_resource_store::moves_record(&request.target.address.action) {
            let id = tilo_actions::remote::record_in(&request.target.address.resource, app)
                .ok_or_else(|| invalid("a move names the record by its path under its app"))?;
            return self.moved(&workspace, app, id, caller, request).await;
        }
        let declared = self
            .declared
            .as_deref()
            .filter(|declared| declared.app == app)
            .ok_or_else(|| rejected(ActionCallError::UnknownAction))?;
        let id = declared.id.as_str();
        let workspace_id =
            WorkspaceId::parse(&workspace).ok_or_else(|| invalid("that is not a workspace"))?;
        let workspaces = self
            .here()
            .ok_or_else(|| rejected(ActionCallError::UnknownAction))?;
        // The person's devices write into their own workspace before this device is taken in
        // (what its desktop says of it, as it starts): the person's own write waits until it is,
        // and is decided then as every other.
        if Self::own_workspace_of(&workspaces, caller)
            && !person_workspace::when_held(&workspaces).await
        {
            return Err(failed("not_written", person_workspace::STOPPED.to_owned()));
        }
        let arguments = named_arguments(&request.argument).map_err(|status| *status)?;
        // Whoever the workspace does not admit is refused before anything of it is read.
        let policy = workspaces
            .workspace_policy(workspace_id, caller)
            .await
            .ok_or_else(|| rejected(ActionCallError::NotPermitted))?;
        let person = policy
            .access
            .person_id()
            .ok_or_else(|| rejected(ActionCallError::NotPermitted))?
            .to_owned();
        // What keeps all of the workspace is its owner's and its administrators' to set.
        if declared.governed
            && !policy.access.policy.is_owner(&person)
            && !policy.access.policy.is_administrator(&person)
        {
            return Err(rejected(ActionCallError::NotPermitted));
        }
        let member = tilo_actions::MemberId::person(person.clone());
        // Who the call is decided as: never the person alone where someone else asks.
        let decider = deciding_actor(
            caller,
            request.context.as_ref(),
            (&person, &policy.access.policy, policy.unix_time),
        )
        .ok_or_else(|| rejected(ActionCallError::NotPermitted))?;
        let workspace_policy = under_policy(&workspace, &policy.access.policy)
            .ok_or_else(|| invalid("that is not a workspace"))?;
        // Who asked: the person, or whoever the shell says acts for them (an agent it admitted),
        // which the change's history names.
        let mut ambient = request.context.clone().unwrap_or_default();
        if ambient.invoker.is_none() {
            ambient = ambient.with_invoker(tilo_actions::ActionInvoker::member(member.clone()));
        }
        // The change is the record's own app's action, which is what the record's history and its
        // receipt check read: a name guessed from the record's type is no app the record has, and
        // every device's write of it would be refused.
        ambient = ambient.with_app(app, declared.kind.app_title().unwrap_or(app));
        let mut registry = tilo_actions::ActionRegistry::new();
        declared.kind.register(&mut registry);
        let asked = Asked {
            declared,
            request,
            arguments: &arguments,
            workspace_policy: &workspace_policy,
            decider: &decider,
            device: &policy.access,
            unix_time: policy.unix_time,
            ambient: &ambient,
            registry: &registry,
        };
        // The action is this device's write of the record in the workspace's store, founding it
        // as its kind does where the store holds none yet.
        workspaces
            .author_record(&workspace, (app, declared.kind.kind(), id), |doc| {
                Ok(asked.on(doc))
            })
            .await
            .map_err(|error| failed("not_written", error))?
            .map(|()| ActionOutput::default())
            .map_err(|status| *status)
    }

    /// `caller`'s move of the record (`app`, `id`) to the workspace `request` names, judged by
    /// the store as the caller's write on each side of it.
    async fn moved(
        &self,
        workspace: &str,
        app: &str,
        id: &str,
        caller: &Caller,
        request: &InvokeRequest,
    ) -> Result<ActionOutput, ReceiptStatus> {
        let argument = |name: &str| match &request.argument {
            InvokeArgument::Json(arguments) => arguments
                .get(name)
                .and_then(serde_json::Value::as_str)
                .map(str::to_owned),
            _ => None,
        };
        let action = request.target.address.action.as_str();
        if action == tilo_resource_store::WITHDRAW_COPY_ACTION {
            let workspaces = self
                .here()
                .ok_or_else(|| rejected(ActionCallError::UnknownAction))?;
            workspaces
                .withdraw_copy(workspace, (app, id), caller)
                .await
                .map_err(|error| failed("refused", error))?;
            return Ok(ActionOutput::default());
        }
        if [
            tilo_resource_store::ACCEPT_OFFER_ACTION,
            tilo_resource_store::SETTLE_OFFER_ACTION,
        ]
        .contains(&action)
        {
            return self.answered(workspace, caller, request).await;
        }
        if action == tilo_resource_store::OFFER_ACTION {
            return self.offered(workspace, (app, id), caller, request).await;
        }
        let (Some(to), Some(target)) = (argument("to"), argument("target")) else {
            return Err(ReceiptStatus::Rejected {
                error: ActionCallError::InvalidRequest {
                    reason: "a move names the workspace it goes `to` and its `target` id there"
                        .to_owned(),
                },
            });
        };
        let workspaces = self
            .here()
            .ok_or_else(|| rejected(ActionCallError::UnknownAction))?;
        let carried = if action == tilo_resource_store::COPY_ACTION {
            workspaces
                .copy_record((workspace, &to), (app, id, &target), caller)
                .await
        } else {
            workspaces
                .move_record((workspace, &to), (app, id, &target), caller)
                .await
        };
        carried.map_err(|error| failed("refused", error))?;
        Ok(ActionOutput::default())
    }

    /// `caller`'s ask that the workspace `request` names `to` take in the record (`app`, `id`) of
    /// `workspace`, under the ask id `offer`, as a copy when it says `keep`.
    async fn offered(
        &self,
        workspace: &str,
        (app, id): (&str, &str),
        caller: &Caller,
        request: &InvokeRequest,
    ) -> Result<ActionOutput, ReceiptStatus> {
        let arguments = named_arguments(&request.argument).map_err(|status| *status)?;
        let text = |name: &str| {
            arguments
                .get(name)
                .and_then(serde_json::Value::as_str)
                .map(str::to_owned)
        };
        let (Some(to), Some(offer), Some(title), Some(from_name)) =
            (text("to"), text("offer"), text("title"), text("from_name"))
        else {
            return Err(rejected(ActionCallError::InvalidRequest {
                reason: "an ask names the workspace it goes `to`, its `offer` id, the record's \
                         `title` and its workspace's name (`from_name`)"
                    .to_owned(),
            }));
        };
        let keep = arguments
            .get("keep")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false);
        let workspaces = self
            .here()
            .ok_or_else(|| rejected(ActionCallError::UnknownAction))?;
        workspaces
            .offer_record(
                (workspace, &to),
                (app, id),
                (&offer, keep),
                (&title, &from_name),
                caller,
            )
            .await
            .map_err(|error| failed("refused", error))?;
        Ok(ActionOutput::default())
    }

    /// `caller`'s answer to, or settling of, the ask `request` names in `workspace`'s record of
    /// asks: what an ask taken in founded is the answer's output.
    async fn answered(
        &self,
        workspace: &str,
        caller: &Caller,
        request: &InvokeRequest,
    ) -> Result<ActionOutput, ReceiptStatus> {
        let arguments = named_arguments(&request.argument).map_err(|status| *status)?;
        let Some(offer) = arguments.get("offer").and_then(serde_json::Value::as_str) else {
            return Err(rejected(ActionCallError::InvalidRequest {
                reason: "an answer names the ask it answers (`offer`)".to_owned(),
            }));
        };
        let workspaces = self
            .here()
            .ok_or_else(|| rejected(ActionCallError::UnknownAction))?;
        if request.target.address.action == tilo_resource_store::SETTLE_OFFER_ACTION {
            workspaces
                .settle_offer(workspace, offer, caller)
                .await
                .map_err(|error| failed("refused", error))?;
            return Ok(ActionOutput::default());
        }
        let founded = workspaces
            .accept_offer(workspace, offer, caller)
            .await
            .map_err(|error| failed("refused", error))?;
        Ok(ActionOutput {
            value: Some(serde_json::json!({ "founded": founded })),
            ..ActionOutput::default()
        })
    }
}

impl ActionProvider for ResourceActions {
    fn published(&self) -> Vec<tilo_actions::ResourceSpec> {
        self.declared
            .as_deref()
            .and_then(Declared::founded)
            .cloned()
            .into_iter()
            .collect()
    }

    /// The record's resource and its actions, as it publishes them founded: what a walk of its
    /// app lists and reads it by. The provider moving any app's record lists nothing.
    fn query(
        &self,
        _caller: &Caller,
        query: CatalogueQuery,
    ) -> Pending<Result<CataloguePage, ActionCallError>> {
        let Some(declared) = self.declared.as_deref() else {
            return Pending::ready(Ok(CataloguePage::from_rows(
                "0".to_owned(),
                Vec::new(),
                &query,
            )));
        };
        let specs = declared.founded().map_or(&[][..], std::slice::from_ref);
        let mut page = CataloguePage::published(declared.provider(), specs, &query);
        for row in &mut page.rows {
            declared.app.clone_into(&mut row.app_id);
        }
        Pending::ready(Ok(page))
    }

    /// Answered once the action ran: its receipt says how it ended, and nothing is left to
    /// follow. The person's own write to their workspace before this device holds it is
    /// answered accepted at once, since the device may never be taken in: it is written once
    /// the device is, and following the invocation ([`Self::observe`]) hears how it went.
    fn invoke(
        &self,
        caller: &Caller,
        request: InvokeRequest,
    ) -> Pending<Result<InvocationReceipt, ActionCallError>> {
        // Asked on whatever thread its caller answers on, which may drive no runtime.
        let runtime = match tilo_rt::asked_runtime() {
            Ok(runtime) => runtime,
            Err(error) => {
                return Pending::ready(Err(ActionCallError::Unavailable {
                    reason: error.to_string(),
                }));
            }
        };
        let (done, answer) = tilo_actions::remote::pending();
        let (actions, caller) = (self.clone(), caller.clone());
        runtime.spawn(async move {
            let receipt = |status| {
                Ok(InvocationReceipt {
                    invocation: request.invocation,
                    status,
                })
            };
            // A read moves nothing: it is answered by what the record holds now.
            if request.target.address.action == READ {
                let read = match (actions.here(), actions.declared.as_deref()) {
                    (Some(workspaces), Some(declared)) => declared.read(&workspaces, &caller).await,
                    _ => Err(ActionCallError::UnknownAction),
                };
                let status = match read {
                    Ok(value) => ReceiptStatus::Completed {
                        output: ActionOutput {
                            value: Some(value),
                            ..ActionOutput::default()
                        },
                    },
                    Err(error) => rejected(error),
                };
                done.complete(receipt(status));
                return;
            }
            // A record whose app answers its actions is only read here.
            if (actions.declared.as_deref()).is_some_and(|declared| !declared.answers) {
                done.complete(receipt(rejected(ActionCallError::UnknownAction)));
                return;
            }
            let mut done = Some(done);
            if let Some(workspaces) = actions.here()
                && Self::own_workspace_of(&workspaces, &caller)
                && !person_workspace::holds_person_workspace(&workspaces).await
                && let Some(done) = done.take()
            {
                let invocation = request.invocation;
                actions.taken_up.keep(
                    &caller,
                    invocation,
                    tilo_actions::InvocationUpdate::Accepted { invocation },
                );
                done.complete(receipt(ReceiptStatus::Accepted));
            }
            let status = match Box::pin(actions.applied(&caller, &request)).await {
                Ok(output) => ReceiptStatus::Completed { output },
                Err(status) => status,
            };
            match done {
                Some(done) => done.complete(receipt(status)),
                None => actions.taken_up.keep(
                    &caller,
                    request.invocation,
                    settled_update(request.invocation, status),
                ),
            }
        });
        answer
    }

    /// Only a write taken up before this device held the person's workspace runs on after its
    /// receipt; every other is answered once it ran.
    fn observe(&self, caller: &Caller, id: &InvocationId) -> Option<InvocationState> {
        self.taken_up.state(caller, id)
    }

    /// Resolves when one of the writes taken up settles, or within a second regardless, as a
    /// waiter's deadline is looked at only when it wakes.
    fn next_change(&self, caller: &Caller, id: &InvocationId) -> Option<Pending<()>> {
        self.taken_up.state(caller, id)?;
        let runtime = tilo_rt::asked_runtime().ok()?;
        let mut settled = self.taken_up.settled.subscribe();
        let (done, changed) = tilo_actions::remote::pending();
        runtime.spawn(async move {
            let _ =
                tokio::time::timeout(std::time::Duration::from_secs(1), settled.changed()).await;
            done.complete(());
        });
        Some(changed)
    }

    fn cancel(&self, _caller: &Caller, _id: &InvocationId) -> Pending<Result<(), ActionCallError>> {
        Pending::ready(Err(ActionCallError::UnknownInvocation))
    }
}

#[cfg(test)]
#[path = "resource_actions_tests.rs"]
mod tests;
