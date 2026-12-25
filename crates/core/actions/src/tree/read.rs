//! Reading a resource: which action reads what a path names, and the resource it answers. Every
//! way in reads through [`Walk::read`]; the words a caller writes about the answer are the
//! caller's.

use std::future::Future;
use std::pin::Pin;
use std::sync::PoisonError;

use serde_json::{Map, Value};

use super::answers::Resource;
use super::{
    Address, AppRef, Levels, Resolved, Unresolved, Walk, app_of, below_app, is_program_form,
    names_files, reads_action,
};
use crate::remote::ActionProvider;
use crate::{ActionAddress, ActionDescriptor};

/// Reads a session keeps of the resource that reads an app's root, by app and revision.
const SWEPT_READS: usize = 256;

/// The label a provider's answer carries when its content came from outside the person's data.
const UNTRUSTED: &str = "untrusted";

/// A future a read's caller hands it, boxed so a read names one type whatever it runs.
pub type Call<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// What a read asks for: the path, the app's cursor for a page after the first, and whether the
/// caller wants an app's surface rather than a read.
#[derive(Clone, Copy)]
pub struct ReadAsk<'a> {
    pub path: &'a str,
    pub app_cursor: Option<&'a str>,
    pub surface: bool,
}

/// What a read needs of its caller: running the action that reads, and the surface an app
/// publishes where the caller keeps one.
pub struct ReadHost<'a> {
    pub run: &'a (
            dyn Fn(String, ActionAddress, Map<String, Value>) -> Call<'a, Result<Value, Unresolved>>
                + Sync
        ),
    pub surface: &'a (dyn Fn(String) -> Call<'a, Option<Vec<u8>>> + Sync),
}

/// The provider that completed a read, and the published root when the
/// action itself read that root. Never taken from the action's output.
#[derive(serde::Serialize, serde::Deserialize)]
pub struct ReadSource {
    pub app: String,
    pub provider: String,
    pub root: Option<String>,
}

fn completed_source(
    value: &Value,
    owner: &str,
    address: &str,
    app: String,
    provider: String,
) -> Option<Box<ReadSource>> {
    if value.pointer("/update/state").and_then(Value::as_str) != Some("succeeded")
        || (owner.starts_with("tl:") && !super::kept_by(owner, &app))
    {
        return None;
    }
    let root = address
        .strip_prefix(&format!("tl:{app}:"))
        .filter(|id| address == owner && id.starts_with("root-") && !id.contains('/'))
        .map(str::to_owned);
    Some(Box::new(ReadSource {
        app,
        provider,
        root,
    }))
}

/// What reading a path came to.
pub enum Reading {
    Surface {
        path: String,
        app: String,
        surface: Vec<u8>,
    },
    /// The path names an action, which a read does not run.
    NamesAction,
    /// What the path names, said instead of read.
    Said(String),
    Resource {
        resource: Resource,
        outside: bool,
        /// The app and actual provider that completed this read, after window selection.
        read_by: Option<Box<ReadSource>>,
    },
    /// The answer the reader action gave, which failed.
    Failed(Value),
    /// Nothing reads it: where it resolved, for the caller to say why.
    NoReader(Box<Resolved>),
}

impl<P: ActionProvider + Sync + Clone + Send + 'static> Walk<P> {
    /// What reading `ask`'s path comes to, with the forms its caller reads programs by.
    ///
    /// # Errors
    /// The path did not resolve, or its reader could not be run.
    pub async fn read(
        &self,
        ask: ReadAsk<'_>,
        forms: Option<&dyn super::Forms>,
        host: &ReadHost<'_>,
    ) -> Result<Reading, Unresolved> {
        let parsed = Address::parse(ask.path).map_err(Unresolved::Said)?;
        if parsed.action.is_some() {
            return Ok(Reading::NamesAction);
        }
        // A segment written the way a program types a type (`tasks.Task`) is read as that type;
        // any other path never asks the task's programs.
        let mut forms = forms.filter(|_| {
            below_app(&parsed)
                .iter()
                .any(|segment| is_program_form(&segment.written()))
        });
        // A bare app answers what it publishes whether or not it runs: the signed package's
        // surface is what its types are read from before its first window.
        if ask.surface
            && below_app(&parsed).is_empty()
            && let Ok(AppRef::Installed { app_id, .. } | AppRef::Running { app_id, .. }) =
                self.app_ref(&app_of(&parsed)).await
            && let Some(surface) = (host.surface)(app_id.clone()).await
        {
            return Ok(Reading::Surface {
                path: app_of(&parsed),
                app: app_id,
                surface,
            });
        }
        // A path in Files reads the workspace's own folder, wherever its tree is kept: a file
        // by its path, or what a folder holds. A window of Files shows another device's folder,
        // which a path in the workspace does not name.
        let types = forms.map(|forms| forms as &dyn super::TypeNames);
        let mut resolved = if names_files(&app_of(&parsed)) {
            self.folder_resolved(&parsed, types, usize::MAX).await?
        } else {
            match self.resolve(&parsed, types).await {
                Ok((resolved, by_type)) => {
                    if !by_type {
                        forms = None;
                    }
                    resolved
                }
                Err(note) if note.is_note() => return Ok(Reading::Said(note.to_string())),
                Err(other) => return Err(other),
            }
        };
        // A typed read of an app, with no resource named, answers what the app publishes: the
        // surface its resources and actions are declared in.
        if ask.surface
            && resolved.node.is_none()
            && let Some(surface) = (host.surface)(resolved.app_id.clone()).await
        {
            return Ok(Reading::Surface {
                path: resolved.path.clone(),
                app: resolved.app_id.clone(),
                surface,
            });
        }
        let provider = resolved.provider.clone();
        let mut levels = std::mem::take(&mut resolved.levels);
        let Some((owner, reader)) = self.reader(&resolved, &mut levels).await? else {
            return Ok(Reading::NoReader(Box::new(resolved)));
        };
        let Some(arguments) = read_arguments(&resolved, &owner, &reader, ask.app_cursor) else {
            return Err(Unresolved::Said(format!(
                "{} reads in one piece; it takes no cursor",
                resolved.path
            )));
        };
        let pinned = parsed.segments.first().is_some_and(|app| app.pin.is_some());
        let (provider, reader) = self
            .for_window(&resolved.app_id, provider, reader, pinned)
            .await?;
        let value = (host.run)(provider.clone(), reader.address.clone(), arguments).await?;
        if value.pointer("/update/state").and_then(Value::as_str) == Some("failed") {
            return Ok(Reading::Failed(value));
        }
        // What a document says is whoever wrote it's, and what its provider says carries
        // content from outside is that when it is read by a path too: either reaches a model
        // behind the label, every page of it.
        let outside = value.get(UNTRUSTED).is_some() || reader.contract.reads_document();
        let output = value
            .pointer("/update/output/value")
            .cloned()
            .unwrap_or_default();
        let mut read = Resource::of(
            &output,
            &resolved.path,
            resolved
                .node
                .as_ref()
                .map(|node| node.resource_type.as_str()),
        );
        // A program reads what a listing showed, so the type it reads is the one the listing
        // named (`tasks.Task`), whether the app's own answer gave it or the node's kind did.
        if let (Some(forms), Some(kind)) = (forms, read.kind.clone())
            && let Some(form) = forms.kind(&kind)
        {
            read.kind = Some(form.to_owned());
        }
        Ok(Reading::Resource {
            resource: read,
            outside,
            read_by: completed_source(
                &value,
                &owner,
                &reader.address.resource,
                resolved.app_id,
                provider,
            ),
        })
    }

    /// The action that reads `resolved`, and the id of the resource that offers it: the
    /// target's own, or its nearest ancestor's, which takes the target as its `item`.
    async fn reader(
        &self,
        resolved: &Resolved,
        levels: &mut Levels,
    ) -> Result<Option<(String, ActionDescriptor)>, Unresolved> {
        if let Some(found) = reads_action(&resolved.actions) {
            let owner = resolved
                .node
                .as_ref()
                .map_or_else(|| found.address.resource.clone(), |node| node.id.clone());
            return Ok(Some((owner, found)));
        }
        for ancestor in resolved.chain.iter().rev().skip(1) {
            let level = self.level(&resolved.provider, &ancestor.id, levels).await?;
            if let Some(found) = reads_action(&level.own) {
                return Ok(Some((ancestor.id.clone(), found)));
            }
        }
        // The app's root resources: a notebook reads its pages. A read that names no item
        // answers a document whole, and a resource inside it is that read's to answer: a
        // listing that takes no item would answer every item with the whole document.
        //
        // Which root resource that is depends on the app's directory alone, so it is looked
        // for once an app's directory stands still: a path that no root resource reads
        // otherwise reads every one of them.
        let sweep = (resolved.provider.clone(), resolved.revision.clone());
        if self.reuse_records()
            && !sweep.1.is_empty()
            && let Some(known) = self
                .swept
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .get(&sweep)
                .cloned()
        {
            return Ok(known);
        }
        let root = if resolved.node.is_none() {
            self.app_root(&resolved.app_id, &resolved.provider, levels)
                .await?
        } else {
            self.level(&resolved.provider, "", levels).await?
        };
        let reading_item = |found: &ActionDescriptor| {
            resolved.node.is_none()
                || found
                    .params
                    .iter()
                    .any(|param| param.name.as_ref() == "item")
        };
        // The app's own root first: an app's directory publishes the workspace's documents, so
        // a document of a package the app's code uses may stand before the app's own. A read of
        // the app itself answers the app's own root resource.
        let own = |id: &str| super::kept_by(id, &resolved.app_id);
        let mut found = None;
        for own_first in [true, false] {
            for node in root
                .children
                .iter()
                .filter(|node| own(&node.id) == own_first)
            {
                let level = self.level(&resolved.provider, &node.id, levels).await?;
                if let Some(reading) = reads_action(&level.own)
                    .or_else(|| reads_action(&node.actions))
                    .filter(reading_item)
                {
                    found = Some((node.id.clone(), reading));
                    break;
                }
            }
            if found.is_some() {
                break;
            }
        }
        if self.reuse_records() && !sweep.1.is_empty() {
            let mut swept = self.swept.lock().unwrap_or_else(PoisonError::into_inner);
            if swept.len() >= SWEPT_READS {
                swept.clear();
            }
            swept.insert(sweep, found.clone());
        }
        Ok(found)
    }
}

/// The arguments `reader`, offered by `owner`, reads `resolved` with: the target as its `item`
/// when an ancestor reads it, the app's cursor, and as large a page as a paged read allows.
/// `None` when the app's cursor is one the reader takes no.
fn read_arguments(
    resolved: &Resolved,
    owner: &str,
    reader: &ActionDescriptor,
    app_cursor: Option<&str>,
) -> Option<Map<String, Value>> {
    let mut arguments = Map::new();
    let has = |name: &str| {
        reader
            .params
            .iter()
            .any(|param| param.name.as_ref() == name)
    };
    if let Some(node) = resolved.node.as_ref().filter(|node| node.id != owner)
        && let Some(param) = reader
            .params
            .iter()
            .find(|param| param.name.as_ref() == "item")
    {
        // A read that names an item by a reference takes the resource's own fields; one that
        // names it by its key takes the key the listing prints.
        arguments.insert(
            "item".into(),
            match param.ty {
                crate::ParamType::Object => serde_json::json!({
                    "id": node.id,
                    "kind": node.resource_type,
                    "label": node.label,
                }),
                // A chain's read names its item by the address it is an item of the chain at,
                // which is what a listing's row carries; a resource published under a bound id
                // goes by the key its id carries.
                _ => Value::String(if node.key == node.id {
                    node.id.clone()
                } else {
                    node.key.clone()
                }),
            },
        );
    }
    if let Some(cursor) = app_cursor {
        if has("cursor") {
            arguments.insert("cursor".into(), cursor.to_owned().into());
        } else {
            return None;
        }
    }
    // A paged read asks for as much as it allows.
    for param in &reader.params {
        if param.name.as_ref() == "pageSize"
            && param.required
            && !arguments.contains_key("pageSize")
        {
            let bound = param
                .schema
                .as_deref()
                .and_then(|schema| schema.get("maximum"))
                .and_then(Value::as_u64)
                .unwrap_or(64);
            arguments.insert("pageSize".into(), bound.into());
        }
    }
    Some(arguments)
}
