//! Who holds the apps' long-lived connections in a workspace, as the person's own acts record it.
//!
//! A connection's program acts as the person whose live delegation names it
//! ([`tilo_workspace_service::work::connection_delegate`]), and runs nowhere while nobody holds
//! it. The person records that they hold one by their own act alone: holding it from Settings or
//! the app's window ([`HOLD_CONNECTION`]), connecting an account, and, once, the first start of
//! their services for a workspace whose connections ran before anyone recorded a holder
//! ([`crate::PersonServices::adopt_connections`]). An app never holds one for them.

use std::collections::BTreeSet;

use serde_json::Value;
use tilo_actions::remote::{ActionCallError, Caller, InvokeRequest};
use tilo_workspace_records::accounts::{AccountsAction, ConnectionView, HOLD_CONNECTION};
use tilo_workspace_service::work::{connection_delegate, hold_connection, hold_unheld_connections};
use tilo_workspace_service::workspaces::workspace_stores::Reach;

/// Whether `asked` connects an account, which its person's own ask makes them hold the
/// workspace's connections nobody holds ([`crate::PersonServices::hold_unheld`]).
pub(crate) const fn connects(asked: &AccountsAction) -> bool {
    matches!(
        asked,
        AccountsAction::AddMail { .. }
            | AccountsAction::AddCalendar { .. }
            | AccountsAction::Reconnect { .. }
            | AccountsAction::BeginSignIn { .. }
            | AccountsAction::SubmitSignInCode { .. }
    )
}

/// The file in a workspace's store whose presence says this device's services adopted its
/// connections once: a connection orphaned after that stays stopped until a person holds it.
const ADOPTED: &str = "connections-adopted";

impl crate::PersonServices {
    /// The apps whose long-lived connection the workspace keeps, as this device knows them: the
    /// ones installed here that keep one, and Mail, whose connection the accounts feed wherever
    /// it runs.
    fn connection_apps(&self) -> Vec<String> {
        let mut apps: BTreeSet<String> = self
            .host_connections()
            .map(|host| host.connections().into_iter().map(|(app, _)| app).collect())
            .unwrap_or_default();
        apps.insert(tilo_app_id::apps::MAIL.to_owned());
        apps.into_iter().collect()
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

    /// Hold every connection nobody holds in each workspace this device keeps, once, as its
    /// person, where they own it: the connections that ran before a person recorded holding them
    /// keep running as theirs without a reconnect. A workspace done once is never done again, so
    /// a connection whose holder lets it go, or leaves, stays stopped until somebody holds it.
    pub async fn adopt_connections(&self) {
        let own = self.own_person();
        for workspace in self.ids().await {
            let workspace = workspace.to_string();
            let marker = self.workspace_root(&workspace).join(ADOPTED);
            if marker.exists() {
                continue;
            }
            let Some(policy) = self.policy_of(&workspace).await else {
                continue;
            };
            if policy.owner() != Some(own.as_str()) {
                continue;
            }
            match hold_unheld_connections(self, &workspace, self.connection_apps()).await {
                Ok(held) => {
                    if !held.is_empty() {
                        tracing::info!(%workspace, ?held, "the workspace's owner holds the connections that ran before anyone held them");
                    }
                    let written = marker
                        .parent()
                        .map_or(Ok(()), std::fs::create_dir_all)
                        .and_then(|()| std::fs::write(&marker, b""));
                    if let Err(error) = written {
                        tracing::warn!(%workspace, %error, "the workspace's connections are adopted again at the next start");
                    }
                }
                Err(error) => {
                    tracing::warn!(%workspace, %error, "the workspace's connections wait for the next start to be adopted");
                }
            }
        }
    }

    /// The connections of `workspace`, each with whether a person holds it, as the accounts
    /// reading shows them.
    pub(crate) async fn connection_views(&self, workspace: &str) -> Vec<ConnectionView> {
        let own = self.own_person();
        let mut views = Vec::new();
        for app in self.connection_apps() {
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
