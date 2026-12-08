//! A record of the workspace the person is in, as a session service: one resource every member
//! reads, published for a tilolang view, an agent and a script whether or not the app that shows
//! it is open. The reading is the record's own fields, and its actions are the record's own verbs,
//! carried out by the device's daemon, which decides each as the record's kind says.
//!
//! Two records are published so:
//!
//! - the workspace's contact directory (`contacts:tilo.contacts.identities`), which Contacts
//!   keeps and Mail, Calendar and Messages address (`tilo_contact_directory`); its people are
//!   everyone's, and the workspace's grants on Contacts' node decide each change;
//! - the workspace's backup plans (`backups:tilo.backups.plans`), which its devices run and only
//!   its owner and administrators set (`tilo_workspace_service::workspaces::backups`).
//!
//! The record is the workspace's, opened at the grants of the workspace the person is in. No
//! member keeps one of their own.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;

use serde_json::{Map, Value};
use tilo_actions::{ActionAddress, ActionInvoker, ApiError, ResourceSpec};
use tilo_resource::{Resource, SharedResource as _};
use tilo_service::{Service, Started};
use tilo_session_client::daemon_documents::DaemonShell;
use tilo_session_core::desktop::state::DesktopHandle;

use crate::followed_resource::FollowedResource;

/// Which record of the workspace is published, and as what.
pub(crate) struct Published {
    /// The resource it is published as: the type itself, under the app that keeps it.
    pub(crate) resource: &'static str,
    /// The label a reader sees for it.
    pub(crate) label: &'static str,
    /// The app that keeps it, and its id in the workspace.
    pub(crate) app: &'static str,
    pub(crate) id: fn() -> String,
    /// What it reads as before it was read here: its list empty, so a view reads its
    /// fields as absent rather than failing on one.
    pub(crate) empty: fn() -> Value,
    /// What a reader is told while it is not read here.
    pub(crate) unread: &'static str,
}

/// The workspace's contact directory.
pub(crate) const CONTACTS: Published = Published {
    resource: "contacts:tilo.contacts.identities",
    label: "Contacts",
    app: tilo_contact_directory::ContactDirectory::OWNER,
    id: || collab_types::workspace_document_id(tilo_contact_directory::ContactDirectory::KIND),
    empty: || serde_json::json!({ "people": [] }),
    unread: "the workspace's contacts are not read here now",
};

/// The workspace's backup plans.
pub(crate) const BACKUP_PLANS: Published = Published {
    resource: "backups:tilo.backups.plans",
    label: "Backups",
    app: tilo_workspace_service::workspaces::backups::PLANS.0,
    id: || {
        tilo_workspace_service::workspaces::backups::PLANS
            .1
            .to_owned()
    },
    empty: || serde_json::json!({ "plans": [] }),
    unread: "the workspace's backups are not read here now",
};

/// A record of the workspace, of the type `R`, as this session publishes it.
pub(crate) struct WorkspaceRecord<R: Resource> {
    published: &'static Published,
    /// The device's daemon, where the record is read and its actions run.
    daemon: DaemonShell,
    /// The layout, where the workspace the person is in and its grants are read.
    handle: DesktopHandle,
    /// Who sits here: whose changes they are, and whose grants are read.
    person: String,
    /// Wakes the session's loop when a change to the record lands.
    wake: tilo_service::Wake,
    /// Each workspace's record, followed from the first read and kept at the grants it was
    /// followed with: a workspace whose grants changed has it followed again.
    open: RefCell<BTreeMap<String, FollowedResource<R>>>,
    /// The resource published last, and the reading it was built at.
    spec: RefCell<Option<(u64, ResourceSpec)>>,
    /// The reading last published, so a move is told once.
    seen: Cell<u64>,
}

impl<R: Resource> WorkspaceRecord<R> {
    /// The record `published` names, read and changed as the person `person` wherever `handle`
    /// says they are, waking the session's loop through `wake` when a change lands.
    pub(crate) fn new(
        published: &'static Published,
        daemon: DaemonShell,
        handle: DesktopHandle,
        person: &str,
        wake: tilo_service::Wake,
    ) -> Self {
        Self {
            published,
            daemon,
            handle,
            person: person.to_owned(),
            wake,
            open: RefCell::new(BTreeMap::new()),
            spec: RefCell::new(None),
            seen: Cell::new(0),
        }
    }

    /// The workspace the person is in.
    fn workspace(&self) -> Option<String> {
        self.handle
            .read(|tree| tree.active_workspace().map(|held| held.id().to_string()))
    }

    /// The record of the workspace the person is in, followed where it is not: its first state
    /// while the workspace keeps none, which the workspace founds when it is first changed (a
    /// first backup plan, a first contact). `None` while it was not read yet.
    fn record(&self) -> Option<FollowedResource<R>> {
        let workspace = self.workspace()?;
        let mut open = self.open.borrow_mut();
        let followed = open.entry(workspace.clone()).or_insert_with(|| {
            FollowedResource::follow(
                &self.daemon,
                (&workspace, self.published.app, &(self.published.id)()),
                &self.person,
                std::sync::Arc::clone(&self.wake),
            )
        });
        followed.held().is_some().then(|| followed.clone())
    }

    /// What the record reads as now, as a view of another language reads it. `None` while it was
    /// not read yet.
    fn reading(&self) -> Option<Value> {
        let record = self.record()?;
        Some(tilo_resource::read::reading::<R>(&*record.get()))
    }

    /// The reading as the record's resource publishes it: its actions, each the record's own.
    fn resource(&self) -> ResourceSpec {
        let Published {
            resource,
            label,
            unread,
            ..
        } = *self.published;
        let Some(record) = self.record() else {
            return tilo_resource::resource::unreadable_parts::<R>(resource, label, unread);
        };
        let revision = record.revision();
        if let Some((at, published)) = self.spec.borrow().as_ref()
            && *at == revision
        {
            return published.clone();
        }
        let published = tilo_resource::publish::<R>(resource, label, &*record.get());
        *self.spec.borrow_mut() = Some((revision, published.clone()));
        published
    }

    /// Carry out `action` on the record as `invoker`.
    fn act(
        &self,
        invoker: &ActionInvoker,
        resource: &str,
        action: &str,
        arguments: &Map<String, Value>,
    ) -> Result<Started, ApiError> {
        let address = ActionAddress::new(resource, action);
        if resource != self.published.resource {
            return Err(ApiError::Unknown(address));
        }
        let record = self.record().ok_or_else(|| ApiError::Unavailable {
            code: "unavailable".to_owned(),
            reason: self.published.unread.to_owned(),
        })?;
        // The arguments are bound here first, so a call that cannot bind says why before it
        // reaches the daemon.
        tilo_resource::resource::build_action::<R>(
            action,
            arguments,
            tilo_resource::origin_now_ms(),
        )
        .map_err(ApiError::InvalidArguments)?;
        record
            .invoke_as(invoker, action, arguments.clone())
            .map_err(ApiError::Failed)?;
        Ok(Started::Done(tilo_actions::ActionOutput::default()))
    }
}

impl<R: Resource> Service for WorkspaceRecord<R> {
    fn resources(&self) -> Vec<ResourceSpec> {
        vec![self.resource()]
    }

    fn read(&self, resource: &str) -> Option<Value> {
        (resource == self.published.resource)
            .then(|| self.reading().unwrap_or_else(self.published.empty))
    }

    fn invoke(
        &mut self,
        resource: &str,
        action: &str,
        arguments: &Map<String, Value>,
    ) -> Result<Started, ApiError> {
        let invoker = ActionInvoker::member(tilo_actions::MemberId::person(self.person.clone()));
        self.act(&invoker, resource, action, arguments)
    }

    fn invoke_as(
        &mut self,
        invoker: &ActionInvoker,
        resource: &str,
        action: &str,
        arguments: &Map<String, Value>,
    ) -> Result<Started, ApiError> {
        self.act(invoker, resource, action, arguments)
    }

    /// Whose changes the record's are: the person sitting here, through whichever app asked.
    fn person_at_this_device(&self) -> Option<&str> {
        Some(&self.person)
    }

    /// What moved in the record, from this device or another: the reading is published again.
    fn poll(&mut self) -> bool {
        let Some(record) = self.record() else {
            return false;
        };
        let revision = record.revision();
        let was = self.seen.replace(revision);
        was != revision
    }
}
