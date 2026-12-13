use tilo_actions::{ActionInput, ActionSpec, ResourceSpec};

use super::{
    AccessState, PromptedMap, Role, SemanticAction, SemanticActionKind, SemanticId, SemanticNode,
};

pub(super) fn resource_actions(
    id: &SemanticId,
    resource: &ResourceSpec,
    prompted: &mut PromptedMap,
) -> Vec<SemanticAction> {
    resource
        .actions
        .iter()
        .map(|spec| resource_action(id, resource.id.as_str(), spec, prompted))
        .collect()
}

pub(super) fn resource_semantic_node(
    id: SemanticId,
    resource: &ResourceSpec,
    actions: Vec<SemanticAction>,
    children: Vec<SemanticId>,
    durable_identity: bool,
) -> SemanticNode {
    SemanticNode {
        id,
        durable_identity,
        role: Role::Group,
        name: Some(resource.label.clone()),
        title: None,
        value: None,
        description: None,
        state: AccessState::default(),
        bounds: None,
        actions,
        children,
        widget_taffy_id: None,
        semantic_target: None,
        place: super::SetPlace::default(),
        item: None,
    }
}

fn resource_action(
    node_id: &SemanticId,
    resource: &str,
    spec: &ActionSpec,
    prompted: &mut PromptedMap,
) -> SemanticAction {
    let kind = match spec.input() {
        ActionInput::Immediate(Some(enc)) => SemanticActionKind::App(enc.as_ref().clone()),
        ActionInput::Immediate(None) | ActionInput::Deferred { .. } => {
            SemanticActionKind::AppDeferred {
                address: tilo_actions::ActionAddress::new(resource, &spec.id),
            }
        }
        ActionInput::Prompted {
            prompt,
            placeholder,
            collects,
        } => {
            prompted.insert((node_id.clone(), spec.id.clone()), spec.clone());
            SemanticActionKind::AppPrompted {
                prompt: prompt.to_owned(),
                placeholder: placeholder.to_owned(),
                collects,
            }
        }
    };
    SemanticAction {
        name: spec.id.clone(),
        label: spec.label.clone(),
        kind,
    }
}
