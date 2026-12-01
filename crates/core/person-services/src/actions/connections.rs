//! Who a workspace's connections are answered to on this server, and what
//! of them an agent finds in its listing.
//!
//! The services a workspace connected are its own, reached as the
//! workspace's policy says ([`Store::CONNECTIONS`]): a member adds one,
//! removes one and reads them as their role lets them, an agent or a key as
//! its grants do. A command that changes something asks the agent's person
//! first unless a grant says otherwise. A caller the workspace does not have
//! is told what a caller asking for something that does not exist is told,
//! before the request is read.
//!
//! An agent whose turn this server carries out itself, with no device of its
//! person's on, is answered by an entry of its own ([`for_turn`]): there a
//! command that changes something asks its person, and a connection is
//! proposed to them.

use serde::Deserialize;
use serde_json::{Map, Value};
use tilo_actions::ActionKind;
use tilo_actions::remote::{
    ActionCallError as Refused, CatalogueRow, InvokeArgument, InvokeRequest,
};
use tilo_resource::{Effect as _, EffectDecl};

use crate::connections::{self, Calling, Reach};
use crate::person_caller::redacted_argument;
use tilo_workspace_records::connections::{self as person_connections, ConnectionsAction};
use tilo_workspace_service::workspaces::actions::{Asked, DeclaredRow as _, Publisher};
use tilo_workspace_service::workspaces::workspace_stores::Store;

mod for_turn;

/// A workspace's connections, as its server publishes them.
pub(super) const CONNECTIONS: Publisher = Publisher {
    provider: person_connections::PROVIDER,
    kind: person_connections::KIND,
};

/// Request payload for `begin-sign-in`, accepting optional pre-registered OAuth
/// client credentials and an optional `returnTo` (when empty and `public_origin`
/// is configured, a server-hosted RFC 9700 browser-bound OAuth flow is started).
#[derive(Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct BeginSignInRequest {
    pub connection: String,
    #[serde(default)]
    pub return_to: String,
    #[serde(default)]
    pub client_id: Option<String>,
    #[serde(default)]
    pub client_secret: Option<String>,
}

impl std::fmt::Debug for BeginSignInRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BeginSignInRequest")
            .field("connection", &self.connection)
            .field("return_to", &self.return_to)
            .field("client_id", &self.client_id)
            .field("has_client_secret", &self.client_secret.is_some())
            .finish()
    }
}

/// Whether an agent is offered the action `id` of the workspace's connections in its listing:
/// the reads an agent does, and a proposal its person answers. Adding, removing, signing in and
/// what a connection was used for are the person's own.
pub(super) fn offered_to_agents(id: &str) -> bool {
    matches!(
        id,
        person_connections::LIST
            | person_connections::LOOK
            | person_connections::REFRESH
            | person_connections::CALL
    )
}

/// What an agent is offered of the workspace's connections.
pub(super) fn agent_rows() -> Vec<CatalogueRow> {
    ConnectionsAction::declarations()
        .iter()
        .filter(|decl| offered_to_agents(decl.id))
        .map(|decl| decl.row(CONNECTIONS, person_connections::RESOURCE, "Connections"))
        .collect()
}

/// Whether this server answers the declared action `decl` for the person: every connection
/// action but a proposal, which only an agent's turn makes to its person.
fn answered(decl: &EffectDecl) -> bool {
    decl.id != person_connections::PROPOSE
}

/// The action `request` asks, its arguments read as the declaration names them.
fn asked_of(request: &InvokeRequest) -> Result<ConnectionsAction, Refused> {
    let arguments = match &request.argument {
        InvokeArgument::Json(arguments) => arguments.clone(),
        _ => Map::new(),
    };
    ConnectionsAction::decode(&request.target.address.action, &arguments).map_err(|error| {
        match error {
            tilo_resource::EffectDecodeError::Unknown(_) => Refused::UnknownAction,
            tilo_resource::EffectDecodeError::Argument { name, .. } => {
                Refused::invalid_request(format!("The `{name}` argument is not readable"))
            }
            other => Refused::invalid_request(other.to_string()),
        }
    })
}

/// The call the declaration's `arguments` make of `command` of `connection`, or the refusal of
/// arguments that are no object.
fn call_made(
    connection: String,
    command: String,
    arguments: Option<Value>,
) -> Result<person_connections::Call, Refused> {
    let arguments = match arguments {
        None => Map::new(),
        Some(Value::Object(arguments)) => arguments,
        Some(_) => {
            return Err(Refused::invalid_request(
                "The `arguments` argument is not readable",
            ));
        }
    };
    Ok(person_connections::Call {
        connection,
        command,
        arguments,
    })
}

/// What the caller reads of an outcome, or the reason it was refused.
fn said<T: serde::Serialize>(outcome: Result<T, String>) -> Result<Value, Refused> {
    let refused = |reason: String| Refused::Refused { reason };
    serde_json::to_value(outcome.map_err(refused)?).map_err(|error| refused(error.to_string()))
}

impl crate::PersonServices {
    /// Whether `caller` is an agent the workspace's policy lets read its
    /// connections: whom they are listed for.
    pub(super) async fn connects_as_agent(&self, asked: Asked<'_>) -> bool {
        asked.1.acting().is_agent()
            && self
                .reaching(
                    asked,
                    Store::CONNECTIONS,
                    person_connections::LIST,
                    ActionKind::Read,
                )
                .await
                .is_ok()
    }

    /// What this server calls for its workspaces' connections: addresses on the
    /// internet, and its own network too where its operator lets it call
    /// the addresses people name. Read anew for every request.
    pub(crate) fn connections_reach(&self) -> Reach {
        Reach::of(self.inner.models.private_addresses())
    }

    /// Answer what no other provider of the server's own answered: a request
    /// for a workspace's connections ([`person_connections::PROVIDER`]).
    /// Anything else is unknown.
    #[allow(
        clippy::too_many_lines,
        reason = "dispatches all connections action variants in one match"
    )]
    pub(super) async fn connections_invoke(
        workspaces: &Self,
        (workspace_id, caller, certificate): Asked<'_>,
        request: &InvokeRequest,
    ) -> Result<Value, Refused> {
        let target = &request.target;
        if target.provider != person_connections::PROVIDER
            || target.address.resource != person_connections::RESOURCE
        {
            return Err(Refused::UnknownAction);
        }
        let action = target.address.action.as_str();
        let action_kind = if action == person_connections::SET_TOKEN {
            ActionKind::Undoable
        } else {
            let Some(decl) = ConnectionsAction::declaration(action).filter(answered) else {
                return Err(Refused::UnknownAction);
            };
            decl.action_kind
        };
        let allowed = workspaces
            .reaching_allowed(
                (workspace_id, caller, certificate),
                Store::CONNECTIONS,
                action,
                action_kind,
                request,
            )
            .await?;
        let by = allowed.by();
        let calling = if allowed.agent.is_none() {
            Calling::Person
        } else {
            Calling::Agent(&by)
        };
        let workspace = allowed.workspace.to_string();
        let root = workspaces.workspace_root(&workspace);
        let vault = workspaces
            .vault_for(&workspace, &allowed.acting)
            .serving(request);
        let reach = workspaces.connections_reach();
        let paces = &workspaces.inner.connection_paces;
        let sign_ins = &workspaces.inner.sign_in_begun;

        if action == person_connections::SET_TOKEN {
            let set: person_connections::SetToken = redacted_argument(
                request,
                "setting a token names its connection and the access token",
            )?;
            let out =
                connections::set_token((&root, vault), &reach, paces, &set.connection, &set.token)
                    .await;
            if out.is_ok() {
                workspaces.person_settings_changed();
            }
            return said(out);
        }

        if action == person_connections::BEGIN_SIGN_IN {
            let begin: BeginSignInRequest = redacted_argument(
                request,
                "a sign-in to begin names its connection and where the browser comes back to",
            )?;
            let supplied = connections::sign_in::SuppliedClient::new(
                begin.client_id.as_deref(),
                begin.client_secret.as_deref(),
            );
            let person = certificate.map_or([0_u8; 32], |cert| cert.user_public_key);
            let step = if begin.return_to.trim().is_empty()
                && let Some(origin) = workspaces.public_origin()
            {
                connections::begin_hosted_sign_in_with_client(
                    connections::sign_in::HostedTarget {
                        person,
                        workspace: &workspace,
                        root: &root,
                        id: &begin.connection,
                    },
                    vault,
                    &reach,
                    (paces, sign_ins),
                    (&origin, supplied),
                )
                .await
            } else {
                connections::begin_sign_in_with_client(
                    (&root, vault),
                    &reach,
                    (paces, sign_ins),
                    (&begin.connection, &begin.return_to),
                    supplied,
                )
                .await
            };
            return said(step);
        }

        let asked = asked_of(request)?;
        match asked {
            ConnectionsAction::List => said(connections::list(&root)),
            ConnectionsAction::Look { address } => {
                said(connections::look_with_pace(&root, &reach, paces, &address).await)
            }
            ConnectionsAction::Add { address } => {
                said(connections::add_with_pace(&root, &reach, paces, &address).await)
            }
            ConnectionsAction::Remove { connection } => {
                said(connections::remove((&root, vault), &connection).await)
            }
            ConnectionsAction::Uses { connection } => said(connections::uses(&root, &connection)),
            ConnectionsAction::FinishSignIn { sign_in } => said(
                connections::finish_sign_in_with_store(
                    (&root, vault),
                    &reach,
                    (paces, sign_ins),
                    &sign_in.connection,
                    &sign_in.returned,
                )
                .await,
            ),
            ConnectionsAction::Call {
                connection,
                command,
                call_arguments,
            } => {
                let call = call_made(connection, command, call_arguments)?;
                said(
                    connections::call_with_pace((&root, vault), &reach, paces, calling, call).await,
                )
            }
            ConnectionsAction::Refresh { connection } => said(
                connections::refresh_with_pace((&root, vault), &reach, paces, &connection, calling)
                    .await,
            ),
            // BeginSignIn is handled above; a proposal is an agent's turn's, answered by [`for_turn`].
            ConnectionsAction::BeginSignIn { .. } | ConnectionsAction::Propose { .. } => {
                Err(Refused::UnknownAction)
            }
        }
    }

    /// Atomically consume a single-use hosted OAuth start ticket, returning
    /// `(authorize_url, browser_nonce)` for setting the browser-binding cookie.
    #[must_use]
    pub fn consume_oauth_start_ticket(&self, raw_ticket: &str) -> Option<(String, String)> {
        connections::consume_hosted_start_ticket(&self.inner.sign_in_begun, raw_ticket)
    }

    /// Complete a server-hosted, browser-bound OAuth redirect callback.
    ///
    /// # Errors
    /// Returns an error if the state or browser-binding cookie is invalid,
    /// expired, mismatched, or if the issuer rejected the token exchange.
    pub async fn complete_hosted_oauth(
        &self,
        state: &str,
        cookie_nonce: Option<&str>,
        code: Option<&str>,
        iss: Option<&str>,
        error: Option<&str>,
    ) -> Result<crate::HostedOAuthOutcome, String> {
        let reach = self.connections_reach();
        let outcome = connections::complete_hosted_sign_in(
            self,
            &reach,
            (&self.inner.connection_paces, &self.inner.sign_in_begun),
            connections::sign_in::HostedCallback {
                state,
                cookie_nonce,
                code,
                iss,
                error,
            },
        )
        .await?;
        tracing::info!(
            person = %hex::encode(outcome.person),
            connection_id = %outcome.connection_id,
            cancelled = outcome.cancelled,
            "hosted OAuth sign-in callback settled"
        );
        if outcome.cancelled {
            return Ok(crate::HostedOAuthOutcome::Cancelled);
        }
        self.person_settings_changed();
        Ok(crate::HostedOAuthOutcome::SignedIn)
    }

    /// Render the MCP OAuth Client ID Metadata Document JSON for an HTTPS `public_origin`.
    ///
    /// # Errors
    /// Returns an error if `public_origin` is not a valid `https://` origin.
    pub fn oauth_client_metadata_json(public_origin: &str) -> Result<String, String> {
        connections::sign_in::oauth_client_metadata_json(public_origin)
    }

    /// Directly verify and seal a static bearer token for `connection` in `workspace`.
    ///
    /// # Errors
    /// Returns an error if the token is invalid, refused by the service, or cannot be vaulted.
    pub async fn set_connection_token(
        &self,
        workspace: &str,
        connection: &str,
        token: &str,
    ) -> Result<person_connections::Connection, String> {
        let root = self.workspace_root(workspace);
        let vault = self.vault_at(workspace);
        let reach = self.connections_reach();
        let out = connections::set_token(
            (&root, vault),
            &reach,
            &self.inner.connection_paces,
            connection,
            token,
        )
        .await?;
        self.person_settings_changed();
        Ok(out)
    }

    #[cfg(any(test, feature = "test-support"))]
    pub async fn begin_hosted_oauth_for_test(
        &self,
        person: [u8; 32],
        workspace: &str,
        service_address: &str,
        client_id: Option<&str>,
    ) -> Result<person_connections::SignInStep, String> {
        let origin = self
            .public_origin()
            .ok_or_else(|| "public_origin is not set".to_owned())?;
        let root = self.workspace_root(workspace);
        let vault = self.vault_at(workspace);
        let reach = self.connections_reach();
        let added = connections::add_with_pace(
            &root,
            &reach,
            &self.inner.connection_paces,
            service_address,
        )
        .await?;
        connections::begin_hosted_sign_in_with_client(
            connections::sign_in::HostedTarget {
                person,
                workspace,
                root: &root,
                id: &added.id,
            },
            vault,
            &reach,
            (&self.inner.connection_paces, &self.inner.sign_in_begun),
            (
                &origin,
                connections::sign_in::SuppliedClient::new(client_id, None),
            ),
        )
        .await
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn list_connections_for_test(
        &self,
        workspace: &str,
    ) -> Result<person_connections::Connections, String> {
        connections::list(&self.workspace_root(workspace))
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::BeginSignInRequest;

    #[test]
    fn begin_sign_in_request_accepts_optional_client_id_and_return_to() {
        let cb = "http://127.0.0.1:49152/signed-in";
        for (input, ret, cid) in [
            (json!({"connection": "c1"}), "", None),
            (json!({"connection": "c1", "returnTo": ""}), "", None),
            (json!({"connection": "c1", "returnTo": cb}), cb, None),
            (
                json!({"connection": "c1", "returnTo": cb, "clientId": "slack-1", "clientSecret": "sec-xyz"}),
                cb,
                Some("slack-1"),
            ),
        ] {
            let parsed: BeginSignInRequest = serde_json::from_value(input).unwrap();
            assert_eq!(
                (
                    parsed.connection.as_str(),
                    parsed.return_to.as_str(),
                    parsed.client_id.as_deref(),
                ),
                ("c1", ret, cid)
            );
            assert!(!format!("{parsed:?}").contains("sec-xyz"));
        }
        assert!(
            serde_json::from_value::<BeginSignInRequest>(
                json!({"connection": "c1", "unexpected": true})
            )
            .is_err()
        );
    }
}
