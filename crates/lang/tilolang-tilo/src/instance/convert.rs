//! What a window is sent of a view: its tree converted into what the window draws, the values
//! its bound controls hold, and how each reference in its rich text reads for the person — by
//! their permissions, their zone and language, and what the catalogue calls each resource now.
//!
//! Converting is also reading: what the host resolves for the window that the view did not read
//! (a card of a document inside the text it holds) is taken into the view's reads
//! ([`ViewInstance::shows`]), so a change to it runs the view again and the host converts again.

use std::cell::RefCell;
use std::rc::Rc;

use tilo_render_protocol::patch::{self as ui, Level, ToUi};

use super::rows;
use super::wire::{self, Convert};
use super::{Instance, cases};
use crate::host::Host;
use crate::runtime::{Actor, Binding, NameHost, ResourceRef, UiNode, Value, ViewInstance};

/// The window's tree of `view`, converted over `host`: what the window is sent, and what
/// converting it read of the workspace beside what the view read — the documents the cards in its
/// text show — which the view then runs again on, so the host converts again. A view that leaves
/// a capture out shows each secret answered for it in its token's place
/// ([`crate::page::shown_in`]); every other view, and the view's own values, hold the token. A
/// `page` — a view the window opened with one of its own (`open(r, view: v)`) — carries the mark
/// the window reads to give it Back ([`mark_page`]).
#[must_use]
pub fn window_tree(
    host: &Host,
    names: &dyn NameHost,
    view: &Rc<RefCell<ViewInstance>>,
    page: bool,
) -> tilo_render_protocol::patch::Node {
    let mut tree = convert_with(host, names, view, |convert, instance| {
        convert.node(instance.tree())
    });
    if view.borrow().capture_protected() {
        crate::page::shown_in(&mut tree);
    }
    if page {
        mark_page(&mut tree);
    }
    tree
}

/// Mark the tree as a page of its own: the window shows it over what it showed and gives it
/// Back ([`ui::PAGE`]), a list beside it or not. The view's shell carries the mark, else the
/// layout at its root where that is a primitive: a component's props are the ones it declares.
fn mark_page(tree: &mut tilo_render_protocol::patch::Node) {
    fn mark(node: &mut tilo_render_protocol::patch::Node) -> bool {
        if node.kind == "ui.NavShell" {
            node.props
                .insert(ui::PAGE.to_owned(), ui::Value::Bool(true));
            return true;
        }
        node.children.iter_mut().any(mark)
    }
    if !mark(tree) && ui::validate::primitive(&tree.kind) {
        // A view that draws no shell of its own is a page all the same: the window wraps what
        // it drew in one, and reads the mark from the root it was given. A component's props are
        // the ones it declares, so only a primitive's root may carry it.
        tree.props
            .insert(ui::PAGE.to_owned(), ui::Value::Bool(true));
    }
}

/// Run `run` with the converter of `view`'s trees over `host`, naming people by `names`, and
/// tell the view what converting read of the workspace beside what it read (what a card shows of
/// the document it projects), so a change to one runs the view again and its tree is converted
/// again.
pub(crate) fn convert_with<T>(
    host: &Host,
    names: &dyn NameHost,
    view: &Rc<std::cell::RefCell<ViewInstance>>,
    run: impl FnOnce(&Convert<'_>, &ViewInstance) -> T,
) -> T {
    let field_name = |binding: &Binding| Instance::field_name(host, binding);
    let cases = |id: &str| cases(host, id);
    let embeds = |reference: &crate::runtime::rich::Reference| inline_view(host, names, reference);
    let link = |target: &ResourceRef| link_of(host, target);
    let published = |target: &ResourceRef| published_of(host, target);
    let (rendered, reads) = {
        let instance = view.borrow();
        let toggles = |key: &str, event: &str| toggles(host, &instance, key, event);
        let invokes = |key: &str, event: &str| invokes(host, &instance, key, event);
        let reads: std::cell::RefCell<Vec<(String, String)>> = std::cell::RefCell::new(Vec::new());
        let preview = |reference: &crate::runtime::rich::Reference| {
            preview(host, names, reference, &mut reads.borrow_mut())
        };
        let rendered = run(
            &Convert {
                names,
                field_name: &field_name,
                cases: &cases,
                toggles: &toggles,
                invokes: &invokes,
                embeds: &embeds,
                preview: &preview,
                link: &link,
                published: &published,
            },
            &instance,
        );
        (rendered, reads.into_inner())
    };
    if !reads.is_empty()
        && let Ok(mut instance) = view.try_borrow_mut()
    {
        instance.shows(reads);
    }
    rendered
}

/// The tilolang resource a reference in rich text names, when it names one of a package this
/// host has loaded: by its id, of no type yet.
pub(crate) fn referenced_resource(
    host: &Host,
    reference: &crate::runtime::rich::Reference,
) -> Option<ResourceRef> {
    let at = reference.as_resource()?;
    host.loaded(&at.app)?;
    let id = crate::runtime::rich::resource_id(reference)?;
    ResourceRef::parse_id(id, String::new())
}

/// The catalogue's reference to the document `target` and how it reads for the viewer now: what a
/// component offering it as a link is given (`ui.BlockEditor`'s `links`). A type no package here
/// declares is named by its own id, as the document is found again by that.
#[must_use]
pub fn link_of(host: &Host, target: &ResourceRef) -> (String, String) {
    use crate::runtime::Store as _;
    let mut target = target.clone();
    if let Ok(ty) = host.store().type_of(&target) {
        target.ty = ty;
    }
    let title = host.label_at(&target);
    let reference = host
        .find_in_packages(|package| {
            let declared = package.meta.type_named(&target.ty)?;
            let app = &package.meta.app;
            Some(
                crate::runtime::rich::resource_reference(app, &declared.name, &target).mark_value(),
            )
        })
        .unwrap_or_default();
    (reference, title)
}

/// The kind of document `target` is and the id it is published under, as its app publishes them:
/// what a control that edits or toggles a field of it names it by, as an action on it is named.
/// `None` for a document of a type no package here declares.
#[must_use]
pub fn published_of(host: &Host, target: &ResourceRef) -> Option<(String, String)> {
    use crate::meta::MetaExt as _;
    host.find_in_packages(|package| {
        let declared = package.meta.type_named(&target.ty)?;
        let id = crate::naming::resource_id(&package.meta.app, &target.id_string());
        Some((package.meta.kind_of(&declared.name), id))
    })
}

/// How a reference in rich text reads for the viewer: a person by what the workspace calls them; a
/// resource of a package here by its title now, when the viewer holds it, and as only existing
/// when they do not (a reference never grants a read); a resource of another app as its run.
#[must_use]
pub fn inline_view(
    host: &Host,
    names: &dyn NameHost,
    reference: &crate::runtime::rich::Reference,
) -> tilo_render_protocol::patch::rich::InlineView {
    use crate::runtime::Store as _;
    use tilo_render_protocol::patch::rich::InlineView;
    if let Some(member) = reference.as_member() {
        return InlineView::Person {
            identity: member.clone(),
            name: names
                .name(&Actor::Member(member.clone()))
                .unwrap_or_else(|| collab_types::history::authors::UNKNOWN_AUTHOR_NAME.to_owned()),
        };
    }
    let Some(mut target) = referenced_resource(host, reference) else {
        return InlineView::Elsewhere;
    };
    match host.store().type_of(&target) {
        Ok(ty) => {
            target.ty = ty;
            InlineView::Resource {
                title: host.label_at(&target),
                icon: None,
                detail: None,
            }
        }
        Err(_) => InlineView::Unreadable,
    }
}

/// The most of a projected document's content a card shows, in characters: the start of what it
/// says, the few lines a card has room for and some past them.
pub const PREVIEW_CHARS: usize = 320;

/// What the document `reference` shows of its own content where a text projects it (an embed):
/// the start of what it says, a paragraph per line it breaks, each reference in it read as it
/// reads now, one level deep — a projection inside it is a link, never opened out, so a note
/// embedding a note that embeds a note ends in a link, as a note embedding itself does. It is
/// [`PREVIEW_CHARS`] of it at most; a card shows the lines of that it has room for. Costs the
/// projected record's one read; `None` when it says nothing, or is a document this reader cannot
/// read.
#[must_use]
pub fn preview(
    host: &Host,
    names: &dyn NameHost,
    reference: &crate::runtime::rich::Reference,
    reads: &mut Vec<(String, String)>,
) -> Option<Vec<tilo_render_protocol::patch::rich::Run>> {
    use tilolang_runtime::Store as _;
    let mut target = referenced_resource(host, reference)?;
    target.ty = host.store().type_of(&target).ok()?;
    // What a card shows is read of the document: the view showing it runs again when it changes.
    reads.push((
        target.id_string(),
        tilolang_runtime::store::ANY_FIELD.to_owned(),
    ));
    reads.extend(
        crate::schema::lookup(&target.ty)
            .map(|schema| {
                schema
                    .fields
                    .iter()
                    .map(|field| (target.id_string(), field.id.clone()))
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default(),
    );
    let rich = first_rich(host, &target)?;
    let mut left = PREVIEW_CHARS;
    let mut runs: Vec<tilo_render_protocol::patch::rich::Run> = Vec::new();
    for block in rich
        .blocks
        .iter()
        .filter(|block| !block.text.trim().is_empty())
    {
        if left == 0 {
            break;
        }
        let said = block_runs(host, names, block);
        if said.is_empty() {
            continue;
        }
        // A paragraph of it stands under the one before, as it does in the document.
        if !runs.is_empty() {
            runs.push(runo("\n".to_owned(), None));
            left = left.saturating_sub(1);
        }
        for run in said {
            let count = run.text.chars().count();
            if count <= left {
                left = left.saturating_sub(count);
                runs.push(run);
                continue;
            }
            let kept: String = run.text.chars().take(left).collect();
            left = 0;
            if !kept.is_empty() {
                runs.push(runo(kept, run.reference));
            }
            break;
        }
    }
    Some(runs).filter(|runs| !runs.is_empty())
}

/// One paragraph of a projected document, as the runs a card shows of it: its text, a run per
/// reference in it, each read as it reads now.
fn block_runs(
    host: &Host,
    names: &dyn NameHost,
    block: &tilo_doc::snapshot::BlockView,
) -> Vec<tilo_render_protocol::patch::rich::Run> {
    let chars: Vec<char> = block.text.chars().collect();
    let written = |from: usize, to: usize| -> Option<String> {
        (from < to).then(|| chars.get(from..to).unwrap_or_default().iter().collect())
    };
    let mut runs: Vec<tilo_render_protocol::patch::rich::Run> = Vec::new();
    let mut at = 0usize;
    let mut marks: Vec<&tilo_doc::document::MarkSpan> = block
        .marks
        .iter()
        .filter(|mark| {
            mark.name == crate::runtime::rich::MENTION
                || mark.name == crate::runtime::rich::PROJECTION
        })
        .filter(|mark| mark.start < mark.end)
        .collect();
    marks.sort_by_key(|mark| (mark.start, std::cmp::Reverse(mark.end)));
    for mark in marks {
        let tilo_doc::document::MarkValue::Str(value) = &mark.value else {
            continue;
        };
        let (start, end) = (mark.start.min(chars.len()), mark.end.min(chars.len()));
        if start < at || start >= end {
            continue;
        }
        if let Some(text) = written(at, start) {
            runs.push(runo(text, None));
        }
        // What it names reads as it reads now, never as the title its run kept.
        let refers_to = crate::runtime::rich::Reference::of_mark(value);
        let title = refers_to
            .as_ref()
            .map(|reference| inline_title(host, names, reference))
            .filter(|title| !title.is_empty());
        let (text, refers) = match (title, written(start, end), refers_to) {
            (Some(title), _, refers_to) => {
                let refers = refers_to
                    .filter(|reference| reference.as_resource().is_some())
                    .map(|_| value.clone());
                (title, refers)
            }
            (None, Some(written), _) => (written, None),
            (None, None, _) => continue,
        };
        runs.push(runo(text, refers));
        at = end;
    }
    if let Some(text) = written(at, chars.len()) {
        runs.push(runo(text, None));
    }
    runs
}

/// One run of a projection's content, naming `refers` when it refers to something.
fn runo(text: String, refers: Option<String>) -> tilo_render_protocol::patch::rich::Run {
    tilo_render_protocol::patch::rich::Run {
        text,
        reference: refers,
    }
}

/// What the document `reference` reads as, a title and nothing else: what a projected run says of
/// what it names.
#[must_use]
pub fn inline_title(
    host: &Host,
    names: &dyn NameHost,
    reference: &crate::runtime::rich::Reference,
) -> String {
    match inline_view(host, names, reference) {
        tilo_render_protocol::patch::rich::InlineView::Resource { title, .. }
            if !title.is_empty() =>
        {
            title
        }
        tilo_render_protocol::patch::rich::InlineView::Person { name, .. } if !name.is_empty() => {
            name
        }
        tilo_render_protocol::patch::rich::InlineView::Unreadable => {
            crate::runtime::rich::UNSHARED.to_owned()
        }
        _ => String::new(),
    }
}

/// The first rich text of the document at `at`: the content it says of itself, read as the
/// document's own fields are.
pub(crate) fn first_rich(host: &Host, at: &ResourceRef) -> Option<crate::runtime::rich::RichValue> {
    use tilolang_runtime::Store as _;
    let schema = crate::schema::lookup(&at.ty)?;
    let field = schema
        .fields
        .iter()
        .find(|field| field.kind == crate::schema::MergeKind::RichText)?;
    let spec = tilolang_runtime::store::FieldSpec {
        id: field.id.clone(),
        kind: tilolang_runtime::meta::FieldKind::RichText,
    };
    match host.store().read(at, &spec).ok()? {
        tilolang_runtime::store::FieldValue::Rich(rich) => Some(rich),
        _ => None,
    }
}

/// The values the bound controls of `view`'s tree hold now, by the control's key: what a window
/// is sent as each control's value, converted as it reads for the person — a rich text's
/// references and the documents its cards show resolved now.
#[must_use]
pub fn shown_values(
    host: &Host,
    names: &dyn NameHost,
    view: &Rc<RefCell<ViewInstance>>,
) -> Vec<(String, ui::Value)> {
    let mut now: Vec<(String, ui::Value)> = Vec::new();
    convert_with(host, names, view, |convert, instance| {
        bound_values(instance.tree(), instance, convert, &mut now);
    });
    now
}

/// The values the bound controls under `node` (a node of `view`) hold now, converted as what a
/// control shows of them: a rich text's references and the documents its cards show as they read
/// for the person, which converting reads and the view watches.
pub(crate) fn bound_values(
    node: &UiNode,
    view: &ViewInstance,
    convert: &Convert<'_>,
    out: &mut Vec<(String, ui::Value)>,
) {
    if node.binding.is_some()
        && let Some(value) = view.bound_value(&node.key)
    {
        out.push((node.key.clone(), convert.value(&value)));
    }
    for child in &node.children {
        if !ui::is_virtual_list(&node.kind) || child.kind == wire::PART {
            bound_values(child, view, convert, out);
        }
    }
}

/// The resource and field the event `event` of the node `key` of `view` toggles, when the
/// action it applies toggles one (`pin` toggles `pinned`).
pub(crate) fn toggles(
    host: &Host,
    view: &ViewInstance,
    key: &str,
    event: &str,
) -> Option<(ResourceRef, String)> {
    let aref = view.event_action(key, event)?;
    let field = host.find_in_packages(|package| {
        package
            .meta
            .actions
            .iter()
            .find(|action| action.id == aref.action)
            .map(|action| action.toggles.clone())
    })??;
    match aref.args.first() {
        Some(Value::Ref(target)) => Some((ResourceRef::clone(&target.target), field)),
        _ => None,
    }
}

/// What the event `event` of the node `key` of `view` runs, when it runs an action as it is: the
/// address the app publishes the action at, the resource and the action's name there. An action
/// that still asks for something (`Pick date…`) opens its form from the view's own event instead.
pub(crate) fn invokes(
    host: &Host,
    view: &ViewInstance,
    key: &str,
    event: &str,
) -> Option<wire::Invoked> {
    let action = view.event_action(key, event)?;
    // An event that runs more than one step (`answer(t, draft).then(set(draft, ""))`) is the
    // view's own: the window fires this control's event, so every step runs. It still names the
    // action it starts with — what the control does is that action and then more — so a person's
    // reader, an agent or a test finds the control where that action is, without the window
    // binding the press to the first step alone.
    let aref = action.acting();
    // A handler that binds an answer must also run its continuation in the view.
    let whole = action.action != aref.action;
    // The host's own action on an invocation record (`host.resolve`): the record's verb, which
    // the dispatch answers at the workspace's invocations provider before any package's action
    // ([`crate::call::Callees::call`]). Its address is the record's id there and the verb, so a
    // test or an agent that names the control names what the press runs.
    if let Some(invoked) = invocation_record_action(aref) {
        return Some(wire::Invoked { whole, ..invoked });
    }
    let given = aref
        .args
        .iter()
        .position(|arg| *arg == Value::Missing)
        .unwrap_or(aref.args.len());
    // As the app publishes it: by its name, on the record it acts on (this app's by its published
    // id, another app's already by the address that app publishes it under), and on the app's own
    // resource when it takes no document of a target type: the one address the window, the API and
    // an agent name it by.
    let (asks, published, on) = host.find_in_packages(|package| {
        package
            .meta
            .actions
            .iter()
            .find(|action| action.id == aref.action)
            .map(|action| {
                // An action runs on a document it is given first; one that takes a document its app
                // declares no target of (Today's cleanup over Tasks' list) is published on the
                // app's own resource. An action given no document is the view's, run in the window.
                // The document is named as the catalogue lists it: a record of this app's by the
                // app and its id (`tl:<app>:<id>`), a reading of another app's already by the
                // address that app publishes it under.
                let on = match aref.args.first() {
                    Some(Value::Ref(target)) => {
                        Some(if package.meta.targets_of(&action.params).is_empty() {
                            crate::naming::package_resource_id(&package.meta.app)
                        } else {
                            let id = target.target.id_string();
                            if id.starts_with("tl:") {
                                id
                            } else {
                                crate::naming::resource_id(&package.meta.app, &id)
                            }
                        })
                    }
                    _ => None,
                };
                (
                    action.unbound(given).next().is_some(),
                    crate::meta::published_name(action).to_owned(),
                    on,
                )
            })
    })?;
    if asks {
        return None;
    }
    // The call a press of the control makes, read here from the view the host runs, never
    // from anything the app's code says: what the person's device signs for the press, so the
    // press makes this call and no other.
    let press = view
        .event_action_now(key, event)
        .and_then(|pressed| super::press::call(host, pressed.acting()))
        .and_then(|press| serde_json::to_string(&press).ok());
    Some(wire::Invoked {
        resource: on?,
        key: aref.args.get(..given).and_then(call_key),
        action: published,
        press,
        whole,
    })
}

/// The address an invocation-record action runs at, when `aref` is one: the record's id in the
/// workspace's invocations provider and the verb, as that provider publishes the action
/// (`share-1#resolve`). The dispatch answers a call whose target is an invocation record there,
/// before it looks for any package's action, so that is what a control running one does. `None`
/// for an action on anything else.
fn invocation_record_action(aref: &crate::runtime::ActionRef) -> Option<wire::Invoked> {
    let Some(Value::Ref(target)) = aref.args.first() else {
        return None;
    };
    let target = &target.target;
    if !tilolang::is_invocation_type(&target.ty) {
        return None;
    }
    Some(wire::Invoked {
        // An invocation is published by the id its record is listed under, which is the item of
        // the address a view names it by (`<workspace>/<record>`).
        resource: target.item.clone().unwrap_or_else(|| target.doc.clone()),
        // The answer itself, after the record it is on (`exec` reads it there too): the card's
        // Allow and Don't allow are two controls that run one action on one record, and what
        // tells them apart is which answer each is, with the choice where one is picked.
        key: answer_key(aref),
        action: aref.action.clone(),
        press: None,
        whole: false,
    })
}

/// What tells this call apart from another of the same action on the same record: the arguments
/// the view gives it after the record it acts on, where each is a value that names the same thing
/// on every device and after every restart (a case, a number, a flag, a record by its own id), so
/// "Move to Done" and "Move to Backlog" are two controls and each seat's Sit here its own. Words
/// and other values a person types or a session holds are no part of the control's name; a call
/// given one of them (or none of these) is told apart by nothing. The record a call acts on is
/// its resource already.
fn call_key(given: &[Value]) -> Option<String> {
    fn part(value: &Value) -> Option<String> {
        match value {
            Value::Int(number) => Some(number.to_string()),
            Value::Bool(flag) => Some(flag.to_string()),
            Value::Enum(case) if case.fields.is_empty() => Some(case.variant.clone()),
            Value::Ref(record) => record.target.item.clone(),
            Value::Opt(Some(inner)) => part(inner),
            Value::Opt(None) => Some("none".to_owned()),
            _ => None,
        }
    }
    let after = match given.first() {
        Some(Value::Ref(_)) => given.get(1..)?,
        _ => given,
    };
    let parts: Vec<String> = after.iter().map(part).collect::<Option<_>>()?;
    let key = parts.join(",");
    (!key.is_empty() && !key.chars().any(char::is_control)).then_some(key)
}

/// What tells an answer to an invocation apart from another on the same record: its resolution
/// (`approve`, `decline`, `approve_and_grant`), with the choice it picks where it picks one
/// (`approve:2`). What the person types or picks along with it is theirs while the card stands,
/// so it is no part of the control's name.
fn answer_key(aref: &crate::runtime::ActionRef) -> Option<String> {
    let Some(Value::Text(resolution)) = aref.args.get(1) else {
        return None;
    };
    let choice = match aref.args.get(2) {
        Some(Value::Int(choice)) => Some(*choice),
        Some(Value::Opt(Some(choice))) => match &**choice {
            Value::Int(choice) => Some(*choice),
            _ => None,
        },
        _ => None,
    };
    let key = choice.map_or_else(
        || resolution.clone(),
        |choice| format!("{resolution}:{choice}"),
    );
    (!key.is_empty() && !key.chars().any(char::is_control)).then_some(key)
}

/// The window's message of rows `requested` of the list `list` of the view `view` of `level`.
pub(crate) fn rows_message(
    host: &Host,
    names: &dyn NameHost,
    view: &Rc<RefCell<ViewInstance>>,
    level: Level,
    list: &str,
    requested: rows::Requested,
) -> ToUi {
    let rows = convert_with(host, names, view, |convert, _| {
        requested.rows.iter().map(|row| convert.node(row)).collect()
    });
    ToUi::Rows {
        level,
        list: list.to_owned(),
        len: u32::try_from(requested.len).unwrap_or(u32::MAX),
        start: u32::try_from(requested.start).unwrap_or(u32::MAX),
        keys: requested.keys,
        rows,
    }
}

#[cfg(test)]
#[allow(
    clippy::unwrap_used,
    clippy::panic,
    reason = "a failed assertion is the test"
)]
mod tests {
    use super::*;
    use std::rc::Rc;

    /// The action a card's answer runs: the record it is on, the resolution, and the choice it
    /// picks where one is chosen.
    fn answer(resolution: &str, choice: Option<i64>) -> wire::Invoked {
        let target =
            crate::runtime::ResourceRef::parse_id("studio/share-1", tilolang::INVOCATION_TYPE)
                .expect("an invocation record");
        let choice = choice.map_or(Value::Opt(None), |choice| {
            Value::Opt(Some(Box::new(Value::Int(choice))))
        });
        let aref = crate::runtime::ActionRef::new(
            "resolve",
            vec![
                Value::Ref(crate::runtime::RefValue {
                    target: Rc::new(target),
                    author: None,
                }),
                Value::text(resolution),
                choice,
            ],
        );
        invocation_record_action(&aref).expect("an answer to a record")
    }

    /// The card's answers run one action on one record: what says which answer a control is,
    /// which is its resolution and the choice it picks, so a caller that names one by what it
    /// does reaches that one.
    #[test]
    fn the_cards_answers_are_controls_of_their_own() {
        let approve = answer("approve", None);
        let decline = answer("decline", None);
        assert_eq!(approve.resource, decline.resource);
        assert_eq!(approve.action, decline.action);
        assert_eq!(approve.key.as_deref(), Some("approve"));
        assert_eq!(decline.key.as_deref(), Some("decline"));
        assert_eq!(
            answer("approve", Some(2)).key.as_deref(),
            Some("approve:2"),
            "a question's choices are answers of their own"
        );
    }
}
