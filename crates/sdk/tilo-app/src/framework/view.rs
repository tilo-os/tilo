//! Building a window's view: the widget it shows over its record, read from
//! the record's live state.

use std::rc::Rc;

use tilo_resource::Resource;
use tilo_ui_base::LocalState;
use tilo_ui_base::widget::Element;
use ui_app::resource::ResourceSaveStatus;

use super::env::ResourceEnv;
use super::live::Live;
use super::scenario::Run;
use super::settings::ViewStorage;
use super::stage::Stages;
use super::surface::ResourceSurface;

/// Everything a view needs: the record's live state, local state, what a
/// search hit or an agent's `open` shows, and the surface it hosts.
pub struct ViewCx<R: Resource> {
    pub(crate) env: ResourceEnv<R>,
    pub(crate) stages: Stages,
}

impl<R: Resource> std::ops::Deref for ViewCx<R> {
    type Target = ResourceEnv<R>;
    fn deref(&self) -> &ResourceEnv<R> {
        &self.env
    }
}

impl<R: Resource> ViewCx<R> {
    /// The scope of a freshly built root view: its own save status and
    /// staging, which no other root shares.
    pub(crate) fn root(
        live: Live<R>,
        alive: &Rc<()>,
        me: Option<tilo_resource::MemberId>,
        run: Run,
        storage: Rc<ViewStorage>,
        wake: Option<tilo_process_services::wake::WakeHandle>,
    ) -> Self {
        Self {
            env: ResourceEnv {
                live,
                alive: Rc::downgrade(alive),
                me,
                saved: LocalState::new(ResourceSaveStatus::Saved),
                saves: super::Saves::default(),
                run,
                storage,
                wake,
            },
            stages: Stages::new(),
        }
    }

    /// The live resource state.
    pub fn live(&self) -> &Live<R> {
        &self.live
    }

    /// Typed process-local view state: never persisted, shared or undone.
    pub fn local<V: Send + Sync + 'static>(&self, initial: V) -> LocalState<V> {
        LocalState::new(initial)
    }

    /// Show what a search hit or an agent's `open` names: `open` runs with
    /// its anchor. It may refuse an anchor it cannot show by returning
    /// `Err`; the person or agent is told why.
    pub fn on_open<O: tilo_resource::Outcome>(&self, mut open: impl FnMut(&str) -> O + 'static) {
        self.stages.push_opener(
            self.alive.clone(),
            Box::new(move |anchor| {
                open(anchor)
                    .into_result()
                    .map_err(|refusal| refusal.reason().to_owned())
            }),
        );
    }

    /// Stage the screenshot scenario in the view's own state, once the
    /// window is laid out.
    pub fn on_stage(&self, stage: impl FnMut(Option<&str>) + 'static) {
        self.stages.push(self.alive.clone(), Box::new(stage));
    }

    /// Host a custom widget that takes part through the [`ResourceSurface`]
    /// contract.
    pub fn surface<S>(&self, surface: S) -> Element
    where
        S: ResourceSurface<R> + 'static,
    {
        super::surface::host_surface(&self.live, &self.stages, self.alive.clone(), surface)
    }
}
