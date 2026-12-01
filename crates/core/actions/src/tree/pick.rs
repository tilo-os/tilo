//! Which node a segment of an address names, and which action a name asks
//! for: by rank, the best one, or an error naming the several it could be.

#![allow(
    clippy::items_after_test_module,
    reason = "the tests sit beside the picking they test, and the helpers a walk reads after them \
              are no worse for it than any other order"
)]

use super::{CLOSE_MATCHES, DEEP_READS, Levels, NAMES_LISTED, Node, Resolved, close_matches};
use crate::{ActionDescriptor, OperationKind};

/// The names programs give the types of resources: what tells
/// whether a segment written the way a program types a type (`tasks.Task`)
/// names a resource of `resource_type`.
pub trait TypeNames: Send + Sync {
    /// Whether `name` is what a program calls `resource_type`.
    fn calls(&self, name: &str, resource_type: &str) -> bool;
}

/// Whether `segment`, a segment of a path, is written the way a program types a type
/// (`tasks.Task`): a package's alias, a dot, and a name that begins with a capital letter.
/// Nothing else is asked of the task's programs: a title, a key or a kind (`notes.notebook`)
/// is never a program form, so a path that reads one does not start a task's host.
pub fn is_program_form(segment: &str) -> bool {
    segment.rsplit_once('.').is_some_and(|(alias, name)| {
        !alias.is_empty() && name.starts_with(|c: char| c.is_ascii_uppercase())
    })
}

/// How well `name`, a segment of a path, names `node`: [`Node::answers_to`]'s rank, and a type
/// named the way a program types it (`tasks.Task`) is rank 2 too, as its resource type is: a listing
/// names a resource by that program form, so a name read off a row walks back to the resource.
pub fn rank(name: &str, node: &Node, types: Option<&dyn TypeNames>) -> Option<u8> {
    node.answers_to(name).or_else(|| {
        types
            .is_some_and(|types| types.calls(name, &node.resource_type))
            .then_some(2)
    })
}

/// Pick the node `name` means among `nodes`: the best-ranked one, when one
/// is. Several equally good is an error naming them.
pub fn pick<'a>(
    name: &str,
    nodes: &'a [Node],
    types: Option<&dyn TypeNames>,
) -> Result<Option<&'a Node>, String> {
    let ranked: Vec<(u8, &Node)> = nodes
        .iter()
        .filter_map(|node| Some((rank(name, node, types)?, node)))
        .collect();
    let Some(best) = ranked.iter().map(|(rank, _)| *rank).min() else {
        return Ok(None);
    };
    let mut found: Vec<&Node> = Vec::new();
    for (_, node) in ranked.iter().filter(|(rank, _)| *rank == best) {
        if !found.iter().any(|seen| seen.id == node.id) {
            found.push(node);
        }
    }
    // One that owns the rest (their keys name it) is the one meant: a note,
    // not the body published beside it under the same title.
    let owners: Vec<&&Node> = found
        .iter()
        .filter(|node| {
            found
                .iter()
                .all(|other| other.id == node.id || node.owns(other))
        })
        .collect();
    if let [owner] = owners.as_slice() {
        return Ok(Some(**owner));
    }
    match found.as_slice() {
        [one] => Ok(Some(one)),
        many => Err(format!(
            "{name} names {} resources: {}; name one by its key",
            many.len(),
            many.iter()
                .take(NAMES_LISTED)
                .map(|node| format!("{} ({})", node.label.trim(), node.key))
                .collect::<Vec<_>>()
                .join(", ")
        )),
    }
}

/// The action `name` means among `actions`: its id, its label, or the one id
/// that starts with it.
pub fn pick_action<'a>(
    name: &str,
    actions: &'a [ActionDescriptor],
    at: &str,
) -> Result<&'a ActionDescriptor, String> {
    let id = |action: &ActionDescriptor| action.address.action.clone();
    if let Some(found) = actions
        .iter()
        .find(|action| same_words(&id(action), name))
        .or_else(|| {
            actions
                .iter()
                .find(|action| same_words(&action.action_label, name))
        })
    {
        return Ok(found);
    }
    let lower = name.to_lowercase();
    let mut starts = actions
        .iter()
        .filter(|action| id(action).to_lowercase().starts_with(&lower));
    if let (Some(only), None) = (starts.next(), starts.next()) {
        return Ok(only);
    }
    let mut ids: Vec<String> = actions.iter().map(id).collect();
    ids.dedup();
    // What the caller may have meant, not everything there is: an app with
    // ninety actions is not told as one wall of names.
    let close = close_matches(name, &ids, CLOSE_MATCHES);
    // An empty list is what this caller is offered here, never the app's whole: what the app
    // offers deeper, or keeps for the person at its device, is not in it.
    Err(if close.is_empty() {
        format!("{at} has no action {name}")
    } else {
        format!(
            "{at} has no action {name}; close matches: {}",
            close.join(", ")
        )
    })
}

/// The one action among `published` whose id is `name`, with its path; `None` when none is or
/// several resources offer one.
pub fn only_by_id<'a>(
    name: &str,
    published: &'a [(String, ActionDescriptor)],
) -> Option<(&'a str, &'a ActionDescriptor)> {
    let mut by_id = published
        .iter()
        .filter(|(_, action)| action_rank(name, action) == Some(0));
    let (path, first) = by_id.next()?;
    by_id
        .all(|(_, other)| other.address == first.address)
        .then_some((path.as_str(), first))
}

/// Whether `a` and `b` are the same words, whatever their case and whichever of `-`, `_` or a
/// space joins them: a native verb is `new-page` and a tilolang action `new_note`, and an agent
/// asked for either writes both.
fn same_words(a: &str, b: &str) -> bool {
    let word = |c: char| {
        if matches!(c, '-' | ' ') {
            '_'
        } else {
            c.to_ascii_lowercase()
        }
    };
    a.len() == b.len() && a.chars().map(word).eq(b.chars().map(word))
}

/// How well `name` names `action`: its id, its label, the start of its id,
/// or not at all.
pub fn action_rank(name: &str, action: &ActionDescriptor) -> Option<u8> {
    if same_words(&action.address.action, name) {
        return Some(0);
    }
    if same_words(&action.action_label, name) {
        return Some(1);
    }
    action
        .address
        .action
        .to_lowercase()
        .starts_with(&name.to_lowercase())
        .then_some(2)
}

/// `picked`, the action `name` was found to mean at `path` and the service it runs at, unless
/// `name` is the word that starts an app (`starts`) and names the action by nothing but the
/// start of its id: `open` begins `open-link` and is neither its id nor its label, so it is not
/// that action.
pub fn named_beyond_its_start(
    starts: bool,
    name: &str,
    path: &str,
    picked: Result<(String, ActionDescriptor, String), String>,
) -> Result<(String, ActionDescriptor, String), String> {
    match picked {
        Ok((_, found, _)) if starts && action_rank(name, &found) == Some(2) => Err(format!(
            "{path} has no action {name}; its {} is another action",
            found.address.action
        )),
        picked => picked,
    }
}

/// The action that reads a resource, among those its directory level offers:
/// the one declared to read its document, else one named `read`, else a view
/// whose action starts with `read` (`read-settings` next to `read`).
pub fn reads_action(actions: &[ActionDescriptor]) -> Option<ActionDescriptor> {
    actions
        .iter()
        .find(|action| action.contract.reads_document())
        .or_else(|| {
            actions
                .iter()
                .find(|action| action.address.action == "read")
        })
        .or_else(|| {
            actions.iter().find(|action| {
                action.kind == OperationKind::View && action.address.action.starts_with("read")
            })
        })
        .cloned()
}

#[cfg(test)]
mod tests {
    use super::{Node, TypeNames, pick, same_words};

    #[test]
    fn an_action_is_named_by_its_words_whichever_joins_them() {
        assert!(same_words("new_note", "new-note"));
        assert!(same_words("New note", "new_note"));
        assert!(!same_words("new_note", "new_notes"));
    }

    fn page(id: &str, label: &str, parent: &str, ordinal: usize) -> Node {
        Node {
            id: format!("notes.page:{id}"),
            resource_type: "notes.page".into(),
            label: label.into(),
            key: format!("notes.page:{id}"),
            parent: parent.into(),
            ordinal,
            container: false,
            actions: Vec::new(),
        }
    }

    #[test]
    fn a_repeated_title_is_named_by_its_place_and_the_path_takes_it() {
        // Two pages titled alike are named by their places, and that name is a
        // path back to each: the first keeps the title, the second its place.
        let nodes = vec![
            page("aaaaaaaa", "TODO", "notes.pages", 1),
            page("bbbbbbbb", "TODO", "notes.pages", 2),
        ];
        assert_eq!(nodes[0].name(&nodes), "TODO");
        assert_eq!(nodes[1].name(&nodes), "TODO 2");
        let id = |name: &str| {
            pick(name, &nodes, None)
                .unwrap()
                .map(|found| found.id.clone())
        };
        assert_eq!(id("TODO"), Some("notes.page:aaaaaaaa".into()));
        assert_eq!(id("TODO 2"), Some("notes.page:bbbbbbbb".into()));
        assert_eq!(id("TODO 3"), None);
    }

    #[test]
    fn a_title_that_names_several_offers_the_keys_that_tell_them_apart() {
        // A title several resources share is refused with the key each one goes by:
        // the key is a name the next path can use.
        let nodes = vec![
            page("aaaaaaaa", "README", "notes.notebook", 1),
            page("bbbbbbbb", "README", "notes.notebook", 1),
        ];
        let error = pick("README", &nodes, None).unwrap_err();
        assert_eq!(
            error,
            "README names 2 resources: README (notes.page:aaaaaaaa), README (notes.page:bbbbbbbb); \
         name one by its key"
        );
    }

    #[test]
    fn a_type_written_as_a_program_types_it_names_its_resources() {
        struct Pages;
        impl TypeNames for Pages {
            fn calls(&self, name: &str, resource_type: &str) -> bool {
                resource_type == "notes.page" && name == "notes.Note"
            }
        }
        let nodes = vec![page("aaaaaaaa", "Todo", "notes.pages", 1)];
        assert!(pick("notes.Note", &nodes, None).unwrap().is_none());
        let found = pick("notes.Note", &nodes, Some(&Pages)).unwrap();
        assert_eq!(
            found.map(|node| node.id.as_str()),
            Some("notes.page:aaaaaaaa")
        );
    }
}

/// The actions published on `nodes`, each with the path below the app that names the
/// resource it is on, and on what each of the `held` containers holds.
pub fn published_on(
    nodes: &[Node],
    held: &[(Node, Vec<Node>)],
    levels: &Levels,
) -> Vec<(String, ActionDescriptor)> {
    let mut published = Vec::new();
    for node in nodes {
        let path = path_of(node, levels).unwrap_or_else(|| node.name(nodes));
        for action in &node.actions {
            published.push((path.clone(), action.clone()));
        }
        let Some((_, inside)) = held.iter().find(|(container, _)| container.id == node.id) else {
            continue;
        };
        for child in inside {
            let at = format!("{path}/{}", child.name(inside));
            for action in &child.actions {
                published.push((at.clone(), action.clone()));
            }
        }
    }
    published
}

/// The names below an app that reach `node`, in the levels this call read
/// (`Notebook/Todo`), or `None` when they do not reach it.
fn path_of(node: &Node, levels: &Levels) -> Option<String> {
    let mut names: Vec<String> = Vec::new();
    let mut current = node.clone();
    for _ in 0..DEEP_READS {
        let level = levels
            .values()
            .find(|level| level.children.iter().any(|seen| seen.id == current.id))?;
        names.push(current.name(&level.children));
        if current.parent.is_empty() {
            names.reverse();
            return Some(names.join("/"));
        }
        current = levels
            .values()
            .flat_map(|level| level.children.iter())
            .find(|seen| seen.id == current.parent)?
            .clone();
    }
    None
}

/// The action `name` means anywhere in what `resolved` names: the target's
/// own actions (`notes/Todo#rename`), else one the app publishes on a
/// resource of its own (`settings#add-email-account` is on `settings.root`).
/// `ranked` is what the app answered for `name`, each action with how well it
/// is named and the key of the resource it is published on. Several
/// resources carrying it equally well is refused naming them, each with the
/// path that names it: the app alone does not mean one of two.
pub fn pick_action_anywhere<'a>(
    name: &str,
    resolved: &'a Resolved,
    ranked: &[(u8, String, &'a ActionDescriptor)],
) -> Result<(Option<String>, &'a ActionDescriptor), String> {
    let error = match pick_action(name, &resolved.actions, &resolved.path) {
        Ok(action) => return Ok((None, action)),
        Err(error) => error,
    };
    // An action some way below what the path names is not that resource's:
    // a note's own action is the note's, not the notebook's. The app is the
    // one name that stands for what it publishes anywhere in its directory.
    if resolved.node.is_some() {
        return Err(error);
    }
    let Some(best) = ranked.iter().map(|(rank, ..)| *rank).min() else {
        return Err(error);
    };
    let mut found: Vec<(String, &'a ActionDescriptor)> = Vec::new();
    for (_, key, action) in ranked.iter().filter(|(rank, ..)| *rank == best) {
        if !found.iter().any(|(_, seen)| seen.address == action.address) {
            found.push((key.clone(), action));
        }
    }
    match found.as_slice() {
        [(key, only)] => Ok((Some(key.clone()), only)),
        // A person is told the few that may be meant, not every action of an
        // app that happens to share a word with the one asked for.
        many => Err(format!(
            "{name} names {} actions in {}: {}; name one with the resource it is on",
            many.len(),
            resolved.path,
            many.iter()
                .take(CLOSE_MATCHES)
                .map(|(key, action)| format!("{}/{}#{}", resolved.path, key, action.address.action))
                .chain(
                    (many.len() > CLOSE_MATCHES)
                        .then(|| format!("… +{}", many.len().saturating_sub(CLOSE_MATCHES)))
                )
                .collect::<Vec<_>>()
                .join(", ")
        )),
    }
}

/// `action`, unless the catalogue lists it to the agent as refused: its permissions deny it
/// ([`crate::Availability::not_allowed`]), said with where that is changed, or it only
/// changes what the person at the publishing device sees
/// ([`crate::Availability::shown_here`]), said naming it. Either is refused before the
/// workspace is asked anything.
pub fn not_allowed(action: crate::ActionDescriptor) -> Result<crate::ActionDescriptor, String> {
    match action.contract.availability.refusal() {
        Some((crate::Availability::PRIVATE_VIEW, refused)) => Err(format!(
            "{}: #{} {refused}; do what it leads to with the app's own actions",
            crate::Availability::PRIVATE_VIEW,
            action.address.action
        )),
        Some((_, refused)) => Err(format!("not_permitted: {refused}")),
        None => Ok(action),
    }
}
