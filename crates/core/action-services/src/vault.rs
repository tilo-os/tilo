//! The workspace's vault, whose provider declares its actions (`tilo_workspace_records::vault`):
//! the actions it serves beyond the ones an app's own process asks, and the steps they take in
//! the record the vault is kept in. Which of its actions take which step, and which answer a
//! secret, its declaration says (`tilo_workspace_records::vault`); the provider, the reference
//! that names one of its items without its secret ([`ItemRef`]), the actions an app's own
//! process asks of it, the kind a reference is the address of, and the parameter that takes one
//! are the action model's (`tilo_actions::remote`).

use tilo_actions::remote::{InvokeArgument, InvokeRequest, PATH_PROVIDER, person_initiative as pi};

/// The provider the workspace's vault answers under, the reference that names one of its items
/// without its secret ([`ItemRef`]), and the actions an app's own process asks of it are the
/// action model's (`tilo_actions::remote`), so a process that only asks the vault depends on no
/// crate above it.
pub use tilo_actions::remote::{
    ItemRef, VAULT_FIND, VAULT_KEEP, VAULT_PROVIDER, VAULT_RELEASE, VAULT_RESOURCE, vault_target,
};

// The vault's actions crates published apart from their provider call by name; the provider's
// registry test checks each against its declaration.
/// The items Passwords lists.
pub const VAULT_LIST: &str = "list";
/// A key derived for this device and an app's purpose.
pub const VAULT_DEVICE_KEY: &str = "device-key";
/// The logins a page's app kept for a site.
pub const VAULT_PAGE_LOGINS: &str = "page-logins";
/// A login a page's app keeps for a site.
pub const VAULT_KEEP_PAGE_LOGIN: &str = "keep-page-login";
/// A login a page's app forgets for a site.
pub const VAULT_FORGET_PAGE_LOGIN: &str = "forget-page-login";
/// A login written into a page, addressed at the item ([`ItemRef::target`]).
pub const VAULT_PAGE_FILL: &str = "page-fill";
/// The website sign-ins the person brought, handed to Browser's window.
pub const VAULT_WEBSITE_SIGN_INS: &str = "website-sign-ins";
/// The vault's action that lists the person's website accounts, for Browser's window alone.
pub const VAULT_WEBSITE_ACCOUNTS: &str = "website-accounts";
/// The vault's action that opens one of the person's website accounts, for Browser's window
/// alone.
pub const VAULT_WEBSITE_ACCOUNT: &str = "website-account";
/// The vault's action that removes one of the person's website accounts, for Browser's window
/// alone.
pub const VAULT_FORGET_WEBSITE_ACCOUNT: &str = "forget-website-account";

// The record kind the workspace keeps its vault in, in Passwords, where every action of the vault
// that writes takes its step, and the id its declaration binds to it.
pub use tilo_app_id::passwords::{VAULT_KIND, VAULT_RECORD};
/// The vault record's step that keeps an item, a new one or an edit of one.
pub const KEEP_SEALED: &str = "keep-sealed";
/// The vault record's step that forgets an item.
pub const REMOVE_SEALED: &str = "remove-sealed";
/// The vault record's step that writes down an item's uses.
pub const KEEP_USES: &str = "keep-uses";

/// Whether `request` answers a secret, so that whatever records it keeps neither its answer nor
/// its arguments: an action whose declaration carries
/// [`SECRET_ANSWER_TAG`](tilo_actions::SECRET_ANSWER_TAG), or a call of the action registry that names
/// one by address.
#[must_use]
pub fn answers_secret(request: &InvokeRequest) -> bool {
    let target = &request.target;
    let action = target.address.action.as_str();
    tilo_actions::remote::answers_a_secret(action)
        || (private_assessment(action)
            && (target.provider == pi::PROVIDER
                || (target.provider == PATH_PROVIDER && assessment_path(&target.address.resource))))
        || calls_answering_a_secret(request)
}

// A device recording a call by address may not host the provider. Protect
// the whole outer call even if the nested call is refused. An unrelated
// application's action also named "assess" retains its own contract.
fn private_assessment(action: &str) -> bool {
    matches!(
        action,
        pi::SNAPSHOT_OPTIONS | pi::SNAPSHOT_CONTEXT | pi::ASSESS
    )
}

fn assessment_path(path: &str) -> bool {
    tilo_actions::tree::Address::parse(path)
        .is_ok_and(|address| tilo_actions::tree::app_of(&address) == pi::PROVIDER)
}

/// The address a call of the action registry (`tilo.actions#call`) names, when `request` is one.
fn called_address(request: &InvokeRequest) -> Option<&str> {
    let target = &request.target;
    if target.address.action != "call" || target.provider != tilo_actions::remote::ACTIONS_PROVIDER
    {
        return None;
    }
    match &request.argument {
        InvokeArgument::Json(arguments) => {
            arguments.get("address").and_then(serde_json::Value::as_str)
        }
        InvokeArgument::None | InvokeArgument::Text(_) => None,
    }
}

/// Whether `request` is a call of the action registry (`tilo.actions#call`) that names, by its
/// address, an action whose answer is a secret.
#[must_use]
pub fn calls_answering_a_secret(request: &InvokeRequest) -> bool {
    let Some(address) = called_address(request) else {
        return false;
    };
    address
        .rsplit_once('#')
        .is_some_and(|(_, action)| tilo_actions::remote::answers_a_secret(action))
        || tilo_actions::tree::Address::parse(address).is_ok_and(|parsed| {
            parsed.action.as_deref().is_some_and(private_assessment)
                && tilo_actions::tree::app_of(&parsed) == pi::PROVIDER
        })
}

/// Whether `request` is a call of the action registry (`tilo.actions#call`) that names the
/// vault's `action` by its address (`tilo.vault/vault#<action>`, or the vault in a workspace's
/// tree): what Passwords' code makes of the vault, whose record follows the vault's own.
#[must_use]
pub fn calls_by_address(request: &InvokeRequest, action: &str) -> bool {
    called_address(request)
        .and_then(|address| address.strip_suffix(action))
        .and_then(|rest| rest.strip_suffix('#'))
        .is_some_and(|rest| rest.ends_with(tilo_actions::remote::WORKSPACE_VAULT))
}
