//! The person's providers as the device's actions registry answers them: each registered to
//! answer in the workspaces the device holds, as the connection that carried a call admitted
//! it ([`Providers::answer_in_workspaces`]).

pub(crate) mod activity;
#[cfg(feature = "agents")]
mod calendars;
mod connections;
pub(crate) mod day;
pub(crate) mod device_context;
pub(crate) mod follows;
pub(crate) mod imessage;
pub(crate) mod knowledge;
mod mail;
mod model_asks;
mod models;
pub(crate) mod telling;
mod vault;

use std::sync::Arc;

use tilo_action_services::workspace_activity;
use tilo_actions::ActionParam;
use tilo_actions::remote::{
    ActionCallError, CatalogueProvider, CatalogueQuery, CatalogueRow, InvokeRequest,
    RemoteActionTarget, asking, person_day, person_device_context, person_imessage,
    person_knowledge, person_profiles, person_telling as assistant_telling,
};
use tilo_workspace_records::models as model_providers;
use tilo_workspace_service::workspaces::actions::LEARNED;
use tilo_workspace_service::workspaces::providers::{
    Answered, Answering, Live, WorkspaceAnswers, WorkspaceCall,
};
use tilo_workspace_service::workspaces::workspace_stores::Store;

use crate::person_caller::CallerAuth;
use crate::{PersonServices, WeakPersonServices};

/// The calendar rows a turn this server carries out is offered
/// ([`crate::person_settings::turn_calendars`]).
#[cfg(feature = "agents")]
pub(crate) fn calendar_rows() -> Vec<CatalogueRow> {
    calendars::rows()
}

/// The providers the person services answer, by id and the application whose grants decide its
/// calls: the store's own app (`Store::VAULT`), which is the provider's id for every one but the
/// vault, whose items are Passwords' records and reached at Passwords' node.
const PROVIDED: [(&str, &str); 8] = [
    (
        tilo_workspace_records::accounts::PROVIDER,
        tilo_workspace_records::accounts::PROVIDER,
    ),
    (model_providers::PROVIDER, model_providers::PROVIDER),
    (
        tilo_workspace_records::vault::PROVIDER,
        tilo_app_id::apps::PASSWORDS,
    ),
    (
        crate::person_telling::PROVIDER,
        crate::person_telling::PROVIDER,
    ),
    (
        tilo_workspace_records::connections::PROVIDER,
        tilo_workspace_records::connections::PROVIDER,
    ),
    // What the workspace's agents learned about the person.
    (LEARNED, LEARNED),
    // Assistant-owned per-person services (day, profiles, asking, device context, iMessage,
    // importance & telling).
    (tilo_app_id::apps::ASSISTANT, tilo_app_id::apps::ASSISTANT),
    // Workspace activity summary / explain / ambient.
    (workspace_activity::PROVIDER, workspace_activity::PROVIDER),
];

/// Register the person services on `workspaces` as they open: an embedder names it among its
/// service's registrations ([`tilo_workspace_service::service::ServiceConfig::registers`]),
/// and the workspaces answer the person's providers from then on.
pub fn register(workspaces: &tilo_workspace_service::workspaces::Workspaces) {
    PersonServices::of(workspaces).register();
}

impl PersonServices {
    /// Answer the person's providers on the device's one actions registry from now on, tell
    /// each call that waits for a person's yes to that person, and carry what the host kept of
    /// its workspaces' vaults before into them, as the workspaces open ([`register`]).
    fn register(&self) {
        let providers = self.providers();
        for (provider, app) in PROVIDED {
            let answers = Arc::new(Provided {
                services: self.downgrade(),
                provider,
            });
            // The vault keeps Passwords' own records: a press in Passwords reaches it as the
            // person who pressed. Every other provider here is no app's own.
            if provider == tilo_workspace_records::vault::PROVIDER {
                providers.answer_own_in_workspaces(provider, app, answers);
            } else {
                providers.answer_in_workspaces(provider, app, answers);
            }
        }
        let services = self.downgrade();
        self.wrap_asked_records(Arc::new(move |records| {
            let Some(services) = services.upgrade() else {
                return records;
            };
            // An app's asked use of a vault item waits in the same store, under its own dispatch.
            if let Some(store) = services.asked_store() {
                services.keep_vault_asks_in(&store);
            }
            services.told(records)
        }));
        // Where a device was reached while its Tilo was closed goes with its key.
        let services = self.downgrade();
        self.on_device_revoked(Arc::new(move |user, device| {
            if let Some(services) = services.upgrade() {
                services.forget_push_address_of(user, device);
            }
        }));
        // A host with its device keys carries the sign-ins it kept before the vault over into it.
        #[cfg(feature = "device-keys")]
        {
            let carrying = self.clone();
            tokio::spawn(async move { carrying.carry_vaults_over().await });
        }
    }
}

/// One of the person's providers ([`PROVIDED`]), answering for the services while they live.
struct Provided {
    services: WeakPersonServices,
    provider: &'static str,
}

impl Provided {
    fn services(&self) -> Result<PersonServices, ActionCallError> {
        self.services
            .upgrade()
            .ok_or_else(|| ActionCallError::Unavailable {
                reason: "the workspace closed".into(),
            })
    }
}

/// How the parameters of a provider's action are read, by the action's name.
type ParamsOf = fn(&str) -> Option<Vec<ActionParam>>;

impl WorkspaceAnswers for Provided {
    fn children(&self) -> &'static [&'static str] {
        match self.provider {
            tilo_workspace_records::vault::PROVIDER => &[tilo_actions::remote::WORKSPACE_VAULT],
            tilo_workspace_records::accounts::PROVIDER => {
                &[tilo_actions::remote::WORKSPACE_MAIL_ACCOUNTS]
            }
            model_providers::PROVIDER => &[tilo_actions::remote::WORKSPACE_MODELS],
            _ => &[],
        }
    }

    fn turn_takes(&self, target: &RemoteActionTarget) -> bool {
        crate::hosted_use::takes(target)
    }

    /// What the host keeps for the person is named as a package too: an app compiles `use
    /// tilo.vault` (or the accounts, or the model providers) against the surface the workspace's
    /// host answers, and a workspace grants it as any other package.
    fn package(&self) -> Option<tilo_actions::remote::ProvidedPackage> {
        match self.provider {
            tilo_workspace_records::vault::PROVIDER => {
                Some(tilo_workspace_records::vault::package())
            }
            tilo_workspace_records::accounts::PROVIDER => {
                Some(tilo_workspace_records::accounts::package())
            }
            model_providers::PROVIDER => Some(tilo_workspace_records::models::package()),
            _ => None,
        }
    }

    /// The resources the host keeps for the person, as this device's catalogue lists them: what
    /// a call by address (`tilo.vault/vault#add`) finds the row that answers it by.
    fn published(&self) -> Vec<tilo_actions::ResourceSpec> {
        match self.provider {
            tilo_workspace_records::vault::PROVIDER => tilo_workspace_records::vault::resources(),
            tilo_workspace_records::accounts::PROVIDER => {
                tilo_workspace_records::accounts::resources()
            }
            model_providers::PROVIDER => tilo_workspace_records::models::resources(),
            _ => Vec::new(),
        }
    }

    fn tree_rows<'a>(
        &'a self,
        call: WorkspaceCall<'a>,
        workspace: &'a str,
    ) -> Answering<'a, Vec<CatalogueRow>> {
        Box::pin(async move {
            let Ok(services) = self.services() else {
                return Vec::new();
            };
            let asked = (call.workspace, call.caller, call.certificate);
            match self.provider {
                tilo_workspace_records::accounts::PROVIDER => {
                    services.mail_account_rows(asked, workspace).await
                }
                tilo_workspace_records::vault::PROVIDER => {
                    services.vault_rows(asked, workspace).await
                }
                model_providers::PROVIDER => services.models_rows(asked, workspace).await,
                _ => Vec::new(),
            }
        })
    }

    fn params(&self, target: &RemoteActionTarget) -> Option<Vec<ActionParam>> {
        let address = &target.address;
        let (child, own): (ParamsOf, _) = match self.provider {
            tilo_workspace_records::vault::PROVIDER => (
                tilo_workspace_records::vault::params_of,
                vault::vault_action(address),
            ),
            tilo_workspace_records::accounts::PROVIDER => {
                (mail::account_params_of, mail::account_action(address))
            }
            model_providers::PROVIDER => (models::params_of, models::models_action(address)),
            _ => return None,
        };
        if let Some((_, action)) = own {
            return child(action);
        }
        match self.provider {
            tilo_workspace_records::accounts::PROVIDER => {
                tilo_workspace_records::accounts::params_of(&address.action)
            }
            _ => child(&address.action),
        }
    }

    fn answers_a_secret(&self, target: &RemoteActionTarget) -> bool {
        let address = &target.address;
        let action = match self.provider {
            tilo_workspace_records::vault::PROVIDER => {
                vault::vault_action(address).map(|(_, action)| action)
            }
            tilo_workspace_records::accounts::PROVIDER => {
                mail::account_action(address).map(|(_, action)| action)
            }
            model_providers::PROVIDER => models::models_action(address).map(|(_, action)| action),
            _ => return false,
        };
        tilo_actions::remote::answers_a_secret(action.unwrap_or(&address.action))
    }

    fn offer<'a>(
        &'a self,
        call: WorkspaceCall<'a>,
        query: &'a CatalogueQuery,
    ) -> Answering<'a, Vec<(CatalogueProvider, Vec<CatalogueRow>)>> {
        Box::pin(async move {
            let Ok(services) = self.services() else {
                return Vec::new();
            };
            if query
                .provider
                .as_deref()
                .is_some_and(|wanted| wanted != self.provider)
            {
                return Vec::new();
            }
            let (caller, certificate) = (call.caller, call.certificate);
            let asked = (call.workspace, caller, certificate);
            let auth = CallerAuth::Device(certificate);
            if self.provider == tilo_app_id::apps::ASSISTANT {
                let mut offered = Vec::new();
                let day_rows = services
                    .day_catalogue_rows(call.workspace, caller, auth)
                    .await;
                if !day_rows.is_empty() {
                    offered.push((day::DAY.entry(""), day_rows));
                }
                let ctx_rows = services
                    .device_context_catalogue_rows(call.workspace, caller, auth)
                    .await;
                if !ctx_rows.is_empty() {
                    offered.push((device_context::DEVICE_CONTEXT.entry(""), ctx_rows));
                }
                let know_rows = services
                    .knowledge_catalogue_rows(call.workspace, caller, auth)
                    .await;
                if !know_rows.is_empty() {
                    offered.push((knowledge::KNOWLEDGE.entry(""), know_rows));
                }
                let imsg_rows = services
                    .imessage_catalogue_rows(call.workspace, caller, auth)
                    .await;
                if !imsg_rows.is_empty() {
                    offered.push((imessage::IMESSAGE.entry(""), imsg_rows));
                }
                let telling_rows = services
                    .assistant_telling_catalogue_rows(call.workspace, caller, auth)
                    .await;
                if !telling_rows.is_empty() {
                    offered.push((telling::ASSISTANT_TELLING.entry(""), telling_rows));
                }
                return offered;
            }
            if self.provider == workspace_activity::PROVIDER {
                let rows = services
                    .activity_catalogue_rows(call.workspace, caller, auth)
                    .await;
                if rows.is_empty() {
                    return Vec::new();
                }
                return vec![(activity::ACTIVITY.entry(""), rows)];
            }
            let (publisher, rows) = match self.provider {
                // An agent or a key the workspace's policy lets read its mail or its calendars
                // finds what it may do with them here. A page asks directly, and is offered no
                // row.
                tilo_workspace_records::accounts::PROVIDER
                    if caller.acting().is_agent() || caller.acting().app().is_some() =>
                {
                    (mail::MAIL, services.mail_rows(asked).await)
                }
                // Passwords finds the vault's own calls its person may make, which it calls by
                // address.
                tilo_workspace_records::vault::PROVIDER => {
                    (vault::VAULT, services.passwords_rows(asked).await)
                }
                // An agent of a person's finds that person's log of what
                // they were told here: it tells them, and marks what it
                // told as not to be missed.
                crate::person_telling::PROVIDER => {
                    if !crate::PersonServices::tells_as_agent(caller, certificate, call.workspace) {
                        return Vec::new();
                    }
                    (telling::TELLING, telling::agent_rows())
                }
                // An agent finds what it may read of the services the workspace connected.
                // Adding one is no row.
                tilo_workspace_records::connections::PROVIDER
                    if services.connects_as_agent(asked).await =>
                {
                    (connections::CONNECTIONS, connections::agent_rows())
                }
                _ => return Vec::new(),
            };
            vec![(publisher.entry(""), rows)]
        })
    }

    /// What an agent's turn asks of what its workspace keeps for the person who asked it is
    /// decided for that turn.
    fn answer_turn<'a>(
        &'a self,
        call: WorkspaceCall<'a>,
        request: &'a InvokeRequest,
    ) -> Answering<'a, Result<Answered, ActionCallError>> {
        Box::pin(async move {
            self.services()?
                .answer_turn(call.caller, request)
                .await
                .and_then(|receipt| match receipt.status {
                    tilo_actions::remote::ReceiptStatus::Completed { output } => {
                        Ok(Answered::Value(output.value.unwrap_or_default()))
                    }
                    _ => Err(ActionCallError::Unanswered),
                })
        })
    }

    fn answer<'a>(
        &'a self,
        call: WorkspaceCall<'a>,
        request: &'a InvokeRequest,
    ) -> Answering<'a, Result<Answered, ActionCallError>> {
        Box::pin(async move {
            let services = self.services()?;
            if model_asks::is_model_ask(request) {
                return services.ask_model(call, request).await;
            }
            if request.target
                == tilo_workspace_records::accounts::target(tilo_workspace_records::accounts::WATCH)
            {
                return services.watch_accounts(call, request).await;
            }
            if request.target.provider == person_day::PROVIDER
                && request.target.address.resource == person_day::RESOURCE
                && request.target.address.action == person_day::WATCH
            {
                return services.watch_day(call).await;
            }
            if request.target.provider == assistant_telling::PROVIDER
                && request.target.address.resource == assistant_telling::IMPORTANCE
                && request.target.address.action == "watch"
            {
                return services.watch_importance(call).await;
            }
            services.answer(call, request).await.map(Answered::Value)
        })
    }
}

/// Whether `target` names a secret by reference, which carries none, so an agent acting for the
/// person asks it too: the vault decides whether the item belongs where it would be used.
fn uses_by_reference(target: &RemoteActionTarget) -> bool {
    matches!(
        (target.provider.as_str(), target.address.action.as_str()),
        (
            tilo_workspace_records::accounts::PROVIDER,
            tilo_workspace_records::accounts::ADD_MAIL_WITH_ITEM
        ) | (
            model_providers::PROVIDER,
            model_providers::SET_KEY_FROM_ITEM
        ) | (
            tilo_workspace_records::vault::PROVIDER,
            tilo_workspace_records::vault::ASK
        )
    )
}

impl PersonServices {
    /// Answer `request` for `call` by what it asks of the person's providers.
    async fn answer(
        &self,
        call: WorkspaceCall<'_>,
        request: &InvokeRequest,
    ) -> Result<serde_json::Value, ActionCallError> {
        let (workspace, caller, certificate) = (call.workspace, call.caller, call.certificate);
        let asked = (workspace, caller, certificate);
        let auth = CallerAuth::Device(certificate);
        let address = &request.target.address;
        // A child of a workspace's own tree is asked of its governance.
        if request.target.provider == tilo_actions::remote::WORKSPACE_GOVERNANCE_PROVIDER {
            if let Some(child) = mail::account_action(address) {
                return Box::pin(self.mail_account_invoke(asked, child, request)).await;
            }
            if let Some(child) = vault::vault_action(address) {
                return Box::pin(self.vault_invoke(asked, child, request)).await;
            }
            if let Some(child) = models::models_action(address) {
                return Box::pin(self.models_invoke(asked, child, request)).await;
            }
            return Err(ActionCallError::UnknownAction);
        }
        match (request.target.provider.as_str(), address.action.as_str()) {
            _ if uses_by_reference(&request.target) => {
                self.vault_use_invoke(workspace, caller, certificate, (&request.target, request))
                    .await
            }
            // The person's own mail accounts and model providers, kept here when their
            // workspace runs here: a page has no connection to a mail server and no vault of
            // its own.
            (tilo_workspace_records::accounts::PROVIDER, _) => {
                Box::pin(self.person_accounts_invoke(workspace, caller, certificate, request)).await
            }
            (model_providers::PROVIDER, _) => {
                self.model_providers_invoke(workspace, caller, certificate, request)
                    .await
            }
            // What the person keeps to sign in with, in that same vault: nothing of it is read
            // back, and no agent asks.
            (tilo_workspace_records::vault::PROVIDER, _) => {
                self.person_vault_invoke(workspace, caller, certificate, request)
                    .await
            }
            // What the person was told: their agents tell them, and only they read it.
            (crate::person_telling::PROVIDER, _) => {
                self.person_telling_invoke(workspace, caller, certificate, request)
                    .await
            }
            // What the workspace's agents learned about the person: theirs to read and to
            // change. A turn reaches the same actions only as its engine offers them.
            (LEARNED, _) => {
                self.person_learned_invoke(workspace, caller, certificate, request)
                    .await
            }
            (tilo_workspace_records::connections::PROVIDER, _) => {
                Self::connections_invoke(self, asked, request).await
            }
            (tilo_app_id::apps::ASSISTANT, _) => match address.resource.as_str() {
                person_day::RESOURCE => self.day_invoke(workspace, caller, auth, request).await,
                person_profiles::RESOURCE => {
                    self.person_profiles_invoke(workspace, caller, certificate, request)
                        .await
                }
                asking::PERMISSIONS => self.asking_invoke(workspace, caller, certificate, request),
                person_device_context::RESOURCE => {
                    self.device_context_invoke(workspace, caller, auth, request)
                        .await
                }
                person_knowledge::RESOURCE => {
                    self.knowledge_invoke(workspace, caller, auth, request)
                        .await
                }
                person_imessage::RESOURCE => {
                    self.imessage_invoke(workspace, caller, auth, request).await
                }
                assistant_telling::IMPORTANCE
                | assistant_telling::TOLD
                | assistant_telling::ADDRESSES => {
                    self.assistant_telling_invoke(workspace, caller, auth, request)
                        .await
                }
                _ => Err(ActionCallError::UnknownAction),
            },
            (workspace_activity::PROVIDER, _) => {
                self.activity_invoke(workspace, caller, auth, request).await
            }
            _ => Err(ActionCallError::UnknownAction),
        }
    }

    /// Answer a hosted-turn call for `so.tilo.assistant` or `tilo.activity`.
    ///
    /// # Errors
    /// Returns [`ActionCallError`] when the target is unknown, forbidden, or invalid.
    pub async fn hosted_assistant_invoke(
        &self,
        turn: &crate::hosted_use::HostedTurn<'_>,
        request: &InvokeRequest,
    ) -> Result<serde_json::Value, ActionCallError> {
        let auth = CallerAuth::HostedTurn(turn);
        let workspace = Some(turn.workspace);
        match request.target.provider.as_str() {
            tilo_app_id::apps::ASSISTANT => match request.target.address.resource.as_str() {
                person_day::RESOURCE => {
                    self.day_invoke(workspace, turn.caller, auth, request).await
                }
                person_device_context::RESOURCE => {
                    self.device_context_invoke(workspace, turn.caller, auth, request)
                        .await
                }
                person_knowledge::RESOURCE => {
                    self.knowledge_invoke(workspace, turn.caller, auth, request)
                        .await
                }
                person_imessage::RESOURCE => {
                    self.imessage_invoke(workspace, turn.caller, auth, request)
                        .await
                }
                assistant_telling::IMPORTANCE | assistant_telling::TOLD => {
                    self.assistant_telling_invoke(workspace, turn.caller, auth, request)
                        .await
                }
                _ => Err(ActionCallError::UnknownAction),
            },
            workspace_activity::PROVIDER => {
                self.activity_invoke(workspace, turn.caller, auth, request)
                    .await
            }
            _ => Err(ActionCallError::UnknownAction),
        }
    }

    /// Catalogue rows offered to a hosted turn for `so.tilo.assistant` and `tilo.activity`.
    pub async fn hosted_assistant_rows(
        &self,
        turn: &crate::hosted_use::HostedTurn<'_>,
        include_context: bool,
    ) -> Vec<CatalogueRow> {
        let auth = CallerAuth::HostedTurn(turn);
        let workspace = Some(turn.workspace);
        let mut rows = Vec::new();
        rows.extend(self.day_catalogue_rows(workspace, turn.caller, auth).await);
        if include_context {
            rows.extend(
                self.device_context_catalogue_rows(workspace, turn.caller, auth)
                    .await,
            );
            rows.extend(
                self.knowledge_catalogue_rows(workspace, turn.caller, auth)
                    .await,
            );
        }
        rows.extend(
            self.imessage_catalogue_rows(workspace, turn.caller, auth)
                .await,
        );
        rows.extend(
            self.assistant_telling_catalogue_rows(workspace, turn.caller, auth)
                .await,
        );
        rows.extend(
            self.activity_catalogue_rows(workspace, turn.caller, auth)
                .await,
        );
        rows
    }

    /// Follow `call`'s workspace's mail accounts, whom its policy lets read them, as `request`
    /// asks ([`tilo_workspace_records::accounts::WATCH`]): the accounts now, and again whenever the person's
    /// settings move and they read differently.
    async fn watch_accounts(
        &self,
        call: WorkspaceCall<'_>,
        request: &InvokeRequest,
    ) -> Result<Answered, ActionCallError> {
        let reach = self
            .reaching_allowed(
                (call.workspace, call.caller, call.certificate),
                Store::MAIL,
                tilo_workspace_records::accounts::WATCH,
                tilo_action_types::ActionKind::Read,
                request,
            )
            .await?;
        let workspace = reach.workspace.to_string();
        let mut changes = self.person_settings_changes();
        let first = self.accounts_listing(&workspace).await?;
        let (live, follows) = tokio::sync::watch::channel(Live::Item(first));
        let services = self.downgrade();
        tokio::spawn(async move {
            loop {
                tokio::select! {
                    moved = changes.changed() => if moved.is_err() { return },
                    () = live.closed() => return,
                }
                let Some(services) = services.upgrade() else {
                    return;
                };
                if let Ok(now) = services.accounts_listing(&workspace).await {
                    live.send_if_modified(|read| {
                        let moved = *read != Live::Item(now.clone());
                        if moved {
                            *read = Live::Item(now);
                        }
                        moved
                    });
                }
            }
        });
        Ok(Answered::Live(follows))
    }

    /// Follow the calling person's day settings as they change.
    async fn watch_day(&self, call: WorkspaceCall<'_>) -> Result<Answered, ActionCallError> {
        let resolved = self
            .resolve_person_caller(
                call.workspace,
                call.caller,
                CallerAuth::Device(call.certificate),
            )
            .await?;
        let person = *resolved.caller.person();
        let workspace = resolved.caller.workspace().to_owned();
        let mut changes = self.day_changes();
        let first = self.day_listing_in(&person, Some(&workspace))?;
        let (live, follows) = tokio::sync::watch::channel(Live::Item(first));
        let services = self.downgrade();
        tokio::spawn(async move {
            loop {
                tokio::select! {
                    moved = changes.changed() => if moved.is_err() { return },
                    () = live.closed() => return,
                }
                let Some(services) = services.upgrade() else {
                    return;
                };
                if let Ok(now) = services.day_listing_in(&person, Some(&workspace)) {
                    live.send_if_modified(|read| {
                        let moved = *read != Live::Item(now.clone());
                        if moved {
                            *read = Live::Item(now);
                        }
                        moved
                    });
                }
            }
        });
        Ok(Answered::Live(follows))
    }

    /// Follow the calling person's importance rule as it changes.
    async fn watch_importance(&self, call: WorkspaceCall<'_>) -> Result<Answered, ActionCallError> {
        let resolved = self
            .resolve_person_caller(
                call.workspace,
                call.caller,
                CallerAuth::Device(call.certificate),
            )
            .await?;
        let person = *resolved.caller.person();
        let mut changes = self.importance_changes();
        let first = serde_json::to_value(self.importance_of(&person)).map_err(|e| {
            ActionCallError::Refused {
                reason: e.to_string(),
            }
        })?;
        let (live, follows) = tokio::sync::watch::channel(Live::Item(first));
        let services = self.downgrade();
        tokio::spawn(async move {
            loop {
                tokio::select! {
                    moved = changes.changed() => if moved.is_err() { return },
                    () = live.closed() => return,
                }
                let Some(services) = services.upgrade() else {
                    return;
                };
                if let Ok(now) = serde_json::to_value(services.importance_of(&person)) {
                    live.send_if_modified(|read| {
                        let moved = *read != Live::Item(now.clone());
                        if moved {
                            *read = Live::Item(now);
                        }
                        moved
                    });
                }
            }
        });
        Ok(Answered::Live(follows))
    }
}

#[cfg(test)]
#[path = "actions_tests.rs"]
pub(crate) mod actions_tests;
