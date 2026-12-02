//! The bodies of [`Widget`]'s default methods that walk a widget's children.

use automerge::ObjId;
use taffy::{NodeId, TaffyTree};
use vello::kurbo::Rect;

use super::{AppModel, ModelPath, Widget};

use crate::time::Instant;

/// A widget's children, read-only: [`Widget::for_each_child`] of the widget
/// a default method runs for.
pub(super) type EachChild<'a> = &'a dyn Fn(&mut dyn FnMut(&dyn Widget));

/// A widget's children, mutably: [`Widget::children_mut`].
pub(super) type ChildrenMut<'a> = Vec<&'a mut (dyn Widget + 'a)>;

pub(super) fn mount_native_views(
    children: ChildrenMut<'_>,
    host: &crate::widget::native_view::NativeViewHost<'_>,
) {
    for child in children {
        child.mount_native_views(host);
    }
}

pub(super) fn unmount_native_views(children: ChildrenMut<'_>) {
    for child in children {
        child.unmount_native_views();
    }
}

pub(super) fn native_view_frame_start(children: ChildrenMut<'_>) {
    for child in children {
        child.native_view_frame_start();
    }
}

pub(super) fn set_platform_conventions(
    children: ChildrenMut<'_>,
    conventions: crate::platform::PlatformConventions,
) {
    for child in children {
        child.set_platform_conventions(conventions);
    }
}

/// Lay everything `children` holds at `scale` (see [`super::Widget::set_visual_scale`]).
pub fn set_visual_scale(children: ChildrenMut<'_>, scale: f64) {
    for child in children {
        child.set_visual_scale(scale);
    }
}

pub fn set_interaction_environment(
    children: ChildrenMut<'_>,
    environment: crate::interaction::InteractionEnvironment,
) {
    for child in children {
        child.set_interaction_environment(environment);
    }
}

pub(super) fn set_window_bar_control(children: ChildrenMut<'_>, in_bar: bool) {
    for child in children {
        child.set_window_bar_control(in_bar);
    }
}

pub(super) fn sync(children: ChildrenMut<'_>, state: &AppModel, path: &ModelPath) {
    for child in children {
        child.sync(state, path);
    }
}

pub fn update(children: ChildrenMut<'_>, state: &AppModel, path: &ModelPath) -> bool {
    let mut changed = false;
    for child in children {
        changed |= child.update(state, path);
    }
    changed
}

pub(super) fn settle(children: ChildrenMut<'_>, edits: &mut super::Edits<'_>, path: &ObjId) {
    for child in children {
        child.settle(edits, path);
    }
}

pub(super) fn for_each_child(children: Vec<&dyn Widget>, visitor: &mut dyn FnMut(&dyn Widget)) {
    for child in children {
        visitor(child);
    }
}

pub(super) fn reveal_descendant(
    children: ChildrenMut<'_>,
    target: *const dyn Widget,
    rect: vello::kurbo::Rect,
) -> bool {
    // A child that stands for the target (a decorator around it, a menu area over a list) is
    // where the target is: the target itself is never among the children it lists.
    children
        .into_iter()
        .any(|child| child.stands_for(target.cast::<()>()) || child.reveal_descendant(target, rect))
}

pub(super) fn take_action_palette_request(
    children: ChildrenMut<'_>,
) -> Option<tilo_action_types::ActionAddress> {
    children
        .into_iter()
        .find_map(|child| child.take_action_palette_request())
}

pub(super) fn take_search_request(children: ChildrenMut<'_>) -> bool {
    children
        .into_iter()
        .any(|child| child.take_search_request())
}

pub(super) fn focus_requested(
    children: ChildrenMut<'_>,
    target: Option<NodeId>,
    tree: &TaffyTree<()>,
) {
    for child in children {
        child.focus_requested(target, tree);
    }
}

/// The text-key-action path [`Widget::perform_semantic_action`] decodes: the key path a
/// `tilo.key-action:` target names, or `None` for any other target.
pub(super) fn key_action_path(target: &str) -> Option<Vec<u64>> {
    // `AccessNode::with_keyed_action_routes` publishes a custom-painted
    // control through the same semantic target that search and agents
    // consume. Decode that target here, at the Widget boundary, so the
    // app author implements `perform_action` once and gets every input
    // route promised by the adapter. Explicit semantic targets keep using
    // their widget-specific implementations because they do not carry
    // this reserved prefix.
    let (_, encoded_path) = target
        .strip_prefix("tilo.key-action:")
        .and_then(|target| target.rsplit_once(':'))?;
    let key_path = encoded_path
        .split('/')
        .map(str::parse::<u64>)
        .collect::<Result<Vec<_>, _>>()
        .ok()?;
    (!key_path.is_empty()).then_some(key_path)
}

pub(super) fn ime_requires_deferred_ack(caret: Option<Rect>, each: EachChild<'_>) -> bool {
    let mut required = false;
    each(&mut |child| {
        if child.ime_cursor_rect() == caret && child.ime_content().is_some() {
            required |= child.ime_requires_deferred_ack();
        }
    });
    required
}

pub(super) fn ime_refuses_ordinary_commits(caret: Option<Rect>, each: EachChild<'_>) -> bool {
    let mut refused = false;
    each(&mut |child| {
        if child.ime_cursor_rect() == caret && child.ime_content().is_some() {
            refused |= child.ime_refuses_ordinary_commits();
        }
    });
    refused
}

fn typing_child<'a>(children: ChildrenMut<'a>, caret: Rect) -> Option<&'a mut (dyn Widget + 'a)> {
    children
        .into_iter()
        .find(|child| child.ime_cursor_rect() == Some(caret) && child.ime_content().is_some())
}

pub(super) fn start_deferred_text(
    children: ChildrenMut<'_>,
    caret: Rect,
) -> Option<tilo_presentation::text_input::Receipt> {
    typing_child(children, caret)?.start_deferred_text()
}

pub(super) fn commit_deferred_text(
    children: ChildrenMut<'_>,
    caret: Rect,
    text: &str,
) -> Option<tilo_presentation::text_input::Receipt> {
    typing_child(children, caret)?.commit_deferred_text(text)
}

pub(super) fn ime_multiline(caret: Rect, each: EachChild<'_>) -> bool {
    let mut matching = 0_usize;
    let mut multiline = false;
    each(&mut |child| {
        if child.ime_cursor_rect() == Some(caret)
            && child.ime_content().is_some_and(|content| {
                !content.is_secret() && content.purpose != crate::ime::InputPurpose::Terminal
            })
        {
            matching = matching.saturating_add(1);
            multiline = child.ime_multiline();
        }
    });
    matching == 1 && multiline
}

pub(super) fn ime_edit_fingerprint(
    caret: Rect,
    key: &[u8; 32],
    each: EachChild<'_>,
    own: &dyn Fn() -> Option<crate::a11y::AccessNode>,
) -> Option<[u8; 32]> {
    let mut index = 0_usize;
    let mut selected = None;
    let mut ambiguous = false;
    each(&mut |child| {
        if child.ime_cursor_rect() == Some(caret) && child.ime_content().is_some() {
            if selected.is_some() {
                ambiguous = true;
            }
            selected = Some(
                child
                    .ime_edit_fingerprint(key)
                    .map(|stamp| crate::ime::scoped_fingerprint(&index.to_le_bytes(), stamp, key)),
            );
        }
        index = index.saturating_add(1);
    });
    if ambiguous {
        return None;
    }
    if let Some(selected) = selected {
        return selected;
    }
    let node = own()?;
    if node.state.protected || node.state.read_only {
        return None;
    }
    let selection = node.text_selection?;
    Some(crate::ime::edit_fingerprint(
        &node.value?,
        selection.anchor,
        selection.focus,
        key,
    ))
}

pub fn on_nav_gesture(
    children: ChildrenMut<'_>,
    dir: crate::gesture::NavDirection,
    state: &AppModel,
    path: &ModelPath,
) -> bool {
    children
        .into_iter()
        .any(|child| child.on_nav_gesture(dir, state, path))
}

pub fn nav_availability(children: Vec<&dyn Widget>) -> crate::gesture::NavAvailability {
    children
        .into_iter()
        .fold(crate::gesture::NavAvailability::default(), |seen, child| {
            seen.or(child.nav_availability())
        })
}

pub(super) fn take_accessibility_request(
    children: ChildrenMut<'_>,
) -> Option<crate::a11y::AccessibilityRequest> {
    children
        .into_iter()
        .find_map(|child| child.take_accessibility_request())
}

#[cfg(feature = "model")]
pub(super) fn take_app_activation(
    children: ChildrenMut<'_>,
    ready: bool,
) -> Option<crate::widget::AppActivation> {
    children
        .into_iter()
        .find_map(|child| child.take_app_activation(ready))
}

pub(super) fn keeps_input(
    children: ChildrenMut<'_>,
    event: &winit::event::WindowEvent,
    modifiers: winit::event::Modifiers,
) -> bool {
    children
        .into_iter()
        .any(|child| child.keeps_input(event, modifiers))
}

pub(super) fn take_focus_request(children: ChildrenMut<'_>) -> Option<String> {
    children
        .into_iter()
        .find_map(|child| child.take_focus_request())
}

pub(super) fn dev_route(children: Vec<&dyn Widget>) -> Option<super::router::RouteSnapshot> {
    children.into_iter().find_map(|child| child.dev_route())
}

pub(super) fn restore_dev_route(
    children: ChildrenMut<'_>,
    route: &super::router::RouteSnapshot,
) -> bool {
    children
        .into_iter()
        .any(|child| child.restore_dev_route(route))
}

pub(super) fn set_motion_reduced(children: ChildrenMut<'_>, reduced: bool) {
    for child in children {
        child.set_motion_reduced(reduced);
    }
}

/// The most any child magnifies what it holds (see [`super::Widget::magnification`]).
pub fn magnification(each: EachChild<'_>) -> f64 {
    let mut most: f64 = 1.0;
    each(&mut |child| {
        most = most.max(child.magnification());
    });
    most
}

pub fn needs_animation_frame(each: EachChild<'_>) -> bool {
    let mut needed = false;
    each(&mut |child| {
        if !needed {
            needed = child.needs_animation_frame();
        }
    });
    needed
}

pub fn next_wake_deadline(each: EachChild<'_>) -> Option<Instant> {
    let mut earliest = None;
    each(&mut |child| {
        if let Some(deadline) = child.next_wake_deadline() {
            earliest = Some(earliest.map_or(deadline, |old: Instant| old.min(deadline)));
        }
    });
    earliest
}

/// Serve every child's due deadline: a subtree serves its own by serving its children's, as it asks
/// them for the earliest one ([`next_wake_deadline`]).
pub fn serve_deadline(children: ChildrenMut<'_>, now: Instant) -> bool {
    let mut served = false;
    for child in children {
        served |= child.serve_deadline(now);
    }
    served
}

pub fn holds_frame_until(each: EachChild<'_>, now: Instant) -> Option<Instant> {
    let mut latest = None;
    each(&mut |child| {
        if let Some(until) = child.holds_frame_until(now) {
            latest = Some(latest.map_or(until, |old: Instant| old.max(until)));
        }
    });
    latest
}

pub(super) fn modal_capture(each: EachChild<'_>) -> Option<Rect> {
    let mut capture = None;
    each(&mut |child| {
        if capture.is_none() {
            capture = child.modal_capture();
        }
    });
    capture
}

/// Close every modal among `children`, as a widget's own default does: the children's own
/// dismissals, in turn.
pub(super) fn dismiss_presented_modal(children: ChildrenMut<'_>) -> bool {
    let mut dismissed = false;
    for child in children {
        dismissed |= child.dismiss_presented_modal();
    }
    dismissed
}

/// Whether a widget presenting `capture` or having `children` presents a modal still drawn:
/// its own, or one of its children's.
pub(super) fn presents_modal(capture: Option<Rect>, each: EachChild<'_>) -> bool {
    if capture.is_some() {
        return true;
    }
    let mut presented = false;
    each(&mut |child| {
        if !presented {
            presented = child.presents_modal();
        }
    });
    presented
}

pub fn take_structure_dirty(children: ChildrenMut<'_>) -> bool {
    let mut dirty = false;
    for child in children {
        dirty |= child.take_structure_dirty();
    }
    dirty
}

pub fn has_pending_visual_work(each: EachChild<'_>) -> bool {
    let mut pending = false;
    each(&mut |child| pending |= child.has_pending_visual_work());
    pending
}

pub(super) fn has_transient_feedback(children: Vec<&dyn Widget>) -> bool {
    children
        .into_iter()
        .any(|child| child.has_transient_feedback())
}

fn any_child(each: EachChild<'_>, dirty: fn(&dyn Widget) -> bool) -> Option<bool> {
    let mut has_children = false;
    let mut found = false;
    each(&mut |child| {
        has_children = true;
        if !found {
            found = dirty(child);
        }
    });
    has_children.then_some(found)
}

/// Whether a container must draw again: a child is dirty, or one of them is
/// on its way (`needs_animation_frame`) and paints other pixels this frame.
/// A cache is only as fresh as the child that can repaint itself.
pub fn needs_redraw(each: EachChild<'_>) -> bool {
    any_child(each, |child| {
        child.needs_redraw() || child.needs_animation_frame()
    })
    .unwrap_or(false)
}

pub fn is_layout_dirty(each: EachChild<'_>) -> bool {
    any_child(each, |child| child.is_layout_dirty()).unwrap_or(true)
}

/// [`Widget::layout_needs_measure`] of the children; `None` without any.
pub fn layout_needs_measure(each: EachChild<'_>) -> Option<bool> {
    any_child(each, |child| child.layout_needs_measure())
}

pub fn mark_drawn(children: ChildrenMut<'_>) {
    for child in children {
        child.mark_drawn();
    }
}

pub(super) fn release_scene_cache(children: ChildrenMut<'_>) {
    for child in children {
        child.release_scene_cache();
    }
}

pub fn draw_overlay(children: ChildrenMut<'_>, ctx: &mut crate::draw::DrawCtx<'_>) {
    for child in children {
        child.draw_overlay(ctx);
    }
}
