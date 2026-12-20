//! The root a mounted window's [`App`] shows: the view a mount built, and everything around it
//! that a window still has without a record of its own.
//!
//! It is the framework root with the record taken out: the window's content ground, its one save
//! status (the app's own saves, on the bar), what a search hit or an agent's `open` shows, and the
//! presentation an agent reads or asks for (`render`, `outline`, `activate`). The view keeps its
//! own state; this root publishes it and carries its operations through, and adds nothing to it.
//!
//! A tl window and the Phone build their root through [`launch_root`].

use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;

use collab_types::app_actions::{AppOpen, OPEN_OPERATION};
use tilo_actions::ResourceSpec;
use tilo_resource::Effect as _;
use tilo_resource::share::outside_document;
use tilo_ui_base::draw::DrawCtx;
use tilo_ui_base::host_operation::{self, ResourceOperation, ResourceOperationStart};
use tilo_ui_base::widget::capability::{capability, capability_mut};
use tilo_ui_base::widget::{
    AppModel, Decorated, Decorator, DrawChild, Edits, Element, ModelPath, StructureChange, Widget,
};
use ui_app::application::WindowRole;
use ui_app::application_view::{
    ApplicationFocusRestore, ApplicationLocalView, ApplicationViewState,
};
use ui_app::automerge::{AutoCommit, ObjId};
use ui_app::component_lifecycle::ComponentLifecycle;
use ui_app::mount::{MountCx, Mounted, SaveIndicator, Staged, Stages};
use ui_app::resource::ResourceSaveStatus;
use ui_app::view::ThawError;
use ui_app::widget::resources::PublishesResources;
use ui_app::widget::{AppKind, AppProcessIntent, AppWidget, IconDescriptor};

use crate::runner::{
    OUTLINE_TYPE, Presentation, RENDER_TYPE, operation_types, rendered_anchor,
    with_native_presentations, with_view_operations,
};

/// Build the root `mount` shows for `cx`, wrapping `inner` (the view the mount built): the window
/// a mounted app's [`App`] mounts.
#[must_use]
pub fn launch_root(cx: &MountCx<'_>, inner: Box<dyn Widget>) -> Box<dyn AppWidget> {
    let mount = cx.mount();
    let ground = !matches!(
        mount.behaviour().window,
        WindowRole::Sheet | WindowRole::InputSurface
    );
    let mut present = Presentation::new(cx.content().cloned());
    if !ground {
        present.without_ground();
    }
    Box::new(LaunchedRoot {
        title: mount.title().to_owned(),
        icon: ui_app::mount::icon(mount),
        kind: mount.kind(),
        label: mount.label(),
        save: SaveIndicator::new(cx.saves(), mount.title()),
        present,
        stages: cx.stages(),
        reveal: RefCell::new(cx.reveal().map(str::to_owned)),
        shown_first: None,
        content: inner,
        _alive: cx.alive(),
        _keep: cx.keep(),
        ground,
    })
}

/// The window's root. See the module docs.
pub(crate) struct LaunchedRoot {
    title: String,
    icon: IconDescriptor,
    /// [`Resource::KIND`](tilo_resource::Resource::KIND) of the window's own resource.
    kind: &'static str,
    /// What the window calls its resource in the palette and History.
    label: &'static str,
    save: SaveIndicator,
    present: Presentation,
    stages: Stages,
    /// The item the launch asked to show, until a view that opens items shows it.
    reveal: RefCell<Option<String>>,
    /// The item a render or outline asked to show first, until the frame after shows it.
    shown_first: Option<String>,
    content: Box<dyn Widget>,
    /// Held as long as the callbacks a [`MountCx`] registered live.
    _alive: Rc<()>,
    /// The private or `--data-dir` profile the window keeps its files in, removed with it.
    _keep: Option<Rc<dyn std::any::Any>>,
    /// Whether the window is cleared to the theme's content colour behind what the view paints.
    ground: bool,
}

impl LaunchedRoot {
    /// Show the item the launch asked for, once a view that opens items can.
    fn reveal_launched(&self) {
        let mut reveal = self.reveal.borrow_mut();
        if let Some(anchor) = reveal.as_deref()
            && self.stages.opens()
            && self.stages.open(anchor).is_ok()
        {
            *reveal = None;
        }
    }

    /// The window's own resource: what an agent's `render` or `outline` names, with the actions
    /// every window answers.
    fn own_resource(&self) -> ResourceSpec {
        let mut resource = with_native_presentations(with_view_operations(ResourceSpec::new(
            self.kind,
            self.kind,
            self.label.to_owned(),
        )));
        if self.stages.opens() {
            resource = resource.with_action(open_spec());
        }
        resource
    }

    /// Start the presentation actions the window answers itself: a render, an outline, an
    /// activation. `None` for every other operation.
    fn start_shown(
        &mut self,
        op: &ResourceOperation<'_>,
        doc: &Edits<'_>,
        path: &ObjId,
    ) -> Result<Option<ResourceOperationStart>, tilo_resource::Refusal> {
        let request = op.request();
        // A render or outline of one item shows it first, and is answered once it is laid out.
        if matches!(request.type_id, RENDER_TYPE | OUTLINE_TYPE)
            && !request.payload.is_empty()
            && let Some(anchor) = asked_first(request.type_id, request.payload)
            && self.shown_first.as_deref() != Some(anchor.as_str())
        {
            self.stages
                .open(&anchor)
                .map_err(tilo_resource::Refusal::new)?;
            if tilo_ui_base::host_operation::host_lays_out_first() {
                self.shown_first = Some(anchor);
                return Err(tilo_ui_base::host_operation::lay_out_first());
            }
            self.content.sync(doc.doc(), path);
        }
        Ok(self
            .present
            .start_operation(op, doc, self.content.as_mut())
            .map_err(tilo_resource::Refusal::new)?
            .map(ResourceOperationStart::Completed))
    }
}

/// The item a render or outline asks to show first.
fn asked_first(type_id: &str, payload: &[u8]) -> Option<String> {
    if type_id != OUTLINE_TYPE {
        return rendered_anchor(payload);
    }
    let collab_types::app_actions::AppOutline::Outline { anchor, .. } =
        collab_types::app_actions::AppOutline::from_payload(payload).ok()?;
    anchor
}

/// The `open` operation a window answers when its view shows what a search hit or an agent
/// names.
fn open_spec() -> tilo_actions::ActionSpec {
    collab_types::app_actions::open_spec()
}

/// `extra`, which names the same resource as `own`, with the actions of `own` it lacks.
fn joined(own: ResourceSpec, mut extra: ResourceSpec) -> ResourceSpec {
    for action in own.actions {
        if !extra.actions.iter().any(|known| known.id == action.id) {
            extra.actions.push(action);
        }
    }
    extra
}

impl Decorator for LaunchedRoot {
    type Inner = dyn Widget;

    // The window's own capabilities; everything else the widget it shows answers.
    tilo_ui_base::provides!(
        dyn PublishesResources,
        dyn host_operation::ResourceOperations,
        dyn Staged,
        dyn ComponentLifecycle,
        dyn ui_app::component_lifecycle::WindowActivation,
        dyn Decorated;
        decorated
    );

    fn accessibility(&self) -> Option<tilo_ui_base::a11y::AccessNode> {
        self.save
            .with_accessible_status(self.inner().accessibility())
    }

    fn inner(&self) -> &(dyn Widget + 'static) {
        self.content.as_ref()
    }

    fn inner_mut(&mut self) -> &mut (dyn Widget + 'static) {
        self.content.as_mut()
    }

    fn paints_ground(&self) -> bool {
        self.ground
    }

    fn sync(&mut self, state: &AppModel, path: &ModelPath) {
        self.content.sync(state, path);
        self.reveal_launched();
        self.save.sync(tilo_process_services::time::now());
    }

    fn settle(&mut self, edits: &mut Edits<'_>, path: &ObjId) {
        self.content.settle(edits, path);
    }

    fn draw(&mut self, ctx: &mut DrawCtx<'_>) {
        let (scene, transform, text, theme, env) = ctx.parts();
        self.present.track_theme(theme);
        if self.ground {
            scene.fill(
                ui_app::vello::peniko::Fill::NonZero,
                transform,
                theme.tokens.colors.surfaces.content,
                None,
                &self.content.get_rect(),
            );
        }
        self.content.draw_child(scene, transform, text, theme, &env);
        self.save.seen();
    }

    fn needs_redraw(&self) -> bool {
        self.present.needs_redraw()
            || self.content.needs_redraw()
            || self.save.needs_redraw(tilo_process_services::time::now())
    }

    fn next_wake_deadline(&self) -> Option<tilo_process_services::time::Instant> {
        self.content
            .next_wake_deadline()
            .into_iter()
            .chain(self.save.next_wake_deadline())
            .min()
    }

    fn serve_deadline(&mut self, now: tilo_process_services::time::Instant) -> bool {
        let own = self.save.next_wake_deadline().is_some_and(|due| due <= now);
        own | self.content.serve_deadline(now)
    }

    fn take_structure_dirty(&mut self) -> bool {
        self.content.take_structure_dirty()
    }

    fn take_structure_change(&mut self) -> StructureChange {
        self.content.take_structure_change()
    }

    fn view_only_scroll(&self, event: &ui_app::winit::event::WindowEvent) -> bool {
        self.content.view_only_scroll(event)
    }

    fn name(&self) -> &'static str {
        "MountedRoot"
    }

    fn as_any_mut(&mut self) -> Option<&mut dyn std::any::Any> {
        Some(self)
    }
}

impl ui_app::component_lifecycle::WindowActivation for LaunchedRoot {
    fn take_window_activation_intent(&self) -> bool {
        self.present.take_window_activation_intent()
    }
}

impl Staged for LaunchedRoot {
    fn stage(&mut self, scenario: Option<&str>) {
        self.stages.run(scenario);
        if let Some(staged) = capability_mut::<dyn Staged>(self.content.as_mut()) {
            staged.stage(scenario);
        }
    }

    fn settle_saves_for_capture(&mut self) {
        // The staged scene is saved before the frame is taken, as it would be by the time anyone
        // looked.
        self.save
            .settle_for_capture(tilo_process_services::time::now());
    }
}

impl ComponentLifecycle for LaunchedRoot {
    fn on_window_close_requested(&mut self) -> tilo_ui_base::widget::WindowCloseAdmission {
        ui_app::component_lifecycle::on_window_close_requested(self.content.as_mut())
    }

    fn take_window_close_intent(&mut self) -> bool {
        ui_app::component_lifecycle::take_window_close_intent(self.content.as_mut())
    }

    fn take_save_status_presentation(&mut self) -> bool {
        self.save.needs_redraw(tilo_process_services::time::now())
    }
}

impl PublishesResources for LaunchedRoot {
    fn resources(&self, doc: &AutoCommit) -> Vec<ResourceSpec> {
        self.resources_for(None, doc)
    }

    fn resources_for(
        &self,
        presence: Option<&tilo_actions::PresenceId>,
        doc: &AutoCommit,
    ) -> Vec<ResourceSpec> {
        let _viewer = presence
            .cloned()
            .map(ui_app::invocation_scope::ViewerScope::enter);
        let mut own = self.own_resource();
        // The view publishes what its instance holds, never a document action: those would be the
        // window's record, which a mounted window has none of. One naming the root joins it.
        let mut resources = Vec::new();
        for extra in ui_app::widget::resources::resources_for(self.content.as_ref(), presence, doc)
        {
            let extra = outside_document(extra);
            if extra.id == own.id {
                own = joined(own, extra);
            } else {
                resources.push(extra);
            }
        }
        resources.insert(0, own);
        resources
    }

    fn resource(&self, doc: &AutoCommit, id: &str) -> Option<ResourceSpec> {
        self.resource_for(None, doc, id)
    }

    fn resource_for(
        &self,
        presence: Option<&tilo_actions::PresenceId>,
        doc: &AutoCommit,
        id: &str,
    ) -> Option<ResourceSpec> {
        if id == self.kind {
            return self.resources_for(presence, doc).into_iter().next();
        }
        ui_app::widget::resources::resource_for(self.content.as_ref(), presence, doc, id)
            .map(tilo_resource::share::resolved_outside_document)
    }

    fn published_action(
        &self,
        id: &str,
        spec: tilo_actions::ActionSpec,
    ) -> tilo_actions::ActionSpec {
        ui_app::widget::resources::published_action(self.content.as_ref(), id, spec)
    }

    fn document_action_result(
        &self,
        doc: &AutoCommit,
        address: &tilo_actions::ActionAddress,
        changes: &[ui_app::automerge::Patch],
    ) -> Option<serde_json::Value> {
        ui_app::widget::resources::document_action_result(
            self.content.as_ref(),
            doc,
            address,
            changes,
        )
    }
}

impl host_operation::ResourceOperations for LaunchedRoot {
    fn resource_operation_handlers(&self) -> HashSet<String> {
        let mut handlers = host_operation::resource_operation_handlers(self.content.as_ref());
        handlers.extend(operation_types().iter().map(|op| (*op).to_owned()));
        if self.stages.opens() {
            handlers.insert(OPEN_OPERATION.to_owned());
        }
        handlers
    }

    fn start_operation(
        &mut self,
        op: &ResourceOperation<'_>,
        doc: &mut Edits<'_>,
        path: &ObjId,
    ) -> Result<Option<ResourceOperationStart>, String> {
        self.start_operation_refused(op, doc, path)
            .map_err(tilo_resource::Refusal::into_reason)
    }

    fn start_operation_refused(
        &mut self,
        op: &ResourceOperation<'_>,
        doc: &mut Edits<'_>,
        path: &ObjId,
    ) -> Result<Option<ResourceOperationStart>, tilo_resource::Refusal> {
        if let Some(started) = self.start_shown(op, doc, path)? {
            return Ok(Some(started));
        }
        let request = op.request();
        if request.type_id == OPEN_OPERATION {
            let AppOpen::Open { anchor } = AppOpen::from_payload(request.payload)
                .map_err(|error| tilo_resource::Refusal::new(error.to_string()))?;
            self.stages
                .open(&anchor)
                .map_err(tilo_resource::Refusal::new)?;
            self.present.request_activation();
            return Ok(Some(ResourceOperationStart::Completed(
                tilo_actions::ActionOutput::default(),
            )));
        }
        tilo_ui_base::widget::start_operation_refused(&mut *self.content, op, doc, path)
    }

    fn poll_resource_operation(
        &mut self,
        invocation: tilo_actions::InvocationId,
        cancellation_requested: bool,
        doc: &AutoCommit,
        path: &ObjId,
    ) -> Option<tilo_actions::InvocationUpdate> {
        host_operation::poll_resource_operation(
            &mut *self.content,
            invocation,
            cancellation_requested,
            doc,
            path,
        )
    }
}

impl AppWidget for LaunchedRoot {
    fn app_kind(&self) -> AppKind {
        AppKind::Editor
    }

    fn app_title(&self) -> &str {
        &self.title
    }

    fn app_icon(&self) -> IconDescriptor {
        self.icon.clone()
    }

    /// Every window has a compact layout that works at phone width, and a person resizing it is
    /// stopped there rather than squeezing it.
    fn min_window_width(&self) -> Option<f64> {
        let phone = f64::from(tilo_ui_base::tokens::Metrics::BASE.window_min_width);
        Some(
            tilo_ui_base::widget::minimum_window_width(self)
                .map_or(phone, |width| width.max(phone)),
        )
    }

    fn resource_save_status(&mut self, _status: ResourceSaveStatus) -> bool {
        false
    }

    fn take_process_intent(&mut self) -> Option<AppProcessIntent> {
        fn take(widget: &mut dyn Widget) -> Option<AppProcessIntent> {
            if let Some(intent) = ui_app::component_lifecycle::take_process_intent(widget) {
                return Some(intent);
            }
            widget.children_mut().into_iter().find_map(take)
        }
        take(self.content.as_mut())
    }

    fn capture_application_view(&self) -> Result<Option<ApplicationLocalView>, ThawError> {
        capability::<dyn ApplicationViewState>(self.content.as_ref())
            .map_or(Ok(None), ApplicationViewState::capture_application_view)
    }

    fn restore_application_view(
        &mut self,
        local: &ApplicationLocalView,
        doc: &AutoCommit,
    ) -> Result<ApplicationFocusRestore, ThawError> {
        match capability_mut::<dyn ApplicationViewState>(self.content.as_mut()) {
            Some(view) => view.restore_application_view(local, doc),
            None => Err(ThawError::State(
                "application-local restoration unsupported".into(),
            )),
        }
    }

    fn finish_application_view_restore(&mut self) -> Result<(), ThawError> {
        capability_mut::<dyn ApplicationViewState>(self.content.as_mut()).map_or(
            Ok(()),
            ApplicationViewState::finish_application_view_restore,
        )
    }
}

/// An element the mount shows in place of a view that could not be built.
#[must_use]
pub fn failed(why: impl Into<String>) -> Element {
    Box::new(ui_app::widget::EmptyState::new(why))
}

/// The instance a capture, a test or a private window mounts.
const CAPTURE_INSTANCE: u64 = 1;

/// Prepare `mount`'s window for this process's launch: its identity, the profile it keeps its
/// files in, the content store it writes pictures into, and the save status and stages its root
/// answers through, on a window built by the mount.
///
/// A capture, a headless drive without a profile and a private window open on a profile of their
/// own, removed with the window; `--data-dir` and a window no runtime connected keep theirs in
/// the directory it names; every other launch keeps them where the person's apps keep theirs.
///
/// # Errors
/// The launch names a package this process is not, or its profile cannot be made.
pub fn prepare(
    mount: &'static dyn Mounted,
    args: &ui_app::launch::LaunchArgs,
) -> Result<ui_app::mount::PreparedMount, ui_app::launch::LaunchError> {
    use ui_app::launch::LaunchError;
    use ui_app::mount::{RunMode, WindowPlan};

    let inputs = ui_app::application::ComponentRunnerInputs::from_native_process();
    let app = mount.app_id();
    let captured = args.shots.is_some()
        || args.responsive_matrix.is_some()
        || (args.headless.is_some() && args.scenario.is_some());
    let isolated = captured
        || ((args.headless.is_some() || args.first_frame) && args.value("--data-dir").is_none());
    let kept_here = kept_on_this_device(app);
    let mode = if captured {
        RunMode::Capture
    } else {
        RunMode::Live
    };
    let (identity, files, content, keep) = if isolated {
        let profile = super::profile::Kept::fresh()?;
        let root = profile.path().to_path_buf();
        let content = super::profile::profile_content(&root);
        let files = ui_app::storage::AppFiles::at(ui_app::storage::AppPaths::under(
            root.join("files"),
            app,
        ));
        let identity = ui_app::application::MountIdentity::capture(
            app,
            tilo_resource::fresh_uuid().to_string(),
            CAPTURE_INSTANCE,
        );
        let keep: Option<Rc<dyn std::any::Any>> = Some(profile);
        (identity, files, Some(content), keep)
    } else if let Some(directory) = args
        .value("--data-dir")
        .map(std::path::Path::new)
        .or(kept_here.as_deref())
    {
        let root = super::profile::data_dir_root(directory);
        let content = super::profile::profile_content(&root);
        let files = ui_app::storage::AppFiles::at(ui_app::storage::AppPaths::under(
            root.join("files"),
            app,
        ));
        let identity = ui_app::application::MountIdentity {
            app_id: app.to_owned(),
            device_id: "local-device".to_owned(),
            workspace: Some(super::profile::DATA_DIR_WORKSPACE.to_owned()),
            author: ::collaboration::local_user_id(),
            instance: super::profile::DATA_DIR_INSTANCE,
        };
        (identity, files, Some(content), None)
    } else {
        let identity = ui_app::application::MountIdentity::open(app)
            .map_err(|error| LaunchError::Operation(error.to_string()))?;
        let files = ui_app::storage::AppFiles::for_app(app);
        (identity, files, Some(tilo_content_device::for_app()), None)
    };
    let plan = WindowPlan::new(
        identity,
        files,
        content,
        mode,
        args.positionals().to_vec(),
        Vec::new(),
        &[],
        ui_app::window_link::requested_reveal(),
        keep,
    );
    Ok(plan.build(mount, inputs))
}

/// Where a window no runtime connected keeps its files when nothing handed it a connection: a
/// profile of this device's own, as a `--data-dir` launch keeps them.
fn kept_on_this_device(app: &str) -> Option<std::path::PathBuf> {
    if ui_app::launch::connection_handed() || ui_app::application::NativeProcess::connected() {
        return None;
    }
    tilo_paths::data_dir().map(|data| data.join(app))
}
