//! A Browser window can outlive its daemon. The original shell holds one
//! anonymous file per mapped window. Only the store writes the file, from a
//! committed, ordinary page of this device's person. It never holds the
//! document, its history, children, engine state or inputs.

mod lifetime;
mod memory;
pub use memory::PAGE_MEMORY_BYTES;

use std::collections::BTreeMap;
use std::fs::File;
use std::sync::{Arc, Mutex, Weak};

use collab_types::store::{Cell, Indexed, Resource, Value, wire::Command};
use lifetime::{Attachment, Provisional};
use memory::{Memory, Saved};
use serde::{Deserialize, Serialize};
use tilo_actions::remote::{Caller, ResourceAddress, ResourceReads};
use tilo_app_id::apps::BROWSER;
use tilo_broker_core::services::{Decided, ResourceRequestContext};
use tilo_lock::MutexRecover as _;
use tilo_resource_store::{Stamp, Store, Written};

use super::{DeviceReader, HostedWorkspace, Workspaces};
use crate::workspaces::MemberDevice;

const ROOT: &str = "tl.so.tilo.browser.Browser";
const PAGE: &str = "tl.so.tilo.browser.Page";
const REFUSED: &str = "this window has no ordinary page to resume";

/// The authenticated shell's original launch and window, on this start of
/// the device service. A new connection alone does not change the epoch.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PageWindow {
    pub workspace: String,
    pub item: String,
    pub instance: u64,
    pub launcher: u32,
    pub started: u64,
    pub person: [u8; 32],
    pub epoch: u64,
}

impl PageWindow {
    fn root(&self) -> Result<&str, &'static str> {
        if self.instance == 0
            || self.launcher == 0
            || self.started == 0
            || !runtime_portal::process_link::page_item(&self.item)
        {
            return Err("the page does not name a live window item");
        }
        self.item
            .split_once('/')
            .map(|(root, _)| root)
            .ok_or("the page has no root")
    }

    fn address(&self, record: &str) -> ResourceAddress {
        ResourceAddress {
            workspace: self.workspace.clone(),
            app: BROWSER.into(),
            record: record.into(),
        }
    }
}

/// The only data carried from the old page. Profile markers are checked
/// explicitly on every capture and reconstituted as ordinary values.
#[derive(Serialize, Deserialize)]
struct Reading {
    order: String,
    url: String,
    title: String,
    muted: bool,
    zoom_level: f64,
}

fn text<'a>(row: &'a Indexed, name: &str) -> Option<&'a str> {
    row.fields.get(name)?.one()?.as_text()
}

impl Reading {
    fn valid(&self) -> bool {
        if self.order.is_empty()
            || self.order.len() > 1024
            || self.title.len() > 4096
            || !(0.25..=5.0).contains(&self.zoom_level)
            || self.url.len() > 16_384
            || self
                .url
                .chars()
                .any(|c| c.is_whitespace() || c.is_control())
            || self.url.contains('\\')
        {
            return false;
        }
        let Some((scheme, rest)) = self.url.split_once("://") else {
            return false;
        };
        let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
        (scheme.eq_ignore_ascii_case("https") || scheme.eq_ignore_ascii_case("http"))
            && !authority.is_empty()
            && !authority.contains('@')
            && tilo_net::Url::parse(&self.url).is_ok_and(|url| {
                url.host().is_some() && url.username().is_empty() && url.password().is_none()
            })
    }

    fn of(store: &Store, window: &PageWindow) -> Result<Self, &'static str> {
        let owner = hex::encode(window.person);
        let device = DeviceReader(Some(window.person));
        let row = store
            .get(PAGE, &window.item, &super::may_read(&owner, device))
            .ok_or("the local page is absent or unreadable")?;
        let root = window.root()?;
        if row.parent.as_deref() != Some(root)
            || row.fields.contains_key(collab_types::touch::STANDS_IN)
            || !has_root(store, root, &window.person)
        {
            return Err("the page does not belong to the current Browser root");
        }
        if !collab_types::stays_on_device(&row.doc)
            || !device.permits_document(store.index(), &row.doc)
            || store.author_person(PAGE, &window.item).as_ref() != Some(&owner)
        {
            return Err("the page's local author could not be verified");
        }
        if !ordinary(row) {
            return Err("the page has no ordinary profile");
        }
        let (Value::Bool(muted), Value::Float(zoom_level)) =
            (row.scalar("muted"), row.scalar("zoom_level"))
        else {
            return Err("the page has no typed playback and zoom settings");
        };
        let reading = Self {
            order: row.order.clone().ok_or("the page has no placement")?,
            url: text(row, "url")
                .ok_or("the page has no committed address")?
                .to_owned(),
            title: text(row, "title")
                .ok_or("the page has no title field")?
                .to_owned(),
            muted,
            zoom_level,
        };
        reading
            .valid()
            .then_some(reading)
            .ok_or("the current page is outside the retention limits")
    }

    fn making(self, window: &PageWindow) -> Result<Command, String> {
        if !self.valid() {
            return Err(REFUSED.into());
        }
        let fields = [
            ("url", Value::Text(self.url)),
            ("title", Value::Text(self.title)),
            ("muted", Value::Bool(self.muted)),
            ("zoom_level", Value::Float(self.zoom_level)),
            ("private_window", Value::Bool(false)),
            ("visitor", Value::Bool(false)),
            ("paused", Value::Bool(false)),
            ("account", Value::Text(String::new())),
        ]
        .into_iter()
        .map(|(key, value)| (key.to_owned(), Cell::One(value)))
        .collect();
        Ok(Command::Put {
            kind: PAGE.into(),
            id: window.item.clone(),
            resource: Resource {
                parent: Some(window.root()?.into()),
                order: Some(self.order),
                fields,
                ..Resource::default()
            },
            // This is a resource's making, with no invocation, press or
            // signed action borrowed from the old window.
            stamp: Stamp {
                verb: tilo_actions::CREATE_ACTION.into(),
                acted_for: Some(hex::encode(window.person)),
                ..Stamp::default()
            },
        })
    }
}

fn has_root(store: &Store, root: &str, person: &[u8; 32]) -> bool {
    store
        .get(
            ROOT,
            root,
            &super::may_read(&hex::encode(person), DeviceReader(Some(*person))),
        )
        .is_some_and(|row| row.parent.is_none())
}

fn ordinary(row: &Indexed) -> bool {
    text(row, "account") == Some("")
        && ["private_window", "visitor", "paused"]
            .iter()
            .all(|name| matches!(row.fields.get(*name), Some(Cell::One(Value::Bool(false)))))
}

/// The workspace follows this page for the pinned launcher's lifetime,
/// even when its shell link is being replaced.
pub struct RetainedPage {
    window: PageWindow,
    surface: [u8; 32],
    device: Arc<MemberDevice>,
    workspace: Weak<tokio::sync::Mutex<HostedWorkspace>>,
    attached: Mutex<Option<Attachment>>,
}

impl RetainedPage {
    fn install(
        self: Arc<Self>,
        resources: &mut super::Resources,
        restore: bool,
    ) -> Result<Arc<Self>, String> {
        // The shell may learn an item before the first committed row.
        // Register it with empty memory until an ordinary row arrives.
        let reading = Reading::of(&resources.store_mut(), &self.window);
        let result = match reading {
            Ok(reading) => self.publish(reading),
            Err(stage) if restore => Err(stage.to_owned()),
            Err(stage) => {
                tracing::debug!(stage, "the window has no committed ordinary page yet");
                Ok(())
            }
        };
        if let Err(reason) = result {
            let attachment = self.attached.lock_recover().take();
            if let Some(mut slot) = attachment {
                if slot.memory.clear().is_err() {
                    tracing::warn!("the rejected page no longer owns its memory");
                }
                if let Some(pending) = slot.provisional.take() {
                    pending.discard(resources, &self.window);
                }
            }
            return Err(reason);
        }
        resources
            .pages
            .0
            .insert(self.window.item.clone(), Arc::clone(&self));
        Ok(self)
    }

    fn publish(&self, reading: Reading) -> Result<(), String> {
        let saved = Saved {
            window: self.window.clone(),
            surface: self.surface,
            reading,
        };
        let mut memory = self.attached.lock_recover();
        let result = memory
            .as_mut()
            .ok_or("the window is no longer attached")?
            .memory
            .publish(&saved, &self.device);
        drop(memory);
        result
    }

    pub(super) fn refresh(self: &Arc<Self>, store: &Store, declared: &BTreeMap<String, [u8; 32]>) {
        if declared.get(BROWSER) == Some(&self.surface)
            && let Ok(reading) = Reading::of(store, &self.window)
            && self.publish(reading).is_err()
        {
            self.closed();
        }
    }
}

/// One watch per item, independent of the authenticated shell link.
#[derive(Default)]
pub(super) struct Pages(BTreeMap<String, Arc<RetainedPage>>);

impl Pages {
    fn replace(
        &mut self,
        window: &PageWindow,
        memory: &mut Memory,
    ) -> Result<Option<Provisional>, String> {
        let Some(old) = self.0.get(&window.item) else {
            memory.clear()?;
            return Ok(None);
        };
        let mut attached = old.attached.lock_recover();
        if old.window != *window
            || attached
                .as_ref()
                .is_none_or(|prior| !prior.memory.same_file(memory))
        {
            return Err("the existing page belongs to another attachment".into());
        }
        // Serialize a simultaneous close against the ownership change.
        memory.clear()?;
        let pending = attached.take().and_then(|mut old| old.provisional.take());
        drop(attached);
        self.0.remove(&window.item);
        Ok(pending)
    }

    /// Read changes against the same index as the write. In a batch a later
    /// change can depend on an earlier one. If its paths cannot be resolved
    /// yet, invalidate everything the affected document could contain.
    pub(super) fn invalidate(
        &mut self,
        store: &Store,
        writes: &[Written],
    ) -> Result<Vec<Arc<RetainedPage>>, String> {
        if self.0.is_empty() {
            return Ok(Vec::new());
        }
        let mut changed = BTreeMap::<String, bool>::new();
        for write in writes {
            if collab_types::store_content_resource(&write.doc).is_some() {
                continue;
            }
            let empty;
            let doc = if let Some(doc) = store.document(&write.doc) {
                doc
            } else {
                empty = automerge::Automerge::new();
                &empty
            };
            if let Some(touched) = collab_types::touch::touches(doc, &write.doc, &write.change) {
                for (id, touch) in touched.resources {
                    if self.0.contains_key(&id)
                        && (touch.made
                            || touch.removed
                            || touch.placed
                            || touch.retyped_from.is_some()
                            || touch.fields.iter().any(|field| {
                                matches!(
                                    field.as_str(),
                                    "private_window"
                                        | "visitor"
                                        | "paused"
                                        | "account"
                                        | "url"
                                        | "title"
                                        | "muted"
                                        | "zoom_level"
                                        | collab_types::touch::STANDS_IN
                                )
                            }))
                    {
                        *changed.entry(id).or_default() |= touch.removed;
                    }
                }
            } else {
                for id in self.0.keys() {
                    if store
                        .index()
                        .get(PAGE, id)
                        .is_none_or(|row| row.doc == write.doc)
                    {
                        changed.entry(id.clone()).or_default();
                    }
                }
            }
        }
        let mut refresh = Vec::new();
        for (item, removed) in changed {
            let Some(page) = self.0.get(&item).cloned() else {
                continue;
            };
            let mut slot = page.attached.lock_recover();
            let Some(memory) = slot.as_mut() else {
                continue;
            };
            memory.memory.clear()?;
            if removed {
                *slot = None;
            }
            drop(slot);
            if removed {
                self.0.remove(&item);
            } else {
                refresh.push(page);
            }
        }
        Ok(refresh)
    }
}

impl Workspaces {
    /// Follow this exact Browser window, after its launcher and ticket have
    /// been admitted by the seat. Only a different service start can use
    /// the signed in-memory reading to make the missing local record.
    pub async fn retain_page(
        &self,
        window: PageWindow,
        memory: File,
        restore: bool,
        reads: Arc<dyn ResourceReads>,
    ) -> Result<Arc<RetainedPage>, String> {
        let mut memory = Memory::new(memory)?;
        let device = self
            .member_identity()
            .map_err(|_| "the page has no active device identity")?;
        let root = window.root()?;
        let person =
            Caller::authenticated(window.person, device.device()).in_workspace(&window.workspace);
        if device.cert.user_public_key != window.person
            || self.device_reader(&person).0 != Some(window.person)
        {
            return Err("the page is outside the local person's scope".into());
        }
        let caller = person.clone().through_app(BROWSER);
        for record in [root, &window.item] {
            reads
                .may_read(&caller, &window.address(record))
                .await
                .map_err(|_| "the Browser record read was not authorized")?;
        }

        let surfaces = &self.inner.host.surfaces;
        let surface = surfaces
            .hash_of(BROWSER)
            .ok_or("the Browser surface is unavailable")?;
        let making = if restore {
            let mut saved = memory.read(&device)?;
            let previous = saved.window.epoch;
            saved.window.epoch = window.epoch;
            if saved.window != window {
                return Err("the saved page belongs to a different window or launch".into());
            }
            if saved.surface != surface {
                return Err("the Browser schema changed since the window opened".into());
            }
            if previous == window.epoch {
                None
            } else {
                let context =
                    ResourceRequestContext::authenticated(BROWSER, &window.workspace, person)
                        .of_app_process()
                        .decided_at(window.address(&window.item))
                        .writing_kinds(surfaces.writes_kinds_of(BROWSER))
                        .deciding_with(reads, caller);
                Some(
                    context
                        .decide(saved.reading.making(&window)?)
                        .await
                        .map_err(|_| "the Browser record change was not authorized")?,
                )
            }
        } else {
            None
        };

        let state = self
            .workspace(&window.workspace)
            .await
            .map_err(|_| "the window's workspace is unavailable")?;
        let mut hosted = state.lock().await;
        drop(self.store_of(&mut hosted));
        self.page_authority(&hosted, &device, surface)?;
        let present = hosted
            .resources
            .store_mut()
            .index()
            .kind_anywhere(&window.item);
        // Retiring the earlier owner and clearing its exact memory slot
        // precedes even a refused same-daemon reattachment. A missing or
        // protected item must stay unavailable across the next restart.
        let mut provisional = hosted.resources.pages.replace(&window, &mut memory)?;
        if present.as_deref().is_some_and(|kind| kind != PAGE) {
            return Err("the item is no longer a Browser page".into());
        }
        if restore && present.is_none() {
            let making = making.ok_or("the current daemon no longer holds this page")?;
            provisional = Some(self.make_retained_page(&mut hosted, &device, &window, making)?);
        }
        let page = Arc::new(RetainedPage {
            window,
            surface,
            device,
            workspace: Arc::downgrade(&state),
            attached: Mutex::new(Some(Attachment {
                memory,
                provisional,
                watching: None,
            })),
        });
        let installed = page.install(&mut hosted.resources, restore);
        drop(hosted);
        installed
    }

    /// The workspace must still run this declaration and admit this
    /// device and Browser's own writes. Earlier installed schemas are
    /// kept for reading history and cannot authorize a new page.
    fn page_authority(
        &self,
        hosted: &HostedWorkspace,
        device: &MemberDevice,
        surface: [u8; 32],
    ) -> Result<(), &'static str> {
        let peer = hosted.peer();
        let now = tilo_clock::wall();
        let app = peer
            .governance()
            .app_version(BROWSER)
            .ok_or("the workspace has no active Browser version")?;
        if app.release.pending.is_some()
            || app
                .release
                .surface_hash()
                .is_some_and(|hash| hash != surface)
            || hosted.resources.declared.get(BROWSER) != Some(&surface)
            || self.inner.host.surfaces.kept_on_device(BROWSER, PAGE) != Some(true)
        {
            return Err("the installed Browser schema is not current and device-only");
        }
        if !peer.permissions(device.device(), now).is_ok_and(|access| {
            tilo_action_policy::roles::app_keeps_its_records(
                &access.policy,
                BROWSER,
                &tilo_action_policy::Context::at_time(now),
            )
        }) {
            return Err("the device or Browser has no active workspace grant");
        }
        drop(peer);
        let store = hosted.resources.store_mut();
        let declared = store.schema().get(ROOT).is_some_and(|root| {
            root.nested
                .iter()
                .any(|(field, kind)| field == "pages" && kind == PAGE)
        }) && store.reads_by_author_rule(PAGE);
        drop(store);
        declared
            .then_some(())
            .ok_or("the Browser schema has no author-only page collection")
    }

    /// Apply the app's freshly decided making through the same attribution,
    /// schema, reader placement and admission as any local write. Reject the
    /// entire draft before keeping anything if any part would leave RAM.
    fn make_retained_page(
        &self,
        hosted: &mut HostedWorkspace,
        device: &MemberDevice,
        window: &PageWindow,
        decided: Decided,
    ) -> Result<Provisional, String> {
        let (context, mut command) = decided.into_parts();
        let press_ran = |press: &_| self.press_ran(press);
        super::stamp_resource_write(
            &context,
            &self.inner.host.surfaces,
            &window.workspace,
            &mut command,
            device,
            (true, &press_ran),
        )
        .map_err(|_| "the Browser page author was not admitted")?;
        let writes = {
            let mut store = self.store_of(hosted);
            if !has_root(&store, window.root()?, &window.person) {
                return Err("the window's Browser root is unavailable".into());
            }
            if store.index().kind_anywhere(&window.item).is_some()
                || store.readers_of(PAGE, &window.item).is_some()
            {
                return Err("the item is already present or was removed".into());
            }
            let draft = tilo_resource_store::wire::draft(&mut store, command);
            drop(store);
            draft.map_err(|_| "the Browser store refused the page draft")?
        };
        let [write] = writes.as_slice() else {
            return Err("the Browser page draft does not make one item".into());
        };
        if !collab_types::stays_on_device(&write.doc)
            || !write.change.deps().is_empty()
            || collab_types::Readers::parse(&write.readers)
                != Some(collab_types::Readers::Device(window.person))
        {
            return Err("the page draft has no separate local document for this author".into());
        }
        self.check_unless_taken_whole(hosted, device.device(), &writes, None)
            .map_err(|_| "the Browser page change was not admitted")?;
        hosted
            .resources
            .keep_here(&writes, device.device())
            .map_err(|_| "the Browser page could not be kept in memory")?;
        Ok(Provisional {
            doc: write.doc.clone(),
            change: write.change.hash(),
        })
    }
}
