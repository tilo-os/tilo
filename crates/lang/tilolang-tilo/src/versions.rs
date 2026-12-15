//! The versions of a published record: every version of a published resource and of the
//! resources published in it, each as the app's history lists it.

use serde_json::Value as Json;
use tilo_actions::ResourceSpec;
/// The words [`say_versions`] reads: an app's catalogue in the reader's language over its source.
pub use tilo_history::{Catalogue, Messages};
use tilolang_runtime::store::{Store as _, Version};
use tilolang_runtime::value::ResourceRef;

use crate::host::Host;
use crate::naming::resource_id;
use crate::publish::split_published;

/// `version`, of a resource of `app` that `host` reads, as its history lists it: the version,
/// its resource by the id it is published under, the label the app's history calls it by, and
/// what it did to the resource, and to each of its fields, with the values `reader` may see.
#[must_use]
pub fn version_entry(
    host: &Host,
    app: &str,
    version: &Version,
    reader: Option<&tilolang_runtime::Actor>,
) -> Json {
    let published = resource_id(app, &version.resource);
    let (label, label_key) = history_label(host, &version.resource);
    let mut entry = serde_json::to_value(version).unwrap_or_default();
    if let Some(entry) = entry.as_object_mut() {
        entry.insert("resource".to_owned(), Json::String(published));
        entry.insert("label".to_owned(), Json::String(label));
        // The message the label reads when the app's words name the resource rather than its
        // own text: history names it in the reader's language.
        if let Some(key) = label_key {
            entry.insert("label_key".to_owned(), Json::String(key));
        }
        // What the version did to the resource it is a version of, read from the store's own
        // kind, beside the change's id.
        entry.insert(
            "happened".to_owned(),
            Json::String(version.kind.what().word().to_owned()),
        );
        // The arguments the words its action declares for what it did read, by name: what
        // history says the change with. The others stay out of the entry, so a value only the
        // action took (a password, a message) is never listed beside the change.
        let said = host.runtime().did_args(version);
        if said.is_empty() {
            entry.remove("args");
        } else {
            entry.insert("args".to_owned(), Json::Object(said.into_iter().collect()));
        }
        // What the change did to each field, with the values `reader` may see of it: none for a
        // feed read by several, whose entry says each change to all of them alike.
        let written = reader
            .map(|reader| host.runtime().field_changes(reader, version))
            .unwrap_or_default();
        // The message each changed field is labelled by, so history names it in the reader's
        // language.
        let labels: serde_json::Map<String, Json> = written
            .iter()
            .map(|change| {
                let key = tilolang::messages::key_of(&change.id);
                (change.field.clone(), key.into())
            })
            .collect();
        let changes: Vec<Json> = written
            .into_iter()
            .map(|change| {
                let mut said = serde_json::Map::new();
                said.insert("field".to_owned(), change.field.into());
                if let Some(before) = change.before {
                    said.insert("before".to_owned(), before);
                }
                if let Some(after) = change.after {
                    said.insert("after".to_owned(), after);
                }
                if change.secret {
                    said.insert("secret".to_owned(), true.into());
                }
                Json::Object(said)
            })
            .collect();
        if !changes.is_empty() {
            entry.insert("changes".to_owned(), Json::Array(changes));
            entry.insert("field_labels".to_owned(), Json::Object(labels));
        }
        if host.runtime().declares_did(&version.action) {
            entry.insert("declared".to_owned(), true.into());
        }
    }
    entry
}

/// The words of the actions a window publishes, as history reads a step of one: each action's
/// label, and what the app says it did, read in the reader's language with the step's own
/// arguments (`did: if on { "turned a rule on" } else { "turned a rule off" }`, the action's
/// `d-<id>.did` message), so a translation picks its own words by them too.
struct Declared<'a> {
    labels: &'a tilo_history::ActionLabels,
    words: &'a dyn tilo_history::Messages,
}

impl tilo_history::Labels for Declared<'_> {
    fn field(&self, _ty: &str, field: &str) -> Option<String> {
        // A field of a change is named by its message: its label in the reader's language.
        self.words.format(field, &tilo_history::FluentArgs::new())
    }

    fn changed(
        &self,
        edit: &tilo_actions::FieldEdit,
        args: &tilo_history::FluentArgs<'_>,
    ) -> Option<String> {
        self.words.format(&format!("{}.changed", edit.field), args)
    }

    fn action(&self, key: &tilo_actions::ActionKey) -> Option<String> {
        // The action's own message is its label in the reader's language, whether or not the
        // window publishes it.
        self.words
            .format(
                &tilolang::messages::key_of(&key.action),
                &tilo_history::FluentArgs::new(),
            )
            .or_else(|| tilo_history::Labels::action(self.labels, key))
    }

    fn did(
        &self,
        key: &tilo_actions::ActionKey,
        args: &tilo_history::FluentArgs<'_>,
    ) -> Option<String> {
        // A change names its action by the id it declares it under, the key of its words.
        let words = format!("{}.did", tilolang::messages::key_of(&key.action));
        self.words
            .format(&words, args)
            .or_else(|| tilo_history::Labels::did(self.labels, key, args))
    }
}

/// Give each version `history` lists (as [`version_entry`] writes each) the sentence it reads as
/// in `locale`, with the app's words from `words`: what was done, in the words its action declares
/// for it and with the arguments they read, else by the label its action is published under in
/// `resources`, to the resource by the name history calls it ("Turned a rule off “https”", "Ran
/// “New note” on Untitled", "Created Notebook"), never by an id.
pub fn say_versions(
    history: &mut Json,
    resources: &[ResourceSpec],
    words: &dyn tilo_history::Messages,
    locale: &str,
) {
    let mut labels = tilo_history::ActionLabels::default();
    labels.learn(resources);
    let declared = Declared {
        labels: &labels,
        words,
    };
    let reader = tilo_history::Reader::new(locale).with_labels(&declared);
    let Some(versions) = history.get_mut("versions").and_then(Json::as_array_mut) else {
        return;
    };
    // What each invocation did, by its id: what an undo or a redo of it says it took back or
    // brought back, in the words the invocation's own entry reads in.
    let mut done: std::collections::HashMap<String, (Option<String>, tilo_actions::Described)> =
        std::collections::HashMap::new();
    for version in versions.iter() {
        let Some(invocation) = version["invocation"].as_str() else {
            continue;
        };
        let undoes = version["undoes"].as_str().map(str::to_owned);
        if undoes.is_none() && !done.contains_key(invocation) {
            let (_, item, what) = entry_did(version, words);
            done.insert(
                invocation.to_owned(),
                (
                    None,
                    tilo_actions::Described {
                        what,
                        item: Some(item),
                    },
                ),
            );
        } else if let Some(undoes) = undoes {
            done.entry(invocation.to_owned()).or_insert_with(|| {
                (
                    Some(undoes),
                    tilo_actions::Described::new(tilo_actions::Did::history(
                        tilo_actions::HistoryOp::Undo,
                        0,
                        None,
                    )),
                )
            });
        }
    }
    let took_back = |undoes: &str| -> Option<(tilo_actions::HistoryOp, tilo_actions::Described)> {
        match done.get(undoes)? {
            // A redo takes back an undo: it brings back what that one undid.
            (Some(undone), _) => Some((tilo_actions::HistoryOp::Redo, done.get(undone)?.1.clone())),
            (None, described) => Some((tilo_actions::HistoryOp::Undo, described.clone())),
        }
    };
    for version in versions.iter_mut() {
        let (app, item, what) = entry_did(version, words);
        let what = match version["undoes"].as_str() {
            Some(undoes) => match took_back(undoes) {
                Some((op, of)) => tilo_actions::Did::history(op, 1, Some(of)),
                None => tilo_actions::Did::history(tilo_actions::HistoryOp::Undo, 0, None),
            },
            None => what,
        };
        let entry = tilo_actions::ActionContext {
            app: Some(tilo_actions::ActionApp {
                id: app,
                label: String::new(),
            }),
            item: Some(item),
            what: Some(what),
            ..tilo_actions::ActionContext::default()
        };
        let sentence = reader.sentence(&entry);
        if let Some(fields) = version.as_object_mut() {
            fields.insert("sentence".to_owned(), sentence.into());
        }
    }
}

/// What the history entry `version` (as [`version_entry`] writes it) did, before an undo or a
/// redo is read as one: its app, the item it names, and what it did, in the words its action
/// declares or by the one field it changed, with `words` for that field's label.
fn entry_did(
    version: &Json,
    words: &dyn tilo_history::Messages,
) -> (String, tilo_actions::ActionItem, tilo_actions::Did) {
    let text = |key: &str| version[key].as_str().unwrap_or_default().to_owned();
    let (resource, action) = (text("resource"), text("action"));
    let label = version["label_key"]
        .as_str()
        .and_then(|key| words.format(key, &tilo_history::FluentArgs::new()))
        .unwrap_or_else(|| text("label"));
    let named = version["named"].as_str().map(str::to_owned);
    let app = crate::publish::app_of(&resource)
        .unwrap_or_default()
        .to_owned();
    // A checkpoint or a restore is a step through history, said as history says it.
    let step = match (action.as_str(), named) {
        ("checkpoint", Some(name)) => Some(tilo_actions::HistoryOp::Checkpoint { name }),
        ("restore", _) => Some(tilo_actions::HistoryOp::Restore),
        _ => None,
    };
    // The arguments the action's words read, as the entry names them.
    let mut args: std::collections::BTreeMap<String, tilo_actions::Scalar> = version["args"]
        .as_object()
        .into_iter()
        .flatten()
        .filter_map(|(name, value)| Some((name.clone(), tilo_actions::Scalar::from_json(value)?)))
        .collect();
    // Each field as the change found and left it, where the reader may see it: what
    // `{limit.before}` and `{limit.after}` read.
    let changes = version["changes"].as_array().cloned().unwrap_or_default();
    for change in &changes {
        let field = change["field"].as_str().unwrap_or_default();
        for when in ["before", "after"] {
            if let Some(value) = tilo_actions::Scalar::from_json(&change[when]) {
                args.insert(format!("{field}_{when}"), value);
            }
        }
    }
    // An action that declares no words for what it did says what it did to each field it
    // changed: in the words the field declares ("Keeps 25 hourly backups"), else by the field
    // ("Changed Weekly of Policy to 5"; a secret one only that it changed). A field is named by
    // its message, which the reader's catalogue says.
    let declared = version["declared"].as_bool().unwrap_or(false);
    let edits: Vec<tilo_actions::Did> = changes
        .iter()
        .map(|change| {
            let value = |when: &str| tilo_actions::Scalar::from_json(&change[when]);
            let field = change["field"].as_str().unwrap_or_default();
            let key = version
                .get("field_labels")
                .and_then(|labels| labels.get(field))
                .and_then(Json::as_str)
                .unwrap_or(field);
            tilo_actions::Did::Edit(tilo_actions::FieldEdit {
                ty: String::new(),
                field: key.to_owned(),
                path: Vec::new(),
                op: tilo_actions::EditOp::Set,
                old: value("before"),
                new: value("after"),
                args: std::collections::BTreeMap::new(),
            })
        })
        .collect();
    let of_fields = version["kind"].as_str() == Some("Changed");
    let edit = match edits.len() {
        // A resource's making or removal is its action's words, naming the resource it made:
        // the fields it began with, or let go with, are not changes a person made to it.
        _ if declared
            || step.is_some()
            || action == "$create"
            || version["kind"].as_str() == Some("Created")
            || version["kind"].as_str() == Some("Removed") =>
        {
            None
        }
        1 => edits.into_iter().next(),
        // Said field by field where a field says in its own words what its change did; else by
        // the action's label, which says more than a list of the fields it changed.
        2.. if of_fields
            && changes
                .iter()
                .any(|change| field_words(version, change, words)) =>
        {
            Some(tilo_actions::Did::Group(tilo_actions::GroupOf {
                count: u32::try_from(edits.len()).unwrap_or(u32::MAX),
                members: edits,
                distinct: Vec::new(),
            }))
        }
        _ => None,
    };
    let what = step.map_or_else(
        || {
            if let Some(edit) = edit {
                return edit;
            }
            tilo_actions::Did::Verb(tilo_actions::VerbCall {
                action: tilo_actions::ActionKey {
                    app: app.clone(),
                    kind: String::new(),
                    action,
                },
                args,
            })
        },
        |op| tilo_actions::Did::history(op, 0, None),
    );
    (
        app,
        tilo_actions::ActionItem {
            id: resource,
            label,
        },
        what,
    )
}

/// Whether the field `change` (of the history entry `version`) changed declares in `words` what
/// a change of it did.
fn field_words(version: &Json, change: &Json, words: &dyn tilo_history::Messages) -> bool {
    let Some(key) = change["field"]
        .as_str()
        .and_then(|field| version.get("field_labels")?.get(field)?.as_str())
    else {
        return false;
    };
    let mut args = tilo_history::FluentArgs::new();
    for (when, name) in [("before", "old"), ("after", "new")] {
        match &change[when] {
            Json::Number(number) => args.set(name, number.as_f64().unwrap_or_default()),
            Json::Null => {}
            value => args.set(
                name,
                value
                    .as_str()
                    .map_or_else(|| value.to_string(), str::to_owned),
            ),
        }
    }
    words.format(&format!("{key}.changed"), &args).is_some()
}

/// What the app's history calls the resource `id` (as [`ResourceRef::id_string`] writes it): an
/// item by its label as published, a package's root by its type ("Notebook"), as the app's name
/// it is published under says nothing in the app's own history. With the message of the app's
/// catalogue it reads, where the app's words name it rather than its own text.
fn history_label(host: &Host, id: &str) -> (String, Option<String>) {
    let Some(at) = host
        .store()
        .type_of_id(id)
        .and_then(|ty| ResourceRef::parse_id(id, ty))
    else {
        return (String::new(), None);
    };
    match (&at.item, crate::schema::lookup(&at.ty)) {
        // The type's noun, not the name its package goes by: a notebook's creation reads
        // "Created Notebook", never "Created Notes".
        (None, Some(schema)) => (
            schema.spoken_name(),
            Some(format!("{}.noun", tilolang::messages::key_of(&at.ty))),
        ),
        _ => host.label_words_at(&at),
    }
}

/// The versions of the published resource `tree`, which `host` reads, and of every resource
/// published in it, oldest first.
///
/// # Errors
/// The store did not read a resource's versions.
pub fn versions(host: &Host, tree: &ResourceSpec) -> Result<Vec<Version>, String> {
    let store = host.store();
    let mut versions = Vec::new();
    for at in published_refs(host, tree) {
        versions.extend(store.versions(&at).map_err(|error| error.to_string())?);
    }
    versions.sort_by(|a, b| a.order().cmp(&b.order()));
    Ok(versions)
}

/// The published resource `tree`, which `host` reads, and every resource published in it, as
/// the store names them; those of no type loaded here left out.
#[must_use]
pub fn published_refs(host: &Host, tree: &ResourceSpec) -> Vec<ResourceRef> {
    let mut refs = Vec::new();
    each_published(tree, &mut |spec| refs.extend(store_ref(host, spec)));
    refs
}

/// The published resource `spec`, as the store names it. Private pages and the
/// records held under them take no part in a root's history, diffs or restores.
#[must_use]
pub fn store_ref(host: &Host, spec: &ResourceSpec) -> Option<ResourceRef> {
    let (_, path) = split_published(spec.id.as_str())?;
    let ty = host
        .store()
        .kinds()
        .of_kind(&spec.kind)
        .map(|entry| entry.id.clone())?;
    ResourceRef::parse_id(path, ty).filter(|at| !host.private_page_item(at))
}

/// Call `visit` with `spec` and every resource published in it, depth first.
pub fn each_published(spec: &ResourceSpec, visit: &mut dyn FnMut(&ResourceSpec)) {
    visit(spec);
    for child in &spec.children {
        each_published(child, visit);
    }
}
