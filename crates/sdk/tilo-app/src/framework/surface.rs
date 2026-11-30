//! The contract a custom widget implements to be a window's content over its
//! record: the record's state is presented to it, a capture stages it, and
//! everything else is the toolkit's `Widget` contract.

use std::cell::RefCell;
use std::rc::{Rc, Weak};

use collab_types::presence::PresencePayload;
use tilo_resource::Resource;
use tilo_ui_base::host_operation::{ResourceOperation, ResourceOperationStart, ResourceOperations};
use tilo_ui_base::presence::PresenceKey;
use tilo_ui_base::{widget::AppModel, widget::ModelPath};
use tilo_ui_base::{widget::Decorator, widget::Widget};
use ui_app::automerge::transaction::Transactable as _;
use ui_app::automerge::{AutoCommit, ObjId};

use super::live::Live;
use tilo_resource::share::{outside_document, resolved_outside_document};

/// A custom widget hosted as a window's content over its record.
///
/// Pixels, layout and input stay the toolkit's `Widget` contract. This
/// trait adds what the framework cannot infer: [`present`](Self::present)
/// receives the record's state whenever it changes, and
/// [`stage`](Self::stage) prepares a screenshot scenario.
pub trait ResourceSurface<R: Resource>: Widget {
    /// Show `state`, the record as it is now (or a past version, in History).
    fn present(&mut self, state: &Rc<R::State>);

    /// Stage the screenshot scenario `scenario` (`None`: a plain `--shots`)
    /// in what the surface holds of its own, once the window is laid out.
    fn stage(&mut self, scenario: Option<&str>) {
        let _ = scenario;
    }
}

/// Have the hosted surface stage what `stages` run, on its next sync
/// through `pending`, while `alive` stands.
fn stage_hosted(stages: &super::stage::Stages, alive: Weak<()>, pending: Staging) {
    stages.push(
        alive,
        Box::new(move |scenario| {
            *pending.borrow_mut() = Some(scenario.map(str::to_owned));
        }),
    );
}

/// Host `surface` over `live` in a view scope alive while `alive` is.
pub(crate) fn host_surface<R: Resource, S: ResourceSurface<R> + 'static>(
    live: &Live<R>,
    stages: &super::stage::Stages,
    alive: Weak<()>,
    mut surface: S,
) -> tilo_ui_base::widget::Element {
    surface.present(&live.get());
    let host = SurfaceHost {
        presented: (live.revision(), live.loads()),
        live: live.clone(),
        staging: Staging::default(),
        surface,
    };
    stage_hosted(stages, alive, Rc::clone(&host.staging));
    HostedSurface::element(Box::new(host))
}

/// Run `forward`, a pass of a surface over the document, keeping every change
/// it makes outside its dispatcher out of the document
/// ([`refuse_raw_writes`]).
fn only_through_actions(
    state: &mut tilo_ui_base::widget::Edits<'_>,
    path: &ModelPath,
    pass: &str,
    forward: impl FnOnce(&mut tilo_ui_base::widget::Edits<'_>, &ModelPath),
) {
    let before = tilo_ui_base::doc::document(state, path).0.pending_ops();
    forward(state, path);
    refuse_raw_writes(tilo_ui_base::doc::document(state, path).0, before, pass);
}

/// A surface changes its resource only through its dispatcher: every action
/// it applies is committed as one change, attributed and undoable. Anything
/// else would remain uncommitted; the typed loan prevents such a write.
/// A debug build also checks this invariant at the callback boundary.
fn refuse_raw_writes(doc: &AutoCommit, before: usize, pass: &str) {
    if before != 0 || doc.pending_ops() == 0 {
        return;
    }
    let dropped = doc.pending_ops();
    tracing::error!(
        pass,
        dropped,
        "a surface wrote the document outside an action; the write was refused"
    );
    debug_assert_eq!(
        dropped, 0,
        "a surface wrote the document outside an action during `{pass}`"
    );
}

/// Where a presence is inside a resource, in the resource's own terms, so
/// it means the same thing on every member's screen.
#[derive(Clone, Debug, PartialEq)]
pub enum ResourceSelection {
    /// An item (a clip, a card, a row) is selected.
    Item(String),
    /// A caret at a position inside an item (a text field, a cell).
    Caret { item: String, at: usize },
    /// A range inside an item: characters of a field, frames of a clip.
    Range {
        item: String,
        start: usize,
        end: usize,
    },
    /// A pointer over an item, at a point of the shared window (logical
    /// pixels): where a member is aiming in a surface that draws
    /// their cursor itself.
    Pointer { item: String, x: f32, y: f32 },
}

impl ResourceSelection {
    /// The toolkit presence frame for this selection, keyed to the resource
    /// item so peers resolve it against their own layout.
    pub fn presence<R: Resource>(&self, app_id: &str) -> (PresenceKey, PresencePayload) {
        self.presence_of(R::KIND, app_id)
    }

    /// [`Self::presence`] for a resource known by its `kind` alone.
    pub fn presence_of(&self, kind: &str, app_id: &str) -> (PresenceKey, PresencePayload) {
        let key = |item: &str| PresenceKey::Resource {
            app: app_id.to_owned(),
            id: item.to_owned(),
            kind: kind.to_owned(),
        };
        match self {
            Self::Item(item) => (key(item), PresencePayload::Selection { start: 0, end: 0 }),
            Self::Caret { item, at } => (key(item), PresencePayload::Caret { pos: *at }),
            Self::Range { item, start, end } => (
                key(item),
                PresencePayload::Selection {
                    start: *start,
                    end: *end,
                },
            ),
            Self::Pointer { item, x, y } => (key(item), PresencePayload::Pointer { x: *x, y: *y }),
        }
    }
}

impl From<tilo_resource::Place> for ResourceSelection {
    fn from(place: tilo_resource::Place) -> Self {
        match place {
            tilo_resource::Place::Item(item) => Self::Item(item),
            tilo_resource::Place::Caret { item, at } => Self::Caret { item, at },
            tilo_resource::Place::Range { item, start, end } => Self::Range { item, start, end },
        }
    }
}

/// Presents record changes to a hosted surface and otherwise stays out of
/// its way: layout, drawing and input are the surface's own.
pub(crate) struct SurfaceHost<R: Resource, S> {
    surface: S,
    live: Live<R>,
    /// The live revision and loads ([`Live::loads`]) of the state last
    /// presented.
    presented: (u64, u64),
    /// A scenario to stage on the next sync.
    staging: Staging,
}

/// The scenario a surface stages on its next sync: outer `None` is nothing
/// to stage, inner `None` is a plain `--shots`.
pub(crate) type Staging = Rc<RefCell<Option<Option<String>>>>;

/// What a [`HostedSurface`] asks of the host of a surface of particular
/// types: the only surface-hosting code compiled per surface.
pub(crate) trait SurfaceDriver {
    /// The surface, as a widget.
    fn surface(&self) -> &(dyn Widget + 'static);
    fn surface_mut(&mut self) -> &mut (dyn Widget + 'static);
    /// The surface by its own type, for whoever reaches it so (a test
    /// driving it, a host that embeds it).
    fn surface_any(&self) -> &dyn std::any::Any;
    fn surface_any_mut(&mut self) -> &mut dyn std::any::Any;
    /// Whether the record the surface shows moved since the surface showed
    /// it: the next sync presents it.
    fn owes_presentation(&self) -> bool;
    /// Present what changed, then sync the surface.
    fn sync(&mut self, state: &AppModel, path: &ModelPath);
}

impl<R: Resource, S: ResourceSurface<R> + 'static> SurfaceDriver for SurfaceHost<R, S> {
    fn surface(&self) -> &(dyn Widget + 'static) {
        &self.surface
    }

    fn surface_mut(&mut self) -> &mut (dyn Widget + 'static) {
        &mut self.surface
    }

    fn surface_any(&self) -> &dyn std::any::Any {
        &self.surface
    }

    fn surface_any_mut(&mut self) -> &mut dyn std::any::Any {
        &mut self.surface
    }

    fn owes_presentation(&self) -> bool {
        (self.live.revision(), self.live.loads()) != self.presented
    }

    fn sync(&mut self, state: &AppModel, path: &ModelPath) {
        let held = (self.live.revision(), self.live.loads());
        if held != self.presented {
            self.presented = held;
            self.surface.present(&self.live.get());
        }
        let staged = self.staging.borrow_mut().take();
        if let Some(scenario) = staged {
            self.surface.stage(scenario.as_deref());
        }
        self.surface.sync(state, path);
    }
}

/// A hosted surface as mounted in the view: its [`SurfaceHost`] behind the
/// one widget type every surface shares.
pub(crate) struct HostedSurface {
    driver: Box<dyn SurfaceDriver>,
}

impl HostedSurface {
    /// `driver` mounted as a widget. The widget is made here, outside any
    /// generic code, so its implementation of the widget contract is
    /// compiled once in the shared runtime rather than in every app.
    #[inline(never)]
    pub(crate) fn element(driver: Box<dyn SurfaceDriver>) -> tilo_ui_base::widget::Element {
        Box::new(Self { driver })
    }
}

// The host presents new resource state before the surface syncs and
// forwards everything else to it. The empty states it
// paints itself are described by the root, as every view's are.
impl Decorator for HostedSurface {
    fn provide<'a>(&'a self, request: &mut tilo_ui_base::widget::capability::Request<'a, '_>) {
        if request.wants::<dyn ui_app::widget::resources::PublishesResources>() {
            request.provide::<dyn ui_app::widget::resources::PublishesResources>(self);
            return;
        }
        if request.wants::<dyn ResourceOperations>() {
            request.provide::<dyn ResourceOperations>(self);
            return;
        }
        self.driver.surface().provide(request);
    }

    fn provide_mut<'a>(
        &'a mut self,
        request: &mut tilo_ui_base::widget::capability::RequestMut<'a, '_>,
    ) {
        if request.wants::<dyn ui_app::widget::resources::PublishesResources>() {
            request.provide::<dyn ui_app::widget::resources::PublishesResources>(self);
            return;
        }
        if request.wants::<dyn ResourceOperations>() {
            request.provide::<dyn ResourceOperations>(self);
            return;
        }
        self.driver.surface_mut().provide_mut(request);
    }

    type Inner = dyn Widget;

    fn inner(&self) -> &(dyn Widget + 'static) {
        self.driver.surface()
    }

    fn inner_mut(&mut self) -> &mut (dyn Widget + 'static) {
        self.driver.surface_mut()
    }

    fn view_only_scroll(&self, event: &ui_app::winit::event::WindowEvent) -> bool {
        !self.driver.owes_presentation() && self.driver.surface().view_only_scroll(event)
    }

    /// The record moved since the surface showed it: the frame's sync presents it, and what the
    /// window reads of the record changes then, so the frame that finds no other reason to sync
    /// runs for this one.
    fn needs_idle_sync(&self) -> bool {
        self.driver.owes_presentation() || self.driver.surface().needs_idle_sync()
    }

    // The host adds no structure of its own: a change its surface can
    // describe stays described.
    fn take_structure_change(&mut self) -> tilo_ui_base::widget::StructureChange {
        self.driver.surface_mut().take_structure_change()
    }

    // The host is invisible to whoever reaches the surface by its type (a
    // test driving it, a host that embeds it): it answers as the surface.
    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self.driver.surface_any())
    }

    fn as_any_mut(&mut self) -> Option<&mut dyn std::any::Any> {
        Some(self.driver.surface_any_mut())
    }

    fn settle(&mut self, edits: &mut tilo_ui_base::widget::Edits<'_>, path: &ObjId) {
        self.driver.surface_mut().settle(edits, path);
    }

    fn sync(&mut self, state: &AppModel, path: &ModelPath) {
        self.driver.sync(state, path);
    }

    fn update(&mut self, state: &AppModel, path: &ModelPath) -> bool {
        self.driver.surface_mut().update(state, path)
    }

    fn handle_event(
        &mut self,
        event: &ui_app::winit::event::WindowEvent,
        ctx: &mut tilo_ui_base::widget::EventCtx<'_>,
    ) {
        let before = ctx.state.pending_ops();
        self.driver.surface_mut().handle_event(event, ctx);
        refuse_raw_writes(ctx.state.doc(), before, "handle_event");
    }

    fn perform_semantic_action(
        &mut self,
        target: &str,
        action: &tilo_ui_base::a11y::Action,
        state: &mut tilo_ui_base::widget::Edits<'_>,
        path: &ModelPath,
    ) -> bool {
        let surface = self.driver.surface_mut();
        let mut performed = false;
        only_through_actions(state, path, "perform_semantic_action", |state, path| {
            performed = surface.perform_semantic_action(target, action, state, path);
        });
        performed
    }
}

impl ResourceOperations for HostedSurface {
    fn resource_operation_handlers(&self) -> std::collections::HashSet<String> {
        let surface = self.driver.surface();
        let mut handlers = tilo_ui_base::host_operation::resource_operation_handlers(surface);
        // A decorated container lists its own; the surface's children it
        // shows over it (a dialog) answer theirs too.
        if decorates_routing(surface) {
            surface.for_each_child(&mut |child| {
                handlers.extend(tilo_ui_base::host_operation::resource_operation_handlers(
                    child,
                ));
            });
        }
        handlers
    }

    fn start_operation(
        &mut self,
        op: &ResourceOperation<'_>,
        doc: &mut tilo_ui_base::widget::Edits<'_>,
        path: &ObjId,
    ) -> Result<Option<ResourceOperationStart>, String> {
        // The surface answers its operations as its effect vocabulary; only
        // the toolkit's own widgets inside it (a button bound to a view)
        // answer theirs, never the surface by hand. A toolkit container the
        // surface decorates (its shell) routes them to its parts, those its
        // children do not list among them too (a header button shown in
        // the window's bar), as it lists their handlers. What it does not
        // answer goes to the surface's own children: a dialog the surface
        // shows over its shell.
        let before = doc.pending_ops();
        let surface = self.driver.surface_mut();
        let started = if decorates_routing(surface) {
            match tilo_ui_base::host_operation::start_operation(surface, op, doc, path) {
                Ok(None) => tilo_ui_base::host_operation::start_in_children(surface, op, doc, path),
                answered => answered,
            }
        } else {
            tilo_ui_base::host_operation::start_in_children(surface, op, doc, path)
        };
        refuse_raw_writes(doc, before, "start_operation");
        started
    }

    fn poll_resource_operation(
        &mut self,
        invocation: tilo_actions::InvocationId,
        cancellation_requested: bool,
        doc: &AutoCommit,
        path: &ObjId,
    ) -> Option<tilo_actions::InvocationUpdate> {
        let surface = self.driver.surface_mut();
        if decorates_routing(surface)
            && let Some(update) = tilo_ui_base::host_operation::poll_resource_operation(
                surface,
                invocation,
                cancellation_requested,
                doc,
                path,
            )
        {
            return Some(update);
        }
        surface.children_mut().into_iter().find_map(|child| {
            tilo_ui_base::host_operation::poll_resource_operation(
                child,
                invocation,
                cancellation_requested,
                doc,
                path,
            )
        })
    }
}

/// Whether `surface` decorates a toolkit container that routes operations
/// itself ([`ResourceOperations`]), rather than leaving them to its
/// children.
fn decorates_routing(surface: &(impl Widget + ?Sized)) -> bool {
    tilo_ui_base::widget::capability::capability::<dyn ResourceOperations>(surface).is_some()
}

// What the surface publishes as a widget passes through here, without
// document actions: those are the resource's, through its dispatcher.
impl ui_app::widget::resources::PublishesResources for HostedSurface {
    fn resources(&self, doc: &AutoCommit) -> Vec<tilo_actions::ResourceSpec> {
        ui_app::widget::resources::resources(self.driver.surface(), doc)
            .into_iter()
            .map(outside_document)
            .collect()
    }

    fn caller_view_resources(&self, doc: &AutoCommit) -> Vec<tilo_actions::ResourceSpec> {
        ui_app::widget::resources::caller_view_resources(self.driver.surface(), doc)
            .into_iter()
            .map(outside_document)
            .collect()
    }

    fn action_directory_resource_page(
        &self,
        doc: &AutoCommit,
        cursor: &[u8],
        max_results: usize,
    ) -> Option<ui_app::widget::ActionDirectoryResourcePage> {
        let mut page = ui_app::widget::resources::action_directory_resource_page(
            self.driver.surface(),
            doc,
            cursor,
            max_results,
        )?;
        page.resources = page.resources.into_iter().map(outside_document).collect();
        Some(page)
    }

    fn action_directory_revision(&self, doc: &AutoCommit) -> Option<String> {
        ui_app::widget::resources::action_directory_revision(self.driver.surface(), doc)
    }

    fn action_directory_invocation_domain(
        &self,
        doc: &AutoCommit,
    ) -> tilo_ui_base::widget::ActionDirectoryInvocationDomain {
        ui_app::widget::resources::action_directory_invocation_domain(self.driver.surface(), doc)
    }

    fn resource(&self, doc: &AutoCommit, id: &str) -> Option<tilo_actions::ResourceSpec> {
        ui_app::widget::resources::resource(self.driver.surface(), doc, id)
            .map(resolved_outside_document)
    }

    fn resources_for(
        &self,
        presence: Option<&tilo_actions::PresenceId>,
        doc: &AutoCommit,
    ) -> Vec<tilo_actions::ResourceSpec> {
        ui_app::widget::resources::resources_for(self.driver.surface(), presence, doc)
            .into_iter()
            .map(outside_document)
            .collect()
    }

    fn resource_for(
        &self,
        presence: Option<&tilo_actions::PresenceId>,
        doc: &AutoCommit,
        id: &str,
    ) -> Option<tilo_actions::ResourceSpec> {
        ui_app::widget::resources::resource_for(self.driver.surface(), presence, doc, id)
            .map(resolved_outside_document)
    }

    fn published_action(
        &self,
        id: &str,
        spec: tilo_actions::ActionSpec,
    ) -> tilo_actions::ActionSpec {
        ui_app::widget::resources::published_action(self.driver.surface(), id, spec)
    }

    fn action_directory_visibility(
        &self,
        doc: &AutoCommit,
        resource_id: &str,
    ) -> Option<tilo_actions::ActionAddress> {
        ui_app::widget::resources::action_directory_visibility(
            self.driver.surface(),
            doc,
            resource_id,
        )
    }

    fn document_action_result(
        &self,
        doc: &AutoCommit,
        address: &tilo_actions::ActionAddress,
        changes: &[ui_app::automerge::Patch],
    ) -> Option<serde_json::Value> {
        ui_app::widget::resources::document_action_result(
            self.driver.surface(),
            doc,
            address,
            changes,
        )
    }
}
