//! What the action model itself reads of the workspace's vault, whose provider declares the
//! rest of its vocabulary (`tilo_action_services::vault`): the kind of resource that names one
//! of its items without its secret, the parameter that takes one, and the actions whose answer
//! is a secret.

/// The kind of resource a reference names one of the vault's items by (`vault.item:<id>`): what
/// a parameter that takes a secret by reference names as its resource kind.
pub const VAULT_ITEM_KIND: &str = "vault.item";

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
