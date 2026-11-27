//! Naming a row a search found by the path a listing writes for it: the app's directory read
//! from the result up to its root, each name taken as [`Walk::ls`] writes it, and the ids an
//! app name means. Every way in that answers a search result names it here, so a result and a
//! listing write one path.

use std::collections::HashMap;

use serde_json::Value;

use super::{
    BOUND_PREFIX, DEEP_READS, InstalledApp, Level, Levels, Node, ROOT_PEEK, Walk, app_meant,
    app_names, bound_key, list_names, listed_as,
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

/// What one name asked of one level of one app's directory: the app's provider, the parent and
/// the name.
type Asked = (String, String, String);

/// What one find has read of the apps' directories, kept while it names its hits: each app's
/// levels apart, and what each name asked of a level answered. A search answers many rows of
/// one conversation, and the steps from each of them up to its app are the same steps, so each
/// is asked once.
#[derive(Default)]
pub struct FoundPaths {
    /// The levels read, by the provider that publishes them.
    levels: HashMap<String, Levels>,
    /// What a level answered a name, by what was asked.
    named: HashMap<Asked, Option<Level>>,
}

impl FoundPaths {
    /// The levels read of what `provider` publishes.
    fn of(&mut self, provider: &str) -> &mut Levels {
        self.levels.entry(provider.to_owned()).or_default()
    }
}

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
        // Only the apps `tilo_ls` lists, by the name it lists them by: a
        // path it cannot read names nothing. The app the search said the row
        // is of is tried first.
        let mut providers: Vec<(String, String)> = Vec::new();
        let mut seen: Vec<String> = Vec::new();
        let mut candidates: Vec<&(String, Value)> = running.iter().rev().collect();
        if let Some(app) = hint {
            let wanted = app_names(std::slice::from_ref(&app.to_owned())).join("");
            candidates.sort_by_key(|(_, entry)| {
                entry["app_id"].as_str().is_none_or(|app_id| {
                    app_names(std::slice::from_ref(&app_id.to_owned())).join("") != wanted
                })
            });
        }
        for (provider, app) in candidates {
            let Some(app_id) = app["app_id"].as_str() else {
                continue;
            };
            if seen.contains(provider) {
                continue;
            }
            seen.push(provider.clone());
            providers.push((
                app_names(std::slice::from_ref(&app_id.to_owned())).join(""),
                provider.clone(),
            ));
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
            let name = app_names(std::slice::from_ref(app)).join("");
            return Some((format!("{name}/{path}"), found.kind.clone()));
        }
        None
    }

    /// Whether `node` is the resource `found` names: the same id, or the
    /// same label and kind (a host mints a fresh id at every publication, so
    /// the search's id may name no node the directory answers now).
    fn same_resource(node: &Node, found: &Searched) -> bool {
        // A bound id names its resource by the logical key at its end, which
        // is the key the directory publishes it under. A bound field's row
        // is never another row that shares its name (a note's body is called
        // what the note is), so nothing else decides it.
        if bound_key(&found.resource).is_some() {
            return bound_key(&found.resource).is_some_and(|key| key == node.key);
        }
        node.id == found.resource
            || (node.label.trim().eq_ignore_ascii_case(found.label.trim())
                && (node.resource_type == found.kind || !found.kind.contains('.')))
    }

    /// The path `tilo_ls` takes from the app's root down to the resource
    /// `found` names, and what it is. It is built upward: each directory row
    /// says the id of the resource that holds it, so the chain from the hit
    /// to the app is followed a level at a time, and each name is the one
    /// `ls` writes at that level. The cost is the resource's depth, never
    /// how many siblings a container holds.
    #[allow(
        clippy::too_many_lines,
        reason = "one walk from a result up to the app's root, its steps in order"
    )]
    pub async fn ls_path(
        &self,
        provider: &str,
        found: &Searched,
        reads: &mut FoundPaths,
    ) -> Option<(String, String)> {
        let node = self.find_node(provider, found, reads).await?;
        let kind = node.resource_type.clone();
        // The name of each step from the hit up, best last.
        let mut names: Vec<String> = Vec::new();
        let mut here = node;
        for _ in 0..DEEP_READS {
            // A row the app publishes at its own top level is named there,
            // however deep its resource also nests it: the shortest address is
            // the one the app's own listing writes.
            let Ok(top) = self.level(provider, "", reads.of(provider)).await else {
                return None;
            };
            if top.children.iter().any(|node| node.id == here.id) {
                names.push(here.found_name(&top.children));
                break;
            }
            let parent = here.parent.clone();
            if parent.is_empty() {
                // A row the top level does not list (a body published beside
                // its note) hangs under the container that feeds it, found by
                // the key its own key extends.
                // A field published beside its record (a note's body) hangs
                // under the record that publishes it: the note is asked for
                // the field's own name, one lookup.
                let field = here.key.rsplit('/').next().unwrap_or_default().to_owned();
                let mut under: Option<(Node, Level)> = None;
                for container in top
                    .children
                    .iter()
                    .filter(|node| node.container)
                    .take(ROOT_PEEK)
                {
                    let got = self
                        .named_once(provider, &container.id, &field, reads)
                        .await;
                    let Ok(Some(at)) = got else {
                        continue;
                    };
                    if let Some(owner) = at.children.iter().find(|node| node.container) {
                        under = Some((owner.clone(), at));
                        break;
                    }
                }
                let Some((owner, at)) = under else {
                    names.push(here.found_name(&top.children));
                    break;
                };
                names.push(here.found_name(&at.children));
                here = owner;
                continue;
            }
            // Asked by the name the row goes by: the rows holding it, not
            // the whole level, whose size the container's contents decide.
            let Ok(level) = self
                .level_named(provider, &parent, here.label.trim(), reads)
                .await
            else {
                return None;
            };
            // The row the parent names, by its id or by the key that id
            // carries: a container is published under one id at the app's
            // root and names another beneath it.
            let key = bound_key(&parent);
            let holder = level
                .children
                .iter()
                .find(|node| node.id == parent)
                .or_else(|| {
                    level.children.iter().find(|node| {
                        node.container
                            && (node.key == parent
                                || key.as_ref().is_some_and(|key| node.key == *key))
                    })
                })
                .cloned()
                // A container the level read does not list is at the app's
                // root instead, which is one more lookup.
                .or_else(|| None);
            let Some(holder) = holder else {
                // Not a row of this level: the top level lists it, and
                // names `here` in the level the parent read.
                let Ok(top) = self.level(provider, "", reads.of(provider)).await else {
                    return None;
                };
                let top_holder = top.children.iter().find(|node| node.id == parent).cloned();
                // A body published beside its note: the note is in the
                // notebook's level, not the body's, and is found by its id
                // there, one container read.
                let top_holder = match top_holder {
                    Some(owner) => Some(owner),
                    // `parent` is an id, not a name a program types a type with: it is found
                    // by the id alone, so no program form is read into it.
                    None => self
                        .deep(provider, &parent, None, reads.of(provider), None)
                        .await
                        .ok()
                        .flatten(),
                };
                // Named among the rows of its own holder's level: the level
                // read for the parent was asked by this row's own name, so
                // it holds this row alone.
                if let Some(owner) = top_holder {
                    let held = self
                        .level_named(provider, &owner.id, here.label.trim(), reads)
                        .await
                        .unwrap_or_else(|_| level.clone());
                    let mut siblings = held.children.clone();
                    siblings.push(owner.clone());
                    names.push(here.found_name(&siblings));
                    here = owner;
                    continue;
                }
                names.push(here.found_name(&level.children));
                break;
            };
            // Named among the siblings of its own holder's level, which is
            // the level `ls` writes its name from, with the holder itself:
            // a field labelled with its record's title is told apart from
            // the record, and falls back to its own key's name (`body`).
            let held = self
                .level_named(provider, &holder.id, here.label.trim(), reads)
                .await
                .unwrap_or_else(|_| level.clone());
            let mut siblings = held.children.clone();
            siblings.push(holder.clone());
            names.push(here.found_name(&siblings));
            here = holder;
        }
        names.reverse();
        Some((names.join("/"), kind))
    }

    /// One level, asked by the name a row goes by where the app answers
    /// that way, and listed where it cannot: a search that names a result
    /// costs the rows naming it, not a page of every sibling.
    async fn level_named(
        &self,
        provider: &str,
        parent: &str,
        name: &str,
        reads: &mut FoundPaths,
    ) -> Result<Level, String> {
        if let Ok(Some(named)) = self.named_once(provider, parent, name, reads).await {
            return Ok(named);
        }
        self.level(provider, parent, reads.of(provider))
            .await
            .map_err(String::from)
    }

    /// [`Self::named`], asked once in one find: the same name under the same parent of the same
    /// app is the same answer for every hit whose path passes it.
    async fn named_once(
        &self,
        provider: &str,
        parent: &str,
        name: &str,
        reads: &mut FoundPaths,
    ) -> Result<Option<Level>, String> {
        let asked: Asked = (
            provider.to_owned(),
            parent.to_owned(),
            name.trim().to_owned(),
        );
        if let Some(answered) = reads.named.get(&asked) {
            return Ok(answered.clone());
        }
        let answered = self.named(provider, parent, name).await?;
        reads.named.insert(asked, answered.clone());
        Ok(answered)
    }

    /// The directory row `found` names: the row whose id it carries, or the
    /// row whose key is the logical key a bound id ends in (a note's body,
    /// which the note's own level lists).
    pub async fn find_node(
        &self,
        provider: &str,
        found: &Searched,
        reads: &mut FoundPaths,
    ) -> Option<Node> {
        let Ok(top) = self.level(provider, "", reads.of(provider)).await else {
            return None;
        };
        let key = bound_key(&found.resource);
        // A bound id's tail names its own logical key, which no app answers
        // by: only an unbound id is asked by its tail.
        let asked = key
            .is_none()
            .then(|| found.resource.rsplit(['/', ':']).next().map(str::to_owned))
            .flatten();
        // Asked at the app's top by the name the search gave it: a host that
        // publishes more rows than one listing reads (a workspace's records)
        // still answers what a name names, and the row may be past the page. A top level that
        // was read whole holds every row a name can name there, and is looked through below
        // by the same rule: only a level the read stopped in is asked. A bound id is asked as
        // before, since its field's row is looked for under what holds it first.
        let asks_top = key.is_some() || top.unread();
        for name in asked.iter().chain([&found.label]).filter(|_| asks_top) {
            let Ok(Some(at)) = self.named_once(provider, "", name, reads).await else {
                continue;
            };
            if let Some(node) = at
                .children
                .iter()
                .find(|node| Self::same_resource(node, found))
            {
                return Some(node.clone());
            }
        }
        // The rows the resource can hang under: the ones the publisher says
        // hold children, and the one its own id extends. A provider that
        // publishes a tree whole lists its root as a plain row, and the tree
        // answers under it all the same, so the id decides as well. The row an
        // id extends is read down alone: its level holds the resource, and the
        // top level of a workspace lists more rows than a peek reads, so the
        // branch that names the resource is not spent looking elsewhere.
        let extends = |node: &&Node| {
            found
                .resource
                .strip_prefix(node.id.as_str())
                .is_some_and(|rest| rest.starts_with('/'))
        };
        let extending: Vec<&Node> = top.children.iter().filter(extends).collect();
        let containers: Vec<&Node> = if extending.is_empty() {
            top.children
                .iter()
                .filter(|node| node.container)
                .take(ROOT_PEEK)
                .collect()
        } else {
            extending.into_iter().take(ROOT_PEEK).collect()
        };
        // A bound field's row (a note's body) is published under the record
        // holding it, named by the key the bound id spells: the record's own
        // key with the field's after it. The record is asked by the name the
        // search gave the field (a field is labelled with its record's), and
        // its own level — the record's contents, never the container's —
        // names the field's row. Asked before the top level is scanned: a
        // API that lists a field beside its record lists both with no
        // parent, and only the key says which holds the other.
        if let Some(key) = key.as_ref()
            && let Some((_, field)) = key.rsplit_once('/')
        {
            let field = field.to_owned();
            for container in &containers {
                for name in [&found.label, &field] {
                    let Ok(Some(at)) = self.named_once(provider, &container.id, name, reads).await
                    else {
                        continue;
                    };
                    let Some(holder) = at.children.iter().find(|node| node.container) else {
                        continue;
                    };
                    let Ok(held) = self.level(provider, &holder.id, reads.of(provider)).await
                    else {
                        continue;
                    };
                    if let Some(node) = held.children.iter().find(|node| node.key == *key) {
                        let mut node = node.clone();
                        // The record that publishes the field is the one
                        // whose level lists it; an API that lists the field
                        // beside the record names no parent either.
                        if node.parent.is_empty() {
                            node.parent.clone_from(&holder.id);
                        }
                        return Some(node);
                    }
                }
            }
        }
        for node in &top.children {
            if Self::same_resource(node, found) {
                return Some(node.clone());
            }
        }
        // The resource can hang below the row its id extends: a mailbox is
        // under its account, not under the app's root.
        self.under_rows(provider, found, asked.as_deref(), &containers, reads)
            .await
    }

    /// The row `found` names below the rows `starts`: a provider that
    /// publishes a tree by path publishes its root as a plain row, so the
    /// tree is walked down, each row asked for the names the search gave the
    /// resource, and a level listed only where its names answer nothing. It
    /// stops when the row is found or the tree is deeper than an app draws
    /// it, reading no more rows than a peek at each level.
    async fn under_rows(
        &self,
        provider: &str,
        found: &Searched,
        asked: Option<&str>,
        starts: &[&Node],
        reads: &mut FoundPaths,
    ) -> Option<Node> {
        let key = bound_key(&found.resource);
        let mut frontier: Vec<Node> = starts.iter().map(|node| (*node).clone()).collect();
        let mut visited: Vec<String> = Vec::new();
        let mut expanded = 0usize;
        for _ in 0..DEEP_READS {
            let mut deeper: Vec<Node> = Vec::new();
            for container in std::mem::take(&mut frontier) {
                if expanded >= ROOT_PEEK || visited.contains(&container.id) {
                    continue;
                }
                visited.push(container.id.clone());
                expanded = expanded.saturating_add(1);
                // Asked by the name the search gave it: the resource's own
                // label names it where its id does not (an id a publication
                // minted is never a name the app knows).
                for name in asked
                    .into_iter()
                    .chain(std::iter::once(found.label.as_str()))
                {
                    let Ok(Some(inside)) =
                        self.named_once(provider, &container.id, name, reads).await
                    else {
                        continue;
                    };
                    if let Some(node) = inside
                        .children
                        .iter()
                        .find(|node| Self::same_resource(node, found))
                    {
                        return Some(node.clone());
                    }
                }
                // A bound field's row is a child of the container itself,
                // named by the key the bound id spells. Only a bound id: a
                // plain resource is a row the level above named.
                let Ok(level) = self
                    .level(provider, &container.id, reads.of(provider))
                    .await
                else {
                    continue;
                };
                // A row the container's level lists is a row the resource
                // can be: a mailbox stands under its account, a note under its
                // notebook, and neither has to be asked for by name.
                if let Some(node) = level
                    .children
                    .iter()
                    .find(|node| Self::same_resource(node, found))
                {
                    return Some(node.clone());
                }
                if found.resource.starts_with(BOUND_PREFIX)
                    && let Some(key) = &key
                    && let Some(node) = level.children.iter().find(|node| node.key == *key)
                {
                    return Some(node.clone());
                }
                // Only a row the publisher says holds children has a level to
                // read: one that says it holds none ends the branch there.
                deeper.extend(level.children.into_iter().filter(|node| node.container));
            }
            if deeper.is_empty() {
                break;
            }
            frontier = deeper;
        }
        None
    }
}

/// The ids of the apps `name` names among those `running` and `installed`:
/// its whole id or the name `tilo_ls` lists it by, any case. An error naming
/// the apps there are when it names none, so a search narrowed to an app
/// that is not there does not answer that nothing matches. `unread` is why
/// the installed apps could not be read, when they could not: an app that
/// is not running may then be installed, and the error says why the agent
/// cannot know rather than that there is no such app.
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
