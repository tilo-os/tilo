//! The permission filter over published resources: what the device refuses the person is
//! withheld, the rest stays (what it has not answered yet, shown as not yet decided).

use super::CallbackBinding;

use super::ResourceSpec;

use super::SharedResource;

use super::same_offer;

pub fn filter_resource(binding: &CallbackBinding, resource: ResourceSpec) -> Option<ResourceSpec> {
    binding
        .permissions
        .borrow()
        .permitted_resource(&binding.app_id, resource)
}

/// [`filter_resource`] of a shared tree, for the permission context `token` names: a subtree whose
/// result under `token` is kept on it is not filtered again, and the result shares every subtree
/// filtering left unchanged.
pub fn filter_shared(
    binding: &CallbackBinding,
    token: u64,
    resource: &SharedResource,
) -> Option<SharedResource> {
    use tilo_ui_controls::published::Filtered;
    let filtered = resource.filtered(token).unwrap_or_else(|| {
        let filtered = filter_shared_node(binding, token, resource);
        resource.remember_filtered(token, filtered.clone());
        filtered
    });
    match filtered {
        Filtered::Same => Some(resource.clone()),
        Filtered::Pruned => None,
        Filtered::Kept(kept) => Some(kept),
    }
}

/// Let `next` take `last`'s filtering under `token` when every action of `last` was permitted and
/// `next` offers the same (a root head rebuilt as it was for a new publication): only its children are
/// filtered, each from what it kept, and nobody is asked about its actions again.
pub fn inherit_filtered(
    binding: &CallbackBinding,
    token: u64,
    last: &SharedResource,
    next: &SharedResource,
) {
    use tilo_ui_controls::published::Filtered;
    if next.filtered(token).is_some()
        || !matches!(last.filtered(token), Some(Filtered::Same))
        || !same_offer(last, next)
        || (next.head().actions.is_empty() && next.children().is_empty())
    {
        return;
    }
    if matches!(
        filter_shared_children(binding, token, next.children()),
        Filtered::Same
    ) {
        next.remember_filtered(token, Filtered::Same);
    }
}

fn filter_shared_node(
    binding: &CallbackBinding,
    token: u64,
    resource: &SharedResource,
) -> tilo_ui_controls::published::Filtered<SharedResource> {
    use tilo_ui_controls::published::Filtered;
    use tilo_ui_controls::published::SharedChildren;
    let _phase = tilo_actions::profiling::Phase::start("ui.filtered_resource");
    let head = resource.head();
    let permissions = binding.permissions.borrow();
    let every_action = head
        .actions
        .iter()
        .all(|action| permissions.shows_published(&binding.app_id, head, action));
    let children = filter_shared_children(binding, token, resource.children());
    if every_action
        && matches!(children, Filtered::Same)
        && (!head.actions.is_empty() || !resource.children().is_empty())
    {
        return Filtered::Same;
    }
    let children = match children {
        Filtered::Same => resource.children().clone(),
        Filtered::Kept(children) => children,
        Filtered::Pruned => SharedChildren::default(),
    };
    let mut head = head.clone();
    head.retain_actions(|action| {
        permissions.shows_published(&binding.app_id, resource.head(), action)
    });
    if head.actions.is_empty() && children.is_empty() {
        Filtered::Pruned
    } else {
        Filtered::Kept(SharedResource::new(head, children))
    }
}

fn filter_shared_children(
    binding: &CallbackBinding,
    token: u64,
    children: &tilo_ui_controls::published::SharedChildren,
) -> tilo_ui_controls::published::Filtered<tilo_ui_controls::published::SharedChildren> {
    use tilo_ui_controls::published::Filtered;
    use tilo_ui_controls::published::SharedChildren;
    if let Some(filtered) = children.filtered(token) {
        return filtered;
    }
    let mut kept: Option<Vec<SharedResource>> = None;
    for (index, child) in children.iter().enumerate() {
        let filtered = filter_shared(binding, token, child);
        let same = filtered
            .as_ref()
            .is_some_and(|filtered| filtered.ptr_eq(child));
        match (&mut kept, same) {
            (None, true) => {}
            (None, false) => {
                let mut list = children.iter().take(index).cloned().collect::<Vec<_>>();
                list.extend(filtered);
                kept = Some(list);
            }
            (Some(list), _) => list.extend(filtered),
        }
    }
    let filtered = match kept {
        None => Filtered::Same,
        Some(list) if list.is_empty() => Filtered::Pruned,
        Some(list) => Filtered::Kept(SharedChildren::new(list)),
    };
    children.remember_filtered(token, filtered.clone());
    filtered
}

/// Add to `allowed` the address of every available action in `resources` that `binding` permits: what
/// [`tilo_actions::api::survey`] lists as available in the trees [`filter_resource`] keeps, read in
/// place rather than through a filtered copy and a descriptor per action.
pub fn insert_available_permitted(
    binding: &CallbackBinding,
    resources: &[ResourceSpec],
    allowed: &mut std::collections::HashSet<tilo_actions::ActionAddress>,
) {
    let permissions = binding.permissions.borrow();
    insert_available(&permissions, &binding.app_id, resources, allowed);
}

fn insert_available(
    permissions: &tilo_ui_base::permissions::Verdicts,
    app: &str,
    resources: &[ResourceSpec],
    allowed: &mut std::collections::HashSet<tilo_actions::ActionAddress>,
) {
    for resource in resources {
        for action in &resource.actions {
            if action.contract.availability.is_available()
                && permissions.permits_published(app, resource, action)
            {
                allowed.insert(tilo_actions::ActionAddress::new(
                    resource.id.as_str(),
                    &action.id,
                ));
            }
        }
        insert_available(permissions, app, &resource.children, allowed);
    }
}
