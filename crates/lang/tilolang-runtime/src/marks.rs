//! Marks in place (task-legibility.md §3): what someone else changed that the person looking
//! has not seen, drawn by the host where the view shows it, with no code of the app's.
//!
//! The host knows what each part of a view is bound to: a `ui.ListItem` row, or a
//! `ui.TreeViewNode` of a tree, presents its item, a bound control edits a field, a window shows
//! its resource. As each node of a view is built, the host reads [`crate::seen::unseen`] there
//! and marks it:
//!
//! - a row gets a `ui.ChangeMark` in its `change` part: who, in which run; a row a list
//!   folds away as done with stands with the rows above while the change is unseen, so the mark
//!   is read where it happened. A row in the unseen part of a list that stands a divider where
//!   it starts (`unseen_from:`) takes no mark: the divider says it is new;
//! - a list or a tree stands a struck row in for each item someone else removed that the person
//!   has not seen go, with who removed it;
//! - a bound text field says, when hovered, who changed it (`changed_by`) and what it held
//!   before the change (`previous`);
//! - a window's header holds a mark with how many records its document holds a new change of,
//!   and by whom: what the person finds by scrolling it, never items put somewhere the window
//!   keeps closed. What it opens says, per record, who changed it and what — a page of each
//!   record's history read from the person's mark, so a record edited many times is one row.
//!
//! A view that places `ui.ChangeMark(r)` itself has it filled in here, and the host places no
//! mark of its own for `r` in that view. Every mark activates to the run that made the change
//! ([`crate::host_ui::REVIEW_ACTION`]). What a mark read is the boundary's reads, so it moves
//! when the versions or the person's seen marks do.

use crate::core::Core;
use crate::error::RuntimeError;
use crate::ids::Actor;
use crate::render::{Acc, Walk};
use crate::store::{FieldSpec, FieldValue, Scalar, Version, VersionKind};
use crate::value::{ActionRef, CollRef, ResourceRef, Value};
use crate::view::UiNode;

/// The node kind of a change mark.
pub const CHANGE_MARK: &str = "ui.ChangeMark";
/// The node kind of a row of a list.
const LIST_ITEM: &str = "ui.ListItem";
/// The node kind of a row of a tree.
const TREE_NODE: &str = "ui.TreeViewNode";
/// The node kind of a window's shell.
const NAV_SHELL: &str = "ui.NavShell";
/// The node kind of a text field.
const TEXT_INPUT: &str = "ui.TextInput";
/// The node kind of a place in a navigation list.
const NAV_ITEM: &str = "ui.NavItem";
/// The kind of a node holding a component's named part.
const PART: &str = "part";
/// The content's actions part of a window's shell, its header's own.
const ACTIONS: &str = "actions";
/// The overview's actions part: the window's actions where it lists items beside what they
/// open, which is the header in front when the window is narrow.
const OVERVIEW_ACTIONS: &str = "overview_actions";
/// The node kind of a list of any length, whose rows are its items'.
const VIRTUAL_LIST: &str = "ui.VirtualList";
/// The node kind of a tree, whose rows are its nodes.
const TREE_VIEW: &str = "ui.TreeView";
/// The node kind of a list row.
const LIST_ROW: &str = "ui.ListRow";
/// How many resources of a window's document a window's mark reads changes of: one page of
/// them, so a window of a workspace of any size costs the same to open, and says when the
/// document holds more. It is the page a window reads of a place as well: what it shows, and
/// the most a number it reads is allowed to cost.
pub(crate) const WINDOW_PAGE: usize = 128;

/// How many changes of one record the catch-up reads to say what changed of it: the newest of
/// them, and how many there are, so what opening a window costs does not grow with the length
/// of a record's history.
pub(crate) const CATCH_UP_PAGE: usize = 16;

/// What someone else changed of one record of a window's document since the person last looked:
/// the newest changes of it read, and how many it holds of those the person has not seen, which
/// the row says it folds.
struct Changed {
    at: ResourceRef,
    /// The newest changes of it since the person's seen mark, oldest first
    /// ([`CATCH_UP_PAGE`] of them at most): the row says the newest.
    versions: Vec<Version>,
    /// How many changes of it the person has not seen: what the row says it folds.
    changes: usize,
}

/// The pseudo-field a mark reads versions through: of a resource, every version of it, and of
/// a document, every version of every resource in it. A mark reads what a step made, not only
/// the values the step wrote, so a step that makes a version of a resource reaches it even when
/// the value reads as the one already there, and the window's count moves when any of its
/// document's resources changes.
pub const DOC_VERSIONS: &str = "$versions";

/// The pseudo-field a window's mark reads its document's versions through while it shows
/// nothing unseen: only someone else's change reaches it. The person's own change is never
/// unseen, so it leaves such a mark as it was, and typing in a window re-runs nothing for its
/// mark.
pub const DOC_VERSIONS_BY_OTHERS: &str = "$versions-by-others";

impl Core {
    /// Mark `node` for `viewer` where it shows something they have not seen.
    ///
    /// # Errors
    ///
    /// The store could not read the versions of what the node shows.
    pub(crate) fn mark_unseen(
        &self,
        node: &mut UiNode,
        (viewer, window): (&Actor, &str),
        listed: Option<&CollRef>,
        walk: Walk<'_>,
        acc: &mut Acc,
    ) -> Result<(), RuntimeError> {
        match node.kind.as_str() {
            VIRTUAL_LIST | TREE_VIEW => match listed {
                Some(coll) => self.mark_removed(node, viewer, coll, acc),
                None => Ok(()),
            },
            CHANGE_MARK => {
                if let Some(Value::Ref(r)) = node.props.get("of").cloned()
                    && let Some(unseen) = self.newest_unseen_noted(viewer, &r.target, acc)?
                {
                    self.fill_mark(node, &r.target, std::slice::from_ref(&unseen), viewer, acc);
                }
                Ok(())
            }
            LIST_ITEM | TREE_NODE => self.mark_row(node, viewer, walk, acc),
            NAV_ITEM => self.mark_nav_item(node, viewer, acc),
            NAV_SHELL => self.mark_window(node, viewer, window, acc),
            TEXT_INPUT => self.mark_field(node, viewer, acc),
            _ => Ok(()),
        }
    }

    /// A row of a list, or of a tree, showing the resource it presents: what someone else
    /// changed of it that the person has not seen goes in its `change` part, and a row of a
    /// list's folded tail stands with the rows above it while its change is unseen.
    fn mark_row(
        &self,
        node: &mut UiNode,
        viewer: &Actor,
        walk: Walk<'_>,
        acc: &mut Acc,
    ) -> Result<(), RuntimeError> {
        let Some(Value::Ref(r)) = node.props.get("item").cloned() else {
            return Ok(());
        };
        let Some(unseen) = self.newest_unseen_noted(viewer, &r.target, acc)? else {
            return Ok(());
        };
        // The row does not hide in a list's folded tail while a change of it is unseen: it
        // stands with the rows above, where its mark is read, and goes back under the tail once
        // the person has seen it.
        if node.props.get("tail") == Some(&Value::Bool(true)) {
            node.props.insert("tail".to_owned(), Value::Bool(false));
        }
        if places_mark(node, &r.target.id_string()) {
            return Ok(());
        }
        // A row in the unseen part of a list that stands a divider where it starts: the divider
        // says the rows from there on are new, so a mark on one of them says it again, whether
        // it was put there or changed since it was.
        if walk.says_new {
            return Ok(());
        }
        // A transcript already names its author. Their initial message can arrive
        // in several writes (a streamed reply). Only call it an edit once the
        // reader has seen an earlier version, or if someone else changed it.
        if node.kind == LIST_ITEM
            && let Some(Value::Actor(author)) = node.props.get("author")
            && unseen.who.as_ref() == Some(author)
            && self.seen_mark_of_tree(viewer, &r.target).is_none()
        {
            return Ok(());
        }
        let mut mark = UiNode::empty(CHANGE_MARK, &format!("{}~change", node.key));
        mark.props
            .insert("of".to_owned(), Value::resource(&r.target));
        self.fill_mark(
            &mut mark,
            &r.target,
            std::slice::from_ref(&unseen),
            viewer,
            acc,
        );
        node.children.push(part("change", &node.key, mark));
        Ok(())
    }

    /// A list or a tree of the collection `coll`: a row after its items for each item someone
    /// else removed from it that `viewer` has not seen go, its title as it was struck through,
    /// its mark saying who removed it in which run and showing that run. A tree's row is a node
    /// of its own, after the nodes at the top level.
    fn mark_removed(
        &self,
        node: &mut UiNode,
        viewer: &Actor,
        coll: &CollRef,
        acc: &mut Acc,
    ) -> Result<(), RuntimeError> {
        acc.reads
            .push((coll.target.doc.clone(), DOC_VERSIONS.to_owned()));
        let removed = match self
            .store
            .borrow()
            .removed(&coll.target, &coll.field, &coll.item)
        {
            Ok(removed) => removed,
            Err(crate::store::StoreError::NotFound(_)) => return Ok(()),
            Err(error) => return Err(error.into()),
        };
        let runs = self.seen_runs(viewer);
        // The field the items' type is named by, which a removed item's row shows.
        let title = {
            let registry = self.registry.borrow();
            registry.type_info(&coll.item).and_then(|(_, info)| {
                info.name_field().map(|f| FieldSpec {
                    id: f.id.clone(),
                    kind: f.kind,
                })
            })
        };
        let mut rows = Vec::new();
        for (resource, removal) in removed {
            self.note_seen_reads(viewer, &resource, acc);
            let mark = self.seen_mark(viewer, &resource);
            let Some(at) = ResourceRef::parse_id(&resource, coll.item.clone()) else {
                continue;
            };
            if !self.row_is_unseen(viewer, &at, &removal, mark.as_ref(), &runs)? {
                continue;
            }
            let said = match &title {
                Some(spec) => text_of(&self.store.borrow().read_before(
                    &at,
                    spec,
                    &removal.change,
                )?),
                None => None,
            };
            let key = format!("{}~removed~{resource}", node.key);
            let name = Value::Text(said.unwrap_or_default());
            let mut mark = UiNode::empty(CHANGE_MARK, &format!("{key}~change"));
            mark.props.insert("of".to_owned(), Value::resource(&at));
            self.fill_mark(&mut mark, &at, std::slice::from_ref(&removal), viewer, acc);
            // A row of a list stands for the item in a list row; a node of a tree is a row of
            // its own, which says what it stood for.
            let mut row = if node.kind == TREE_VIEW {
                let mut struck = UiNode::empty(TREE_NODE, &key);
                struck.props.insert("item".to_owned(), Value::resource(&at));
                struck.props.insert("label".to_owned(), name);
                struck
            } else {
                let mut line = UiNode::empty(LIST_ROW, &format!("{key}~row"));
                line.props.insert("title".to_owned(), name);
                let mut item = UiNode::empty(LIST_ITEM, &key);
                item.children.push(line);
                item
            };
            row.props.insert("removed".to_owned(), Value::Bool(true));
            row.children.push(part("change", &key, mark));
            rows.push(row);
        }
        if !rows.is_empty() {
            let mut removed = UiNode::empty(PART, &format!("{}~part-removed", node.key));
            removed
                .props
                .insert("name".to_owned(), Value::Text("removed".to_owned()));
            removed.children = rows;
            node.children.push(removed);
        }
        Ok(())
    }

    /// The boundary reads every mark of `resource` makes: the person's seen mark of it and the
    /// runs they reviewed, the record's versions of it, and each of its fields.
    fn note_unseen_reads(&self, viewer: &Actor, at: &ResourceRef, acc: &mut Acc) {
        let id = at.id_string();
        self.note_seen_reads(viewer, &id, acc);
        // A step that makes a version of it reaches the mark even when the value it writes
        // reads as the one already there ([`DOC_VERSIONS`]).
        acc.reads.push((id.clone(), DOC_VERSIONS.to_owned()));
        // Any field of it changing is a new version. A resource of no type the runtime knows
        // (one removed) is read as its versions alone.
        if let Ok((_, info)) = self.type_of_ref(&at.ty) {
            for field in &info.fields {
                acc.reads.push((id.clone(), field.id.clone()));
            }
        }
    }

    /// Whether `person` has seen `version` of `resource`: it is their own, or the one their seen
    /// mark of the resource, or of what it was made from and what holds it, names. A mark of a
    /// resource whose newest version is such a one has nothing unseen to show, and says so
    /// without reading the resource's log.
    fn seen_before(&self, person: &Actor, at: &ResourceRef, version: &Version) -> bool {
        !crate::seen::is_marked(version, person)
            || self
                .seen_mark_of_tree(person, at)
                .is_some_and(|mark| mark.change == version.change)
    }

    /// The newest version of `at` that `viewer` has not seen, if any, read by the boundary
    /// being built: what a row's mark says, answered by the index's newest version of the
    /// resource without its log.
    fn newest_unseen_noted(
        &self,
        viewer: &Actor,
        at: &ResourceRef,
        acc: &mut Acc,
    ) -> Result<Option<Version>, RuntimeError> {
        self.note_unseen_reads(viewer, at, acc);
        Ok(self.newest_unseen_of(viewer, at)?)
    }

    /// The boundary read `viewer`'s seen mark of `resource` and the runs they reviewed.
    fn note_seen_reads(&self, viewer: &Actor, resource: &str, acc: &mut Acc) {
        let states = self.view_states.borrow();
        for key in [
            crate::seen::seen_key(viewer, resource),
            crate::seen::runs_key(viewer),
        ] {
            let generation = states.generation(&key);
            let value = states.get(&key).cloned().unwrap_or_else(Value::none);
            acc.state_reads.push((key.clone(), generation));
            acc.state_seen.push((key, value));
        }
    }

    /// Fill a change mark of `at` from what is unseen of it: who made the newest change, in
    /// which run, what it did, how many there are, everyone who made one of them, and what
    /// activating it does.
    fn fill_mark(
        &self,
        mark: &mut UiNode,
        at: &ResourceRef,
        unseen: &[Version],
        viewer: &Actor,
        acc: &mut Acc,
    ) {
        let Some(newest) = unseen.last() else {
            return;
        };
        mark.props
            .insert("by".to_owned(), Value::Actor(self.made_by(newest, at)));
        // Everyone who made one of the changes, oldest first: the label reads "Bo and Scout",
        // in the order they changed it.
        let mut by_all: Vec<Value> = Vec::new();
        for version in unseen {
            let who = Value::Actor(self.made_by(version, at));
            if !by_all.contains(&who) {
                by_all.push(who);
            }
        }
        mark.props.insert("by_all".to_owned(), Value::List(by_all));
        // What the newest change did, in the words history says it with ([`Core::version_line`]):
        // a row says it under its title, and the catch-up lists it step by step. A row that was
        // just made stands under the title it was made with, so it says "created it", never the
        // title twice.
        let said = if newest.kind == VersionKind::Created && !mark.props.contains_key("window") {
            self.word("tilolang-did-created", "created it")
        } else {
            self.version_line(newest, at, viewer)
        };
        mark.props.insert("said".to_owned(), Value::Text(said));
        // A row presents its own item. The header names all the records it counted
        // together in `name_window_records`.
        if !mark.props.contains_key("window")
            && let Some((one, many)) = self
                .resolved_type(at)
                .as_deref()
                .and_then(|ty| self.item_nouns(ty))
        {
            mark.props.insert("noun_one".to_owned(), Value::Text(one));
            mark.props.insert("noun".to_owned(), Value::Text(many));
        }
        if let Some(run) = newest.run.as_ref().filter(|run| !run.title.is_empty()) {
            mark.props
                .insert("run".to_owned(), Value::Text(run.title.clone()));
        }
        mark.props.insert(
            "kind".to_owned(),
            Value::Text(newest.kind.word().to_owned()),
        );
        mark.props.insert(
            "count".to_owned(),
            Value::Int(i64::try_from(unseen.len()).unwrap_or(i64::MAX)),
        );
        if let Some(run) = &newest.run
            && !mark.events.contains_key("activate")
        {
            let review = Value::Action(ActionRef::new(
                crate::host_ui::REVIEW_ACTION,
                vec![Value::Text(run.id.clone()), Value::resource(at)],
            ));
            let retained = self.frames.borrow_mut().retain(review);
            acc.retained.push(retained);
            mark.events.insert("activate".to_owned(), retained);
        }
    }

    /// A text field bound to a field someone else changed unseen: their colour, and what it
    /// held before.
    fn mark_field(
        &self,
        node: &mut UiNode,
        viewer: &Actor,
        acc: &mut Acc,
    ) -> Result<(), RuntimeError> {
        let Some((target, field)) = node
            .binding
            .as_ref()
            .and_then(|b| b.field())
            .map(|(t, f)| (t.clone(), f.clone()))
        else {
            return Ok(());
        };
        self.note_unseen_reads(viewer, &target, acc);
        // What last changed the field answers the mark when the person has seen it: nothing
        // else can be unseen of the field, and the resource's log is not read.
        let Some(last) = self.store.borrow().field_changed(&target, &field)? else {
            return Ok(());
        };
        if self.seen_before(viewer, &target, &last) {
            return Ok(());
        }
        let unseen = self.unseen_of(viewer, &target)?;
        let touching: Vec<&Version> = unseen
            .iter()
            .filter(|v| v.fields.contains(&field))
            .collect();
        let (Some(first), Some(newest)) = (touching.first(), touching.last()) else {
            return Ok(());
        };
        node.props.insert(
            "changed_by".to_owned(),
            Value::Actor(self.made_by(newest, &target)),
        );
        let (_, info) = self
            .type_of_ref(&target.ty)
            .map_err(RuntimeError::NotFound)?;
        let Some(spec) = info
            .fields
            .iter()
            .find(|f| f.id == field)
            .map(|f| FieldSpec {
                id: f.id.clone(),
                kind: f.kind,
            })
        else {
            return Err(RuntimeError::NotFound(format!("the field {field}")));
        };
        // A bound field's previous value is the one text it held. What a change made of a rich
        // text is the paragraphs it typed into, which is the record's history to show, not a
        // field's: read nothing of the whole text here.
        if spec.kind == crate::meta::FieldKind::RichText {
            return Ok(());
        }
        let before = self
            .store
            .borrow()
            .read_before(&target, &spec, &first.change)?;
        if let Some(text) = text_of(&before) {
            node.props.insert("previous".to_owned(), Value::Text(text));
        }
        Ok(())
    }

    /// A place in a navigation list that names a resource (`ui.NavItem(item: c)`, a channel):
    /// how much of it the person has not seen stands on the row, and the row's label lifts
    /// when anything does. What a sidebar shows without the app counting anything.
    fn mark_nav_item(
        &self,
        node: &mut UiNode,
        viewer: &Actor,
        acc: &mut Acc,
    ) -> Result<(), RuntimeError> {
        let Some(Value::Ref(r)) = node.props.get("item").cloned() else {
            return Ok(());
        };
        self.note_unseen_reads(viewer, &r.target, acc);
        // Its newest version answers the row when the person has seen it: nothing is unseen of
        // it, and the resource's log is not read.
        let newest = self.store.borrow().newest(&r.target)?;
        if newest
            .as_ref()
            .is_none_or(|newest| self.seen_before(viewer, &r.target, newest))
        {
            return Ok(());
        }
        let unseen = self.unseen_of(viewer, &r.target)?;
        if unseen.is_empty() {
            return Ok(());
        }
        // The place counts the items of what it opens the person has not read, which is the
        // number the window of it says in its header ([`Self::mark_window`]): one count, read
        // from one place. A resource holding no items of its own counts its unseen changes.
        let count = self
            .unread_count_of(viewer, &r.target)?
            .unwrap_or_else(|| i64::try_from(unseen.len()).unwrap_or(i64::MAX));
        // A `live` the view set itself (a count of what it knows) is the view's; the host
        // fills only what the view left for it, as with a row's change mark.
        node.props
            .entry("live".to_owned())
            .or_insert(Value::Int(count));
        node.props
            .entry("unread".to_owned())
            .or_insert(Value::Bool(true));
        Ok(())
    }

    /// A window's header mark: how many records of what it shows (its resource and everything
    /// in its document) someone changed that the person has not seen, who made them, and the
    /// catch-up that says each in words.
    ///
    /// It counts a page of the document's resources, read from the index, and says when the
    /// document holds more; only those whose newest change is unseen are read for a page of
    /// their own changes since the person's mark.
    fn mark_window(
        &self,
        node: &mut UiNode,
        viewer: &Actor,
        window: &str,
        acc: &mut Acc,
    ) -> Result<(), RuntimeError> {
        // A window of no resource (a view of its own) shows nothing anyone changed.
        let Some(at) = ResourceRef::parse_id(window, String::new()) else {
            return Ok(());
        };
        // A window on one item only counts changes to that item. It can be
        // older than every entry on the first page of the document.
        let store = self.store.borrow();
        let activity = if at.item.is_some() {
            store.newest(&at).map(|latest| {
                let row = latest.map(|version| (window.to_owned(), version));
                (row.into_iter().collect(), false)
            })
        } else {
            store.newest_page(&at.doc, WINDOW_PAGE)
        };
        drop(store);
        let (within, more) = match activity {
            Ok(page) => page,
            // A window named for no document (one a host opened by a name of its own) shows
            // no resource anyone changed.
            Err(crate::store::StoreError::NotFound(_)) => {
                acc.reads.push((at.doc.clone(), DOC_VERSIONS.to_owned()));
                return Ok(());
            }
            Err(error) => return Err(error.into()),
        };
        let changed = self.changed_since(&at, viewer, window, within, acc);
        let changed = if at.item.is_some() {
            changed
        } else {
            self.records_of(changed)
        };
        if changed.is_empty() {
            acc.reads
                .push((at.doc.clone(), DOC_VERSIONS_BY_OTHERS.to_owned()));
            return Ok(());
        }
        // What it shows the person's own change may take back: any change reaches it.
        acc.reads.push((at.doc.clone(), DOC_VERSIONS.to_owned()));
        // Everything unseen, oldest first, for who made it and what the newest change did: the
        // page comes newest first and a record's steps in the log's order, so reading the
        // records the other way round is oldest first, and the one the log holds last is what
        // the mark says was done.
        let unseen: Vec<Version> = changed
            .iter()
            .rev()
            .flat_map(|changed| changed.versions.iter().cloned())
            .collect();
        let mut mark = UiNode::empty(CHANGE_MARK, &format!("{}~change", node.key));
        mark.props.insert("of".to_owned(), Value::resource(&at));
        mark.props.insert("window".to_owned(), Value::Bool(true));
        // The document holds more resources than the page read: what it counted of them is a
        // lower bound, and the mark says so.
        if more {
            mark.props.insert("more".to_owned(), Value::Bool(true));
        }
        self.fill_mark(&mut mark, &at, &unseen, viewer, acc);
        // A view opened on a page directly (such as its activity list) names the
        // same page as the document window. Count the page once, independently
        // of how many actions or downloads its collections hold.
        let pages = self.name_window_records(&mut mark, &changed, at.item.is_some());
        let (count, added) = if pages {
            (i64::try_from(changed.len()).unwrap_or(i64::MAX), false)
        } else {
            self.window_count(&at, &changed, viewer)?
        };
        mark.props.insert("count".to_owned(), Value::Int(count));
        if added {
            mark.props.insert("added".to_owned(), Value::Bool(true));
        }
        // Activating the chip opens the catch-up, so what the chip does is show its list, not
        // the run of the newest step.
        mark.events.remove("activate");
        // The catch-up: a row per record someone changed, saying who and what.
        let content = self.catch_up(&mark.key.clone(), &changed, viewer, acc);
        mark.children
            .push(part("content", &mark.key.clone(), content));
        // First among the actions of the title it marks: a window that lists items beside what
        // they open has a header over its list, and a window narrow enough to show one column
        // shows that one, so the mark stands there whatever the width and wherever the app put
        // its own actions. A window of one surface says it in its content header.
        let name = if place(node, "overview").is_some() || place(node, OVERVIEW_ACTIONS).is_some() {
            OVERVIEW_ACTIONS
        } else {
            ACTIONS
        };
        match place(node, name) {
            Some(actions) => actions.children.insert(0, mark),
            None => node.children.push(part(name, &node.key, mark)),
        }
        Ok(())
    }

    /// Count the records in the catch-up. The first collection a document declares may
    /// be unrelated to any of them, and a record can have collections of its own.
    /// Mixed and unknown types use the widget's generic count. Return whether
    /// the mark counts engine pages, whose interactions describe the page itself.
    fn name_window_records(&self, mark: &mut UiNode, changed: &[Changed], item: bool) -> bool {
        // An ordinary item keeps the newest history sentence that fill_mark
        // supplied. A document instead names the records in its catch-up.
        if !item {
            mark.props.remove("said");
        }
        let Some((first, rest)) = changed.split_first() else {
            return false;
        };
        let ty = &first.at.ty;
        if ty.is_empty() || rest.iter().any(|other| other.at.ty != *ty) {
            return false;
        }
        let Ok((package, info)) = self.type_of_ref(ty) else {
            return false;
        };
        // A change in a device-local window can be an interaction such as a click
        // or scroll. It does not establish that an external document was edited.
        let page = crate::meta::window_page(&package.meta).is_some_and(|page| page.id == info.id);
        if item && !page {
            return false;
        }
        if rest.is_empty() {
            let title = self.item_title(&first.at, first.versions.last());
            let (key, source) = if page {
                ("tilolang-did-worked-in", format!("worked in “{title}”"))
            } else {
                ("tilolang-did-changed-titled", format!("changed {title}"))
            };
            let said = self.word_args(key, &[("title".to_owned(), title)], &source);
            mark.props.insert("said".to_owned(), Value::Text(said));
        } else if let Some(declared) = package.meta.types.iter().find(|t| t.id == info.id) {
            let (one, many) = self.record_nouns(declared);
            mark.props.insert("noun_one".to_owned(), Value::Text(one));
            mark.props.insert("noun".to_owned(), Value::Text(many));
            if page {
                mark.props
                    .insert("kind".to_owned(), Value::text("activity"));
            }
        }
        page
    }

    /// The records of what a window of `at` shows that someone changed since `viewer` last
    /// looked, newest first: each with the newest changes of it since their mark (a page of
    /// them) and how many it holds since then.
    fn changed_since(
        &self,
        at: &ResourceRef,
        viewer: &Actor,
        window: &str,
        within: Vec<(String, Version)>,
        acc: &mut Acc,
    ) -> Vec<Changed> {
        let runs = self.seen_runs(viewer);
        // The window of an item shows that item; the window of a document every item in it,
        // each counted once (the document's own versions are its collections moving as they
        // are made and removed).
        let shown = |resource: &str| match &at.item {
            Some(_) => resource == window,
            None => resource != at.doc,
        };
        let mut changed: Vec<Changed> = Vec::new();
        for (resource, newest) in within.into_iter().filter(|(r, _)| shown(r)) {
            self.note_seen_reads(viewer, &resource, acc);
            let mark = self.seen_mark(viewer, &resource);
            // Only the newest version is available here. A different change at
            // the same instant may follow the seen one. Let versions_since find
            // the exact mark in the record's history in that case.
            if !Self::may_be_unseen(viewer, &newest, mark.as_ref(), &runs) {
                continue;
            }
            let Some(mut rid) = ResourceRef::parse_id(&resource, String::new()) else {
                continue;
            };
            if let Ok(ty) = self.store.borrow().type_of(&rid) {
                rid.ty = ty;
            } else if newest.kind == VersionKind::Removed
                && newest.resource == resource
                && let Some(ty) = newest.left.as_ref().and_then(|left| left.ty.as_ref())
            {
                // The live record is gone. Its own removal still identifies
                // the type of the item that left the collection.
                rid.ty.clone_from(ty);
            }
            // An app preparing its own device-only item is local setup, whether
            // the window opened the item directly or shows it in its document.
            // Keep later edits and creations by other actors in the catch-up.
            if rid.item.is_some()
                && newest.kind == VersionKind::Created
                && let Some(Actor::App(maker)) = &newest.who
                && newest.whose().as_ref() == Some(viewer)
                && let Ok((package, info)) = self.type_of_ref(&rid.ty)
                && maker.as_str() == package.meta.app
                && matches!(
                    info.readers,
                    Some(crate::meta::ReaderRule::Author {
                        here: true,
                        until: None
                    })
                )
            {
                continue;
            }
            acc.reads.push((resource.clone(), DOC_VERSIONS.to_owned()));
            // The newest changes of it since the person last saw it: a page of them, whatever
            // the length of the record's history.
            let Ok(since) = self
                .store
                .borrow()
                .versions_since(&rid, mark.as_ref(), CATCH_UP_PAGE)
            else {
                continue;
            };
            let fresh = crate::seen::unseen_after(&since.versions, viewer, &runs);
            if fresh.is_empty() {
                continue;
            }
            // What the person catches up on: every change of it since their mark, when the page
            // holds them all; else how many the record holds since then, which a page of them
            // leaves the rest of out.
            let holds = if since.total <= since.versions.len() {
                fresh.len()
            } else {
                since.total
            };
            changed.push(Changed {
                at: rid,
                versions: fresh,
                changes: holds,
            });
        }
        // A change a record made from `resource` stands under both, as that record's own
        // change and as a change to what it was made from: each counts once, where the record
        // that made it stands.
        let mut own: std::collections::HashSet<String> = std::collections::HashSet::new();
        for changed in &changed {
            let resource = changed.at.id_string();
            for version in &changed.versions {
                if version.resource == resource {
                    own.insert(version.change.clone());
                }
            }
        }
        for changed in &mut changed {
            let resource = changed.at.id_string();
            changed
                .versions
                .retain(|version| version.resource == resource || !own.contains(&version.change));
        }
        changed.retain(|changed| !changed.versions.is_empty());
        changed
    }

    /// How many of what a window of `at` shows are new to `viewer`, and whether every change it
    /// counts only put items in — so what it says is new rather than changed.
    ///
    /// A window counts the records someone changed since the person last looked, which is what
    /// its catch-up lists a row of: one number, one row per record, however many changes one
    /// record holds. The window of one resource that holds items of its own
    /// ([`Self::unread_count_of`]) counts the items it shows the person has not read, which is
    /// the number the place that opens it shows on its badge ([`Self::mark_nav_item`]): one
    /// count for one thing, read from one place.
    /// Of what changed in a document's window, the records to count: an item a change put in
    /// or took out of another record that changed with it (an event's guest, a contact's
    /// number) is that record's change, which its own version names, and no record of its own.
    fn records_of(&self, changed: Vec<Changed>) -> Vec<Changed> {
        let ids: std::collections::BTreeSet<String> = changed
            .iter()
            .map(|changed| changed.at.id_string())
            .collect();
        let store = self.store.borrow();
        changed
            .into_iter()
            .filter(|changed| {
                !store.container(&changed.at).is_ok_and(|holder| {
                    holder.is_some_and(|(holder, _)| ids.contains(&holder.id_string()))
                })
            })
            .collect()
    }

    fn window_count(
        &self,
        at: &ResourceRef,
        changed: &[Changed],
        viewer: &Actor,
    ) -> Result<(i64, bool), RuntimeError> {
        // Every change only put items in: what is new is said as new, not as changed.
        let added = changed
            .iter()
            .flat_map(|changed| &changed.versions)
            .all(|version| self.puts_items_in(version, at));
        if at.item.is_some()
            && let Some(unread) = self.unread_count_of(viewer, at)?
        {
            return Ok((unread, added));
        }
        Ok((i64::try_from(changed.len()).unwrap_or(i64::MAX), added))
    }

    /// The type of the resource `at` shows: its ref names one, and a window's mark stands for
    /// the document's own resource, whose type only the store names.
    fn resolved_type(&self, at: &ResourceRef) -> Option<String> {
        if self.type_of_ref(&at.ty).is_ok() {
            Some(at.ty.clone())
        } else {
            self.store.borrow().type_of(at).ok()
        }
    }

    /// Whether `version` only put items into one of `at`'s collections: a change to a collection
    /// of what the window shows and nothing else, and no item taken out of it.
    fn puts_items_in(&self, version: &Version, at: &ResourceRef) -> bool {
        if version.kind != VersionKind::Changed
            || version.left.is_some()
            || version.fields.len() != 1
        {
            return false;
        }
        let Some(ty) = self.resolved_type(at) else {
            return false;
        };
        let Some((_, info)) = self.type_of_ref(&ty).ok() else {
            return false;
        };
        info.fields.iter().any(|field| {
            field.kind == crate::meta::FieldKind::Collection
                && version.fields.first() == Some(&field.id)
        })
    }

    /// The catch-up a window's mark opens (*Since you looked*): a row per record someone changed
    /// since the person last looked, newest first, saying who changed it and what the newest
    /// change did in the words history says it in — and, where the record holds more than one
    /// change since, how many, as history folds a step's changes into one entry — and the one
    /// move that marks them all seen.
    fn catch_up(&self, key: &str, changed: &[Changed], viewer: &Actor, acc: &mut Acc) -> UiNode {
        let mut stack = UiNode::empty("stack", &format!("{key}~since"));
        stack.props.insert("gap".to_owned(), Value::text("related"));
        let mut title = UiNode::empty("ui.Text", &format!("{key}~since-title"));
        title.props.insert(
            "value".to_owned(),
            Value::Text(self.word("tilolang-since-you-looked", "Since you looked")),
        );
        title
            .props
            .insert("role".to_owned(), Value::text("heading"));
        stack.children.push(title);
        for (row, changed) in changed.iter().enumerate() {
            stack.children.push(self.catch_up_row(
                &format!("{key}~since-{row}"),
                changed,
                viewer,
                acc,
            ));
        }
        // One move for all of it.
        let mut footer = UiNode::empty("row", &format!("{key}~since-actions"));
        footer
            .props
            .insert("distribute".to_owned(), Value::text("end"));
        let mut all = UiNode::empty("ui.Button", &format!("{key}~mark-all"));
        all.props.insert(
            "label".to_owned(),
            Value::Text(self.word("tilolang-mark-all-seen", "Mark all seen")),
        );
        // The one move of the whole catch-up: it reads as the panel's action, not as a line of
        // the list above it.
        all.props.insert("role".to_owned(), Value::text("primary"));
        let ids = changed
            .iter()
            .map(|changed| Value::text(changed.at.id_string()))
            .collect();
        all.events.insert(
            "press".to_owned(),
            self.retained(
                Value::Action(ActionRef::new(
                    crate::host_ui::MARK_SEEN_ACTION,
                    vec![Value::List(ids)],
                )),
                acc,
            ),
        );
        footer.children.push(all);
        stack.children.push(footer);
        stack
    }

    /// One row of a catch-up: what a record someone changed is called, everyone who changed it
    /// and what the newest of them did in one line, how many changes it holds since the person
    /// looked, and the run that made the newest of them.
    fn catch_up_row(
        &self,
        row_key: &str,
        changed: &Changed,
        viewer: &Actor,
        acc: &mut Acc,
    ) -> UiNode {
        let Changed {
            at: rid,
            versions,
            changes,
        } = changed;
        let mut held = UiNode::empty("stack", row_key);
        held.props.insert("gap".to_owned(), Value::text("tight"));
        // The item it changed, by its title: pressing it opens the item, which marks it seen.
        // An item whose title cannot be read — one a change removed, or a record that names
        // itself no way — is named by what pressing it does, the action's own label, never by
        // the id its node stands under.
        let titled = self.item_title(rid, versions.last());
        // Assistive technology hears the item and what changed of it, after what the press
        // does, so a catch-up of many rows never reads as the same control again and again.
        let named = self.catch_up_name(rid, &titled, versions);
        let label = if titled.trim().is_empty() {
            self.word("tilolang-open-item", "Open")
        } else {
            titled
        };
        let mut item = UiNode::empty("ui.Button", &format!("{row_key}~item"));
        item.props.insert("label".to_owned(), Value::Text(label));
        item.props
            .insert("accessible_name".to_owned(), Value::Text(named));
        item.props.insert("role".to_owned(), Value::text("plain"));
        item.events.insert(
            "press".to_owned(),
            self.retained(
                Value::Action(ActionRef::new(
                    crate::host_ui::OPEN_ACTION,
                    vec![Value::resource(rid)],
                )),
                acc,
            ),
        );
        held.children.push(item);
        // Who changed it, and what the newest of them did, one line: as history says a step of a
        // record — who, what they did, and when.
        let Some(newest) = versions.last() else {
            return held;
        };
        // What the step did, where its changes are one action's and its words say how many: the
        // count stands in the sentence ("wrote 7 messages"), as history says it.
        let counted = self.counted_said(versions, *changes);
        held.children.push(self.step_line(
            &format!("{row_key}~step"),
            rid,
            versions,
            viewer,
            counted.as_deref(),
        ));
        // Changed more than once since the person looked: the row says how many, as history
        // says the changes a step folds, where its sentence does not.
        if *changes > 1 && counted.is_none() {
            let mut many = UiNode::empty("ui.Text", &format!("{row_key}~changes"));
            many.props.insert(
                "value".to_owned(),
                Value::Text(self.word_args(
                    "tilolang-history-changes",
                    &[("count".to_owned(), changes.to_string())],
                    &format!("{changes} changes"),
                )),
            );
            many.props.insert("role".to_owned(), Value::text("caption"));
            many.props.insert("secondary".to_owned(), Value::Bool(true));
            held.children.push(many);
        }
        // A step of a run offers the run, as the mark did: pressing it shows what the run did.
        if let Some(run) = newest.run.as_ref() {
            let mut review = UiNode::empty("ui.Button", &format!("{row_key}~run"));
            let label = if run.title.is_empty() {
                self.word("tilolang-history-show", "Show changes")
            } else {
                run.title.clone()
            };
            review.props.insert("label".to_owned(), Value::text(label));
            review.props.insert("role".to_owned(), Value::text("plain"));
            review.events.insert(
                "press".to_owned(),
                self.retained(
                    Value::Action(ActionRef::new(
                        crate::host_ui::REVIEW_ACTION,
                        vec![Value::Text(run.id.clone()), Value::resource(rid)],
                    )),
                    acc,
                ),
            );
            held.children.push(review);
        }
        held
    }

    /// One step of a catch-up: the faces of everyone who made one of `versions`, their names, and
    /// what they did in the words history says it in — `said` where the step's own sentence names
    /// how many changes it folds, else the newest change's — and when.
    fn step_line(
        &self,
        key: &str,
        of: &ResourceRef,
        versions: &[Version],
        viewer: &Actor,
        said: Option<&str>,
    ) -> UiNode {
        let mut line = UiNode::empty("row", key);
        line.props.insert("gap".to_owned(), Value::text("tight"));
        line.props.insert("align".to_owned(), Value::text("center"));
        // What changed it, beside the time: it wraps rather than squeezing its faces or its names,
        // so the time keeps its place at the line's end in a narrow window with large text.
        let mut told = UiNode::empty("row", &format!("{key}~told"));
        told.props.insert("gap".to_owned(), Value::text("tight"));
        told.props.insert("align".to_owned(), Value::text("center"));
        told.props.insert("wrap".to_owned(), Value::Bool(true));
        told.props.insert("fill".to_owned(), Value::Float(1.0));
        // Everyone who changed it since the person looked, oldest first, each once: a record two
        // people changed shows both their faces and names them both, as the window's chip does.
        let mut changers: Vec<Actor> = Vec::new();
        for version in versions {
            let who = self.made_by(version, of);
            if !changers.contains(&who) {
                changers.push(who);
            }
        }
        for (index, who) in changers.iter().enumerate() {
            let mut face = UiNode::empty("ui.Avatar", &format!("{key}~face-{index}"));
            face.props
                .insert("who".to_owned(), Value::Actor(who.clone()));
            told.children.push(face);
        }
        // The line leads with the names, as history writes a sentence: name, then what they did
        // ("Scout marked it done"). A face alone does not say who.
        let names: Vec<String> = changers
            .iter()
            .map(|who| self.actor(who, viewer == who))
            .collect();
        let mut who = UiNode::empty("ui.Text", &format!("{key}~who"));
        who.props
            .insert("value".to_owned(), Value::Text(self.names(&names)));
        who.props.insert("role".to_owned(), Value::text("label"));
        told.children.push(who);
        let Some(newest) = versions.last() else {
            return line;
        };
        let mut what = UiNode::empty("ui.Text", &format!("{key}~said"));
        what.props.insert(
            "value".to_owned(),
            Value::Text(said.map_or_else(|| self.version_line(newest, of, viewer), str::to_owned)),
        );
        what.props.insert("truncate".to_owned(), Value::Bool(true));
        told.children.push(what);
        line.children.push(told);
        // The time stands at the line's end, out of the sentence's way: what they did reads
        // first, and when it happened lines up down the panel's edge.
        let mut at = UiNode::empty("ui.Time", &format!("{key}~at"));
        at.props.insert("at".to_owned(), Value::text(&newest.at));
        at.props.insert("role".to_owned(), Value::text("caption"));
        at.props.insert("secondary".to_owned(), Value::Bool(true));
        line.children.push(at);
        line
    }

    /// `value` kept for the nodes of a view built now, as an action a control of it runs.
    fn retained(&self, value: Value, acc: &mut Acc) -> crate::handles::Retained {
        let retained = self.frames.borrow_mut().retain(value);
        acc.retained.push(retained);
        retained
    }
}

/// The part `name` under `node`, if it has one.
fn place<'a>(node: &'a mut UiNode, name: &str) -> Option<&'a mut UiNode> {
    node.children.iter_mut().find(|child| {
        child.kind == PART
            && matches!(child.props.get("name"), Some(Value::Text(held)) if held == name)
    })
}

/// A part `name` of the node `key` holding `child`.
fn part(name: &str, key: &str, child: UiNode) -> UiNode {
    let mut part = UiNode::empty(PART, &format!("{key}~part-{name}"));
    part.props
        .insert("name".to_owned(), Value::Text(name.to_owned()));
    part.children.push(child);
    part
}

/// Whether the view placed a `ui.ChangeMark` of `resource` inside `node`.
fn places_mark(node: &UiNode, resource: &str) -> bool {
    node.children.iter().any(|child| {
        (child.kind == CHANGE_MARK
            && matches!(child.props.get("of"), Some(Value::Ref(r)) if r.target.id_string() == resource))
            || places_mark(child, resource)
    })
}

/// What a field held, as a person reads it.
fn text_of(value: &FieldValue) -> Option<String> {
    match value {
        FieldValue::Text(text) | FieldValue::Scalar(Scalar::Text(text)) => Some(text.clone()),
        FieldValue::Rich(rich) => Some(rich.written_text()),
        FieldValue::Scalar(Scalar::Int(n)) | FieldValue::Counter(n) => Some(n.to_string()),
        FieldValue::Scalar(Scalar::Float(n)) => Some(n.to_string()),
        FieldValue::Scalar(Scalar::Bool(b)) => Some(b.to_string()),
        _ => None,
    }
}
