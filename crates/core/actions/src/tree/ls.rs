//! What a path lists, walked for a caller: the apps, the records of one, what a resource holds
//! and the actions on it, or the one action a path names. Every way in lists through
//! [`Walk::ls`] and writes its own words over the typed [`Listing`] it answers.

use std::collections::{BTreeMap, HashSet};
use std::future::Future;
use std::sync::Arc;

use serde_json::Value;

use super::answers::{ActionRow, Listing, Param, Row, UnreadService};
use super::pick::{pick_action_anywhere, published_on};
use super::{
    Address, AppRef, Level, LsCursor, Names, Node, PageMark, Resolved, Titles, Tree, TypeNames,
    Unresolved, action_rank, app_names, app_of, below_app, named_beyond_its_start, names_files,
    not_allowed, only_by_id, pick_action, reads_action, shared_names,
};
use crate::remote::{ActionProvider, CatalogueQuery};
use crate::{ActionDescriptor, ActionParam};

/// Rows a listing's page holds when its caller names no limit.
const LS_LINES: usize = super::LISTED_NEAR;
/// The most rows one page of a listing holds: a bound on what one call holds and sends, and
/// enough that a tracker of a company's issues is listed in a couple of calls.
const LS_PAGE_MAX: usize = 1_000;

/// How the task's programs write what a listing shows: each type by the name a program types it
/// with, and each action as a program calls it.
pub trait Forms: TypeNames {
    /// How a program names the type of a resource of `kind`, when it does.
    fn kind(&self, kind: &str) -> Option<&str>;
    /// How a program calls `action`, listed under the app `listed`, when it does.
    fn called(&self, action: &ActionDescriptor, listed: &str) -> Option<&str>;
}

/// The names a caller with no programs to read them by lists by: every type as the app publishes
/// it, and every action by its id.
pub struct PlainForms;

impl TypeNames for PlainForms {
    fn calls(&self, _name: &str, _resource_type: &str) -> bool {
        false
    }
}

impl Forms for PlainForms {
    fn kind(&self, _kind: &str) -> Option<&str> {
        None
    }

    fn called(&self, _action: &ActionDescriptor, _listed: &str) -> Option<&str> {
        None
    }
}

/// The published tree as one caller walks it: what a path lists, and the action a name means
/// there. It reads through its [`Tree`], whose caches it shares with every other use of it.
#[derive(Clone)]
pub struct Walk<P> {
    tree: Tree<P>,
    /// The resource that reads an app's root, by app and directory revision: a path that no
    /// root resource reads asks every root resource once, and the answer holds until the
    /// directory moves.
    pub(super) swept: SweptReads,
}

pub(super) type Swept =
    std::collections::HashMap<(String, String), Option<(String, ActionDescriptor)>>;

pub(super) type SweptReads = std::sync::Arc<std::sync::Mutex<Swept>>;

impl<P> Walk<P> {
    pub fn new(tree: Tree<P>) -> Self {
        Self {
            tree,
            swept: std::sync::Arc::default(),
        }
    }

    /// This walk read in `language` (`de-DE`): its listings, the actions they offer and the
    /// resources they read name their words in it. It shares this walk's caches, so a call
    /// that declares its own language costs a clone.
    #[must_use]
    pub fn in_language(mut self, language: Option<String>) -> Self {
        self.tree.set_language(language);
        self
    }

    pub fn set_language(&mut self, language: Option<String>) {
        self.tree.set_language(language);
    }
}

impl<P> std::ops::Deref for Walk<P> {
    type Target = Tree<P>;

    fn deref(&self) -> &Tree<P> {
        &self.tree
    }
}

/// What a listing is asked for: a path (none for the apps), the cursor a page before answered,
/// how many rows, and `resources` or `actions` alone.
#[derive(Clone, Copy, Default)]
pub struct LsAsk<'a> {
    pub path: Option<&'a str>,
    pub cursor: Option<&'a str>,
    pub limit: Option<usize>,
    pub kind: Option<&'a str>,
}

/// What a walk listed: the listing, or what the path names said in its place, and the app and
/// the provider that served it, when one did.
pub struct Walked {
    pub listing: Result<Listing, String>,
    /// The app and the provider that served it, when a resource was listed or an action named.
    pub on: Option<(String, String)>,
    /// The actions the listing names, as their apps declare them: what its words are made from.
    pub declared: Vec<Declared>,
    pub page: Option<Declared>,
    pub unread: Option<String>,
    pub unopened: bool,
    pub restarted: bool,
}

impl Walked {
    fn action(
        mut listing: Listing,
        on: (String, String),
        action: &ActionDescriptor,
        forms: Option<&dyn Forms>,
    ) -> Self {
        listing.actions = vec![action_row(action)];
        let declared = Declared::of(action, forms, &on.0);
        Self {
            listing: Ok(listing),
            on: Some(on),
            declared: vec![declared.clone()],
            page: Some(declared),
            unread: None,
            unopened: false,
            restarted: false,
        }
    }
}

/// An action as its app declares it, with how a program in this task calls it: what the words
/// about it are made from, and nothing about the answer type.
#[derive(Clone)]
pub struct Declared {
    pub action: ActionDescriptor,
    pub call: Option<String>,
}

impl Declared {
    fn of(action: &ActionDescriptor, forms: Option<&dyn Forms>, app: &str) -> Self {
        Self {
            call: forms
                .and_then(|forms| forms.called(action, app))
                .map(str::to_owned),
            action: action.clone(),
        }
    }
}

/// The word `value` serializes as: a parameter's type, an action's kind.
fn word<T: serde::Serialize>(value: &T) -> String {
    serde_json::to_value(value)
        .ok()
        .and_then(|value| value.as_str().map(str::to_owned))
        .unwrap_or_default()
}

/// `param` whole, as the one action's page answers it.
fn param_of(param: &ActionParam) -> Param {
    Param {
        name: param.name.to_string(),
        ty: word(&param.ty),
        required: param.required,
        description: Some(param.description.to_string()),
        choices: (!param.choices.is_empty()).then(|| {
            param
                .choices
                .iter()
                .map(|choice| Value::from(choice.as_ref()))
                .collect()
        }),
        schema: param.schema.as_deref().cloned(),
        entry: param.entry,
        nullable: param.nullable,
    }
}

/// `action` whole, as the one action's page answers it: what it takes in full, what it does,
/// and what it answers.
#[must_use]
pub fn action_row(action: &ActionDescriptor) -> ActionRow {
    ActionRow {
        id: action.address.action.clone(),
        label: action.action_label.clone(),
        description: action
            .description
            .as_deref()
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .map(str::to_owned),
        params: action.params.iter().map(param_of).collect(),
        kind: word(&action.contract.kind),
        now: action.state.badge.clone(),
        result: match &action.contract.result {
            crate::ResultSpec::Json { schema } => Some(schema.clone()),
            _ => None,
        },
    }
}

/// One action of a listing of what a thing holds: what it is called, what it may reach, and
/// each thing it takes by its name and type with whether it must be given. What a parameter
/// means, its choices and its schema are answered where that one action is asked for
/// ([`action_row`]): said of every action of every kind on a page they were nine tenths of a
/// listing, and its rows stood behind them.
#[must_use]
pub fn action_named(action: &ActionDescriptor) -> ActionRow {
    ActionRow {
        id: action.address.action.clone(),
        label: action.action_label.clone(),
        params: action
            .params
            .iter()
            .map(|param| Param {
                name: param.name.to_string(),
                ty: word(&param.ty),
                required: param.required,
                ..Param::default()
            })
            .collect(),
        kind: word(&action.contract.kind),
        now: action.state.badge.clone(),
        ..ActionRow::default()
    }
}

/// `node`'s row in a listing of `parent`: the path a call names it by, its title and kind as a
/// listing prints them, the actions it offers by their ids, and whether a read answers it as a
/// resource of its own (`reads`), or it is only a place inside what it is listed under (an
/// option, a choice): those are part of their parent's read and name no resource, so a walk that
/// reads resources one by one reads only the rows that say so.
fn row_of(node: &Node, parent: &str, name: &str, kind: &str, reads: bool) -> Row {
    let item = node.item_segment();
    let segment = item.as_deref().unwrap_or(name);
    Row {
        path: format!("{parent}/{segment}"),
        name: name.to_owned(),
        id: Some(node.id.clone()),
        key: Some(node.key.clone()),
        label: node.label.clone(),
        kind: kind.to_owned(),
        has_children: node.container,
        reads,
        actions: node
            .listed_actions()
            .map(|action| action.address.action.clone())
            .collect(),
        ..Row::default()
    }
}

/// A row that names a place by its path alone: an app, a record, another document of an app.
fn place(path: String, name: String, label: String, kind: String, has_children: bool) -> Row {
    Row {
        path,
        name,
        label,
        kind,
        has_children,
        reads: true,
        ..Row::default()
    }
}

fn kind_in<'a>(forms: Option<&'a dyn Forms>, kind: &'a str) -> &'a str {
    forms.and_then(|forms| forms.kind(kind)).unwrap_or(kind)
}

/// Whether `entry`, a provider the workspace lists, is one a listing shows: a provider whose
/// resources are not browsed (a webhook) is reached by its path, and never listed.
#[must_use]
pub fn browsable(entry: &Value) -> bool {
    entry["browsable"].as_bool() != Some(false)
}

impl<P: ActionProvider + Sync + Clone + Send + 'static> Walk<P> {
    /// What `ask` lists, typed. `forms` is how the task's programs write what it shows, asked
    /// only for a listing that shows types: the apps and the records name none.
    ///
    /// # Errors
    /// The path did not resolve, or the listing could not be read.
    pub async fn ls<F: Forms>(
        &self,
        ask: LsAsk<'_>,
        forms: impl Future<Output = Option<F>>,
    ) -> Result<Walked, Unresolved> {
        let cursor = match ask.cursor {
            None | Some("") => LsCursor {
                offset: 0,
                resume: None,
                after: None,
                titles: Titles::new(),
            },
            Some(cursor) => LsCursor::parse(cursor).ok_or("cursor is not one tilo_ls issued")?,
        };
        let limit = ask.limit.unwrap_or(LS_LINES).clamp(1, LS_PAGE_MAX);
        let (want_resources, want_actions) = match ask.kind {
            None | Some("") => (true, true),
            Some("resources") => (true, false),
            Some("actions") => (false, true),
            Some(other) => {
                return Err(format!("kind is resources or actions, not {other}").into());
            }
        };
        let path = ask.path.map(str::trim).unwrap_or_default();
        if path.is_empty() {
            return self.apps(cursor.offset, limit).await;
        }
        let forms = forms.await;
        self.resources(
            path,
            &cursor,
            limit,
            (want_resources, want_actions),
            forms.as_ref().map(|forms| forms as &dyn Forms),
        )
        .await
    }

    /// The apps: running ones first, then the installed ones to open. An installed list that
    /// could not be read is said, with why: read as empty it would tell the caller there are
    /// no apps.
    async fn apps(&self, offset: usize, limit: usize) -> Result<Walked, Unresolved> {
        let (_, running) = self.providers().await?;
        let running = running
            .iter()
            .filter(|(_, entry)| browsable(entry))
            .collect::<Vec<_>>();
        let running_ids = running_app_ids(&running);
        let (installed, unread) = match self.installed().await {
            Ok(installed) => (installed, None),
            Err(reason) => (Vec::new(), Some(reason)),
        };
        // What each app holds rows of: a document this is served of holds what the app has,
        // the workspace's own folder holds its files, and a service holds only windows. An app
        // is no resource of its own. Who works in which app's window now, as their presence
        // says: the window a person has in front of them is the one they mean by "this".
        let here = self.provider().here(self.caller()).unwrap_or_default();
        let mut rows: Vec<Row> = Vec::new();
        let mut app = |app_id: &str, label: &str, state: String, holds, workers| {
            let name = app_names(&[app_id.to_owned()]).join("");
            let mut row = place(
                name.clone(),
                name,
                label.to_owned(),
                "app".to_owned(),
                holds,
            );
            row.reads = false;
            row.state = Some(state);
            row.works_in_it = workers;
            rows.push(row);
        };
        for app_id in &running_ids {
            let label = installed
                .iter()
                .find(|app| app.app_id == *app_id)
                .map_or("", |app| app.label.as_str());
            // A host service (the desktop's layout) runs with the session, and has no window.
            let windowed = running.iter().any(|(provider, app)| {
                (provider.parse::<u64>().is_ok() || provider == app_id)
                    && app["app_id"].as_str() == Some(app_id)
            });
            let workers = if windowed {
                people_working_in(&here, app_id)
            } else {
                Vec::new()
            };
            let state = running_state(windowed, &workers);
            app(
                app_id,
                label,
                state,
                windowed || names_files(app_id),
                workers,
            );
        }
        let mut unopened = false;
        for installed in installed
            .iter()
            .filter(|app| !running_ids.contains(&app.app_id))
        {
            let state = if installed.opens {
                "installed"
            } else {
                unopened = true;
                "installed, not yours to open"
            };
            // Installing starts a document; a walk never makes one.
            app(
                &installed.app_id,
                &installed.label,
                state.to_owned(),
                names_files(&installed.app_id),
                Vec::new(),
            );
        }
        let total = rows.len();
        let end = offset.saturating_add(limit);
        Ok(Walked {
            listing: Ok(Listing {
                path: "apps".to_owned(),
                kind: Some("apps".to_owned()),
                rows: rows.into_iter().skip(offset).take(limit).collect(),
                next_cursor: (end < total).then(|| end.to_string()),
                left: Some(total.saturating_sub(end)),
                ..Listing::default()
            }),
            on: None,
            declared: Vec::new(),
            page: None,
            unread: unread.map(|reason| reason.words()),
            unopened,
            restarted: false,
        })
    }

    /// What the resource `path` names holds and the actions on it, a page from `cursor`; or the
    /// one action it names.
    #[allow(
        clippy::too_many_lines,
        reason = "one listing, its rows in the order it lists them"
    )]
    async fn resources(
        &self,
        path: &str,
        cursor: &LsCursor,
        limit: usize,
        (want_resources, want_actions): (bool, bool),
        forms: Option<&dyn Forms>,
    ) -> Result<Walked, Unresolved> {
        let offset = cursor.offset;
        // What this page lists up to: how far an app's own page is read for it.
        let end = offset.saturating_add(limit);
        let parsed = Address::parse(path)?;
        // A workspace folder change runs without starting a Files window. Describe
        // the same target a call without a device names, under this caller's grants.
        if parsed.segments.len() == 1
            && let Some(action) = parsed.action.as_deref()
            && crate::remote::DEVICE_FILES_VERBS.contains(&action)
            && let Some(target) = self.folder_target(&parsed, action, &serde_json::Map::new())
        {
            return self.folder_change(&parsed, target, forms).await;
        }
        let types = forms.map(|forms| forms as &dyn TypeNames);
        // A page read on from one before it lists what the app's path named when that page
        // was read, by the resolution kept for the directory revision its cursor names: the
        // app's directory has not moved on since, or its pages would not be read from it. The
        // path is resolved again only when no page of that revision was listed.
        let reused = cursor
            .resume
            .as_ref()
            .filter(|_| self.reuse_records())
            .and_then(|(mark, _)| self.listing_resolution(path, &mark.revision));
        let cached = reused.is_some();
        let mut resolved = match reused {
            Some(resolved) => resolved,
            None => match self.resolve_listed(&parsed, types, end).await? {
                Ok(resolved) => Arc::new(resolved),
                Err(note) => {
                    return Ok(Walked {
                        listing: Err(note),
                        on: None,
                        declared: Vec::new(),
                        page: None,
                        unread: None,
                        unopened: false,
                        restarted: false,
                    });
                }
            },
        };
        self.saw_running(&resolved.app_id, &resolved.provider);
        let listed_app = resolved.app_id.clone();
        let kind_of = |resolved: &Resolved| {
            resolved.node.as_ref().map_or_else(
                || resolved.app_id.clone(),
                |node| kind_in(forms, &node.resource_type).to_owned(),
            )
        };
        if let Some(action) = &parsed.action {
            let (named_at, found, _) = match self.pick_action_in(action, &resolved).await {
                Ok(found) => found,
                Err(error) if error.contains(&format!(" has no action {action}")) => {
                    return Err(Unresolved::NoAction {
                        app_id: listed_app,
                        action: action.clone(),
                        said: match resolved.unread_words() {
                            Some(unread) => format!("{error}; {unread}"),
                            None => error,
                        },
                    });
                }
                Err(error) => return Err(error.into()),
            };
            return Ok(Walked::action(
                Listing {
                    path: named_at,
                    kind: Some(kind_of(&resolved)),
                    unread: UnreadService::all(&resolved.unread),
                    ..Listing::default()
                },
                (listed_app, resolved.provider.clone()),
                &found,
                forms,
            ));
        }
        // What the resource holds, read as far as this page reaches: a directory read stops at
        // its bound, and a listing paging past it reads on, so every resource is reachable and
        // the cursor says whether more follow.
        let mut children = resolved.children.clone();
        // The index of `children`'s first among everything listed: a page read on from where
        // the last one ended starts past the start.
        let mut first = 0usize;
        let mut read: Option<(Level, usize)> = None;
        // The absolute index this page starts at: the cursor's offset, or the row after the one
        // the page before ended at when a change moved the rows before it.
        let mut page_start = offset;
        // Whether this page had to read the directory again from its first page because the app
        // published a change since the page before it.
        let mut restarted = false;
        if want_resources && resolved.node.is_some() {
            let resumed = match (&cursor.resume, &resolved.node) {
                (Some((mark, skip)), Some(node)) if offset > 0 => self
                    .level_from(
                        &resolved.provider,
                        &node.id,
                        mark.clone(),
                        cursor.titles.clone(),
                        skip.saturating_add(limit),
                    )
                    .await?
                    .map(|level| {
                        // Where writes put resources before the row it reads on from, the
                        // resource the page before ended at is found again: this page starts
                        // after it.
                        let past = cursor.after.as_deref().and_then(|after| {
                            level.children.iter().position(|child| child.id == after)
                        });
                        let skip = past.map_or(*skip, |at| at.saturating_add(1).max(*skip));
                        (level, skip)
                    })
                    .filter(|(level, skip)| level.children.len() >= *skip),
                _ => None,
            };
            // An offset provider can leave its mark at the end of the directory.
            // After a mixed page there is no last child at the offset. The title
            // counts include each preceding child once (including namesakes),
            // but never the later rows or actions. Only use this position at
            // a confirmed end of the same revision.
            let mut tail = None;
            if let Some((mark, 0)) = &cursor.resume
                && cursor.after.is_none()
                && !cursor.titles.is_empty()
                && !mark.cursor.is_empty()
            {
                let stale = || Unresolved::Asked(crate::remote::ActionCallError::StaleRevision);
                let count = cursor
                    .titles
                    .values()
                    .try_fold(0usize, |n, v| n.checked_add(*v))
                    .ok_or_else(stale)?;
                if offset > count {
                    let (level, _) = resumed.as_ref().ok_or_else(stale)?;
                    if mark.revision.is_empty()
                        || mark.revision != level.revision
                        || level.unread()
                        || !level.children.is_empty()
                    {
                        return Err(stale());
                    }
                    tail = Some(count);
                }
            }
            if resumed.is_none() && cached && cursor.resume.is_some() {
                // The app's directory moved on since that page was read, so this page lists
                // what the path names now: resolved again, and read from its first page.
                restarted = true;
                match self.resolve_listed(&parsed, types, end).await? {
                    Ok(fresh) => resolved = Arc::new(fresh),
                    Err(note) => {
                        return Ok(Walked {
                            listing: Err(note),
                            on: None,
                            declared: Vec::new(),
                            page: None,
                            unread: None,
                            unopened: false,
                            restarted: false,
                        });
                    }
                }
            }
            if let Some(node) = resolved.node.clone()
                && let Some(level) = resolved.levels.get(&node.id).cloned()
            {
                // Related rows were resolved beside the directory. When present,
                // distinguish them from earlier children against the whole level.
                let related_tail = resolved.children.len() > level.children.len();
                // Older end marks lack the title counts. Count from the start
                // instead of treating the whole offset as a child count.
                let uncounted_end = cursor.after.is_none()
                    && cursor.titles.is_empty()
                    && resumed
                        .as_ref()
                        .is_some_and(|(part, _)| !part.unread() && part.children.is_empty());
                let resumed =
                    resumed.filter(|(part, _)| !uncounted_end && (!related_tail || part.unread()));
                let (level, skipped, from_start) = if let Some((level, skip)) = resumed {
                    (level, skip, false)
                } else {
                    let mut level = self
                        .level_reaching(&resolved.provider, &node.id, level, end)
                        .await?;
                    // This page carries on after the row the one before ended at, wherever a
                    // change since put it; only if that row is gone does the offset stand.
                    let skipped = cursor
                        .after
                        .as_deref()
                        .and_then(|after| {
                            level
                                .children
                                .iter()
                                .position(|child| child.id == after)
                                .map(|at| at.saturating_add(1))
                        })
                        .unwrap_or(offset);
                    if skipped.saturating_add(limit) > level.children.len() && level.unread() {
                        level = self
                            .level_reaching(
                                &resolved.provider,
                                &node.id,
                                level,
                                skipped.saturating_add(limit),
                            )
                            .await?;
                    }
                    page_start = skipped;
                    (level, skipped, true)
                };
                first = if from_start {
                    if tail.is_some_and(|count| count != level.children.len())
                        || ((tail.is_some() || uncounted_end)
                            && cursor
                                .resume
                                .as_ref()
                                .is_some_and(|(mark, _)| mark.revision != level.revision))
                    {
                        return Err(Unresolved::Asked(
                            crate::remote::ActionCallError::StaleRevision,
                        ));
                    }
                    0
                } else {
                    tail.unwrap_or_else(|| page_start.saturating_sub(skipped))
                };
                let related: Vec<Node> = resolved
                    .children
                    .iter()
                    .filter(|child| !level.children.iter().any(|read| read.id == child.id))
                    .cloned()
                    .collect();
                children.clone_from(&level.children);
                // What the resource names beside its directory follows the directory's last
                // page, once: a page read on from a later page holds none of the first, which
                // are no more related for that.
                if !level.unread() && from_start {
                    children.extend(related);
                }
                read = Some((level, first));
            }
        }
        let unread = read.as_ref().is_some_and(|(level, _)| level.unread());
        if let [only] = children.as_mut_slice()
            && want_actions
            && resolved.node.is_none()
            && resolved.actions.is_empty()
            && !only.container
            && only.actions.is_empty()
            && let Ok(Some(child_level)) = self
                .read_level(&resolved.provider, &only.id, None, usize::MAX)
                .await
            && !child_level.own.is_empty()
        {
            only.actions = child_level.own;
        }
        let page_end = page_start.saturating_add(limit);
        // Each row is a resource's, in the order it lists them; the resource's own actions
        // follow them. A page is a window of the two; what is off it is only counted.
        let mut rows: Vec<Row> = Vec::new();
        let mut rows_total = 0usize;
        if want_resources {
            // Whether a read answers the rows listed here without their offering one: the
            // resource they are listed under reads one of its items at a time, as a notebook
            // reads its notes. A row neither that nor its own actions read is only a place
            // inside what lists it (an option, a choice), which the row says.
            let inherited_read = read
                .as_ref()
                .map(|(level, _)| &level.own)
                .or_else(|| resolved.node.is_none().then_some(&resolved.actions))
                .and_then(|own| reads_action(own))
                .is_some_and(|read| {
                    read.params
                        .iter()
                        .any(|param| param.name.as_ref() == "item")
                });
            let titled = Names::of(children.iter().chain(&resolved.node));
            let shared = shared_names(&children, &titled);
            for (index, child) in children.iter().enumerate() {
                let at = first.saturating_add(index);
                if at < page_start || at >= page_end {
                    continue;
                }
                let name = child.name_in(&titled);
                // What the resource is, by the name a program types its type with
                // (`tasks.Task`): the one name a listing prints and a path resolves by, so a
                // row read off the listing walks back to this very resource. Never the
                // published kind (`tl.<app>.<Type>`), which no program writes.
                let kind = kind_in(forms, &child.resource_type).to_owned();
                let mut row = row_of(
                    child,
                    &resolved.path,
                    &name,
                    &kind,
                    inherited_read || reads_action(&child.actions).is_some(),
                );
                // A title two rows share does not say which is which: the row's own id does.
                row.shared = shared.contains(&name.trim().to_lowercase());
                rows.push(row);
            }
            rows_total = first.saturating_add(children.len());
            // The app's other documents follow what the path itself holds, as rows of their own.
            let others = self.other_resources(&parsed, &resolved).await;
            for (offset, row) in others.iter().enumerate() {
                let at = rows_total.saturating_add(offset);
                if at >= page_start && at < page_end {
                    rows.push(row.clone());
                }
            }
            rows_total = rows_total.saturating_add(others.len());
        }
        // What acts on an item this resource holds is listed on that item, bound to it; a call
        // naming the item still finds it here.
        let own: Vec<ActionDescriptor> = resolved
            .actions
            .iter()
            .filter(|action| !action.contract.needs_an_item())
            .cloned()
            .collect();
        // The actions of each kind of resource on the page, once: a row names the ones it
        // offers, by id. Each is named here; what one takes in full is answered where that one
        // action is asked for.
        let mut kinds: BTreeMap<String, Vec<ActionRow>> = BTreeMap::new();
        let mut named_kinds: HashSet<(String, String)> = HashSet::new();
        let mut declared: Vec<Declared> = Vec::new();
        for child in children
            .iter()
            .skip(page_start.saturating_sub(first))
            .take(limit)
        {
            let kind = kind_in(forms, &child.resource_type).to_owned();
            let listed = kinds.entry(kind.clone()).or_default();
            for action in child.listed_actions() {
                if named_kinds.insert((kind.clone(), action.address.action.clone())) {
                    listed.push(action_named(action));
                    if !declared
                        .iter()
                        .any(|held| held.action.address.action == action.address.action)
                    {
                        declared.push(Declared::of(action, forms, &listed_app));
                    }
                }
            }
        }
        let total = rows_total.saturating_add(if want_actions { own.len() } else { 0 });
        declared.extend(
            own.iter()
                .map(|action| Declared::of(action, forms, &listed_app)),
        );
        let mut actions: Vec<ActionRow> = Vec::new();
        if want_actions {
            for (offset, action) in own.iter().enumerate() {
                let at = rows_total.saturating_add(offset);
                if at < page_start || at >= page_end {
                    continue;
                }
                actions.push(action_row(action));
            }
        }
        // The next page starts at the directory page its first resource was read in, when one
        // was.
        let next = (page_end < total || unread).then(|| {
            let marked = read.as_ref().and_then(|(level, first)| {
                let node = resolved.node.as_ref()?;
                level.row_mark(&node.id, page_end.checked_sub(*first)?)
            });
            let (resume, titles) =
                marked.map_or((None, Titles::new()), |(cursor, revision, skip, titles)| {
                    (
                        Some((
                            PageMark {
                                row: 0,
                                cursor,
                                revision,
                            },
                            skip,
                        )),
                        titles,
                    )
                });
            let after = read.as_ref().and_then(|(level, first)| {
                let last = page_end.checked_sub(first.saturating_add(1))?;
                Some(level.children.get(last)?.id.clone())
            });
            LsCursor {
                offset: page_end,
                after: resume.as_ref().and(after),
                titles: if resume.is_some() {
                    titles
                } else {
                    Titles::new()
                },
                resume,
            }
        });
        // The page after this one lists by this path's resolution at the directory revision
        // its cursor names, rather than resolving the path again.
        if self.reuse_records()
            && let Some(cursor) = &next
            && let Some((mark, _)) = &cursor.resume
        {
            self.remember_listing_resolution(path, &mark.revision, &resolved);
        }
        Ok(Walked {
            listing: Ok(Listing {
                path: resolved.path.clone(),
                kind: Some(kind_of(&resolved)),
                rows,
                actions,
                kinds,
                next_cursor: next.map(|cursor| cursor.write()),
                left: (!unread).then(|| total.saturating_sub(page_end)),
                unread: UnreadService::all(&resolved.unread),
            }),
            on: Some((listed_app, resolved.provider.clone())),
            declared,
            page: None,
            unread: None,
            unopened: false,
            restarted,
        })
    }

    /// The action `ask` calls, at the resource it is published on, resolved as a listing
    /// resolves it: the call to invoke, the app that must be started or shown first, or what
    /// the path says instead of calling anything.
    ///
    /// # Errors
    /// The path names no app that runs or can be started, or it could not be resolved.
    pub async fn call(&self, ask: CallAsk<'_>) -> Result<Calling, Unresolved> {
        let parsed = ask.parsed;
        let action = ask.action;
        let acting = match ask.acting {
            Some(acting) => Some(acting),
            None => self.acting_in(parsed, action, ask.wait_ms).await?,
        };
        let Some((app_id, provider, pinned)) = acting else {
            // The word starts an app that does not run: it is started, and the call goes on to
            // what its path names once it does.
            let AppRef::Installed { app_id, .. } = self.app_ref(&app_of(parsed)).await? else {
                return Err(format!("{} started while it was asked to", app_of(parsed)).into());
            };
            return Ok(Calling::Launch {
                app_id,
                provider: String::new(),
                action: action.to_owned(),
                opens: false,
            });
        };
        // Resolve an explicit resource read from the same live directory as its listing.
        // The first write can put a notebook called Notes ahead of the package called
        // Notes. The old level still answers that name, but with the wrong resource.
        let mut levels = if action == "read" && !below_app(parsed).is_empty() {
            super::Levels::new()
        } else {
            self.levels_kept(&provider)
        };
        let resolved = if !pinned && below_app(parsed).is_empty() {
            // An action named on an app several services publish is the one the app's listing
            // shows by that name: the services merged, the newest first, its own actions before
            // what its containers hold. Resolved any other way (the newest service alone first),
            // a copy in the newest's container or one it labels with another's id would run
            // where the listing shows another service's.
            self.resolve_published(
                parsed,
                app_id,
                provider,
                true,
                ask.forms,
                &mut levels,
                super::LISTED_NEAR,
            )
            .await?
        } else {
            // A path names a type the way a listing does (`tasks.Task`), so an action is found
            // on the resource a listing showed: such a segment is read by the program form
            // first, and a form no app declares is read plainly, as a title may be.
            // Creating the first record can replace a placeholder parent. Looking
            // again under its old id will never find the newly listed child.
            // Rewalk from the same provider once, before selecting or invoking
            // any action. A refusal or an ambiguous name stays conclusive.
            let kept_parent = !levels.is_empty() && below_app(parsed).len() > 1;
            let mut resolved = match self
                .resolve_at(parsed, (&app_id, &provider), pinned, ask.forms, &mut levels)
                .await
            {
                Err(Unresolved::NoSuch { .. }) if kept_parent => {
                    levels.clear();
                    self.resolve_at(parsed, (&app_id, &provider), pinned, ask.forms, &mut levels)
                        .await?
                }
                result => result?,
            };
            if ask.forms.is_some() && resolved.chain.is_empty() {
                resolved = self
                    .resolve_at(parsed, (&app_id, &provider), pinned, None, &mut levels)
                    .await?;
            }
            resolved
        };
        self.keep_levels(&resolved.provider, &resolved.levels);
        self.saw_running(&resolved.app_id, &resolved.provider);
        // A name found nowhere says which of the app's services could not be read: one of them
        // may hold it.
        Ok(
            match self
                .in_target(parsed, action, resolved, ask.arguments, pinned)
                .await?
            {
                Calling::Unnamed { resolved, error } => {
                    let error = match resolved.unread_words() {
                        Some(unread) => format!("{error}; {unread}"),
                        None => error,
                    };
                    Calling::Unnamed { resolved, error }
                }
                calling => calling,
            },
        )
    }

    /// `parsed` resolved for a call at the app `(app_id, provider)`: only there when the path
    /// pinned it to that one service, else at the newest service that published it.
    async fn resolve_at(
        &self,
        parsed: &Address,
        (app_id, provider): (&str, &str),
        pinned: bool,
        forms: Option<&dyn TypeNames>,
        levels: &mut super::Levels,
    ) -> Result<Resolved, Unresolved> {
        let (app_id, provider) = (app_id.to_owned(), provider.to_owned());
        if pinned {
            self.resolve_in(parsed, app_id, provider, false, forms, levels, usize::MAX)
                .await
        } else {
            self.resolve_published(parsed, app_id, provider, false, forms, levels, usize::MAX)
                .await
        }
    }

    /// The app and provider the action `action` on `parsed` runs in, and whether the path pinned
    /// it (`None` for starting the app itself).
    pub async fn acting_in(
        &self,
        parsed: &Address,
        action: &str,
        wait_ms: Option<u64>,
    ) -> Result<Option<(String, String, bool)>, Unresolved> {
        let reference = match self.app_ref(&app_of(parsed)).await {
            Ok(reference) => reference,
            // An action's answer names the resource it made by its kind
            // (`tasks.tracker/issues/7`), which a path the next call takes as it is.
            Err(why) => match self.app_of_type(&app_of(parsed)).await {
                Some(found) => return Ok(Some(found)),
                None => return Err(why),
            },
        };
        match reference {
            AppRef::Installed { opens: false, .. } => Err(Unresolved::NotRunning {
                name: app_of(parsed),
                opens: false,
            }),
            AppRef::Installed { .. } if starts_app(action) && below_app(parsed).is_empty() => {
                Ok(None)
            }
            // Any other action, on the app or on a resource inside it, starts the app without a
            // window first and is then done where its path points: a fresh workspace's first
            // `notes/Notes#new_note` works the way the refusal for a read says it will.
            AppRef::Installed { app_id, .. } => {
                let provider = self
                    .started_provider(&app_id, wait_ms.map(std::time::Duration::from_millis))
                    .await?;
                Ok(Some((app_id, provider, true)))
            }
            AppRef::Running {
                app_id,
                provider,
                pinned,
            } => Ok(Some((app_id, provider, pinned))),
        }
    }

    /// The action `action` in the target `resolved`: the call, or how it ended instead (its app
    /// must be started or shown first, or the workspace refuses it).
    async fn in_target(
        &self,
        parsed: &Address,
        action: &str,
        mut resolved: Resolved,
        arguments: &serde_json::Map<String, Value>,
        pinned: bool,
    ) -> Result<Calling, Unresolved> {
        let (named_at, descriptor, at) = if let Some(found) = delivered_action(&resolved, action) {
            let at = offered_at(&resolved, &found);
            (resolved.path.clone(), not_allowed(found)?, at)
        } else if let Some(descriptor) = self.action_named(&resolved, action).await? {
            let at = offered_at(&resolved, &descriptor);
            (resolved.path.clone(), descriptor, at)
        } else {
            // Not one of the target's actions by its id: what the target offers decides (a
            // label, the start of an id), as listing it shows. A path naming the app alone
            // means the app's own actions and those it publishes on its resources.
            if let Some(node) = resolved.node.clone() {
                let mut levels = std::mem::take(&mut resolved.levels);
                let here = self
                    .level(&resolved.provider, &node.id, &mut levels)
                    .await?;
                resolved.levels = levels;
                resolved.actions = if here.own.is_empty() {
                    node.actions.clone()
                } else {
                    here.own
                };
            }
            // `notes#open` is what the listing of a stopped app says to call; once the app
            // runs, it answers what is in it.
            let opens = below_app(parsed).is_empty() && arguments.is_empty();
            // There it names the app's own verb, never an action whose id only begins with it
            // (Notes' `open-link`): one by its whole id was asked above.
            if opens && starts_app(action) {
                return Ok(Calling::Launch {
                    app_id: resolved.app_id.clone(),
                    provider: resolved.provider.clone(),
                    action: action.to_owned(),
                    opens: true,
                });
            }
            // With arguments the word that starts an app is no other action's either: it names
            // an action of the running app only where the app calls one that, by its id or its
            // label, never another whose id merely begins with it, which nobody asked for.
            let starts = below_app(parsed).is_empty() && starts_app(action);
            let picked = self.pick_action_in(action, &resolved).await;
            // Found, and refused below as the word that starts an app: the word only begins
            // the id of another action the app offers.
            let begins_another = starts && picked.is_ok();
            match named_beyond_its_start(starts, action, &resolved.path, picked) {
                Ok((at, found, runs_at)) => (at, not_allowed(found)?, runs_at),
                // The open's own arguments are a file, which reaches the app's open whether
                // the app runs or not. Arguments that name no file are another action's where
                // the app offers one the word begins: the caller is told which, and nothing
                // is run.
                Err(_) if starts && (opens_a_file(arguments) || !begins_another) => {
                    return Ok(Calling::Launch {
                        app_id: resolved.app_id.clone(),
                        provider: String::new(),
                        action: action.to_owned(),
                        opens: false,
                    });
                }
                // Not offered here: the workspace decides whether it is the caller's role that
                // keeps it from them, as a call by its address is decided.
                Err(error) => {
                    return Ok(Calling::Unnamed {
                        resolved: Box::new(resolved),
                        error,
                    });
                }
            }
        };
        // A running app publishes an open action for its root search hit. Opening
        // the app itself must also put its window on the person's layout, even
        // when the process was started without one. A pinned window or an
        // explicit resource still handles its own navigation.
        if action == crate::remote::APPLICATION_OPEN_ACTION
            && arguments.is_empty()
            && matches!(parsed.segments.as_slice(), [app] if app.pin.is_none())
            && descriptor
                .contract
                .tags
                .iter()
                .any(|tag| tag == crate::OPENS_HIT_TAG)
        {
            return Ok(Calling::Launch {
                app_id: resolved.app_id,
                provider: at,
                action: action.to_owned(),
                opens: true,
            });
        }
        self.keep_levels(&resolved.provider, &resolved.levels);
        let (at, descriptor) = self
            .for_window(&resolved.app_id, at, descriptor, pinned)
            .await?;
        // The call runs at the service the descriptor was read from: the path names the app,
        // and its services are all of it.
        Ok(Calling::At(Box::new(Call {
            app_id: resolved.app_id,
            provider: at,
            path: named_at,
            action: descriptor,
        })))
    }

    /// Every window's directory can list the same page, while only one window runs its
    /// engine. A query without a provider asks the broker for the live surfaces themselves.
    /// Choose among the caller's exact offers before dispatch, never by trying a call in
    /// another window. A named service or an explicit window is already its own destination.
    pub(super) async fn for_window(
        &self,
        app: &str,
        provider: String,
        action: ActionDescriptor,
        pinned: bool,
    ) -> Result<(String, ActionDescriptor), Unresolved> {
        if pinned || !action.contract.uses_window_page() || provider.parse::<u64>().is_err() {
            return Ok((provider, action));
        }
        let action = not_allowed(action)?;
        let page = self
            .ask(CatalogueQuery {
                app_id: Some(app.to_owned()),
                target: Some(action.address.clone()),
                ..CatalogueQuery::default()
            })
            .await?;
        if let Some(reason) = page.unavailable {
            return Err(Unresolved::Unavailable(reason));
        }
        if !page.next_cursor.is_empty() || page.stale_cursor || page.budget_exhausted {
            return Err(Unresolved::CannotListNow);
        }
        // A host that placed the window on another device publishes the exact record
        // it serves, with no surface of its own. Keep that same provider only for the
        // page its authorized directory and the host both name. Never transfer the
        // directory's offer to a different provider on the strength of a document id.
        if page.rows.is_empty()
            && page.providers.iter().any(|source| {
                source.provider == provider
                    && source.app_id == app
                    && source.workspace == self.workspace()
                    && !source.live
                    && source.browsable
                    && !source.document_id.is_empty()
                    && action.address.resource == format!("tl:{app}:{}", source.document_id)
            })
        {
            return Ok((provider, action));
        }
        if !page.exhausted {
            return Err(Unresolved::CannotListNow);
        }
        let mut offers = page.rows.into_iter().filter_map(|row| {
            let offered = row.action?;
            (row.app_id == app
                && offered.address == action.address
                && offered.resource_kind == action.resource_kind
                && offered.contract.uses_window_page()
                && row.provider.parse::<u64>().is_ok()
                && page.providers.iter().any(|source| {
                    source.provider == row.provider
                        && source.app_id == app
                        && source.workspace == self.workspace()
                        && source.live
                }))
            .then_some((row.provider, offered))
        });
        let Some((window, offered)) = offers.next() else {
            return Err("not_found: no window offers this page action here".into());
        };
        if offers.any(|(other, _)| other != window) {
            return Err("More than one window offers this action. Name the window to use.".into());
        }
        Ok((window, not_allowed(offered)?))
    }

    /// The action `action` on the resource `resolved` names, as the app publishes it now: the
    /// exact target asked of the workspace, with the availability it holds for this caller.
    /// `None` where the app's own rows already delivered it ([`delivered_action`]) or the app
    /// has no directory revision to ask at.
    async fn action_named(
        &self,
        resolved: &Resolved,
        action: &str,
    ) -> Result<Option<ActionDescriptor>, Unresolved> {
        let (Some(node), false) = (&resolved.node, resolved.revision.is_empty()) else {
            return Ok(None);
        };
        let Ok(page) = self
            .ask(CatalogueQuery {
                provider: Some(resolved.provider.clone()),
                target: Some(crate::ActionAddress::new(node.id.clone(), action)),
                revision: Some(resolved.revision.clone()),
                max_results: 1,
                ..CatalogueQuery::default()
            })
            .await
        else {
            return Ok(None);
        };
        Ok(page
            .rows
            .into_iter()
            .filter_map(|row| row.action)
            .find(|found| found.address.resource == node.id && found.address.action == action)
            .map(not_allowed)
            .transpose()?)
    }

    /// [`Tree::resolve_with`] as a listing reads it: the resolution, or what the path names
    /// said instead.
    async fn resolve_listed(
        &self,
        parsed: &Address,
        forms: Option<&dyn TypeNames>,
        reaching: usize,
    ) -> Result<Result<Resolved, String>, Unresolved> {
        if names_files(&app_of(parsed))
            && (parsed.action.is_none()
                || (!super::is_device_resource(parsed) && !below_app(parsed).is_empty()))
        {
            return self.files_resolved(parsed, forms, reaching).await.map(Ok);
        }
        match self.resolve_with(parsed, forms, reaching).await {
            Ok(resolved) => Ok(Ok(resolved)),
            Err(note) if note.is_note() => Ok(Err(note.to_string())),
            Err(other) => Err(other),
        }
    }

    /// Ask the caller's catalogue for the precise folder offer. Naming a provider
    /// directly would ask the device service instead of the broker's filtered rows.
    async fn folder_change(
        &self,
        parsed: &Address,
        target: crate::remote::RemoteActionTarget,
        forms: Option<&dyn Forms>,
    ) -> Result<Walked, Unresolved> {
        let app = super::FILES_APP;
        let page = self
            .ask(CatalogueQuery {
                app_id: Some(app.to_owned()),
                target: Some(target.address.clone()),
                ..CatalogueQuery::default()
            })
            .await?;
        if let Some(reason) = page.unavailable {
            return Err(Unresolved::Unavailable(reason));
        }
        if !page.exhausted
            || !page.next_cursor.is_empty()
            || page.stale_cursor
            || page.budget_exhausted
        {
            return Err(Unresolved::CannotListNow);
        }
        let visible = page.providers.iter().any(|source| {
            source.workspace == self.workspace()
                && source.app_id == app
                && source.provider == target.provider
                && source.browsable
        });
        let mut offers = page.rows.into_iter().filter_map(|row| {
            let offered = row.action?;
            (visible
                && row.provider == target.provider
                && row.app_id == app
                && offered.address == target.address
                && offered.resource_kind == crate::remote::DEVICE_FILES_FOLDER)
                .then_some(offered)
        });
        let path = app_of(parsed).to_lowercase();
        let Some(offered) = offers.next() else {
            let action = target.address.action;
            return Err(Unresolved::NoAction {
                app_id: app.to_owned(),
                said: format!("{path} has no action {action}"),
                action,
            });
        };
        if offers.next().is_some() {
            return Err(Unresolved::CannotListNow);
        }
        let mut action = not_allowed(offered)?;
        // A typed listing cannot show why an action cannot run. Refuse before
        // declaring a call, keeping the permission and private-view errors above.
        if let crate::Availability::Unavailable { code, reason } = action.contract.availability {
            let error = crate::api::ApiError::Unavailable { code, reason };
            return Err(Unresolved::Unavailable(format!(
                "{}: {error}",
                error.code()
            )));
        }
        // This selector belongs to the path, not the workspace provider. The CLI
        // binds named arguments using this page before dispatch chooses the target.
        // An older service with no declared parameters still takes arbitrary names.
        if !action.params.is_empty() && !action.params.iter().any(|p| p.name == "device") {
            action.params.push(ActionParam::optional(
                "device",
                crate::ParamType::Text,
                "Name a computer to act on its disk instead of the workspace folder",
            ));
        }
        Ok(Walked::action(
            Listing {
                path,
                kind: Some(app.to_owned()),
                ..Listing::default()
            },
            (app.to_owned(), target.provider),
            &action,
            forms,
        ))
    }

    /// What a listing of the workspace's folder lists: its files and folders by their paths (a
    /// file with Files' `read-text` on it, a folder with its `list`); not the apps it offers to
    /// open beside it. The folder is the workspace's, wherever its tree is kept, so it is
    /// listed whether or not Files is open anywhere.
    async fn files_resolved(
        &self,
        parsed: &Address,
        forms: Option<&dyn TypeNames>,
        reaching: usize,
    ) -> Result<Resolved, Unresolved> {
        let mut resolved = self.folder_resolved(parsed, forms, reaching).await?;
        resolved
            .children
            .retain(|node| node.resource_type == FOUND_FILE || node.resource_type == FOLDER_KIND);
        Ok(resolved)
    }

    /// `parsed` resolved in the workspace's own folder, wherever its tree is kept — never in a
    /// window of Files, whose rows are that device's own folder: the workspace's files and
    /// folders are the rows the workspace's listing offers, and its reads are answered by
    /// whoever keeps the tree. `reaching` is how many of the folder's entries to read for a
    /// listing's page and one past it, or every one.
    ///
    /// # Errors
    /// The path names nothing in the folder, or the folder could not be read.
    pub async fn folder_resolved(
        &self,
        parsed: &Address,
        forms: Option<&dyn TypeNames>,
        reaching: usize,
    ) -> Result<Resolved, Unresolved> {
        let provider = crate::remote::workspace_provider(self.workspace());
        let app_id = super::FILES_APP.to_owned();
        let mut levels = super::Levels::new();
        let entries = below_app(parsed);
        if entries.is_empty() || super::is_device_resource(parsed) {
            return self
                .resolve_in(parsed, app_id, provider, true, forms, &mut levels, reaching)
                .await;
        }
        // The workspace provider also lists installed apps. Its Files container publishes
        // every entry by its full path, including the paths a listing escapes as one segment.
        // Look there directly so a missing or hidden file never resolves to an app.
        let root = format!("{}{app_id}", crate::remote::APPLICATION_RESOURCE_PREFIX);
        let name = entries
            .iter()
            .map(super::Segment::written)
            .collect::<Vec<_>>()
            .join("/");
        let find = |level: &Level| {
            level
                .whole_children()
                .iter()
                .find(|node| {
                    matches!(node.resource_type.as_str(), FOUND_FILE | FOLDER_KIND)
                        && node.label == name
                })
                .cloned()
        };
        let (entry, level) = match self.named(&provider, &root, &name).await? {
            Some(level) => (find(&level), level),
            None => {
                self.level_holding(&provider, &root, &mut levels, |level| Ok(find(level)))
                    .await?
            }
        };
        let node = entry.ok_or_else(|| {
            Unresolved::Said(format!("not_found: no {name} in {}", app_of(parsed)))
        })?;
        let here = self.level_near(&provider, &node.id, &mut levels).await?;
        let mut path = app_of(parsed).to_lowercase();
        for segment in entries {
            path.push('/');
            path.push_str(&super::path_name(&segment.written()));
        }
        Ok(Resolved {
            app_id,
            provider,
            path,
            node: Some(node.clone()),
            actions: node.actions.clone(),
            children: here.children,
            chain: vec![node],
            levels,
            revision: level.revision,
            offered_by: std::collections::HashMap::new(),
            unread: Vec::new(),
        })
    }

    /// The app's other documents, where it keeps one per file (a PDF each): a row each, by the
    /// path that names it (`pdf-viewer@4711`) and what it holds. Listing the app shows the
    /// record it acts in; these are the rest, so none of them goes unseen.
    async fn other_resources(&self, parsed: &Address, resolved: &Resolved) -> Vec<Row> {
        if !below_app(parsed).is_empty() || app_of(parsed).contains('@') {
            return Vec::new();
        }
        let Ok((_, running)) = self.providers().await else {
            return Vec::new();
        };
        let name = app_names(std::slice::from_ref(&resolved.app_id)).join("");
        let mut others = Vec::new();
        for (provider, entry) in &running {
            if entry["app_id"].as_str() != Some(resolved.app_id.as_str())
                || *provider == resolved.provider
                || *provider != resolved.app_id
                || !browsable(entry)
            {
                continue;
            }
            // A record that holds nothing yet is no item of the app's.
            let Some(label) = self
                .level(provider, "", &mut super::Levels::new())
                .await
                .ok()
                .and_then(|top| top.children.first().map(|node| node.label.clone()))
                .filter(|label| !label.is_empty())
            else {
                continue;
            };
            let path = format!("{name}@{provider}");
            others.push(place(
                path,
                label.clone(),
                label,
                resolved.app_id.clone(),
                true,
            ));
        }
        others
    }

    /// The action `name` means in what `resolved` names, with the path to the resource it is
    /// published on and the service it runs at: the target's own actions, else — a path naming
    /// the app — the actions the app publishes on the resources it lists, one bounded read deep
    /// (a Settings root, a notebook's notes), never a walk of the app. The service is the one
    /// the action was read from, so a copy another service publishes under the same address does
    /// not draw the call to that other service.
    ///
    /// # Errors
    /// No action, or several, goes by `name` there; or the app's directory could not be read.
    pub async fn pick_action_in(
        &self,
        name: &str,
        resolved: &Resolved,
    ) -> Result<(String, ActionDescriptor, String), String> {
        // A path naming the app means what the app publishes on its resources: its root's, and
        // those of the resources one level down in the containers it lists (a notebook's notes
        // are the app's), as far as one listing reads, never a walk of the app. The target's
        // own actions are asked first: they need no listing.
        if let Ok(action) = pick_action(name, &resolved.actions, &resolved.path) {
            return Ok((
                resolved.path.clone(),
                action.clone(),
                offered_at(resolved, action),
            ));
        }
        let mut levels = resolved.levels.clone();
        let mut published: Vec<(String, ActionDescriptor)> = Vec::new();
        if resolved.node.is_none() {
            // The app's own level first: an action one of its top resources offers by that id
            // (`notes#create-page` is the notebook's) is found without reading what the
            // containers hold, so finding it costs the same however many notes there are.
            let top = self.level(&resolved.provider, "", &mut levels).await?;
            if let Some((path, action)) =
                only_by_id(name, &published_on(&top.children, &[], &levels))
            {
                return Ok((
                    format!("{}/{path}", resolved.path),
                    action.clone(),
                    resolved.provider.clone(),
                ));
            }
            let root = self.app_children(&resolved.provider, &mut levels).await?;
            // What a container publishes of its own, read with what it holds, is the app's as
            // its root's own actions are.
            if let Ok(action) = pick_action(name, &root.own, &resolved.path) {
                return Ok((
                    resolved.path.clone(),
                    action.clone(),
                    resolved.provider.clone(),
                ));
            }
            // The containers at the app's top hold what is one level down; what they hold is
            // listed beside them already, and what that holds in turn is a walk of the app.
            let mut inside = Vec::new();
            for container in root
                .children
                .iter()
                .filter(|node| node.container && node.parent.is_empty())
            {
                let level = self
                    .level(&resolved.provider, &container.id, &mut levels)
                    .await?;
                inside.push((container.clone(), level.children));
            }
            published = published_on(&root.children, &inside, &levels);
        }
        let ranked: Vec<(u8, String, &ActionDescriptor)> = published
            .iter()
            .filter_map(|(path, action)| Some((action_rank(name, action)?, path.clone(), action)))
            .collect();
        let (path, action) = match pick_action_anywhere(name, resolved, &ranked) {
            Ok(found) => found,
            Err(error) => {
                return Err(self.kept_here(name, resolved).await.unwrap_or(error));
            }
        };
        // What a level read at the app's own service answered is that service's; what came from
        // the app's listing beside it is the service the listing shows it from.
        let at = if path.is_some() {
            resolved.provider.clone()
        } else {
            offered_at(resolved, action)
        };
        let named_at = match path {
            Some(path) => format!("{}/{}", resolved.path, path),
            None => resolved.path.clone(),
        };
        Ok((named_at, action.clone(), at))
    }

    /// Why `name` is refused when it names, by its id, an action the app keeps for the person at
    /// its device, wherever in the app it stands: such an action is never listed to an agent,
    /// and a call of it is told whose it is rather than that the app has no such action. `None`
    /// when the path names a resource (its own actions were asked by id already) or the app
    /// keeps none by that id.
    async fn kept_here(&self, name: &str, resolved: &Resolved) -> Option<String> {
        if resolved.node.is_some() {
            return None;
        }
        let page = self
            .ask(CatalogueQuery {
                provider: Some(resolved.provider.clone()),
                action: Some(name.to_owned()),
                ..CatalogueQuery::default()
            })
            .await
            .ok()?;
        page.rows
            .into_iter()
            .filter_map(|row| row.action)
            .find_map(|found| super::not_allowed(found).err())
    }
}

/// What a call asks for: the path's address and the action it names, the arguments it is
/// given, how long it may wait for an app to start, the program forms its segments are read by,
/// and the app and provider already known when its caller looked them up (`None` to look them
/// up here).
pub struct CallAsk<'a> {
    pub parsed: &'a Address,
    pub action: &'a str,
    pub arguments: &'a serde_json::Map<String, Value>,
    pub wait_ms: Option<u64>,
    pub forms: Option<&'a dyn TypeNames>,
    pub acting: Option<(String, String, bool)>,
}

/// The action a path calls: the action, the resource it is published on, and the app and the
/// provider that serve it.
#[derive(Clone)]
pub struct Call {
    pub app_id: String,
    pub provider: String,
    pub path: String,
    pub action: ActionDescriptor,
}

/// What calling a path came to.
pub enum Calling {
    At(Box<Call>),
    /// The app must be started first, or its window shown: `opens` says the word names the app's
    /// own open, and `provider` is empty when the app runs nowhere yet.
    Launch {
        app_id: String,
        provider: String,
        action: String,
        opens: bool,
    },
    /// Nothing by that name here: what the path said, and where it resolved.
    Unnamed {
        resolved: Box<Resolved>,
        error: String,
    },
}

#[must_use]
pub fn starts_app(action: &str) -> bool {
    action == crate::remote::APPLICATION_OPEN_ACTION
        || action == crate::remote::APPLICATION_START_ACTION
}

/// Whether `arguments` name a file an action opens (`content`).
#[must_use]
pub fn opens_a_file(arguments: &serde_json::Map<String, Value>) -> bool {
    arguments.contains_key("content")
}

/// The service `descriptor` is listed from when it is one beside the service `resolved` names;
/// the service the path resolved at otherwise. It is where a call of the descriptor runs.
fn offered_at(resolved: &Resolved, descriptor: &ActionDescriptor) -> String {
    resolved
        .offering(&descriptor.address)
        .map_or_else(|| resolved.provider.clone(), str::to_owned)
}

/// The action `action` among the actions the rows `resolved` read delivered for its target,
/// when they hold it: what the workspace answered with the path, without asking it again.
fn delivered_action(resolved: &Resolved, action: &str) -> Option<ActionDescriptor> {
    let resource = resolved.node.as_ref().map(|node| node.id.as_str());
    resolved
        .actions
        .iter()
        .chain(resolved.node.iter().flat_map(|node| node.actions.iter()))
        .find(|descriptor| {
            descriptor.address.action == action
                && resource.is_none_or(|resource| descriptor.address.resource == resource)
        })
        .cloned()
}

const FOLDER_KIND: &str = "folder";
/// The kind a search names a file of the workspace's folder by, as the search publishes it.
const FOUND_FILE: &str = "file";

fn running_app_ids(running: &[&(String, Value)]) -> Vec<String> {
    let mut ids: Vec<String> = Vec::new();
    for (_, app) in running {
        if let Some(app_id) = app["app_id"].as_str()
            && !ids.iter().any(|seen| seen == app_id)
        {
            ids.push(app_id.to_owned());
        }
    }
    ids
}

fn people_working_in(here: &[crate::remote::Here], app_id: &str) -> Vec<String> {
    here.iter()
        .filter(|member| member.kind == "person")
        .filter(|member| {
            member
                .works_in
                .as_ref()
                .is_some_and(|window| window.app == app_id)
        })
        .map(|member| member.name.clone())
        .collect()
}

/// A running app's state: a service has no window, and a windowed app names who works in it.
fn running_state(windowed: bool, workers: &[String]) -> String {
    match (windowed, workers) {
        (false, _) => "service".to_owned(),
        (true, []) => "running".to_owned(),
        (true, names) => format!("running, {} works in it", names.join(" and ")),
    }
}
