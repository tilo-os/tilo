//! The window root: the app's view over its record, the content ground, the
//! unreadable-document state, the window's save status and the operations
//! the framework answers for every window (open, render, outline).

use std::collections::HashSet;
use std::rc::Rc;

use collab_types::app_actions::{AppOpen, OPEN_OPERATION};
use tilo_actions::ResourceSpec;
use tilo_resource::Effect as _;
use tilo_resource::Resource;
use tilo_ui_base::host_operation::{ResourceOperation, ResourceOperationStart};
use tilo_ui_base::permissions::LivePermissions;
use tilo_ui_base::widget::DrawChild;
use tilo_ui_base::{LocalState, Theme};
use tilo_ui_base::{widget::AppModel, widget::ModelPath};
use tilo_ui_base::{widget::Element, widget::Widget};
use tilo_ui_base::{widget::capability::capability, widget::capability::capability_mut};
use ui_app::application_view::{
    ApplicationFocusRestore, ApplicationLocalView, ApplicationViewState,
};
use ui_app::automerge::AutoCommit;
use ui_app::resource::ResourceSaveStatus;
use ui_app::shown_actions::ShownAction;
use ui_app::vello::Scene;
use ui_app::vello::kurbo::Affine;
use ui_app::view::ThawError;
use ui_app::{widget::AppKind, widget::AppWidget, widget::IconDescriptor};

use crate::runner::{with_native_presentations, with_view_operations};
use tilo_resource::share::outside_document;

use super::live::Live;
use super::scenario::Run;
use super::stage::Stages;
use super::view::ViewCx;

mod unopened;
mod widget;
pub(crate) use unopened::Unopened;
pub(crate) use widget::{RootApp, RootModel, RootPublishes, RootWidget};

/// The record a root shows, read through its type: the only part of the
/// root generic over the resource.
pub(crate) trait TypedRoot {
    /// Follow `doc` when it moved. Whether it did.
    fn sync(&self, doc: &AutoCommit) -> Result<bool, tilo_resource::ModelError>;
    /// Why the record does not read as the resource, while it does not.
    fn unreadable(&self) -> Option<String>;
    /// Present the stored state again (after a refused edit).
    fn represent(&self);
}

/// The record of `R` a root shows.
pub(crate) struct Typed<R: Resource> {
    pub(crate) live: Live<R>,
}

impl<R: Resource> TypedRoot for Typed<R> {
    fn sync(&self, doc: &AutoCommit) -> Result<bool, tilo_resource::ModelError> {
        self.live.sync(doc)
    }

    fn unreadable(&self) -> Option<String> {
        self.live
            .unreadable()
            .map(|unreadable| unreadable.to_string())
    }

    fn represent(&self) {
        self.live.represent();
    }
}

pub(crate) struct ResourceRoot {
    title: &'static str,
    icon: IconDescriptor,
    /// [`Resource::KIND`] and [`Resource::LABEL`] of the record: the
    /// root's resource is published under its kind.
    kind: &'static str,
    /// What the app calls its record ([`ResourceApp::label`](super::ResourceApp::label)).
    label: String,
    typed: Box<dyn TypedRoot>,
    /// The view's scope: retired with the root.
    _alive: Rc<()>,
    saved: LocalState<ResourceSaveStatus>,
    save: super::saves::SaveIndicator,
    /// The member's permissions as the host keeps them, followed while the
    /// app runs; `None` in a view of a past version.
    permissions: Option<LivePermissions>,
    /// What the window asked the device of its permissions, and what it
    /// asks the person to decide now.
    shown_asked: (bool, Vec<ShownAction>),
    shown_remote: ui_app::remote_actions::RemoteActions,
    shown: Option<ui_app::remote_actions::ShownCall>,
    shown_decisions: Option<u64>,
    /// The permission that makes the app's records editable.
    write: Option<ShownAction>,
    stages: Stages,
    /// The anchor a render or outline showed first, laid out before it is
    /// answered.
    shown_first: Option<String>,
    pub(crate) run: Run,
    pub(crate) storage: Rc<super::settings::ViewStorage>,
    pub(crate) content: Element,
    /// Why the record does not read, and what the window shows instead of
    /// the view while it does not.
    unreadable: Option<(String, Element)>,
    swapped: bool,
    ground: bool,
    native_presentation: crate::runner::Presentation,
}

impl ResourceRoot {
    pub(crate) fn new<R: Resource>(
        (title, icon): (&'static str, IconDescriptor),
        label: String,
        cx: ViewCx<R>,
        alive: Rc<()>,
        content: Element,
        presents_record_save: bool,
    ) -> Self {
        let native_presentation = crate::runner::Presentation::new(&cx);
        let ViewCx { env, stages } = cx;
        let shown_remote = ui_app::remote_of_the_window(R::KIND);
        Self {
            title,
            icon,
            kind: R::KIND,
            label,
            typed: Box::new(Typed { live: env.live }),
            _alive: alive,
            saved: env.saved,
            save: super::saves::SaveIndicator::new(env.saves, title, presents_record_save),
            permissions: None,
            shown_asked: (false, Vec::new()),
            shown_remote,
            shown: None,
            shown_decisions: None,
            write: None,
            stages,
            shown_first: None,
            run: env.run,
            storage: env.storage,
            content,
            unreadable: None,
            swapped: false,
            ground: true,
            native_presentation,
        }
    }

    pub(crate) fn without_ground(mut self) -> Self {
        self.ground = false;
        self.native_presentation.without_ground();
        self
    }

    /// Draw a past version of the record with `past`: History's preview.
    #[cfg(not(target_family = "wasm"))]
    pub(crate) fn drawing_past(mut self, past: crate::runner::DrawPast) -> Self {
        self.native_presentation.drawing_past(past);
        self
    }

    /// Run the screenshot scenario `scenario` on the view, and answer the
    /// members it shows, where they are: a window over a tilolang instance
    /// shows its members itself.
    pub(crate) fn stage(&self, scenario: Option<&str>) {
        self.stages.run(scenario);
    }

    pub(crate) fn settle_saves_for_capture(&mut self) {
        self.save
            .settle_for_capture(tilo_process_services::time::now());
    }

    /// Follow `permissions` while the app runs: the window is view only once
    /// the device refused `write`.
    pub(crate) fn following(
        mut self,
        permissions: Option<LivePermissions>,
        write: ShownAction,
    ) -> Self {
        self.permissions = permissions;
        self.write = Some(write);
        self
    }

    pub(crate) fn into_widget(self) -> Box<dyn AppWidget> {
        RootWidget::boxed(Box::new(self))
    }

    pub(crate) fn into_root_widget(self) -> Box<dyn Widget> {
        Box::new(RootWidget::new(Box::new(self)))
    }

    pub(crate) fn app_view(&self) -> &dyn Widget {
        self.content.as_ref()
    }

    fn sync_over(&mut self, state: &AutoCommit, path: &automerge::ObjId) {
        self.refresh_access();
        if let Err(error) = self.typed.sync(state) {
            tracing::warn!(%error, kind = self.kind, "resource unreadable");
        }
        self.follow_readability();
        self.storage.refresh();
        {
            let _profile = tilo_resource::profiling::Phase::start("framework.content_sync");
            self.content.sync(state, path);
        }
        self.reveal_launched();
        // The save status says itself in the window's bar: the record's where this window's
        // record is what the person edits, and the app's saves always.
        self.save.sync(tilo_process_services::time::now());
    }

    /// Show why the record does not read as the resource instead of the
    /// view while it does not, never the last state as if it were current.
    fn follow_readability(&mut self) {
        let reason = self.typed.unreadable();
        if self.unreadable.as_ref().map(|(shown, _)| shown) == reason.as_ref() {
            return;
        }
        self.unreadable = reason.map(|reason| {
            let shown: Element = Box::new(unreadable_state(&reason));
            (reason, shown)
        });
        self.swapped = true;
    }

    /// Show the item the launch asked to show, once a view that opens items
    /// can.
    fn reveal_launched(&self) {
        let mut reveal = self.run.launched.reveal.borrow_mut();
        if let Some(anchor) = reveal.as_deref()
            && self.stages.opens()
            && self.stages.open(anchor).is_ok()
        {
            *reveal = None;
        }
    }

    /// Apply a permission change made while the app runs: the window says
    /// it is view only once the device refused writing.
    fn refresh_access(&self) {
        let _profile = tilo_resource::profiling::Phase::start("framework.access_refresh");
        if let (Some(permissions), Some(write)) = (&self.permissions, &self.write) {
            let refused = permissions
                .current()
                .refusal(write)
                .is_some_and(|why| why != tilo_actions::shown::CHECKING);
            let read_only = refused && !self.may_change_shown_item(permissions);
            ui_app::window_toolbar::show_view_only(read_only);
        }
    }

    /// Whether the person may change the one item the window shows, beyond
    /// what they may do with its record: an item shared with them to edit.
    fn may_change_shown_item(&self, permissions: &LivePermissions) -> bool {
        let Some(anchor) = ui_app::window_toolbar::declared()
            .and_then(|toolbar| toolbar.location)
            .and_then(|location| location.anchor)
        else {
            return false;
        };
        let Some((collection, item)) = anchor.rsplit_once('/') else {
            return false;
        };
        let Some((kind, _)) = collection.split_once('/') else {
            return false;
        };
        let record = self
            .run
            .launched
            .record
            .as_ref()
            .map_or("", |record| record.route());
        permissions.permits(&ShownAction::at(
            tilo_ui_base::permissions::TreePath::root()
                .app(self.kind)
                .kind(kind)
                .resource(record)
                .item(item),
            tilo_ui_base::permissions::ActionKind::Undoable,
        ))
    }

    fn paint_ground(
        &mut self,
        scene: &mut Scene,
        transform: Affine,
        theme: &Theme,
        env: &tilo_ui_base::DrawEnv<'_>,
    ) {
        self.native_presentation.track_theme(theme);
        if self.ground {
            scene.fill(
                ui_app::vello::peniko::Fill::NonZero,
                transform,
                theme.tokens.colors.surfaces.content,
                None,
                &self.content.get_rect(),
            );
        }
        if let Some(presence) = env.presence {
            self.run.people.follow(presence);
        }
    }

    /// The root's own resource: the record, named by its kind, with what
    /// the framework answers for every window — render and outline its
    /// view, and open what a search hit or an agent names. The record's own
    /// actions are its instance's, published by the view.
    fn own_resource(&self) -> ResourceSpec {
        let mut resource = with_native_presentations(with_view_operations(ResourceSpec::new(
            self.kind,
            self.kind,
            self.label.clone(),
        )));
        if self.stages.opens() {
            resource = resource.with_action(open_spec());
        }
        resource
    }

    /// Ask the device what the window's person may do with the app's
    /// records, and take up what they decided.
    fn shown_to_ask(&mut self) {
        let Some(permissions) = self.permissions.as_ref() else {
            return;
        };
        let missed = permissions.take_missed();
        if !self.shown_asked.0 {
            permissions.ask(self.write.clone());
            self.shown_asked.0 = true;
        } else if !missed {
            return;
        }
        let asked = permissions.current().asked();
        if asked == self.shown_asked.1 {
            return;
        }
        self.shown = (!asked.is_empty()).then(|| self.shown_remote.shown(asked.clone()));
        self.shown_asked.1 = asked;
        self.shown_decisions = None;
    }

    fn apply_shown_decisions(&mut self) {
        let Some(shown) = &self.shown else {
            return;
        };
        let call = shown.call();
        if self.shown_decisions == Some(call.revision()) {
            return;
        }
        let Some(decisions) = call.get().ready().cloned() else {
            return;
        };
        let Some(permissions) = &self.permissions else {
            return;
        };
        self.shown_decisions = Some(call.revision());
        permissions.decide(&decisions);
        self.refresh_access();
    }

    fn start_shown(
        &mut self,
        op: &ResourceOperation<'_>,
        doc: &tilo_ui_base::widget::Edits<'_>,
        path: &ui_app::automerge::ObjId,
    ) -> Result<Option<ResourceOperationStart>, tilo_resource::Refusal> {
        let request = op.request();
        // A render or outline of one item shows it first, and is answered
        // once it is laid out.
        if matches!(
            request.type_id,
            crate::runner::RENDER_TYPE | crate::runner::OUTLINE_TYPE
        ) && !request.payload.is_empty()
            && let Some(anchor) = asked_first(request.type_id, request.payload)
            && self.shown_first.take().as_deref() != Some(anchor.as_str())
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
            .native_presentation
            .start_operation(op, doc, self.content.as_mut())
            .map_err(tilo_resource::Refusal::new)?
            .map(ResourceOperationStart::Completed))
    }
}

/// The item a render or outline asks to show first.
fn asked_first(type_id: &str, payload: &[u8]) -> Option<String> {
    if type_id != crate::runner::OUTLINE_TYPE {
        return crate::runner::rendered_anchor(payload);
    }
    let collab_types::app_actions::AppOutline::Outline { anchor, .. } =
        collab_types::app_actions::AppOutline::from_payload(payload).ok()?;
    anchor.filter(|anchor| !anchor.is_empty())
}

/// The `open` operation a window answers when its view shows what a search
/// hit or an agent names.
fn open_spec() -> tilo_actions::ActionSpec {
    collab_types::app_actions::open_spec()
}

/// `extra`, which names the same resource as `own`, with the actions of
/// `own` it lacks.
fn joined(own: ResourceSpec, mut extra: ResourceSpec) -> ResourceSpec {
    for action in own.actions {
        if !extra.actions.iter().any(|known| known.id == action.id) {
            extra.actions.push(action);
        }
    }
    extra
}

impl ui_app::component_lifecycle::WindowActivation for ResourceRoot {
    fn take_window_activation_intent(&self) -> bool {
        let own = self.native_presentation.take_window_activation_intent();
        let view = ui_app::component_lifecycle::take_window_activation_intent(self.app_view());
        own || view
    }
}

impl ui_app::component_lifecycle::HearsElsewhere for ResourceRoot {
    fn take_heard(&mut self) -> Vec<ui_app::component_lifecycle::Heard> {
        ui_app::component_lifecycle::take_heard(self.content.as_mut())
    }

    fn say(&mut self, said: &ui_app::component_lifecycle::Said) -> bool {
        ui_app::component_lifecycle::say_elsewhere(self.content.as_mut(), said)
    }
}

impl ui_app::component_lifecycle::WindowTitle for ResourceRoot {
    fn window_title(&self) -> Option<&str> {
        ui_app::component_lifecycle::window_title(self.app_view())
    }
}

impl ui_app::widget::WindowHistory for ResourceRoot {
    fn set_window_presents_history(&mut self, tab_presents: bool) {
        if let Some(history) =
            capability_mut::<dyn ui_app::widget::WindowHistory>(self.content.as_mut())
        {
            history.set_window_presents_history(tab_presents);
        }
    }

    fn window_history_control(&self) -> Option<ui_app::history_api::HistoryControl> {
        capability::<dyn ui_app::widget::WindowHistory>(self.app_view())?.window_history_control()
    }

    fn invoke_window_history_control(
        &mut self,
        control: ui_app::history_api::HistoryControl,
    ) -> Result<(), String> {
        capability_mut::<dyn ui_app::widget::WindowHistory>(self.content.as_mut())
            .ok_or("History is unavailable")?
            .invoke_window_history_control(control)
    }
}

impl ui_app::widget::Collaborative for ResourceRoot {
    fn take_collab_requests(&mut self) -> Vec<::collaboration::CollabRequest> {
        self.shown_to_ask();
        self.apply_shown_decisions();
        self.shown_remote.poll();
        let mut requests =
            ui_app::widget::Collaborative::take_collab_requests(&mut self.shown_remote);
        if let Some(content) =
            capability_mut::<dyn ui_app::widget::Collaborative>(self.content.as_mut())
        {
            requests.extend(content.take_collab_requests());
        }
        requests
    }

    fn handle_collab_event(&mut self, event: &::collaboration::CollabEvent) {
        ui_app::widget::Collaborative::handle_collab_event(&mut self.shown_remote, event);
        if let Some(content) =
            capability_mut::<dyn ui_app::widget::Collaborative>(self.content.as_mut())
        {
            content.handle_collab_event(event);
        }
    }
}

impl RootModel for ResourceRoot {
    tilo_ui_base::provides!(dyn ui_app::history_mode::capability::DocumentHistory, dyn ui_app::widget::Collaborative, #[cfg(not(target_family = "wasm"))] dyn ui_app::component_lifecycle::WindowActivation, #[cfg(not(target_family = "wasm"))] dyn ui_app::component_lifecycle::WindowTitle, dyn ui_app::component_lifecycle::HearsElsewhere, dyn ui_app::widget::WindowHistory; inner = content);

    fn view(&self) -> &(dyn Widget + 'static) {
        match &self.unreadable {
            Some((_, shown)) => shown.as_ref(),
            None => self.content.as_ref(),
        }
    }

    fn view_mut(&mut self) -> &mut (dyn Widget + 'static) {
        match &mut self.unreadable {
            Some((_, shown)) => shown.as_mut(),
            None => self.content.as_mut(),
        }
    }

    fn paints_ground(&self) -> bool {
        self.ground
    }

    fn take_structure_dirty(&mut self) -> bool {
        let swapped = std::mem::take(&mut self.swapped);
        self.view_mut().take_structure_dirty() || swapped
    }

    fn view_only_scroll(&self, event: &ui_app::winit::event::WindowEvent) -> bool {
        self.content.view_only_scroll(event)
    }

    fn take_structure_change(&mut self) -> tilo_ui_base::widget::StructureChange {
        let change = self.view_mut().take_structure_change();
        if std::mem::take(&mut self.swapped) {
            tilo_ui_base::widget::StructureChange::Rebuild
        } else {
            change
        }
    }

    fn resource_owners(&self) -> Vec<ui_app::history_mode::HistoryOwner> {
        let mut owners = self.storage.kept_beside();
        owners.extend(ui_app::bound_dispatch::resource_owners(
            self.content.as_ref(),
        ));
        owners
    }

    fn sync(&mut self, state: &AppModel, path: &ModelPath) {
        let (state, path) = tilo_ui_base::doc::document_ref(state, path);
        self.sync_over(state, path);
    }

    fn settle(
        &mut self,
        edits: &mut tilo_ui_base::widget::Edits<'_>,
        path: &ui_app::automerge::ObjId,
    ) {
        self.content.settle(edits, path);
    }

    fn draw(&mut self, ctx: &mut tilo_ui_base::DrawCtx<'_>) {
        let (scene, transform, text, theme, env) = ctx.parts();
        self.paint_ground(scene, transform, theme, &env);
        self.content.draw_child(scene, transform, text, theme, &env);
        self.save.seen();
    }

    fn needs_redraw(&self) -> bool {
        self.native_presentation.needs_redraw()
            || self.content.needs_redraw()
            || self.save.needs_redraw(tilo_process_services::time::now())
    }

    fn gives_up_at(&self) -> Option<tilo_process_services::time::Instant> {
        None
    }

    fn save_indicator(&self) -> &super::saves::SaveIndicator {
        &self.save
    }

    #[cfg(test)]
    fn save_indicator_mut(&mut self) -> &mut super::saves::SaveIndicator {
        &mut self.save
    }

    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }

    fn resource_operation_handlers(&self) -> HashSet<String> {
        let mut handlers = tilo_ui_base::host_operation::resource_operation_handlers(self.view());
        handlers.extend(
            crate::runner::operation_types()
                .iter()
                .map(|op| (*op).to_owned()),
        );
        if self.stages.opens() {
            handlers.insert(OPEN_OPERATION.to_owned());
        }
        handlers
    }

    fn poll_resource_operation(
        &mut self,
        invocation: tilo_actions::InvocationId,
        cancellation_requested: bool,
        doc: &AutoCommit,
        path: &ui_app::automerge::ObjId,
    ) -> Option<tilo_actions::InvocationUpdate> {
        tilo_ui_base::host_operation::poll_resource_operation(
            self.content.as_mut(),
            invocation,
            cancellation_requested,
            doc,
            path,
        )
    }

    fn start_operation(
        &mut self,
        op: &ResourceOperation<'_>,
        doc: &mut tilo_ui_base::widget::Edits<'_>,
        path: &ui_app::automerge::ObjId,
    ) -> Result<Option<ResourceOperationStart>, String> {
        self.start_operation_refused(op, doc, path)
            .map_err(tilo_resource::Refusal::into_reason)
    }

    fn start_operation_refused(
        &mut self,
        op: &ResourceOperation<'_>,
        doc: &mut tilo_ui_base::widget::Edits<'_>,
        path: &ui_app::automerge::ObjId,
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
            self.native_presentation.request_activation();
            return Ok(Some(ResourceOperationStart::Completed(
                tilo_actions::ActionOutput::default(),
            )));
        }
        tilo_ui_base::host_operation::start_operation(self.view_mut(), op, doc, path)
            .map_err(tilo_resource::Refusal::new)
    }
}

impl RootPublishes for ResourceRoot {
    fn resources_for(
        &self,
        member: Option<&tilo_actions::PresenceId>,
        doc: &AutoCommit,
    ) -> Vec<ResourceSpec> {
        let _viewer = member
            .cloned()
            .map(ui_app::invocation_scope::ViewerScope::enter);
        let mut own = self.own_resource();
        // The view publishes what its instance holds, never a document
        // action: those would be the record's. One naming the root joins it.
        let mut resources = Vec::new();
        for extra in ui_app::widget::resources::resources_for(self.app_view(), member, doc) {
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

    fn resource_for(
        &self,
        member: Option<&tilo_actions::PresenceId>,
        doc: &AutoCommit,
        id: &str,
    ) -> Option<ResourceSpec> {
        if id == self.kind {
            return self.resources_for(member, doc).into_iter().next();
        }
        ui_app::widget::resources::resource_for(self.app_view(), member, doc, id)
            .map(tilo_resource::share::resolved_outside_document)
    }

    fn published_action(
        &self,
        id: &str,
        spec: tilo_actions::ActionSpec,
    ) -> tilo_actions::ActionSpec {
        ui_app::widget::resources::published_action(self.app_view(), id, spec)
    }

    fn document_action_result(
        &self,
        doc: &AutoCommit,
        address: &tilo_actions::ActionAddress,
        changes: &[ui_app::automerge::Patch],
    ) -> Option<serde_json::Value> {
        ui_app::widget::resources::document_action_result(self.app_view(), doc, address, changes)
    }
}

impl ui_app::history_mode::capability::DocumentHistory for ResourceRoot {
    fn history_registration(
        &self,
    ) -> Result<
        Option<ui_app::history_mode::HistoryRegistration>,
        ui_app::history_mode::HistoryRegistrationError,
    > {
        ui_app::history_mode::capability::history_registration(self.app_view())
    }

    fn history_restore_readiness(&self, scope: &str) -> Result<(), String> {
        capability::<dyn ui_app::history_mode::capability::DocumentHistory>(self.app_view())
            .map_or(Ok(()), |content| content.history_restore_readiness(scope))
    }

    fn document_history_definition(
        &self,
    ) -> Option<&'static ui_app::history_mode::HistoryDefinition> {
        ui_app::history_mode::capability::document_history_definition(self.app_view())
    }

    fn document_action_applied(
        &mut self,
        action: &tilo_actions::EncodedAction,
        before: &[ui_app::automerge::ChangeHash],
        doc: &ui_app::automerge::AutoCommit,
        path: &ui_app::automerge::ObjId,
    ) {
        if let Some(content) = capability_mut::<dyn ui_app::history_mode::capability::DocumentHistory>(
            self.content.as_mut(),
        ) {
            content.document_action_applied(action, before, doc, path);
        }
    }
}

impl RootApp for ResourceRoot {
    fn app_kind(&self) -> AppKind {
        AppKind::Editor
    }

    fn app_title(&self) -> &str {
        self.title
    }

    fn app_icon(&self) -> IconDescriptor {
        self.icon.clone()
    }

    fn take_process_intent(&mut self) -> Option<ui_app::widget::AppProcessIntent> {
        fn take(widget: &mut dyn Widget) -> Option<ui_app::widget::AppProcessIntent> {
            if let Some(intent) = ui_app::component_lifecycle::take_process_intent(widget) {
                return Some(intent);
            }
            widget.children_mut().into_iter().find_map(take)
        }
        take(self.content.as_mut())
    }

    fn take_save_retry(&mut self) -> bool {
        self.save.take_resource_retry()
    }

    fn resource_save_status(&mut self, status: ResourceSaveStatus) -> bool {
        let shown = self
            .save
            .record(&status, tilo_process_services::time::now());
        self.saved.set_if_changed(status);
        shown
    }

    fn record_refused(&mut self, refusal: &ui_app::resource::ResourceRefusal) {
        tracing::warn!(
            ?refusal,
            kind = self.kind,
            "the workspace refused the record's change"
        );
        self.typed.represent();
    }

    fn capture_application_view(&self) -> Result<Option<ApplicationLocalView>, ThawError> {
        capability::<dyn ApplicationViewState>(self.app_view())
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

fn unreadable_state(reason: &str) -> ui_app::widget::EmptyState {
    ui_app::widget::EmptyState::new(tilo_ui_base::i18n::widget_text("framework-unreadable"))
        .with_icon(tilo_ui_base::icons::Icon::CircleAlert)
        .with_message(tilo_ui_base::i18n::widget_text("framework-unreadable-hint"))
        .with_details(reason)
}
