//! The cloud-storage accounts a device's mount reads, and the sign-ins it is handed.
//!
//! A mount runs outside any sandbox and keeps no vault: it holds a cloud account's files at
//! `~/Remote` and speaks to the provider over HTTPS. Everything it needs to sign in comes from
//! here, where the workspace's accounts and vault are: each mount is told the accounts it mounts
//! ([`workspace_accounts::CLOUD_ACCOUNTS`]), and hands back what one signs in with now
//! ([`workspace_accounts::CLOUD_CREDENTIAL`]): a password, a grant's current access token, or an
//! iCloud session's headers. A grant that was renewed is kept in the workspace's vault here, so
//! the mount never writes a sign-in down.
//!
//! These answers are the person's own: only a plain connection of theirs to their own
//! computer's daemon is answered, never an agent's, an app's or another device's. A credential's
//! answer is a secret ([`tilo_actions::SECRET_ANSWER_TAG`]): the receipt carries it, and nothing
//! is kept of it.

use accounts::vault_items::ItemKind;
use serde_json::Value;
use tilo_actions::remote::ActionCallError;
use tilo_workspace_records::accounts::{
    AccountsAction, CloudAccount, CloudAccounts, CloudCredential, CloudCredentialKind,
};
use zeroize::Zeroizing;

use super::answer;
use crate::PersonServices as Workspaces;
use crate::person_settings::kept_sign_ins::{self, Signing};

/// What a cloud mount's sign-in is written down as among its item's uses.
const SIGN_IN: &str = "tilo.accounts/sign-in";

/// Answer `asked`, one of `tilo.accounts`' cloud mount actions, with what `signing` names.
///
/// # Errors
/// The caller is not the person on their own connection, or the vault or the account refused.
pub(super) async fn invoke(
    workspaces: &Workspaces,
    signing: Signing<'_>,
    workspace: &str,
    acting: &tilo_member_types::Acting,
    asked: AccountsAction,
) -> Result<Value, ActionCallError> {
    match asked {
        AccountsAction::CloudAccounts => {
            let held = signing
                .vault
                .accounts()
                .await
                .map_err(ActionCallError::refused)?;
            let accounts: Vec<CloudAccount> = held
                .all()
                .iter()
                .filter(|account| {
                    account.enabled && account_credentials::is_cloud_type(account.type_id.as_str())
                })
                .filter_map(|account| {
                    let signed_in = held
                        .syncs_of(account.id.as_str())
                        .into_iter()
                        .any(|sync| sync.signed_in_ms.is_some());
                    Some(CloudAccount {
                        account: serde_json::to_value(account).ok()?,
                        signed_in,
                    })
                })
                .collect();
            answer(&Ok::<_, String>(CloudAccounts { accounts }))
        }
        AccountsAction::CloudCredential { account, rejected } => {
            let credential = credential(workspaces, signing, &account, rejected.unwrap_or(false))
                .await
                .map_err(ActionCallError::refused)?;
            Ok(
                serde_json::to_value(credential).map_err(|error| ActionCallError::Refused {
                    reason: error.to_string(),
                })?,
            )
        }
        AccountsAction::ReportSync {
            account,
            health,
            signed_in,
            message,
            kind,
            attached,
            checking,
            device,
        } => {
            report_sync(
                workspaces,
                (workspace, acting),
                (&account, &health, signed_in.unwrap_or(false)),
                &message.unwrap_or_default(),
                &kind.clone().unwrap_or_default(),
                attached.unwrap_or(true),
                checking.unwrap_or(false),
                device.as_deref(),
            )
            .await
            .map_err(ActionCallError::refused)?;
            Ok(Value::Null)
        }
        _ => Err(ActionCallError::UnknownAction),
    }
}

/// Report from `app`, which speaks to an account's server, as [`AccountsAction::ReportSync`]
/// carries it: the row written is the device the app runs on, and a report naming another
/// device is refused. The app's connection acts for the person who holds it, the holder of its
/// live delegation, so the change is theirs, made through the app: the app's grant admits the
/// report and nothing else. A device signs only for its own person, as it attests a held launch
/// only for them, so where someone else holds the connection, or nobody does, the report is
/// refused and nothing is written.
///
/// # Errors
/// The action is not a report, nobody holds the app's connection or another person does, the
/// account is not the workspace's, its health is no health, or the report names another device.
pub(super) async fn reported(
    workspaces: &Workspaces,
    workspace: &str,
    app: &tilo_member_types::AppId,
    asked: &AccountsAction,
) -> Result<Value, ActionCallError> {
    let AccountsAction::ReportSync {
        account,
        health,
        signed_in,
        message,
        kind,
        attached,
        checking,
        device,
    } = asked
    else {
        return Err(ActionCallError::Refused {
            reason: "An app that speaks to an account's server reports only how its sync \
                     goes"
                .to_owned(),
        });
    };
    let holder =
        tilo_workspace_service::work::connection_delegate(workspaces, workspace, app.as_str())
            .await
            .ok_or_else(|| ActionCallError::Refused {
                reason: tilo_workspace_service::work::NOBODY_HOLDS.to_owned(),
            })?;
    if holder != hex::encode(workspaces.device_person()) {
        return Err(ActionCallError::Refused {
            reason: "This connection is held by someone else: their own device reports its sync"
                .to_owned(),
        });
    }
    let acting = tilo_member_types::Acting::person(holder).in_app(app.clone());
    report_sync(
        workspaces,
        (workspace, &acting),
        (account, health, signed_in.unwrap_or(false)),
        &message.clone().unwrap_or_default(),
        &kind.clone().unwrap_or_default(),
        attached.unwrap_or(true),
        checking.unwrap_or(false),
        device.as_deref(),
    )
    .await
    .map_err(ActionCallError::refused)?;
    Ok(Value::Null)
}

/// What `account` signs in with now, from the sign-in the workspace's vault
/// keeps for it: a password as it is, an `OAuth` grant's access token renewed when it was due
/// (or when the mount refused the last one), or an iCloud session's headers. A renewed grant is
/// kept in the vault in its place, as a change to the account's own sign-in.
///
/// # Errors
/// The account is not the workspace's cloud account, or its sign-in is not here or not renewed.
async fn credential(
    workspaces: &Workspaces,
    signing: Signing<'_>,
    account: &str,
    rejected: bool,
) -> Result<CloudCredential, String> {
    let held = signing.vault.accounts().await?;
    let account = held
        .account(account)
        .filter(|account| account.enabled)
        .filter(|account| account_credentials::is_cloud_type(account.type_id.as_str()))
        .ok_or_else(|| "That account is not kept here".to_owned())?;
    let reference = kept_sign_ins::sign_in_of(&account.config)
        .ok_or_else(|| "That account's sign-in is not kept here".to_owned())?;
    let places = kept_sign_ins::places_of(&account)?;
    let released = signing
        .vault
        .use_sign_in(
            &reference,
            (ItemKind::Login, &places),
            signing.by,
            accounts::vault_items::UsedFor {
                using: SIGN_IN,
                what: &format!("{}'s files on this device", account.display_name),
                allowed: None,
            },
        )
        .await?;
    let password = account.type_id.as_str();
    if account_credentials::providers::password_type(password) {
        let username = account
            .config
            .get("username")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        return Ok(CloudCredential {
            kind: CloudCredentialKind::Basic,
            username,
            secret: released.secret.to_string(),
            headers: Vec::new(),
            expires_at_ms: None,
        });
    }
    let store = workspaces.cloud_credentials(signing.root);
    let secret = accounts::Secret {
        password: String::new(),
        token: Some(released.secret.to_string()),
    };
    let account = account.clone();
    let made =
        tokio::task::spawn_blocking(move || store.drive_credential(&account, &secret, rejected))
            .await
            .map_err(|_| "That account's sign-in was not read to the end".to_owned())?
            .map_err(|error| match error {
                account_credentials::CredentialError::NeedsAuthentication => {
                    "That account's sign-in needs renewing. Sign in again".to_owned()
                }
                account_credentials::CredentialError::Offline => {
                    "That account's provider could not be reached. Try again".to_owned()
                }
                other => format!("That account's sign-in could not be read: {other}"),
            })?;
    let credential = made.mount_credential();
    if let Some(renewed) = made.renewed {
        signing
            .vault
            .renew_sign_in(
                &reference,
                Zeroizing::new(renewed.token.unwrap_or_default()),
            )
            .await?;
    }
    let Some(credential) = credential else {
        return Err("That account's sign-in needs renewing. Sign in again".to_owned());
    };
    Ok(credential)
}

/// Report how the sync of `account` goes on this device, `message` summing it up, as every
/// member's Settings reads it.
///
/// # Errors
/// The account is not the workspace's, its health is no health, the report names another
/// device, or the record does not take the write on this device.
async fn report_sync(
    workspaces: &Workspaces,
    (workspace, acting): (&str, &tilo_member_types::Acting),
    (account, health, signed_in): (&str, &str, bool),
    message: &str,
    kind: &str,
    attached: bool,
    checking: bool,
    named: Option<&str>,
) -> Result<(), String> {
    let health = accounts::SyncHealth::from_word(health)
        .ok_or_else(|| format!("{health} is no account's sync health"))?;
    workspaces
        .report_account_sync(
            (workspace, acting, None),
            account,
            health,
            signed_in,
            (message, kind),
            (attached, checking),
            named,
        )
        .await
}
