//! Naming a row a search found by the path a listing writes for it: the app's directory read
//! from the result up to its root, each name taken as [`Walk::ls`] writes it, and the ids an
//! app name means. Every way in that answers a search result names it here, so a result and a
//! listing write one path.

use std::collections::HashMap;

use serde_json::Value;

use super::{
    DEEP_READS, InstalledApp, Levels, Node, Walk, app_meant, app_names, bound_key, list_names,
    listed_as,
};
use crate::remote::ActionProvider;

/// A row a search found, as a walk names it: its published id, its kind, its label and the app
/// that publishes it.
#[derive(Clone, Debug)]
pub struct Searched {
    pub resource: String,
    pub kind: String,
    pub label: String,
    pub app: Option<String>,
}

/// The levels one find has read of each app's directory, by the provider that publishes them:
/// a search answers many rows of one conversation, and the steps from each of them up to its
/// app are the same steps, so each level is read once.
#[derive(Default)]
pub struct FoundPaths(HashMap<String, Levels>);

/// A path written as what a person types to name a resource (an issue's
/// `#12`), split into that name and what follows it: `None` for a path that
/// begins with anything else. The name goes up to the next unescaped `#`, which
/// starts an action as it does after any other address.
pub fn split_reference(path: &str) -> Option<(&str, &str)> {
    let text = path.trim();
    let rest = text.strip_prefix('#')?;
    let end = rest
        .char_indices()
        .find(|(at, character)| {
            *character == '#'
                && (*at == 0 || rest.as_bytes().get(at.saturating_sub(1)) != Some(&b'\\'))
        })
        .map_or(text.len(), |(at, _)| at.saturating_add(1));
    let (reference, after) = text.split_at(end);
    (!reference.trim_matches('#').trim().is_empty()).then_some((reference.trim(), after))
}

impl<P: ActionProvider + Sync + Clone + Send + 'static> Walk<P> {
    /// The path and kind of `resource` in the directories of the apps that
    /// publish one: the app `hint` names first, then every other running
    /// app and the host's services, oldest instance first. A workspace's
    /// records are published under the provider that keeps them, whose name
    /// is not the app the person knows, so a resource is found where it is,
    /// never where its id suggests. Each directory is read once per call.
    pub async fn locate(
        &self,
        hint: Option<&str>,
        found: &Searched,
        running: &[(String, Value)],
        reads: &mut FoundPaths,
    ) -> Option<(String, String)> {
        // Only the apps a listing shows, by the name it shows them by, the search's app first.
        let short = |id: &str| app_names(&[id.to_owned()]).join("");
        let mut candidates: Vec<&(String, Value)> = running.iter().rev().collect();
        if let Some(app) = hint {
            let wanted = short(app);
            candidates.sort_by_key(|(_, entry)| {
                entry["app_id"]
                    .as_str()
                    .is_none_or(|id| short(id) != wanted)
            });
        }
        let mut providers: Vec<(String, String)> = Vec::new();
        for (provider, app) in candidates {
            if let Some(app_id) = app["app_id"].as_str()
                && !providers.iter().any(|(_, seen)| seen == provider)
            {
                providers.push((short(app_id), provider.clone()));
            }
        }
        for (name, provider) in providers {
            let Some((path, kind)) = self.ls_path(&provider, found, reads).await else {
                continue;
            };
            return Some((format!("{name}/{path}"), kind));
        }
        // A resource a tilolang app publishes (`tl:<app>:<path>`) is named by its app's name and
        // the path its app gave it: the host that keeps the record publishes its search entries
        // where no listing of this workspace holds its rows (a server runs the app for the people
        // who call it), and the entry the search found is what names it.
        if let (Some(app), Some(rest)) = (&found.app, found.resource.strip_prefix("tl:"))
            && let Some(path) = rest
                .strip_prefix(app.as_str())
                .and_then(|rest| rest.strip_prefix(':'))
        {
            return Some((format!("{}/{path}", short(app)), found.kind.clone()));
        }
        None
    }

    /// Whether `node` is the resource `found` names: the same id, or the
    /// same label and kind (a host mints a fresh id at every publication, so
    /// the search's id may name no node the directory answers now).
    fn same_resource(node: &Node, found: &Searched) -> bool {
        // A bound id's key decides alone: a note's body is titled what the note is.
        if let Some(key) = bound_key(&found.resource) {
            return key == node.key;
        }
        // A published tilolang id is stable. A same-title neighbour is never a substitute.
        if found.resource.starts_with("tl:") {
            return node.id == found.resource || node.key == found.resource;
        }
        node.id == found.resource
            || (node.label.trim().eq_ignore_ascii_case(found.label.trim())
                && (node.resource_type == found.kind || !found.kind.contains('.')))
    }

    /// The path a listing takes from the app's root down to the resource
    /// `found` names, and what it is. It is built upward: each row names its
    /// parent, so the chain from the hit to the app is followed a level at a
    /// time, and each name is the one `ls` writes at that level.
    pub async fn ls_path(
        &self,
        provider: &str,
        found: &Searched,
        reads: &mut FoundPaths,
    ) -> Option<(String, String)> {
        let levels = reads.0.entry(provider.to_owned()).or_default();
        let top = self.level(provider, "", levels).await.ok()?;
        let mut here = self.found_row(provider, found, &top, levels).await?;
        let kind = here.resource_type.clone();
        // An item found by its id can be the sole row in a partial directory.
        // Its ordinal there says nothing about which sibling owns its title.
        // Keep the exact published key as one segment, as a keyed read does.
        if found.resource.starts_with("tl:")
            && found.resource.contains('/')
            && here.id == found.resource
        {
            return Some((super::path_name(&here.id), kind));
        }
        let mut names: Vec<String> = Vec::new();
        for _ in 0..DEEP_READS {
            // A row the app publishes at its own top level is named there,
            // however deep its resource also nests it: the shortest address is
            // the one the app's own listing writes.
            if top.children.iter().any(|node| node.id == here.id) {
                break;
            }
            let Some(owner) = self.owner_of(provider, &here, levels).await else {
                break;
            };
            // Named among the level that lists it, with its parent: a field labelled with its
            // record's title is told apart from the record, and falls back to its own key's
            // name (`body`).
            let listed = if here.parent.is_empty() {
                owner.id.clone()
            } else {
                here.parent.clone()
            };
            let answer = self
                .named_kept(provider, &listed, &here.label, levels)
                .await;
            let mut siblings = if answer.children.iter().any(|node| node.id == here.id) {
                answer.children
            } else {
                self.level(provider, &listed, levels).await.ok()?.children
            };
            siblings.push(owner.clone());
            names.push(here.found_name(&siblings));
            here = owner;
        }
        names.push(here.found_name(&top.children));
        names.reverse();
        Some((names.join("/"), kind))
    }

    /// The row `found` names in `provider`'s directory, looked for down it by the names the
    /// search gave it ([`super::Tree::deep_by`]), the row its id extends or its key names first;
    /// the app's top level is asked too where one read does not take it whole (a workspace's
    /// records). One whose id is the search's wins over one that only shares its title and kind.
    async fn found_row(
        &self,
        provider: &str,
        found: &Searched,
        top: &super::Level,
        levels: &mut Levels,
    ) -> Option<Node> {
        let key = bound_key(&found.resource);
        let tail = key
            .is_none()
            .then(|| found.resource.rsplit(['/', ':']).next());
        let names: Vec<&str> = tail
            .flatten()
            .into_iter()
            .chain([found.label.as_str()])
            .collect();
        for name in names.iter().filter(|_| top.unread()) {
            self.named_kept(provider, "", name, levels).await;
        }
        let matching = |levels: &Levels| {
            let rows = || levels.values().flat_map(|level| level.children.iter());
            Ok(rows()
                .find(|node| node.id == found.resource)
                .or_else(|| rows().find(|node| Self::same_resource(node, found)))
                .cloned())
        };
        let first = |node: &Node| {
            let leads = found
                .resource
                .strip_prefix(node.id.as_str())
                .is_some_and(|rest| rest.starts_with('/'))
                || key
                    .as_ref()
                    .is_some_and(|key| node.token().len() >= 8 && key.contains(node.token()));
            if leads {
                Some(0)
            } else if node.container && node.label.trim().eq_ignore_ascii_case(found.label.trim()) {
                Some(1)
            } else {
                node.container.then_some(2)
            }
        };
        self.deep_by(provider, levels, &names, matching, first)
            .await
            .ok()
            .flatten()
    }

    /// The parent row of `here`: the one its parent names, by its id or by the key that id
    /// carries (a container is published under one id at the app's root and names another
    /// beneath it), or, for a field published with no parent (a note's body), the container
    /// whose key names it most closely.
    async fn owner_of(&self, provider: &str, here: &Node, levels: &mut Levels) -> Option<Node> {
        let parent = here.parent.as_str();
        let key = bound_key(parent);
        let is_parent = |node: &&Node| {
            if parent.is_empty() {
                node.container && node.owns(here)
            } else {
                node.id == parent
                    || (node.container
                        && (node.key == parent || key.as_ref().is_some_and(|key| node.key == *key)))
            }
        };
        let owner = |levels: &Levels| {
            Ok(levels
                .values()
                .flat_map(|level| level.children.iter())
                .filter(is_parent)
                .max_by_key(|node| node.token().len())
                .cloned())
        };
        self.deep_by(provider, levels, &[], owner, |node| {
            node.container.then_some(0)
        })
        .await
        .ok()
        .flatten()
    }
}

/// The ids of the apps `name` names among those `running` and `installed`, by whole id or
/// listed name, any case. Naming none is an error that lists the apps, so a search narrowed to
/// a missing app does not answer that nothing matches. `unread` is why the installed apps could
/// not be read: the error then says the app may be installed, not that there is none.
pub fn apps_named(
    name: &str,
    running: &[String],
    installed: &[InstalledApp],
    unread: Option<&str>,
) -> Result<Vec<String>, String> {
    let known = running
        .iter()
        .chain(installed.iter().map(|app| &app.app_id));
    let mut meant: Vec<String> = Vec::new();
    let mut all: Vec<String> = Vec::new();
    for app_id in known {
        all.push(app_id.clone());
        let short = app_names(std::slice::from_ref(app_id)).join("");
        if (app_id.eq_ignore_ascii_case(name) || short.eq_ignore_ascii_case(name))
            && !meant.contains(app_id)
        {
            meant.push(app_id.clone());
        }
    }
    if meant.is_empty() {
        meant.extend(listed_as(installed, name).map(|app| app.app_id.clone()));
    }
    if meant.is_empty() {
        // No app is called exactly that: the name as a model writes one, among the same apps.
        let named: Vec<(&str, &str)> = installed
            .iter()
            .map(|app| (app.app_id.as_str(), app.label.as_str()))
            .chain(running.iter().map(|app_id| (app_id.as_str(), "")))
            .collect();
        meant.extend(app_meant(name, &named)?);
    }
    if !meant.is_empty() {
        return Ok(meant);
    }
    if let Some(reason) = unread {
        return Err(format!(
            "no running app is named {name}, and the installed apps could not be read: {reason}"
        ));
    }
    let listed = app_names(&all);
    Err(if listed.is_empty() {
        format!("no app {name}: no app is running or installed")
    } else {
        format!("no app {name}; the apps: {}", list_names(&listed))
    })
}
