//! History mode for every framework app: past versions rendered by the app's
//! own view, read-only.
//!
//! A view is a function of the resource state, so a historical version needs
//! no separate renderer: the framework reads the resource from the frozen
//! document, builds the view again with editing disabled, and lays it out in
//! History mode's preview pane. Restoring a version is equally generic: the
//! store's `restore` verb, checked against what the resource reads.

use std::any::TypeId;

use tilo_resource::{Reader, Resource};
use ui_app::automerge::AutoCommit;
use ui_app::history_mode::{
    FrozenRootPreview, HistoryDefinition, HistoryPresentation, HistoryPreview,
    HistoryScopeDefinition, PreviewInput, PreviewView,
};
use ui_app::vello::kurbo::Rect;

use super::app::{Editing, ResourceApp, build_root, leaked};
use super::root::ResourceRoot;
use ui_app::storage::AppStorage;

struct HistoryKey<A>(std::marker::PhantomData<A>);

/// The History of `A`'s window: its record's versions, drawn by its own view.
pub(crate) fn history_definition<A: ResourceApp>() -> &'static HistoryDefinition {
    leaked(TypeId::of::<HistoryKey<A>>(), || {
        history_definition_of(
            super::app::hooks::<A>().id(),
            (<A::Resource as Resource>::LABEL, preview::<A>),
        )
    })
}

#[inline(never)]
fn history_definition_of(
    app_id: &'static str,
    (label, create): (&'static str, ui_app::history_mode::PreviewFactory),
) -> HistoryDefinition {
    let scopes: &'static [HistoryScopeDefinition] = Box::leak(Box::new([HistoryScopeDefinition {
        key: "resource",
        title: label,
        presentation: HistoryPresentation::Domain { create },
    }]));
    HistoryDefinition { app_id, scopes }
}

fn preview<A: ResourceApp>(input: PreviewInput) -> Result<Box<dyn HistoryPreview>, String> {
    preview_of(input, <A::Resource as Resource>::LABEL, &past_root::<A>)
}

/// [`preview`] of the app whose root over a past version `root` builds;
/// `label` is its resource's [`Resource::LABEL`]. Not generic, so loading
/// the version is compiled once rather than for every app.
#[inline(never)]
fn preview_of(
    input: PreviewInput,
    label: &'static str,
    root: &dyn Fn(&AutoCommit) -> Result<ResourceRoot, String>,
) -> Result<Box<dyn HistoryPreview>, String> {
    let doc = AutoCommit::load(input.snapshot.bytes()).map_err(|error| error.to_string())?;
    let root = root(&doc)?;
    Ok(open_preview(root, doc, label, input.initial_view))
}

/// [`open_preview`] of a copy of `doc`. Not generic, so the generic code
/// that calls it never holds a document, and a document's teardown is
/// compiled once rather than in every app.
#[inline(never)]
fn open_preview(
    root: ResourceRoot,
    doc: AutoCommit,
    label: &'static str,
    view: PreviewView,
) -> Box<dyn HistoryPreview> {
    Box::new(past_preview(root, doc, label).with_view(view))
}

/// `root` drawing `doc`, the past version it was built over; `label` is
/// the shown resource's [`Resource::LABEL`].
fn past_preview(root: ResourceRoot, doc: AutoCommit, label: &'static str) -> FrozenRootPreview {
    FrozenRootPreview::new(root.into_root_widget(), doc, label)
}

/// `A`'s root over `doc`, a frozen past version: read-only, keeping
/// nothing of the person's.
fn past_root<A: ResourceApp>(doc: &AutoCommit) -> Result<ResourceRoot, String> {
    let reader = Reader::<A::Resource>::read(doc).map_err(|error| error.to_string())?;
    Ok(build_root::<A>(
        reader,
        Editing::ReadOnly(Box::new(super::scenario::Run::past())),
        AppStorage::for_app(super::app::hooks::<A>().id()),
        super::settings::Hosted::default(),
    ))
}

/// What draws a part's version in a window of its app ([`part_preview`]).
#[cfg(not(target_family = "wasm"))]
type RootBuilder<'a> = dyn Fn(&AutoCommit) -> Result<ResourceRoot, String> + 'a;

/// Lay out `A`'s view over `doc`, a frozen past version, in `bounds` and
/// draw it: what `render` answers for a version.
#[cfg(not(target_family = "wasm"))]
pub(crate) fn draw_past<A: ResourceApp>(
    doc: AutoCommit,
    bounds: Rect,
    scene: &mut ui_app::vello::Scene,
    transform: ui_app::vello::kurbo::Affine,
    theme: &tilo_ui_base::Theme,
) -> Result<(), String> {
    draw_over(
        doc,
        (<A::Resource as Resource>::LABEL, &past_root::<A>),
        bounds,
        scene,
        transform,
        theme,
    )
}

/// [`draw_past`] of the app whose root over `doc` the second of `app`
/// builds, its resource labelled the first. Not generic, so the generic code
/// that calls it never holds a document, and the drawing and a document's
/// teardown are compiled once rather than in every app.
#[cfg(not(target_family = "wasm"))]
#[inline(never)]
fn draw_over(
    doc: AutoCommit,
    (label, root): (&'static str, &RootBuilder<'_>),
    bounds: Rect,
    scene: &mut ui_app::vello::Scene,
    transform: ui_app::vello::kurbo::Affine,
    theme: &tilo_ui_base::Theme,
) -> Result<(), String> {
    let root = root(&doc)?;
    let mut preview = past_preview(root, doc, label);
    let mut text = tilo_ui_base::text_render::TextRenderer::new();
    preview.layout(bounds, &mut text, theme)?;
    preview.draw(scene, transform, &mut text, theme);
    Ok(())
}
