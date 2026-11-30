//! The layouts of the workspaces this device keeps, and the actions that read them and open and
//! close windows on them ([`LayoutActions`]): the one way a desktop page's shell, an agent's
//! "show this" and any other caller change a workspace's layout.
//!
//! A layout is read as the device's own read of the workspace's document, and a window opened or
//! closed on it is written as the device's own write: signed as the device and committed through
//! the workspace service's one commit path, so it is kept and carried to the workspace's other
//! devices as any of its writes is ([`tilo_workspace_service::device_documents`]). Whose window it
//! is, is the caller's: the person who asked, or the person an agent acts for.
//!
//! An agent's "show this" (its app's `open` on the application, or on a record of it) puts the
//! view on its person's layout through the same place, where every device of theirs shows it, and
//! starts nothing.

use std::sync::{Arc, Mutex};

use serde_json::{Map, Value, json};
use tilo_action_calls::{InvocationLog, Reservation};
use tilo_actions::remote::{
    APPLICATION_OPEN_ACTION, ActionCallError, ActionProvider, Caller, CataloguePage,
    CatalogueQuery, InvocationReceipt, InvocationState, InvokeArgument, InvokeRequest, Pending,
    ReceiptStatus, application_provider, application_provider_resource,
};
use tilo_actions::{ActionOutput, InvocationId, InvocationUpdate, ResourceSpec};
use tilo_desktop_model::WorkspaceId;
use tilo_desktop_model::ownership::{DESKTOP_APP, DESKTOP_DOCUMENT, DESKTOP_KIND};
use tilo_desktop_model::person_view::{self, PersonView};
use tilo_desktop_model::reading::{LayoutPlaceReading, LayoutReading, Naming, SHELL};
use tilo_lock::MutexRecover as _;
use tilo_peer_state::workspace_documents::{
    DeviceDocuments as _, DeviceWrites as _, DocumentRead, DocumentWriting,
};
use tilo_workspace_service::device_documents::{ServiceDocuments, ServiceWrites};

use super::workspaces::{ServiceWorkspaces, block_on_owned};

/// The provider the layout's actions are published under: a device's own, named apart from the
/// app it is listed under ([`APP`]), so a change made through it shows no window of its own, as a
/// change through `tilo.wifi` shows none.
pub const PROVIDER: &str = tilo_actions::remote::LAYOUT_PROVIDER;

/// The app the layout is listed under, whose grants decide what is asked of it, and which a
/// path names it by (`layout#place`).
pub const APP: &str = "so.tilo.layout";

/// The resource they are published on: the layout of the workspace the call is made in.
pub const RESOURCE: &str = tilo_actions::remote::LAYOUT_RESOURCE;

/// The layout of a workspace, as its actions publish it.
#[derive(tilo_resource::Row)]
#[row(kind = "so.tilo.layout", label = "Layout")]
struct LayoutRow;

/// What a caller asks of the layout of the workspace they call in, by the keys a reading of it
/// names windows by: each but `Read` is one [`tilo_desktop_model::layout::LayoutAction`], applied as the layout's
/// one writer applies it.
#[derive(Clone, Debug, PartialEq, tilo_resource::Effect)]
#[effect(operation = "so.tilo.layout")]
pub enum LayoutCall {
    /// Read the layout: the workspaces, strips and windows on it, the app and record each window
    /// shows, and the other workspaces the caller reaches here.
    #[effect(returns, kind = "read")]
    #[effect(icon = "layout-grid", keywords = "windows, desktop")]
    Read,
    /// Open a window of an app on the layout, as the caller's: beside the window in front, on the
    /// record it names or the app's own. A record a window shows already stays where it is.
    #[effect(kind = "undoable")]
    #[effect(icon = "app-window", keywords = "open window, show")]
    Place {
        #[param("The app the window shows, by its id")]
        app: String,
        #[param("The record the window shows; the app's own when empty")]
        record: Option<String>,
    },
    /// Close a window on the layout, everywhere it is shown. Its record stays in the workspace.
    #[effect(kind = "undoable")]
    #[effect(icon = "x", keywords = "close window")]
    Close {
        #[param("The window, by its key on the layout")]
        window: String,
    },
    /// Stand a window at a point on its workspace's canvas, as a drag that let it go there
    /// leaves it: one arranging step for the whole gesture.
    #[effect(kind = "undoable")]
    #[effect(icon = "app-window", keywords = "move window, drag")]
    Position {
        #[param("The window, by its key on the layout")]
        window: String,
        #[param("Its canvas x")]
        x: i64,
        #[param("Its canvas y")]
        y: i64,
    },
    /// Give a window a size on its workspace's canvas, as dragging its edge does.
    #[effect(kind = "undoable")]
    #[effect(icon = "app-window", keywords = "resize window")]
    Size {
        #[param("The window, by its key on the layout")]
        window: String,
        #[param("Its width in canvas pixels")]
        width: i64,
        #[param("Its height in canvas pixels")]
        height: i64,
    },
    /// Bring a window in front of its strip, and its workspace forward, as a press on its bar
    /// does.
    #[effect(kind = "undoable")]
    #[effect(icon = "app-window", keywords = "focus window")]
    Activate {
        #[param("The window, by its key on the layout")]
        window: String,
    },
}

/// The workspace's layout as this device has it.
enum LayoutHere {
    /// The layout document.
    Here(Box<automerge::AutoCommit>),
    /// This device keeps the workspace and has no layout: none was written yet.
    Unwritten,
    /// This device does not have it (yet): another device keeps it.
    Elsewhere,
}

/// The layouts of the workspaces `workspaces` keeps, read and written as this device.
pub(crate) struct DeviceLayouts {
    workspaces: Arc<ServiceWorkspaces>,
}

impl DeviceLayouts {
    pub(crate) const fn new(workspaces: Arc<ServiceWorkspaces>) -> Self {
        Self { workspaces }
    }

    /// The person this device is.
    pub(crate) fn device_person(&self) -> String {
        hex::encode(self.workspaces.device_cert().user_public_key)
    }

    /// The person `caller` is, as a layout names whose a window is: the person who called, or the
    /// person an agent acts for. A caller acting for nobody acts as this device's person.
    pub(crate) fn person_of(&self, caller: &Caller) -> String {
        let acting = caller.acting();
        acting
            .person_id()
            .or_else(|| acting.acted_for_person())
            .map_or_else(|| self.device_person(), ToOwned::to_owned)
    }

    /// `workspace`'s shared layout as this device has it now.
    fn layout(&self, workspace: &str) -> LayoutHere {
        let copies = self.workspaces.copies().clone();
        let read = ServiceDocuments::of(copies.clone()).read(
            workspace,
            DESKTOP_APP,
            DESKTOP_DOCUMENT,
            None,
        );
        match read {
            Ok(DocumentRead::Whole { bytes, .. }) => automerge::AutoCommit::load(&bytes)
                .map_or(LayoutHere::Elsewhere, |layout| {
                    LayoutHere::Here(Box::new(layout))
                }),
            // A workspace this device keeps has every layout written in it: none here is none.
            Ok(DocumentRead::Absent) => {
                let Some(id) = WorkspaceId::parse(workspace) else {
                    return LayoutHere::Elsewhere;
                };
                if block_on_owned(async move { copies.hosted_copy(id).await.is_some() }) {
                    LayoutHere::Unwritten
                } else {
                    LayoutHere::Elsewhere
                }
            }
            _ => LayoutHere::Elsewhere,
        }
    }

    /// Write `changes` into `workspace`'s layout as this device: the record is founded from them
    /// when the workspace holds none of it.
    fn write(&self, workspace: &str, changes: &[u8]) -> Result<(), String> {
        let written = ServiceWrites::of(self.workspaces.copies().clone()).write(
            workspace,
            changes,
            DocumentWriting {
                app: DESKTOP_APP,
                kind: Some(DESKTOP_KIND),
                record: DESKTOP_DOCUMENT,
            },
        );
        block_on_owned(written).map_err(|refusal| format!("the layout was not written: {refusal}"))
    }

    /// What `workspace` is called here, when it has a name.
    fn name(&self, workspace: &str) -> Option<String> {
        WorkspaceId::parse(workspace)
            .and_then(|id| self.workspaces.workspace(id))
            .map(|kept| kept.name)
            .filter(|name| !name.trim().is_empty())
    }

    /// Put a window of `app` (`(id, title)`) showing `document` (empty: the app's primary record)
    /// on `workspace`'s layout, as `person`'s, opened by the agent session `opened_by` names, and
    /// bring the window in front of its strip: what is in front is the person's, so the window it
    /// opened is written to their view of the layout. A record a window shows already is left where
    /// the people put it, and [`Self::show`] is what brings that window forward. A workspace this
    /// device keeps with no layout yet gets one; where another device keeps the layout, the view is
    /// asked for in its document ([`tilo_desktop_model::asked`]) and that device places it.
    ///
    /// # Errors
    /// The layout has no place for the window, or a write was refused.
    pub(crate) fn place(
        &self,
        workspace: &str,
        person: &str,
        (app, title, document): (&str, &str, &str),
        opened_by: Option<tilo_desktop_model::ownership::OpenedBy>,
    ) -> Result<(), String> {
        let layout = match self.layout(workspace) {
            LayoutHere::Here(layout) => *layout,
            LayoutHere::Unwritten => {
                // The name the workspace was founded with, never one made up here: the one its
                // governance holds, when this device's shell does not show it yet.
                let copies = self.workspaces.copies().clone();
                let name = self.name(workspace).or_else(|| {
                    WorkspaceId::parse(workspace).and_then(|id| {
                        block_on_owned(async move { copies.workspace_name(id).await })
                    })
                });
                let founded = founded_layout(workspace, &name.unwrap_or_default(), person)?;
                self.write(workspace, &founded.clone().save())?;
                founded
            }
            LayoutHere::Elsewhere => {
                let view = tilo_desktop_model::asked::AskedView {
                    app_id: app.to_owned(),
                    title: title.to_owned(),
                    document: document.to_owned(),
                    person: person.to_owned(),
                    opened_by,
                };
                let mut ask = tilo_desktop_model::record::founded(workspace)?;
                tilo_desktop_model::asked::ask(
                    &mut ask,
                    &format!("{person}:{app}:{document}"),
                    &view,
                )
                .map_err(|error| error.to_string())?;
                ask.commit_with(
                    automerge::transaction::CommitOptions::default().with_message(
                        tilo_desktop_model::shared_resource::housekeeping_message(person, &ask),
                    ),
                );
                return self.write(workspace, &ask.save());
            }
        };
        let action = tilo_desktop_model::layout::LayoutAction::OpenWindow {
            app: app.to_owned(),
            title: title.to_owned(),
            record: document.to_owned(),
            opened_by,
        };
        self.apply_to(workspace, &layout, person, &action)
            .map_err(|why| format!("{title}'s window is not on the person's layout: {why}"))
    }

    /// Make `action` of `workspace`'s layout as `person`'s: the daemon's write of it, which every
    /// shell showing the layout follows, and of the person's own view of it where the action brings
    /// a window in front. An action naming a window the layout no longer holds, or a layout this
    /// device does not have, is left as it is.
    ///
    /// # Errors
    /// The action names what the layout cannot do, or a write was refused.
    pub(crate) fn apply(
        &self,
        workspace: &str,
        person: &str,
        action: &tilo_desktop_model::layout::LayoutAction,
    ) -> Result<(), String> {
        let LayoutHere::Here(layout) = self.layout(workspace) else {
            return Ok(());
        };
        self.apply_to(workspace, &layout, person, action)
    }

    /// Make `action` of `layout`, `workspace`'s layout as this device has it, as `person`'s.
    fn apply_to(
        &self,
        workspace: &str,
        layout: &automerge::AutoCommit,
        person: &str,
        action: &tilo_desktop_model::layout::LayoutAction,
    ) -> Result<(), String> {
        // What a resource is shown as is the shell's to resolve, where what is published is: the
        // daemon's actions name windows of apps, never resources.
        let shows = |_: &str, _: &str| None;
        let applying = tilo_desktop_model::layout::Applying {
            by_the_person: true,
            author: person,
            shows: &shows,
            records: &[],
        };
        let view = self.view_record(workspace, person);
        let written =
            tilo_desktop_model::layout::apply_to_document(layout, &view, action, &applying, now())
                .map_err(|why| why.to_string())?;
        if let Some(change) = written.layout {
            self.write(workspace, &change)?;
        }
        match written.view {
            Some(change) => self.write_view(workspace, person, &change),
            None => Ok(()),
        }
    }

    /// Show the window of `app` that shows `document` on `workspace`'s layout as this device's
    /// person's: a layout showing none gets one placed, and the window showing it comes forward.
    /// Whether the layout showed it already.
    ///
    /// # Errors
    /// The layout has no place for the window, or a write was refused.
    #[cfg_attr(
        not(target_os = "linux"),
        expect(
            dead_code,
            reason = "a tilolang app's window is the person's layout's on Linux alone: every \
                      other platform launches a window process for it"
        )
    )]
    pub(crate) fn show(
        &self,
        workspace: &str,
        (app, title, document): (&str, &str, &str),
    ) -> Result<bool, String> {
        let person = self.device_person();
        let showing = self.showing(workspace, app, document);
        match showing {
            // The window the layout shows comes forward as one just placed does.
            Some(place) => self.apply(
                workspace,
                &person,
                &tilo_desktop_model::layout::LayoutAction::Activate { place },
            )?,
            None => {
                self.place(workspace, &person, (app, title, document), None)?;
            }
        }
        Ok(showing.is_some())
    }

    /// The window `workspace`'s layout shows `app`'s `document` in, where this device has the
    /// layout.
    #[cfg_attr(
        not(target_os = "linux"),
        expect(
            dead_code,
            reason = "used by [`Self::show`], which only a Linux launch asks"
        )
    )]
    fn showing(&self, workspace: &str, app: &str, document: &str) -> Option<u64> {
        let LayoutHere::Here(layout) = self.layout(workspace) else {
            return None;
        };
        showing_of(&layout, app, document)
    }

    /// Bring the window `place` in front in `person`'s own view of `workspace`'s layout, on
    /// `press`, the press they signed for it on a page: the change keeps the press, which makes
    /// it theirs on a device that is not their own, and the workspace admits it only as the one
    /// change that press was for. A window in front already, or one the layout here does not
    /// hold, is left as it is.
    ///
    /// # Errors
    /// The workspace refused the change as theirs.
    fn activate_pressed(
        &self,
        workspace: &str,
        person: &str,
        place: u64,
        press: &tilo_actions::remote::SignedCall,
    ) -> Result<(), String> {
        let LayoutHere::Here(layout) = self.layout(workspace) else {
            return Ok(());
        };
        let Some(desktop) = tilo_desktop_model::shared_resource::read(&layout, None) else {
            return Ok(());
        };
        let message =
            |doc: &automerge::AutoCommit| person_view::pressed_change_message(person, press, doc);
        let view = self.view_record(workspace, person);
        let Some(changes) =
            tilo_desktop_model::layout::written_view(&view, &desktop.tree, place, &message, now())
                .map_err(|why| why.to_string())?
        else {
            return Ok(());
        };
        let copies = self.workspaces.copies().clone();
        let (workspace, record, press) = (
            workspace.to_owned(),
            person_view::resource_of(person),
            press.clone(),
        );
        block_on_owned(async move {
            copies
                .own_record_write(
                    &workspace,
                    (DESKTOP_APP, Some(person_view::PERSON_VIEW_KIND), &record),
                    &changes,
                    Some(&press),
                )
                .await
        })
        .map_err(|refusal| format!("the window was not brought forward: {refusal}"))
    }

    /// The window that comes in front for `person` when `place` of `workspace`'s layout closes
    /// while it is in front in their view ([`PersonView::successor`]).
    fn successor(&self, workspace: &str, person: &str, place: u64) -> Option<u64> {
        let LayoutHere::Here(layout) = self.layout(workspace) else {
            return None;
        };
        let desktop = tilo_desktop_model::shared_resource::read(&layout, None)?;
        self.view(workspace, person).successor(&desktop.tree, place)
    }

    /// The people's view of `workspace`'s layout as `person` keeps it: the strip and group in
    /// front, the tab in front of each group.
    fn view(&self, workspace: &str, person: &str) -> PersonView {
        PersonView::read(&self.view_record(workspace, person))
    }

    /// `person`'s view of `workspace`'s layout as this device has the record: an empty one where
    /// they keep none yet, or this device does not have it.
    fn view_record(&self, workspace: &str, person: &str) -> automerge::AutoCommit {
        let copies = self.workspaces.copies().clone();
        let record = person_view::resource_of(person);
        let read = ServiceDocuments::of(copies).read(workspace, DESKTOP_APP, &record, None);
        match read {
            Ok(DocumentRead::Whole { bytes, .. }) => {
                automerge::AutoCommit::load(&bytes).unwrap_or_default()
            }
            _ => automerge::AutoCommit::new(),
        }
    }

    /// Write `changes` into `person`'s view of `workspace`'s layout as this device, under the
    /// record's own kind: the workspace refuses a view written as the shared layout.
    fn write_view(&self, workspace: &str, person: &str, changes: &[u8]) -> Result<(), String> {
        let record = person_view::resource_of(person);
        let written = ServiceWrites::of(self.workspaces.copies().clone()).write(
            workspace,
            changes,
            DocumentWriting {
                app: DESKTOP_APP,
                kind: Some(person_view::PERSON_VIEW_KIND),
                record: &record,
            },
        );
        block_on_owned(written).map_err(|refusal| format!("the view was not written: {refusal}"))
    }

    /// `workspace`'s layout as `caller` reads it: the layout, each window by the app and record it
    /// shows (`windows`), and the other workspaces they reach here (`workspaces`, each with its
    /// key and name). `title` names an app by its id. A layout this device does not have reads as
    /// an empty one.
    pub(crate) fn read(
        &self,
        workspace: &str,
        caller: &Caller,
        title: &dyn Fn(&str) -> String,
    ) -> Value {
        let desktop = match self.layout(workspace) {
            LayoutHere::Here(layout) => tilo_desktop_model::shared_resource::read(&layout, None),
            LayoutHere::Unwritten | LayoutHere::Elsewhere => None,
        };
        let mut windows = Vec::new();
        let reading = desktop
            .as_ref()
            .map_or_else(LayoutReading::default, |desktop| {
                // What is in front is the person's view of the layout, laid over the windows the
                // workspace shares: the shell frames the window they are looking at. The view is
                // laid on whatever it changes, and the group in front read off the result, so
                // the reading says where they are whether or not the layout already stood there.
                let mut tree = desktop.tree.clone();
                let view = self.view(workspace, &self.person_of(caller));
                let layout = WorkspaceId::parse(workspace);
                if let Some(id) = layout {
                    view.applied(&mut tree, id);
                }
                let front = layout
                    .and_then(|id| {
                        let held = tree.workspaces.iter().find(|held| held.id() == id)?;
                        tree.active_strip_for(held)
                    })
                    .and_then(|strip| tree.active_group.get(&strip).copied())
                    .map_or_else(String::new, |group| group.to_string());
                tilo_desktop_model::reading::of(
                    &tree,
                    front,
                    &Naming {
                        workspace: &|name: &str| name.trim().to_owned(),
                        row: &|name: &str, at: usize| {
                            let name = name.trim();
                            if name.is_empty() {
                                format!("Strip {}", at.saturating_add(1))
                            } else {
                                name.to_owned()
                            }
                        },
                    },
                    |tab, group| {
                        let app = tilo_desktop_model::apps::canonical_app_id(&tab.tile)
                            .map(String::from)
                            .unwrap_or_default();
                        let app_title = if app.is_empty() {
                            String::new()
                        } else {
                            title(&app)
                        };
                        let shown = tab.title.trim().to_owned();
                        let name = match (shown.is_empty(), app_title.is_empty()) {
                            (false, false) if shown != app_title => {
                                format!("{shown} — {app_title}")
                            }
                            (false, _) => shown.clone(),
                            (true, _) => app_title.clone(),
                        };
                        let record = desktop
                            .records
                            .iter()
                            .find(|(on, _)| *on == tab.id)
                            .map(|(_, record)| record.clone())
                            .unwrap_or_default();
                        windows.push(json!({
                            "key": tab.id.to_string(),
                            "app": app,
                            "app_title": app_title,
                            "record": record,
                        }));
                        LayoutPlaceReading {
                            key: tab.id.to_string(),
                            strip: group.to_string(),
                            shows: app,
                            shown_as: tab.view.clone(),
                            // What the window shows is its app's to draw, where its app runs.
                            resource: String::new(),
                            title: shown,
                            name,
                            pinned: tab.pinned,
                            leaving: false,
                            shell: SHELL.to_owned(),
                        }
                    },
                )
            });
        json!({
            "layout": reading,
            "windows": windows,
            "workspaces": self.reached(workspace, caller),
        })
    }

    /// The workspaces besides `workspace` that `caller` reaches here, each as `{key, name}`: every
    /// workspace kept here is this device's person's, and another member reaches only the one
    /// they called in.
    fn reached(&self, workspace: &str, caller: &Caller) -> Vec<Value> {
        if self.person_of(caller) != self.device_person() {
            return Vec::new();
        }
        let here = WorkspaceId::parse(workspace);
        self.workspaces
            .workspaces()
            .into_iter()
            .filter(|kept| Some(kept.id()) != here)
            .map(|kept| json!({ "key": kept.id().to_string(), "name": kept.name }))
            .collect()
    }
}

/// The time a change of the layout is made: seconds since the epoch, as its history entry says.
fn now() -> i64 {
    i64::try_from(tilo_clock::unix_now()).unwrap_or(i64::MAX)
}

/// The window `layout` shows `app`'s `document` in: the record's, by the app its window runs.
fn showing_of(layout: &automerge::AutoCommit, app: &str, document: &str) -> Option<u64> {
    let desktop = tilo_desktop_model::shared_resource::read(layout, None)?;
    desktop
        .records
        .iter()
        .find(|(tab, shown)| {
            shown == document
                && desktop.tree.tab(*tab).is_some_and(|tab| {
                    tilo_desktop_model::apps::canonical_app_id(&tab.tile)
                        .is_some_and(|shown| shown == app)
                })
        })
        .map(|(tab, _)| *tab)
}

/// The layout a workspace's first window is placed on: the workspace by its own id and one strip,
/// in the shape a shared layout is kept in ([`tilo_desktop_model::desktop_doc`]), on the founding
/// every copy of the record derives.
fn founded_layout(
    workspace: &str,
    name: &str,
    person: &str,
) -> Result<automerge::AutoCommit, String> {
    use tilo_desktop_model::{Layout, Strip, StripId, Workspace};
    let id = WorkspaceId::parse(workspace).unwrap_or_else(|| WorkspaceId::from_u128(1));
    let mut shown = Workspace::new(id, name);
    shown.strips = vec![Strip::new(StripId(1), "Main")];
    let tree = Layout {
        active: id,
        workspaces: vec![shown],
        ..Layout::default()
    };
    let mut doc = tilo_desktop_model::record::founded(workspace)?;
    tilo_desktop_model::desktop_doc::write_shared(
        &mut doc,
        &tree,
        &[],
        &[],
        &std::collections::BTreeMap::default(),
    );
    // The founding names the workspace's strips again where they were named otherwise.
    let message = tilo_desktop_model::shared_resource::claiming_renames(
        &doc,
        &automerge::transaction::Transactable::base_heads(&doc),
        tilo_desktop_model::shared_resource::housekeeping_message(person, &doc),
    );
    doc.commit_with(automerge::transaction::CommitOptions::default().with_message(message));
    Ok(doc)
}

/// How an app is named by its id: what a window of it is titled.
pub(crate) type Titles = Arc<dyn Fn(&str) -> String + Send + Sync>;

/// The layout's actions on this device's dispatch ([`LayoutCall`]), run as each caller.
pub(crate) struct LayoutActions {
    layouts: Arc<DeviceLayouts>,
    titles: Titles,
    log: Mutex<InvocationLog<Arc<Mutex<InvocationState>>>>,
}

impl LayoutActions {
    /// The actions on the layouts of the workspaces `workspaces` keeps, naming apps by `titles`.
    pub(crate) fn new(workspaces: Arc<ServiceWorkspaces>, titles: Titles) -> Self {
        Self {
            layouts: Arc::new(DeviceLayouts::new(workspaces)),
            titles,
            log: Mutex::default(),
        }
    }

    /// What the layout publishes, named in the language read now: built for each answer.
    fn resources() -> Vec<ResourceSpec> {
        let mut resource = tilo_resource::offer::<LayoutCall>(tilo_resource::typed_resource::<
            LayoutRow,
        >(RESOURCE, "Layout"));
        resource.app_id = Some(APP.to_owned());
        vec![resource]
    }

    /// What `request` asks, checked against the actions' parameters.
    fn admit(request: &InvokeRequest) -> Result<LayoutCall, ActionCallError> {
        let address = &request.target.address;
        if request.target.provider != PROVIDER || address.resource != RESOURCE {
            return Err(ActionCallError::UnknownAction);
        }
        let arguments = match &request.argument {
            InvokeArgument::Json(arguments) => arguments.clone(),
            InvokeArgument::None | InvokeArgument::Text(_) => Map::new(),
        };
        tilo_resource::decode::<LayoutCall>(
            &Self::resources(),
            RESOURCE,
            &address.action,
            &arguments,
        )
        .map_err(|error| ActionCallError::from_api(&error))
    }
}

/// Run `action` on `workspace`'s layout as `caller`: what it answers, or why it did not run.
fn run(
    layouts: &DeviceLayouts,
    titles: &Titles,
    (workspace, caller): (&str, &Caller),
    action: LayoutCall,
) -> Result<Option<Value>, String> {
    let person = layouts.person_of(caller);
    match action {
        LayoutCall::Read => Ok(Some(layouts.read(workspace, caller, titles.as_ref()))),
        LayoutCall::Place { app, record } => {
            let title = titles(&app);
            let record = record.unwrap_or_default();
            layouts
                .place(workspace, &person, (&app, &title, &record), None)
                .map(|()| None)
        }
        LayoutCall::Close { window } => {
            let place = window_key(&window)?;
            // Where it stood in front in the person's own view, the window beside it comes in
            // front there instead, as this device's change: a press that closed it signed the
            // close, not that.
            let next = layouts.successor(workspace, &person, place);
            layouts.apply(
                workspace,
                &person,
                &tilo_desktop_model::layout::LayoutAction::Close { place },
            )?;
            // The window closed whether or not their view takes the next one in front: on a
            // device not theirs, only a press of theirs changes it.
            if let Some(next) = next
                && let Err(refusal) = layouts.apply(
                    workspace,
                    &person,
                    &tilo_desktop_model::layout::LayoutAction::Activate { place: next },
                )
            {
                tracing::debug!(%refusal, "a window closed, the next not brought forward in its person's view");
            }
            Ok(None)
        }
        LayoutCall::Position { window, x, y } => {
            let place = window_key(&window)?;
            layouts
                .apply(
                    workspace,
                    &person,
                    &tilo_desktop_model::layout::LayoutAction::Position { place, x, y },
                )
                .map(|()| None)
        }
        LayoutCall::Size {
            window,
            width,
            height,
        } => {
            let place = window_key(&window)?;
            layouts
                .apply(
                    workspace,
                    &person,
                    &tilo_desktop_model::layout::LayoutAction::Size {
                        place,
                        width,
                        height,
                    },
                )
                .map(|()| None)
        }
        LayoutCall::Activate { window } => {
            let place = window_key(&window)?;
            // A window comes forward on its person's own word: a press they signed, or a call of
            // theirs that no app makes for them. An app's own call, a press nobody signed among
            // them, moves nobody's front window.
            let brought = match caller.signed_press() {
                Some(press) => layouts.activate_pressed(workspace, &person, place, press),
                None if caller.acting().app.is_some() => {
                    Err("a window comes forward only on a press its person signed".to_owned())
                }
                None => layouts.apply(
                    workspace,
                    &person,
                    &tilo_desktop_model::layout::LayoutAction::Activate { place },
                ),
            };
            // A press that brings nothing forward leaves the screen as it was: the refusal is
            // what says why, for whoever looks into a press that did nothing.
            if let Err(refusal) = &brought {
                tracing::warn!(
                    actor = ?caller.acting(),
                    action = "activate",
                    window = place,
                    %refusal,
                    "the layout refused to bring a window forward"
                );
            }
            brought.map(|()| None)
        }
    }
}

/// The window a caller names by its key on the layout.
fn window_key(window: &str) -> Result<u64, String> {
    window
        .parse()
        .map_err(|_| format!("{window} is no window on the layout"))
}

impl ActionProvider for LayoutActions {
    fn serves(&self, provider: &str) -> bool {
        provider == PROVIDER
    }

    fn published(&self) -> Vec<ResourceSpec> {
        Self::resources()
    }

    fn query(
        &self,
        _caller: &Caller,
        query: CatalogueQuery,
    ) -> Pending<Result<CataloguePage, ActionCallError>> {
        Pending::ready(Ok(CataloguePage::published(
            PROVIDER,
            &Self::resources(),
            &query,
        )))
    }

    fn invoke(
        &self,
        caller: &Caller,
        request: InvokeRequest,
    ) -> Pending<Result<InvocationReceipt, ActionCallError>> {
        let action = match Self::admit(&request) {
            Ok(action) => action,
            Err(error) => return Pending::ready(Err(error)),
        };
        let Some(workspace) = caller.workspace().map(ToOwned::to_owned) else {
            return Pending::ready(Err(ActionCallError::InvalidRequest {
                reason: "a layout is a workspace's: call it in one".to_owned(),
            }));
        };
        let id = request.invocation;
        let reservation = self.log.lock_recover().reserve(caller, &request);
        match reservation {
            Err(error) => return Pending::ready(Err(error)),
            Ok(Reservation::Admitted) => {
                let state = self.log.lock_recover().get(caller, &id).cloned();
                return Pending::ready(
                    state
                        .map(|state| state.lock_recover().receipt())
                        .ok_or(ActionCallError::UnknownInvocation),
                );
            }
            Ok(Reservation::Reserved) => {}
        }
        let state = Arc::new(Mutex::new(InvocationState::new(
            id,
            InvocationUpdate::Accepted { invocation: id },
        )));
        self.log.lock_recover().complete(&id, Arc::clone(&state));
        let (layouts, titles, caller) = (
            Arc::clone(&self.layouts),
            Arc::clone(&self.titles),
            caller.clone(),
        );
        let (done, answer) = tilo_actions::remote::pending();
        // The layout is read and written as the device, which waits on the workspace service:
        // never on the caller's thread.
        std::thread::spawn(move || {
            let update = match run(&layouts, &titles, (&workspace, &caller), action) {
                Ok(value) => InvocationUpdate::Succeeded {
                    invocation: id,
                    output: ActionOutput {
                        value,
                        resources: Vec::new(),
                    },
                },
                Err(reason) => InvocationUpdate::Failed {
                    invocation: id,
                    error: tilo_actions::ActionFailure {
                        code: "layout_unwritten".to_owned(),
                        message: reason,
                        details: None,
                        retryable: true,
                    },
                },
            };
            let receipt = {
                let mut state = state.lock_recover();
                *state = InvocationState::new(id, update);
                state.receipt()
            };
            done.complete(Ok(receipt));
        });
        answer
    }

    fn cancel(&self, _caller: &Caller, _id: &InvocationId) -> Pending<Result<(), ActionCallError>> {
        Pending::ready(Err(ActionCallError::NotCancellable {
            reason: "a layout change ends as it is asked".to_owned(),
        }))
    }

    fn observe(&self, caller: &Caller, id: &InvocationId) -> Option<InvocationState> {
        self.log
            .lock_recover()
            .get(caller, id)
            .map(|state| state.lock_recover().clone())
    }
}

/// The view an agent's `request` asks to be shown, when it is its app's `open` in `workspace`:
/// placed on the layout of the person the agent acts for, as the layout's `place` places it,
/// named as the agent session that opened it, answered once it is written. `None` for any other
/// request. `title` names an app by its id.
pub(super) fn show_on_layout(
    workspaces: &Arc<ServiceWorkspaces>,
    workspace: &str,
    (caller, request): (&Caller, &InvokeRequest),
    title: impl FnOnce(&str) -> String,
) -> Option<Pending<Result<InvocationReceipt, ActionCallError>>> {
    if request.target.address.action != APPLICATION_OPEN_ACTION {
        return None;
    }
    let (named, app) = application_provider(&request.target.provider)?;
    if named != workspace {
        return None;
    }
    let document = application_provider_resource(&request.target.provider)
        .unwrap_or_default()
        .to_owned();
    let (app, title) = (app.to_owned(), title(app));
    let opened_by = opened_by(caller, request);
    let layouts = DeviceLayouts::new(Arc::clone(workspaces));
    let person = layouts.person_of(caller);
    let (workspace, invocation) = (workspace.to_owned(), request.invocation);
    let (done, answer) = tilo_actions::remote::pending();
    // The layout is read and written as the device, which waits on the workspace service: never
    // on the caller's thread.
    std::thread::spawn(move || {
        let placed = layouts.place(&workspace, &person, (&app, &title, &document), opened_by);
        done.complete(Ok(InvocationReceipt {
            invocation,
            status: match placed {
                Ok(()) => ReceiptStatus::Completed {
                    output: tilo_actions::ActionOutput::default(),
                },
                Err(reason) => ReceiptStatus::Rejected {
                    error: ActionCallError::Unavailable { reason },
                },
            },
        }));
    });
    Some(answer)
}

/// The agent session that opens a window for `request`: what the window's mark says beside it.
fn opened_by(
    caller: &Caller,
    request: &InvokeRequest,
) -> Option<tilo_desktop_model::ownership::OpenedBy> {
    caller.acting().agent_id()?;
    let session = request
        .context
        .as_ref()
        .and_then(|context| context.group.as_ref())
        .filter(|group| group.kind == tilo_actions::context::AGENT_SESSION_GROUP);
    // The session the call is a step of, as the request names it; the agent's own acting
    // session where the caller keeps one (a run this device admitted with its execution).
    let run = session.map_or_else(
        || caller.agent_session().map(|session| session.id),
        |group| Some(group.id.clone()),
    )?;
    // What the agent called the step that opened it, in its own words: never its session's
    // name, which the mark says already.
    let title = session
        .and_then(|group| group.label.as_deref())
        .and_then(|label| {
            tilo_actions::context::one_line(label, tilo_actions::context::MAX_LABEL_CHARS)
        })
        .filter(|title| request.said_session_name().as_deref() != Some(title.as_str()))
        .unwrap_or_default();
    Some(tilo_desktop_model::ownership::OpenedBy {
        run,
        agent: caller
            .acting()
            .member_id()
            .filter(|member| member.is_agent())?
            .clone(),
        label: caller
            .clone()
            .in_session_of(request)
            .agent_called()
            .unwrap_or_default()
            .to_owned(),
        title,
    })
}
