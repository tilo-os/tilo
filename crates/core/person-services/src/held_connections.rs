//! Who holds the apps' long-lived connections in a workspace, as the person's own acts record it.
//!
//! A connection's program acts as the person whose live delegation names it
//! ([`tilo_workspace_service::work::connection_delegate`]), and runs nowhere while nobody holds
//! it. The person records that they hold one by their own act alone: holding it from Settings or
//! the app's window ([`HOLD_CONNECTION`]), connecting an account, and, once for the workspace,
//! the owner's first start of their services after its connections ran before anyone recorded a
//! holder ([`crate::PersonServices::adopt_connections`]). An app never holds one for them.

use std::collections::BTreeSet;

use serde_json::Value;
use tilo_actions::remote::{ActionCallError, Caller, InvokeRequest};
use tilo_workspace_records::accounts::{AccountsAction, ConnectionView, HOLD_CONNECTION};
use tilo_workspace_service::work::{
    Actor, NotTaken, Turn, connection_delegate, hold_connection, hold_unheld_connections,
    keep_done, takes_turn,
};
use tilo_workspace_service::workspaces::workspace_stores::Reach;

/// Whether `asked` connects an account, or turns on what an app's connection serves of one, which
/// its person's own ask makes them hold the workspace's connections nobody holds
/// ([`crate::PersonServices::hold_unheld`]).
pub(crate) const fn connects(asked: &AccountsAction) -> bool {
    matches!(
        asked,
        AccountsAction::AddMail { .. }
            | AccountsAction::AddMailWithItem { .. }
            | AccountsAction::AddCalendar { .. }
            | AccountsAction::SetServices { .. }
            | AccountsAction::Reconnect { .. }
            | AccountsAction::BeginSignIn { .. }
            | AccountsAction::BeginCloudSignIn { .. }
            | AccountsAction::SubmitSignInCode { .. }
    )
}

/// The apps whose connection signs in to the workspace's accounts, each with the type of account
/// its connector signs in to: its connection has something to do only while the workspace keeps
/// one.
const ACCOUNT_APPS: [(&str, &str); 2] = [
    (tilo_app_id::apps::MAIL, accounts::email::TYPE_ID),
    (tilo_app_id::apps::CALENDAR, accounts::calendar::TYPE_ID),
];

/// The step that adopts a workspace's connections, which runs once for the workspace: every
/// device of it reads the step done once one did it ([`keep_done`]), so a connection let go after
/// that stays stopped until a person holds it, whichever device of the owner starts next.
const ADOPT: &str = "tilo.accounts/connections#adopt";

/// The turn [`ADOPT`] runs as, acting as the workspace's owner `owner`.
fn adoption(owner: &str) -> Turn {
    Turn::once(ADOPT, Value::Object(serde_json::Map::new()))
        .acting_as(Actor::Person(owner.to_owned()))
}

impl crate::PersonServices {
    /// The apps whose long-lived connection the workspace keeps, as this device knows them: the
    /// ones installed here that keep one, and the ones whose connection the workspace's accounts
    /// feed wherever it runs ([`ACCOUNT_APPS`]).
    fn connection_apps(&self) -> Vec<String> {
        let mut apps = self.installed_connection_apps();
        apps.extend(ACCOUNT_APPS.map(|(app, _)| app.to_owned()));
        apps.into_iter().collect()
    }

    /// The apps installed here that keep a long-lived connection.
    fn installed_connection_apps(&self) -> BTreeSet<String> {
        self.host_connections()
            .map(|host| host.connections().into_iter().map(|(app, _)| app).collect())
            .unwrap_or_default()
    }

    /// The apps whose connection `workspace` has something connected to: Mail and Calendar while
    /// the workspace keeps an account of the type they sign in to, and each other app
    /// installed here that keeps a connection of its own. A workspace with nothing connected has
    /// no connection to hold or show.
    ///
    /// # Errors
    /// The workspace's accounts do not read on this device yet.
    async fn connected_apps(&self, workspace: &str) -> Result<Vec<String>, String> {
        let accounts = self.workspace_accounts(workspace).await?;
        let mut apps = self.installed_connection_apps();
        for (app, kind) in ACCOUNT_APPS {
            apps.remove(app);
            if !accounts.of_type(kind).is_empty() {
                apps.insert(app.to_owned());
            }
        }
        Ok(apps.into_iter().collect())
    }

    /// This device's person, by person id.
    fn own_person(&self) -> String {
        hex::encode(self.device_cert().user_public_key)
    }

    /// Hold every connection of `workspace` nobody holds yet as this device's person, once
    /// `reach`'s person `connected` an account there themselves and it was `answered`: their
    /// act, never an app's. A connect asked for anybody else, or by an agent, holds nothing.
    pub(crate) async fn hold_unheld(
        &self,
        workspace: &str,
        reach: &Reach,
        connected: bool,
        answered: &Result<Value, ActionCallError>,
    ) {
        if !connected
            || answered.is_err()
            || reach.agent.is_some()
            || reach.person != self.device_cert().user_public_key
        {
            return;
        }
        if let Err(error) = hold_unheld_connections(self, workspace, self.connection_apps()).await {
            tracing::warn!(%workspace, %error, "the connections nobody held stay unheld after the person's connect");
        }
    }

    /// Hold every connection nobody holds in each workspace this device keeps whose owner is its
    /// person, as them, once for the workspace: the connections that ran before a person recorded
    /// holding them keep running as theirs without a reconnect. A workspace adopted once, on any
    /// device of the owner's, is never adopted again, so a connection whose holder lets it go, or
    /// leaves, stays stopped until somebody holds it. A workspace made after this start has its
    /// connections held by its person's connect of an account ([`Self::hold_unheld`]).
    pub async fn adopt_connections(&self) {
        let own = self.own_person();
        for workspace in self.ids().await {
            let workspace = workspace.to_string();
            let Some(policy) = self.policy_of(&workspace).await else {
                continue;
            };
            if policy.owner() != Some(own.as_str()) {
                continue;
            }
            let turn = adoption(&own);
            let claim = match takes_turn(self, &workspace, &turn).await {
                Ok(claim) => claim,
                Err(NotTaken::Done(_)) => continue,
                Err(why) => {
                    tracing::info!(%workspace, %why, "the workspace's connections wait for the next start to be adopted");
                    continue;
                }
            };
            match self.adopt_in(&workspace).await {
                Ok(held) => {
                    if !held.is_empty() {
                        tracing::info!(%workspace, ?held, "the workspace's owner holds the connections that ran before anyone held them");
                    }
                    let done = serde_json::json!({ "held": held });
                    if let Err(error) = keep_done(self, &workspace, &turn, done).await {
                        tracing::warn!(%workspace, %error, "the workspace's connections are adopted again at the next start");
                    }
                }
                Err(error) => {
                    tracing::warn!(%workspace, %error, "the workspace's connections wait for the next start to be adopted");
                }
            }
            claim.release().await;
        }
    }

    /// Hold the connections of `workspace` that have something connected and nobody holds, as
    /// this device's person, answering the apps held. Its accounts not read yet hold nothing.
    async fn adopt_in(&self, workspace: &str) -> Result<Vec<String>, String> {
        let apps = self.connected_apps(workspace).await?;
        hold_unheld_connections(self, workspace, apps)
            .await
            .map_err(|error| error.to_string())
    }

    /// Whether `workspace`'s connections were adopted, on any device of it.
    #[cfg(test)]
    pub(crate) async fn connections_adopted(&self, workspace: &str) -> bool {
        tilo_workspace_service::work::turn_done(self, workspace, &adoption(&self.own_person()))
            .await
            .is_some()
    }

    /// The connections of `workspace` that have something connected, each with whether a person
    /// holds it, as the accounts reading shows them: none while its accounts do not read here.
    pub(crate) async fn connection_views(&self, workspace: &str) -> Vec<ConnectionView> {
        let own = self.own_person();
        let mut views = Vec::new();
        for app in self.connected_apps(workspace).await.unwrap_or_default() {
            let holder = connection_delegate(self, workspace, &app).await;
            views.push(ConnectionView {
                held: holder.is_some(),
                mine: holder.as_deref() == Some(own.as_str()),
                app,
            });
        }
        views
    }

    /// Answer [`HOLD_CONNECTION`], or `None` for any other action: the person holds an app's
    /// connection, from Settings or from the app's own window. Only this device's person asks
    /// it, as themselves; their agent, another person, or an app naming another app's connection
    /// is refused.
    pub(crate) async fn hold_connection_invoke(
        &self,
        workspace_id: Option<collab_types::WorkspaceId>,
        caller: &Caller,
        request: &InvokeRequest,
    ) -> Option<Result<Value, ActionCallError>> {
        if request.target.address.action != HOLD_CONNECTION {
            return None;
        }
        Some(self.hold_asked(workspace_id, caller, request).await)
    }

    async fn hold_asked(
        &self,
        workspace_id: Option<collab_types::WorkspaceId>,
        caller: &Caller,
        request: &InvokeRequest,
    ) -> Result<Value, ActionCallError> {
        let workspace = workspace_id.ok_or(ActionCallError::UnknownAction)?;
        let AccountsAction::HoldConnection { app } = crate::person_settings::asked_of(request)?
        else {
            return Err(ActionCallError::UnknownAction);
        };
        let refused = |reason: &str| ActionCallError::Refused {
            reason: reason.to_owned(),
        };
        let acting = caller.acting();
        if !acting.is_person() || acting.is_agent() {
            return Err(refused("Only a person holds a connection, never an agent"));
        }
        if acting.person_id() != Some(self.own_person().as_str()) {
            return Err(refused(
                "A connection is held from a device of the person who holds it",
            ));
        }
        if let Some(asking) = acting.app().map(ToString::to_string)
            && asking != app
            && asking != tilo_app_id::apps::SETTINGS
        {
            return Err(refused("An app holds no other app's connection"));
        }
        if !self.connection_apps().contains(&app) {
            return Err(refused("That app keeps no connection here"));
        }
        let workspace = workspace.to_string();
        hold_connection(self, &workspace, &app, true)
            .await
            .map_err(|error| refused(&format!("The connection could not be held: {error}")))?;
        Ok(Value::Object(serde_json::Map::new()))
    }
}

#[cfg(test)]
#[path = "held_connections_tests.rs"]
mod held_connections_tests;
