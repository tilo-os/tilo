//! The resources a host publishes for actions another provider answers: a package a device's
//! provider offers (`use tilo.accounts as accounts`), or the actions a shell lists under fixed
//! addresses. The host answers none of them itself: each action says what it is (its contract
//! and parameters) for the dispatch to admit a call, and what it encodes names the provider's
//! own operation, which the host hands on rather than runs.

use crate::surface::FieldType;
use crate::{
    ActionContract, ActionKind, ActionParam, ActionSpec, EncodedAction, OperationKind, ParamType,
    ResourceSpec, ResultSpec,
};

use super::{CataloguePage, ProvidedResource};

/// The action `id` handed on to the provider that answers it as the operation `operation`, with
/// the contract `contract` says it keeps.
fn handed_on(
    id: String,
    label: String,
    description: String,
    kind: OperationKind,
    operation: String,
    params: Vec<ActionParam>,
    contract: impl FnOnce(&mut ActionContract),
) -> ActionSpec {
    let encoded = operation.clone();
    let mut action =
        ActionSpec::typed_operation(id, label, description, kind, operation, params, move |_| {
            EncodedAction {
                type_id: encoded.clone(),
                payload: Vec::new(),
            }
        });
    contract(&mut action.type_mut().contract);
    action
}

impl ProvidedResource {
    /// The resource at the address the provider answers at, with the actions its surface
    /// declares, each handed on as the provider's own operation. `title`, the package's name,
    /// names the resource where its surface carries no label of its own.
    #[must_use]
    pub fn resource(&self, title: &str) -> ResourceSpec {
        let surface = &self.surface;
        let label = if surface.label.is_empty() {
            title.to_owned()
        } else {
            surface.label.clone()
        };
        let mut spec = ResourceSpec::new(self.address.clone(), surface.kind.clone(), label);
        for verb in surface.verbs.iter().filter(|verb| !verb.is_platform()) {
            let id = verb.offered().to_owned();
            let operation = format!("{}/{}", surface.kind, id);
            let params = verb
                .params
                .iter()
                .map(|param| {
                    let mut held = ActionParam::optional_owned(
                        param.name.clone(),
                        param_type(&param.ty),
                        crate::field_type::label_of(&param.name),
                    );
                    held.required = param.required;
                    held.schema = (!param.schema.is_null())
                        .then(|| std::sync::Arc::new(param.schema.clone()));
                    held
                })
                .collect();
            let label = if verb.label.is_empty() {
                crate::field_type::label_of(&id)
            } else {
                verb.label.clone()
            };
            let kind = match verb.kind {
                ActionKind::Read => OperationKind::View,
                ActionKind::Undoable | ActionKind::Outside => OperationKind::Effect,
            };
            let action = handed_on(
                id,
                label,
                verb.description.clone().unwrap_or_default(),
                kind,
                operation,
                params,
                |contract| {
                    contract.kind = verb.kind;
                    if let Some(returns) = &verb.returns {
                        contract.result = ResultSpec::Json {
                            schema: returns.schema.clone(),
                        };
                    }
                },
            );
            spec = spec.with_action(action);
        }
        spec
    }
}

impl CataloguePage {
    /// The resources the page lists actions under, as the app `app`'s: where a call naming one
    /// of those addresses finds the provider that listed them. A document's edit is its
    /// record's, never at an address of its own, so it is not among them.
    #[must_use]
    pub fn handed_on(&self, app: &str) -> Vec<ResourceSpec> {
        let mut resources: Vec<ResourceSpec> = Vec::new();
        let actions = self.rows.iter().filter_map(|row| row.action.as_ref());
        for action in actions.filter(|action| action.kind != OperationKind::Document) {
            let spec = handed_on(
                action.address.action.clone(),
                action.action_label.clone(),
                String::new(),
                action.kind,
                format!("{app}.{}", action.address.action),
                action.params.clone(),
                |contract| *contract = action.contract.clone(),
            );
            let resource = &action.address.resource;
            if let Some(held) = resources
                .iter_mut()
                .find(|held| held.id.as_str() == resource)
            {
                held.actions.push(spec);
            } else {
                let mut held = ResourceSpec::new(
                    resource.clone(),
                    action.resource_kind.clone(),
                    action.resource_label.clone(),
                )
                .with_action(spec);
                held.app_id = Some(app.to_owned());
                resources.push(held);
            }
        }
        resources
    }
}

/// The wire type of a parameter whose surface gives its field type: the schema a provider
/// publishes carries only for values no field names, so the field type is what a call is read by.
fn param_type(ty: &FieldType) -> ParamType {
    match ty {
        FieldType::Text | FieldType::RichText | FieldType::Identifier | FieldType::Actor => {
            ParamType::Text
        }
        FieldType::Secret => ParamType::Secret,
        FieldType::Int => ParamType::Integer,
        FieldType::Float => ParamType::Number,
        FieldType::Bool => ParamType::Boolean,
        FieldType::Date | FieldType::Time => ParamType::DateTime,
        FieldType::Resource(_) => ParamType::Resource,
        FieldType::Option(inner) => param_type(inner),
        FieldType::List(_) | FieldType::Set(_) | FieldType::Collection(_) => ParamType::Array,
        FieldType::Any
        | FieldType::Named(_)
        | FieldType::Json
        | FieldType::Map(_)
        | FieldType::Union(_)
        | FieldType::Reactions
        | FieldType::Outbox(_)
        | FieldType::Duration => ParamType::Object,
    }
}
