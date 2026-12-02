//! What the action model itself reads of the workspace's vault, whose provider declares the
//! rest of its vocabulary (`tilo_action_services::vault`): the provider its actions answer
//! under, the reference that names one of its items without its secret ([`ItemRef`]), the
//! actions an app's own process asks of it, and the kind of resource a reference is, the
//! parameter that takes one, and the actions whose answer is a secret.

use serde::{Deserialize, Serialize};

use crate::api::ActionAddress;
use crate::remote::RemoteActionTarget;

/// The provider the workspace's vault answers under.
pub const VAULT_PROVIDER: &str = "tilo.vault";
/// The resource the vault's own actions are of.
pub const VAULT_RESOURCE: &str = "vault";
/// The vault's action that hands one item's secret to a process of an app's own, addressed at
/// the item ([`ItemRef::target`]).
pub const VAULT_RELEASE: &str = "release";
/// The item an app's own process kept for a purpose.
pub const VAULT_FIND: &str = "find";
/// A secret an app's own process keeps for a purpose.
pub const VAULT_KEEP: &str = "keep";

/// The kind of resource a reference names one of the vault's items by (`vault.item:<id>`): what
/// a parameter that takes a secret by reference names as its resource kind.
pub const VAULT_ITEM_KIND: &str = "vault.item";

/// The target of the vault's action `action` of [`VAULT_RESOURCE`].
#[must_use]
pub fn vault_target(action: &str) -> RemoteActionTarget {
    RemoteActionTarget {
        provider: VAULT_PROVIDER.to_owned(),
        address: ActionAddress::new(VAULT_RESOURCE, action),
    }
}

/// A reference to one item of the workspace's vault: its address (`vault.item:<id>`), which
/// names it and is not its secret.
///
/// An agent may have one, pass it as an argument and keep it in a document. It opens nothing
/// by itself: the host resolves it only for whoever the workspace's vault lets reach the item,
/// and only at a place the item belongs to. The id is random, so a reference cannot be guessed
/// from another.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct ItemRef {
    id: String,
}

impl ItemRef {
    /// The reference to the entry of the workspace's vault `id` names, when `id` is an
    /// entry's id: 32 lowercase hexadecimal digits, or an older entry's, the same spelled as a
    /// UUID with its four hyphens.
    #[must_use]
    pub fn from_id(id: &str) -> Option<Self> {
        let hex = |part: &str| {
            part.bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        };
        let entry = match id.len() {
            32 => hex(id),
            36 => {
                let parts: Vec<&str> = id.split('-').collect();
                parts.iter().map(|part| part.len()).eq([8, 4, 4, 4, 12])
                    && parts.iter().all(|part| hex(part))
            }
            _ => false,
        };
        entry.then(|| Self { id: id.to_owned() })
    }

    /// The reference `address` spells, when it is one.
    #[must_use]
    pub fn parse(address: &str) -> Option<Self> {
        let id = address.strip_prefix(VAULT_ITEM_KIND)?.strip_prefix(':')?;
        Self::from_id(id)
    }

    /// The id of the item it names.
    #[must_use]
    pub fn id(&self) -> &str {
        &self.id
    }

    /// The vault's action `action` addressed at this item (`vault.item:<id>#<action>`), so a
    /// grant on it is a grant on this one item alone.
    #[must_use]
    pub fn target(&self, action: &str) -> RemoteActionTarget {
        RemoteActionTarget {
            provider: VAULT_PROVIDER.to_owned(),
            address: ActionAddress::new(self.to_string(), action),
        }
    }

    /// The item an action at `target` of the vault is addressed at, when it is one of `action`
    /// and addressed at an item.
    #[must_use]
    pub fn addressed(target: &RemoteActionTarget, action: &str) -> Option<Self> {
        (target.provider == VAULT_PROVIDER && target.address.action == action)
            .then(|| Self::parse(&target.address.resource))
            .flatten()
    }
}

impl std::fmt::Display for ItemRef {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{VAULT_ITEM_KIND}:{}", self.id)
    }
}

impl TryFrom<String> for ItemRef {
    type Error = &'static str;

    fn try_from(address: String) -> Result<Self, Self::Error> {
        Self::parse(&address).ok_or("a reference to a vault item reads vault.item:<id>")
    }
}

impl From<ItemRef> for String {
    fn from(reference: ItemRef) -> Self {
        reference.to_string()
    }
}

/// A parameter that takes a secret by reference: the address of an item of the workspace's
/// vault, never the secret's text.
///
/// It is a resource parameter of kind [`VAULT_ITEM_KIND`], so every surface that lists, checks
/// or records arguments carries it as it carries any record's address, and a draft shows it
/// withheld, as it shows a secret.
#[must_use]
pub fn item_param(name: &'static str, description: &'static str) -> crate::ActionParam {
    crate::ActionParam::required(name, crate::ParamType::Resource, description)
        .of_resource_kind(VAULT_ITEM_KIND)
}

/// The vault's actions whose answer is a secret ([`crate::SECRET_ANSWER_TAG`]): a secret shown
/// to its person, and the code of this moment.
pub const VAULT_SECRET_ANSWERS: [&str; 2] = ["reveal", "code"];

/// Whether `param` takes a secret by reference ([`item_param`]).
#[must_use]
pub fn takes_item(param: &crate::ActionParam) -> bool {
    param.ty == crate::ParamType::Resource && param.resource_kind() == Some(VAULT_ITEM_KIND)
}

#[cfg(test)]
mod tests {
    #![allow(
        clippy::unwrap_used,
        reason = "in a test these are the assertion, not a hazard"
    )]

    use super::*;

    const ID: &str = "0123456789abcdef0123456789abcdef";

    /// A reference is an item's address and nothing else reads as one.
    #[test]
    fn a_reference_is_an_items_address() {
        let reference = ItemRef::from_id(ID).unwrap();
        assert_eq!(reference.to_string(), format!("vault.item:{ID}"));
        assert_eq!(
            ItemRef::parse(&reference.to_string()),
            Some(reference.clone())
        );
        assert_eq!(reference.id(), ID);
        let json = serde_json::to_value(&reference).unwrap();
        assert_eq!(json, serde_json::json!(format!("vault.item:{ID}")));
        assert_eq!(serde_json::from_value::<ItemRef>(json).unwrap(), reference);
        let release = reference.target(VAULT_RELEASE);
        assert_eq!(release.address.resource, format!("vault.item:{ID}"));
        assert_eq!(ItemRef::addressed(&release, VAULT_RELEASE), Some(reference));
        assert_eq!(ItemRef::addressed(&release, "code"), None);

        for other in [
            String::new(),
            ID.to_owned(),
            format!("vault.item:{}", ID.to_uppercase()),
            format!("vault.item:{ID}0"),
            format!("vault.item:{}", ID.get(1..).unwrap()),
            format!("vault.items:{ID}"),
            format!("vault.item:{ID}/secret"),
            "vault.item:../../people".to_owned(),
        ] {
            assert_eq!(ItemRef::parse(&other), None, "{other}");
            assert!(
                serde_json::from_value::<ItemRef>(serde_json::json!(other)).is_err(),
                "{other}"
            );
        }
    }

    /// A parameter that takes a secret by reference is a resource parameter of the vault
    /// item's kind, and what binds as a reference there is an item's address, never typed
    /// text.
    #[test]
    fn a_parameter_takes_a_secret_by_reference() {
        let param = item_param("password", "The account's password, by reference");
        assert!(takes_item(&param));
        assert_eq!(param.ty, crate::ParamType::Resource);
        let typed = crate::ActionParam::required("password", crate::ParamType::Secret, "typed");
        assert!(!takes_item(&typed));
        let other = crate::ActionParam::required("folder", crate::ParamType::Resource, "a folder")
            .of_resource_kind("files.entry");
        assert!(!takes_item(&other));

        let params = [param];
        let named = serde_json::json!({"password": format!("{VAULT_ITEM_KIND}:{ID}")});
        let address = |args: crate::ActionArgs| match args.get("password") {
            Some(crate::ArgValue::Resource(address) | crate::ArgValue::Text(address)) => {
                Some(address.to_owned())
            }
            _ => None,
        };
        let bound = crate::ActionArgs::bind_json(&params, named.as_object().unwrap()).unwrap();
        assert_eq!(address(bound), Some(format!("{VAULT_ITEM_KIND}:{ID}")));
        let typed = serde_json::json!({"password": "hunter2"});
        let bound = crate::ActionArgs::bind_json(&params, typed.as_object().unwrap());
        // Text that is no address either does not bind or binds as no address.
        assert!(!bound.is_ok_and(|bound| {
            address(bound).is_some_and(|address| address.starts_with(VAULT_ITEM_KIND))
        }));
    }
}
