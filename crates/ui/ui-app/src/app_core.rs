//! The app core: what [`crate::app::App`] does while its frames run, written once.

use std::collections::HashMap;

use taffy::{NodeId, TaffyTree};

#[cfg(feature = "model")]
use crate::history_mode::embedded::{PendingCommand, PendingCommandOutcome};
#[cfg(feature = "model")]
use crate::history_mode::pending_controls::{
    ContinuationCommand, PendingControlStatus, PreparedContinuation,
};
use tilo_ui_base::widget::Widget;

#[cfg(feature = "model")]
mod controls;
mod keys;
mod tooltips;

#[cfg(feature = "model")]
pub(crate) use controls::{FollowUpControl, WaitingControl, json_argument};
pub(crate) use keys::RootEvent;
pub(crate) use tooltips::TooltipLayer;

/// A host's document and laid-out widget tree, borrowed for one read.
pub(crate) struct AppTree<'a> {
    #[cfg(feature = "model")]
    pub(crate) state: &'a crate::State,
    pub(crate) root: &'a dyn Widget,
    /// The app's registered framework History, when it has one.
    #[cfg(feature = "model")]
    pub(crate) history: Option<&'a crate::history_mode::host::HistoryHost>,
    pub(crate) bindings: &'a tilo_ui_base::widget::bound_nodes::BoundNodeMap,
    pub(crate) node_map: &'a HashMap<NodeId, *mut dyn Widget>,
    pub(crate) taffy: &'a TaffyTree<()>,
    pub(crate) focused: Option<NodeId>,
    /// The laid-out root, once the host built its layout.
    pub(crate) root_node: Option<NodeId>,
    #[cfg(feature = "model")]
    pub(crate) pointer: &'a PointerPlace,
}

impl AppTree<'_> {
    /// The window a palette is asked for from, when the root lays several out (the shell's strip of
    /// app tiles): the tile under the pointer that pressed, else the one holding keyboard focus.
    #[cfg(feature = "model")]
    pub(crate) fn invoking_window_rect(&self) -> Option<vello::kurbo::Rect> {
        crate::action_palette::invoking_window(
            self.taffy,
            self.root_node,
            self.pointer.pressed_at,
            self.focused,
            |node| {
                self.inspect_node(node, crate::action_palette::tile_rect)
                    .ok()
                    .flatten()
            },
        )
    }

    /// The control the person acted on last, in window coordinates: under their last press, else the
    /// one holding the keyboard.
    #[cfg(feature = "model")]
    pub(crate) fn acting_control_rect(&self) -> Option<vello::kurbo::Rect> {
        crate::control_notice::acting_control(
            self.taffy,
            self.root_node,
            self.pointer.pressed_at,
            self.focused,
            |node| {
                self.inspect_node(node, |widget| {
                    Some((widget.get_rect(), widget.is_focusable()))
                })
                .ok()
                .flatten()
            },
        )
    }

    /// Read the widget laid out at `node`, through its component binding.
    pub(crate) fn inspect_node<R>(
        &self,
        node: NodeId,
        callback: impl FnOnce(&dyn Widget) -> R,
    ) -> Result<R, crate::bound_dispatch::BoundDispatchError> {
        // SAFETY: the host owns this stable tree; no target reference escapes.
        unsafe {
            tilo_ui_base::widget::bound_nodes::inspect_bound_node(
                self.bindings,
                self.node_map,
                node,
                callback,
            )
            .map_err(Into::into)
        }
    }

    /// Whether `node` is History's: its chrome, or an embedded History surface's.
    #[cfg(feature = "model")]
    pub(crate) fn history_owns(&self, node: NodeId) -> bool {
        crate::history_mode::embedded::owns_node(self.root, node, self.taffy)
            || self
                .history
                .is_some_and(|history| history.owns_node(node, self.taffy))
    }

    /// The presented action palette's laid-out node: while it is up, the whole focus order.
    pub(crate) fn action_palette_node(&self) -> Option<NodeId> {
        self.node_map.keys().copied().find(|&node| {
            self.inspect_node(node, |widget| widget.test_id() == Some("action-palette"))
                .unwrap_or(false)
        })
    }

    /// What embedded History surfaces allow of the focus order.
    #[cfg(feature = "model")]
    pub(crate) fn focus_restrictions(&self) -> crate::focus_navigation::FocusRestrictions {
        crate::history_mode::embedded::focus_restrictions(self.root, self.taffy)
    }

    /// Without the model no History surface is embedded: focus is restricted nowhere.
    #[cfg(not(feature = "model"))]
    pub(crate) fn focus_restrictions(&self) -> crate::focus_navigation::FocusRestrictions {
        crate::focus_navigation::FocusRestrictions::default()
    }

    /// The keyboard focus order of the app laid out at `app_node`, and whether a focus trap holds it:
    /// read off the layout maps where History (open for review, it is walked instead), an embedded
    /// History surface or a hosted component lays out nodes the widget walk cannot reach, else walked
    /// over the widget tree.
    pub(crate) fn focus_order_under(
        &self,
        app_node: NodeId,
        restrictions: &crate::focus_navigation::FocusRestrictions,
    ) -> (Vec<NodeId>, bool) {
        // Focus travels the laid out tree: a widget can lay its children out
        // under nodes of its own (a shell's columns), and a component or
        // History lays out nodes no widget lists as a child, so a walk of the
        // widgets beside the layout pairs controls with the wrong nodes.
        #[cfg(feature = "model")]
        let root = self
            .history
            .and_then(|history| history.review_layout_node())
            .unwrap_or(app_node);
        #[cfg(not(feature = "model"))]
        let root = app_node;
        self.layout_map_focus_order(root, restrictions)
    }

    /// The focus order under `root` read off the layout maps, as History and embedded History surfaces
    /// need it, and whether a trap holds it.
    pub(crate) fn layout_map_focus_order(
        &self,
        root: NodeId,
        restrictions: &crate::focus_navigation::FocusRestrictions,
    ) -> (Vec<NodeId>, bool) {
        // One sweep asks every mapped node, entering each component's scope
        // once rather than once a node.
        let sweep = std::cell::RefCell::new(tilo_ui_base::widget::bound_nodes::NodeSweep::new(
            self.bindings,
            self.node_map,
        ));
        crate::focus_navigation::layout_map_order(
            root,
            self.taffy,
            restrictions,
            self.focus_surface(),
            |node| {
                // SAFETY: the host owns this stable tree; no target reference
                // escapes.
                unsafe {
                    sweep
                        .borrow_mut()
                        .inspect(node, crate::focus_navigation::probe)
                }
                .ok()
            },
            |node| {
                // SAFETY: the host owns this stable tree; no target reference
                // escapes.
                unsafe {
                    sweep
                        .borrow_mut()
                        .inspect(node, |widget| widget.focus_child_order())
                }
                .ok()
                .flatten()
            },
        )
    }

    /// The surface laid over the app that focus order reads: its registered History.
    #[cfg(feature = "model")]
    fn focus_surface(&self) -> Option<&dyn crate::focus_navigation::FocusSurface> {
        self.history
            .map(|history| history as &dyn crate::focus_navigation::FocusSurface)
    }

    /// Without the model nothing is laid over the app.
    #[cfg(not(feature = "model"))]
    #[allow(
        clippy::unused_self,
        reason = "the model build reads the app's History here"
    )]
    const fn focus_surface(&self) -> Option<&dyn crate::focus_navigation::FocusSurface> {
        None
    }

    /// The control of `order` that takes focus when content resets it: the one the content marks as its
    /// default (so Enter takes the encouraged action), else the first.
    pub(crate) fn default_focus(&self, order: &[NodeId]) -> Option<NodeId> {
        order
            .iter()
            .copied()
            .find(|&node| {
                self.inspect_node(node, |widget| widget.is_default_keyboard_focus())
                    .unwrap_or(false)
            })
            .or_else(|| order.first().copied())
    }

    /// The controls in `order` that the tree marks as the keyboard's default, by the identity each
    /// keeps across a rebuild, with the node each stands at.
    pub(crate) fn default_focus_controls(&self, order: &[NodeId]) -> Vec<(String, NodeId)> {
        let mut sweep =
            tilo_ui_base::widget::bound_nodes::NodeSweep::new(self.bindings, self.node_map);
        let mut controls = Vec::new();
        for &node in order {
            // SAFETY: the host owns this stable tree; no target reference escapes.
            let identity = unsafe {
                sweep.inspect(node, |widget| {
                    widget
                        .is_default_keyboard_focus()
                        .then(|| tilo_ui_base::widget::layout::focus_identity(widget))
                        .flatten()
                })
            }
            .ok()
            .flatten();
            if let Some(identity) = identity {
                controls.push((identity, node));
            }
        }
        controls
    }

    /// Whether the app's registered History is still valid over its root.
    #[cfg(feature = "model")]
    pub(crate) fn validate_history_registration(
        &self,
    ) -> Result<(), crate::history_mode::HistoryRegistrationError> {
        let history = self
            .history
            .ok_or(crate::history_mode::HistoryRegistrationError::Missing)?;
        history.validate()?;
        history.validate_root(self.root)
    }

    /// What the laid-out widgets offer at `point` (logical coords) for the pointer's shape
    /// ([`tilo_ui_base::widget::cursor`]).
    pub(crate) fn cursor_pick_at(
        &self,
        point: vello::kurbo::Point,
    ) -> tilo_ui_base::widget::cursor::CursorPick {
        let mut pick = tilo_ui_base::widget::cursor::CursorPick::default();
        for &node in self.node_map.keys() {
            let _ = self.inspect_node(node, |widget| pick.offer(widget, point));
        }
        pick
    }

    /// Every tooltip a laid-out widget offers at `point` (logical coords), with the side of its control
    /// it prefers.
    pub(crate) fn tooltips_at(
        &self,
        point: vello::kurbo::Point,
    ) -> Vec<(
        vello::kurbo::Rect,
        String,
        tilo_ui_base::widget::TooltipSide,
    )> {
        self.node_map
            .keys()
            .filter_map(|&node| {
                self.inspect_node(node, |widget| {
                    crate::widget::tooltip::placed_target_at(widget, point)
                })
                .ok()
                .flatten()
            })
            .collect()
    }

    /// Whether a laid-out widget claims raw per-finger touch at `point` (logical coords); see
    /// [`Widget::claims_raw_touch`].
    pub(crate) fn claims_raw_touch_at(&self, point: vello::kurbo::Point) -> bool {
        self.node_map.keys().any(|&node| {
            self.inspect_node(node, |widget| {
                widget.get_rect().contains(point) && widget.claims_raw_touch(point)
            })
            .unwrap_or(false)
        })
    }

    /// What a contact beginning at `point` (logical coords) means: raw for a widget that reads fingers
    /// itself, else what the widget under it claims ([`tilo_ui_base::widget::Widget::touch_claim`]), else
    /// ordinary pointer emulation.
    pub(crate) fn touch_claim_at(
        &self,
        point: vello::kurbo::Point,
    ) -> tilo_ui_base::interaction::TouchClaim {
        use tilo_ui_base::interaction::TouchClaim;
        if self.claims_raw_touch_at(point) {
            return TouchClaim::Raw;
        }
        self.node_map
            .keys()
            .find_map(|&node| {
                self.inspect_node(node, |widget| {
                    if widget.get_rect().contains(point) {
                        widget.touch_claim(point)
                    } else {
                        TouchClaim::Pointer
                    }
                })
                .ok()
                .filter(|claim| *claim != TouchClaim::Pointer)
            })
            .unwrap_or(TouchClaim::Pointer)
    }

    /// Tab normally belongs to the host's focus order.
    pub(crate) fn focused_widget_wants_tab_input(&self) -> bool {
        let mut node = self.focused.or(self.root_node);
        while let Some(at) = node {
            if self
                .inspect_node(at, |widget| widget.wants_tab_input())
                .unwrap_or(false)
            {
                return true;
            }
            node = self.taffy.parent(at);
        }
        false
    }

    /// `order` kept inside the keyboard scope: the focused shell window
    /// ([`tilo_ui_base::widget::Marks::SCOPES_KEYBOARD_FOCUS`]).
    pub(crate) fn within_keyboard_scope(&self, order: Vec<NodeId>) -> Vec<NodeId> {
        let scopes: Vec<NodeId> = self
            .node_map
            .keys()
            .copied()
            .filter(|&node| {
                self.inspect_node(node, |widget| {
                    widget
                        .marks()
                        .contains(tilo_ui_base::widget::Marks::SCOPES_KEYBOARD_FOCUS)
                })
                .unwrap_or(false)
            })
            .collect();
        crate::focus_navigation::within_keyboard_scope(order, &scopes, self.taffy)
    }
}

/// A host's document beside its bindings, borrowed for one write through a laid-out widget.
pub(crate) struct HostDocument<'a> {
    pub(crate) state: &'a mut crate::State,
    pub(crate) bindings: &'a tilo_ui_base::widget::bound_nodes::BoundNodeMap,
    pub(crate) node_map: &'a HashMap<NodeId, *mut dyn Widget>,
}

/// One invocation a host hands an API: who asks, with what argument, under which invocation and
/// context; whether the workspace admitted it (the person's yes included, where it waited for one); and
/// the person's approve of the asked record it was kept as, when it is that call sent again.
#[derive(Clone, Copy)]
#[cfg(feature = "model")]
pub(crate) struct ResourceInvocation<'a> {
    pub(crate) address: &'a tilo_actions::ActionAddress,
    pub(crate) actor: &'a tilo_actions::Actor,
    pub(crate) argument: Option<&'a str>,
    pub(crate) approval: Option<&'a tilo_actions::remote::asked::Approval>,
    pub(crate) broker_admitted: bool,
    pub(crate) invocation: Option<tilo_actions::InvocationId>,
    pub(crate) ambient_context: Option<&'a tilo_actions::ActionContext>,
    /// The person's own press made it (a control, a palette row, a menu item): it waits for their
    /// yes as [`tilo_actions::ActionContract::confirms`] says a press does.
    pub(crate) pressed: bool,
    /// The compositor's serial of the press the control queued it in, while the window routed
    /// that input ([`tilo_actions::ControlInvocation::press`]): what the call it makes names.
    pub(crate) press: Option<u32>,
}

#[cfg(feature = "model")]
impl<'a> ResourceInvocation<'a> {
    pub(crate) fn new(
        address: &'a tilo_actions::ActionAddress,
        actor: &'a tilo_actions::Actor,
    ) -> Self {
        Self {
            address,
            actor,
            argument: None,
            approval: None,
            broker_admitted: false,
            invocation: None,
            ambient_context: None,
            pressed: false,
            press: None,
        }
    }

    pub(crate) fn press(mut self, press: Option<u32>) -> Self {
        self.press = press;
        self
    }

    pub(crate) fn pressed(mut self, pressed: bool) -> Self {
        self.pressed = pressed;
        self
    }

    pub(crate) fn argument(mut self, argument: Option<&'a str>) -> Self {
        self.argument = argument;
        self
    }

    pub(crate) fn approval(
        mut self,
        approval: Option<&'a tilo_actions::remote::asked::Approval>,
    ) -> Self {
        self.approval = approval;
        self
    }

    pub(crate) fn broker_admitted(mut self, admitted: bool) -> Self {
        self.broker_admitted = admitted;
        self
    }

    pub(crate) fn invocation(mut self, invocation: Option<tilo_actions::InvocationId>) -> Self {
        self.invocation = invocation;
        self
    }

    pub(crate) fn ambient_context(
        mut self,
        context: Option<&'a tilo_actions::ActionContext>,
    ) -> Self {
        self.ambient_context = context;
        self
    }
}

/// A host's laid-out tree, writable: what letting go of nodes touches.
pub(crate) struct HostLayout<'a> {
    pub(crate) taffy: &'a mut TaffyTree<()>,
    pub(crate) node_map: &'a mut HashMap<NodeId, *mut dyn Widget>,
    pub(crate) bindings: &'a mut tilo_ui_base::widget::bound_nodes::BoundNodeMap,
    pub(crate) focused: &'a mut Option<NodeId>,
}

/// What moving keyboard focus between the app and History touches.
#[cfg(feature = "model")]
pub(crate) struct HostFocus<'a> {
    pub(crate) root: &'a mut dyn Widget,
    #[cfg(feature = "model")]
    pub(crate) history: Option<&'a mut crate::history_mode::host::HistoryChrome>,
    pub(crate) node_map: &'a HashMap<NodeId, *mut dyn Widget>,
    pub(crate) bindings: &'a tilo_ui_base::widget::bound_nodes::BoundNodeMap,
    pub(crate) taffy: &'a TaffyTree<()>,
    pub(crate) focused: &'a mut Option<NodeId>,
}

/// What laying a host's widgets out again in place touches.
pub(crate) struct HostRemount<'a> {
    pub(crate) root: &'a mut dyn Widget,
    pub(crate) state: &'a crate::State,
    pub(crate) theme: &'a tilo_ui_base::theme::Theme,
    pub(crate) taffy: &'a mut TaffyTree<()>,
    pub(crate) node_map: &'a mut HashMap<NodeId, *mut dyn Widget>,
    pub(crate) bindings: &'a mut tilo_ui_base::widget::bound_nodes::BoundNodeMap,
    #[cfg(feature = "model")]
    pub(crate) close_reports: &'a mut Vec<crate::application::ComponentCloseReport>,
    /// How the person reaches the window: what the remount mounts hears it.
    pub(crate) interaction: tilo_ui_base::interaction::InteractionEnvironment,
}

/// How many times one remount carries out the in-place changes the widgets report: the changes
/// widgets it built made as they were built, and theirs.
const REMOUNT_PASSES: usize = 4;

/// The approve a call the person allowed comes back with, as tests send it.
#[cfg(test)]
pub(crate) static TEST_APPROVAL: std::sync::LazyLock<tilo_actions::remote::asked::Approval> =
    std::sync::LazyLock::new(|| {
        tilo_actions::remote::asked::Approval::new(
            tilo_actions::remote::asked::RecordRef {
                workspace: tilo_actions::verdicts::LOCAL_WORKSPACE.to_owned(),
                record: "invocations/allowed".to_owned(),
                device: None,
            },
            None,
        )
    });

impl crate::app::App {
    /// The tooltip the laid-out surface offers at logical `point`: the smallest-area widget there
    /// offering one, with the side of its control it prefers (so a nested icon button beats its
    /// enclosing toolbar).
    pub(crate) fn tooltip_target_at(
        &self,
        point: vello::kurbo::Point,
    ) -> Option<(
        vello::kurbo::Rect,
        String,
        tilo_ui_base::widget::TooltipSide,
    )> {
        if !self.pointer_hovers() {
            return None;
        }
        let mut targets = self.tree().tooltips_at(point);
        for root in self.presentation_roots() {
            tooltips::targets_under(root, point, &mut targets);
        }
        crate::widget::tooltip::smallest_target(targets)
    }

    /// Right after a build registered widgets in the maps, before any widget code runs: find each of
    /// them in the live tree.
    pub(crate) fn admit_layout_maps(&mut self) {
        self.layout_admitted();
        let mut maps = std::mem::take(self.adopted_layout_mut());
        let tree = self.tree();
        // SAFETY: every pointer not yet adopted was registered by the build
        // that just ran on these trees, and no widget code ran since.
        unsafe {
            maps.admit(
                tree.node_map,
                &|visit| self.visit_layout_roots(visit),
                tree.taffy,
            );
        }
        *self.adopted_layout_mut() = maps;
    }

    /// Whether the maps name a widget that is no longer in the tree: a widget replaced children without
    /// reporting it.
    pub(crate) fn layout_maps_stale(&mut self) -> bool {
        if self.tree().node_map.is_empty() {
            return false;
        }
        let maps = std::mem::take(self.adopted_layout_mut());
        let mut relaid = Vec::new();
        let live = maps.still_live(&|visit| self.visit_layout_roots(visit), &mut relaid);
        *self.adopted_layout_mut() = maps;
        if live {
            let layout = self.layout_mut();
            let removed =
                crate::retained_widgets::let_go_under(&relaid, layout.taffy, layout.node_map);
            layout.bindings.forget(&removed);
            if layout.focused.is_some_and(|node| removed.contains(&node)) {
                *layout.focused = None;
            }
            return false;
        }
        self.discard_layout_maps();
        true
    }

    /// Where focus is, as an identity that survives a rebuild.
    #[cfg(feature = "model")]
    pub(crate) fn capture_focus_identity(
        &mut self,
    ) -> Option<tilo_ui_base::widget::layout::CompositionFocus> {
        let replaced = self.composition_replaced();
        let tree = self.tree();
        if replaced || tree.node_map.is_empty() {
            return tilo_ui_base::widget::layout::CompositionFocus::capture_live(tree.root);
        }
        // SAFETY: no widget was replaced since the maps were admitted, so
        // they describe this exclusively owned live tree.
        unsafe {
            tilo_ui_base::widget::layout::CompositionFocus::capture(
                tree.focused,
                tree.node_map,
                tree.bindings,
            )
        }
    }

    /// Carry out the change the root's widgets make in place
    /// ([`tilo_ui_base::widget::StructureChange::Children`]) in the retained tree: mount what they added,
    /// unmount what they let go of, keep the rest.
    ///
    /// The sync after a remount hands what it mounted its content (a list its rows), which may
    /// change its children again: that change is carried out here too, so the solve after the
    /// remount lays out the whole of it.
    pub(crate) fn remount_in_place(&mut self) -> bool {
        for _ in 0..REMOUNT_PASSES {
            if !self.remount_once() {
                return false;
            }
            if !self.remount_requested() {
                break;
            }
        }
        true
    }

    /// One remount and the sync after it ([`Self::remount_in_place`]).
    pub(crate) fn remount_once(&mut self) -> bool {
        // History lays out its own chrome around the app; while it is live,
        // the app's widgets change only what is theirs.
        if !self.begin_remount() || self.history_holds_layout() {
            return false;
        }
        let parts = self.remount_parts();
        #[cfg(feature = "model")]
        parts
            .close_reports
            .extend(crate::component_lifecycle::take_component_close_reports(
                parts.root,
            ));
        parts.root.set_interaction_environment(parts.interaction);
        let mapped = parts.node_map.len();
        let mut remount =
            tilo_ui_base::widget::Remount::new(parts.taffy, parts.theme, parts.node_map);
        let mut applied = parts.root.remount_children(&mut remount);
        // A widget the remount built may change its own parts in place as it is built (a part
        // view filled in as its component mounts): that change is carried out in the same remount.
        let mut after = parts.root.take_structure_change();
        for _ in 1..REMOUNT_PASSES {
            if !applied || after != tilo_ui_base::widget::StructureChange::Children {
                break;
            }
            applied = parts.root.remount_children(&mut remount);
            after = parts.root.take_structure_change();
        }
        let (mounted, unmounted) = remount.finish();
        let built = (parts.node_map.len() + unmounted.len()).saturating_sub(mapped);
        // What was mounted was built after the tell above, as a rebuild's controls are: tell
        // the whole tree once more, so a control the remount just made is sized for how the
        // person reaches the window too.
        parts.root.set_interaction_environment(parts.interaction);
        // The rows it mounted are checked against the live tree at once, as
        // a build's are, so the next structure check finds the maps live.
        self.admit_layout_maps();
        let parts = self.remount_parts();
        if !applied || after != tilo_ui_base::widget::StructureChange::None {
            return false;
        }
        parts.bindings.forget(&unmounted);
        // A node a later pass let go of again is no longer in the tree.
        for (parent, child) in mounted
            .into_iter()
            .filter(|(_, child)| !unmounted.contains(child))
        {
            // SAFETY: the host exclusively owns this tree, its maps and
            // widgets; the remount above admitted `child` into both.
            if !unsafe {
                parts
                    .bindings
                    .admit_mounted(parent, child, parts.taffy, parts.node_map)
            } {
                return false;
            }
        }
        parts.root.sync(&parts.state.doc, &parts.state.root);
        self.remounted(built);
        !self.composition_dirty()
    }

    /// Whether History, live over the app, keeps the app's widgets to changing only what is theirs.
    #[cfg(feature = "model")]
    fn history_holds_layout(&self) -> bool {
        self.tree().history.is_some_and(|history| {
            !history.live_interactive() || history.returning_live() || history.review_is_open()
        })
    }

    /// Without the model no History lays out chrome around the app.
    #[cfg(not(feature = "model"))]
    #[allow(
        clippy::unused_self,
        reason = "the model build reads the app's History here"
    )]
    const fn history_holds_layout(&self) -> bool {
        false
    }

    /// Before focus moves to `target`: an embedded History surface lets go of it.
    #[cfg(feature = "model")]
    pub(crate) fn suspend_history_focus(&mut self, target: Option<NodeId>) {
        let parts = self.focus_parts();
        // SAFETY: the host exclusively owns this admitted tree and its maps.
        if unsafe {
            crate::history_mode::embedded::move_focus(
                parts.root,
                target,
                *parts.focused,
                parts.node_map,
                parts.bindings,
                parts.taffy,
            )
        } {
            *parts.focused = None;
        }
        let taffy = parts.taffy;
        if let Some(history) = parts.history
            && !history.captures_input()
            && history.has_saved_focus()
            && target.is_some_and(|node| !history.owns_node(node, taffy))
        {
            history.discard_saved_focus();
            self.history_focus_resumed();
            let tree = self.tree();
            let outgoing: Vec<_> = tree
                .node_map
                .keys()
                .copied()
                .filter(|&node| {
                    Some(node) != target
                        && tree
                            .inspect_node(node, |widget| widget.is_focused())
                            .unwrap_or(false)
                })
                .collect();
            for node in outgoing {
                let _ = self.mutate_node(node, |widget| widget.set_focus(false));
            }
        }
        let parts = self.focus_parts();
        if let Some(history) = parts.history
            && target.is_some_and(|node| history.owns_node(node, parts.taffy))
            && parts
                .focused
                .is_some_and(|node| !history.owns_node(node, parts.taffy))
        {
            // SAFETY: as above.
            unsafe {
                history.preserve_focus(*parts.focused, parts.node_map, parts.bindings, parts.taffy);
            }
            *parts.focused = None;
        }
    }

    pub(crate) fn inspect_node<R>(
        &self,
        node: NodeId,
        callback: impl FnOnce(&dyn Widget) -> R,
    ) -> Result<R, crate::bound_dispatch::BoundDispatchError> {
        self.tree().inspect_node(node, callback)
    }

    pub(crate) fn mutate_node<R>(
        &mut self,
        node: NodeId,
        callback: impl FnOnce(&mut dyn Widget) -> R,
    ) -> Result<R, crate::bound_dispatch::BoundDispatchError> {
        self.widget_reached();
        let document = self.document();
        tilo_ui_base::widget::component_walk::note_input(document.bindings, node);
        // SAFETY: exclusive host access prevents overlapping target references.
        unsafe {
            tilo_ui_base::widget::bound_nodes::mutate_bound_node(
                document.bindings,
                document.node_map,
                node,
                callback,
            )
            .map_err(Into::into)
        }
    }

    pub(crate) fn dispatch_node<R>(
        &mut self,
        node: NodeId,
        callback: impl FnOnce(&mut dyn Widget, &mut automerge::AutoCommit, &automerge::ObjId) -> R,
    ) -> Result<R, crate::bound_dispatch::BoundDispatchError> {
        self.widget_reached();
        let document = self.document();
        // SAFETY: the exclusive host owns both maps and the stable live tree.
        unsafe {
            crate::bound_dispatch::invoke_bound_node(
                document.bindings,
                document.node_map,
                node,
                &mut document.state.doc,
                &document.state.root,
                callback,
            )
        }
    }

    /// Perform `action` on the widget laid out at `node`, writing through its binding.
    pub(crate) fn perform_node_action(
        &mut self,
        node: NodeId,
        action: &tilo_ui_base::a11y::Action,
    ) -> Result<bool, crate::bound_dispatch::BoundDispatchError> {
        self.dispatch_node(node, |widget, doc, root| {
            widget.perform_action(
                action,
                &[],
                &mut tilo_ui_base::widget::Edits::lend(doc),
                root,
            )
        })
    }

    /// Keep why an edit the running effect `on_behalf_of` submitted was refused: the effect then fails
    /// rather than claim what it did not do.
    #[cfg(feature = "model")]
    pub(crate) fn note_continuation(
        &mut self,
        on_behalf_of: Option<tilo_actions::InvocationId>,
        result: &Result<tilo_ui_base::widget::ResourceOperationStart, tilo_actions::ApiError>,
    ) {
        let Err(error) = result else {
            return;
        };
        if let Some(continuation) = on_behalf_of.and_then(|id| self.acting_for_mut().get_mut(&id))
            && continuation.refused.is_none()
        {
            continuation.refused = Some(crate::invocation_scope::Continuation::failure(error));
        }
    }

    pub(crate) fn dispatch_semantic_node<R>(
        &mut self,
        node: NodeId,
        callback: impl FnOnce(&mut dyn Widget, &mut automerge::AutoCommit, &automerge::ObjId) -> R,
    ) -> Result<R, String> {
        self.widget_reached();
        let document = self.document();
        // SAFETY: the host exclusively owns the unchanged admitted tree.
        unsafe {
            crate::bound_dispatch::invoke_bound_semantic_node(
                document.bindings,
                document.node_map,
                node,
                document.state,
                callback,
            )
        }
    }

    /// Perform `action` on an accessibility node the widget laid out at `node` exports: the widget
    /// itself, a child its painting ancestor routes to (`semantic_target`), or the synthetic element
    /// `key_path` names.
    pub(crate) fn perform_exported_action(
        &mut self,
        node: NodeId,
        semantic_target: Option<&str>,
        key_path: &[u64],
        action: &tilo_ui_base::a11y::Action,
    ) -> Result<bool, String> {
        self.dispatch_semantic_node(node, |widget, doc, root| {
            let edits = &mut tilo_ui_base::widget::Edits::lend(doc);
            match semantic_target {
                Some(target) => {
                    tilo_ui_base::a11y_child_route::perform(widget, target, action, edits, root)
                        || (names_the_widget(widget, target)
                            && widget.perform_action(action, &[], edits, root))
                }
                None => widget.perform_action(action, key_path, edits, root),
            }
        })
    }

    /// Perform `verb` on the semantic target `target` the widget laid out at `owner` publishes: a
    /// `tilo.key-action:` target names the element by its key path, any other is routed to the child it
    /// names.
    pub(crate) fn perform_semantic_target(
        &mut self,
        owner: NodeId,
        target: &str,
        verb: &tilo_ui_base::a11y::Action,
    ) -> Result<bool, String> {
        let key_path = target
            .strip_prefix("tilo.key-action:")
            .and_then(|target| target.rsplit_once(':'))
            .map(|(_, path)| {
                path.split('/')
                    .map(str::parse::<u64>)
                    .collect::<Result<Vec<_>, _>>()
            })
            .transpose()
            .map_err(|error| format!("invalid keyed semantic action: {error}"))?;
        self.dispatch_node(owner, |widget, doc, root| {
            let edits = &mut tilo_ui_base::widget::Edits::lend(doc);
            match &key_path {
                Some(key_path) => widget.perform_action(verb, key_path, edits, root),
                None => {
                    tilo_ui_base::a11y_child_route::perform(widget, target, verb, edits, root)
                        || (names_the_widget(widget, target)
                            && widget.perform_action(verb, &[], edits, root))
                }
            }
        })
        .map_err(|error| format!("component dispatch refused: {error:?}"))
    }

    /// Where an activation the widget left to the pointer presses: on the routed child where its
    /// painting ancestor stands it, else on the synthetic element `ordinal_path` names, else on the
    /// widget.
    pub(crate) fn exported_press_point(
        &self,
        node: NodeId,
        semantic_target: Option<&str>,
        ordinal_path: &[usize],
    ) -> vello::kurbo::Point {
        self.inspect_node(node, |widget| {
            semantic_target
                .and_then(|target| tilo_ui_base::a11y_child_route::rect(widget, target))
                .or_else(|| {
                    (!ordinal_path.is_empty())
                        .then(|| widget.synthetic_accessibility_rect(ordinal_path))
                        .flatten()
                })
                .unwrap_or_else(|| widget.get_rect())
        })
        .unwrap_or(vello::kurbo::Rect::ZERO)
        .center()
    }

    /// What the person's own press completes at the exported node: an action a widget left to the
    /// pointer is a press where the node is drawn (else where its widget stands it), the left
    /// button for an activation and the secondary one for a menu. `None` when the action is not
    /// the pointer's to complete: the node is disabled, or it is no checkable and the action
    /// toggles.
    pub(crate) fn pointer_completion(
        &self,
        action: &tilo_ui_base::a11y::Action,
        node: &accesskit::Node,
        widget: NodeId,
        semantic_target: Option<&str>,
        ordinal_path: &[usize],
    ) -> Option<(vello::kurbo::Point, winit::event::MouseButton)> {
        use tilo_ui_base::a11y::Action;
        if node.is_disabled() {
            return None;
        }
        let button = match action {
            Action::Activate => winit::event::MouseButton::Left,
            Action::ToggleCheck => match node.role() {
                accesskit::Role::CheckBox
                | accesskit::Role::RadioButton
                | accesskit::Role::Switch
                | accesskit::Role::MenuItemCheckBox
                | accesskit::Role::MenuItemRadio => winit::event::MouseButton::Left,
                _ => return None,
            },
            Action::ShowContextMenu => winit::event::MouseButton::Right,
            _ => return None,
        };
        let point = node.bounds().map_or_else(
            || self.exported_press_point(widget, semantic_target, ordinal_path),
            |drawn| {
                vello::kurbo::Point::new(
                    f64::midpoint(drawn.x0, drawn.x1),
                    f64::midpoint(drawn.y0, drawn.y1),
                )
            },
        );
        Some((point, button))
    }

    pub(crate) fn touch_claim_at(
        &self,
        point: vello::kurbo::Point,
    ) -> tilo_ui_base::interaction::TouchClaim {
        self.tree().touch_claim_at(point)
    }

    pub(crate) fn focused_widget_wants_tab_input(&self) -> bool {
        self.tree().focused_widget_wants_tab_input()
    }

    /// Run a control History held back while it was open, refused when its meaning or confirmation
    /// policy changed since. One whose action waits for the person's yes goes through the device's
    /// dispatch, as their press does ([`Self::ask_through_device`]).
    #[cfg(feature = "model")]
    pub(crate) fn dispatch_prepared_history_control(
        &mut self,
        prepared: PreparedContinuation,
    ) -> Result<tilo_ui_base::widget::ResourceOperationStart, tilo_actions::ApiError> {
        let captured = prepared.observation.as_ref().map_err(|reason| {
            tilo_actions::ApiError::Unavailable {
                code: "stale_pending_control".into(),
                reason: reason.clone(),
            }
        })?;
        let tree = self.tree();
        let current = crate::bound_dispatch::control_observation(
            tree.root,
            &tree.state.doc,
            &prepared.target,
            &prepared.invocation,
        )?;
        if &current != captured {
            return Err(tilo_actions::ApiError::Unavailable {
                code: "stale_pending_control".into(),
                reason: "The action meaning or confirmation policy changed while History was open"
                    .into(),
            });
        }
        let target = prepared.target.clone();
        let invocation = prepared.invocation.clone();
        match self.dispatch_current_history_control(prepared) {
            Err(tilo_actions::ApiError::ConfirmationRequired) => self.ask_through_device(
                &target,
                &invocation.address,
                &crate::bound_dispatch::ControlContinuationArguments::Json(invocation.arguments),
                true,
            ),
            started => started,
        }
    }

    /// Run a control the registered History kept back and record how it ended there: done or
    /// refused.
    #[cfg(feature = "model")]
    pub(crate) fn settle_history_control(
        &mut self,
        prepared: PreparedContinuation,
    ) -> Option<PendingControlStatus> {
        let id = prepared.id;
        let result = self.dispatch_prepared_history_control(prepared);
        let history = self.registered_history_mut()?;
        Some(match result {
            Ok(_) => {
                history.pending_control_consumed(id);
                PendingControlStatus::Consumed
            }
            Err(error) => {
                let reason = error.to_string();
                history.pending_control_refused(id, reason.clone());
                PendingControlStatus::Refused(reason)
            }
        })
    }

    /// Carry out what the registered History and the History surfaces embedded in the app asked of
    /// their kept-back controls: continue or cancel each, while History still has input.
    #[cfg(feature = "model")]
    pub(crate) fn service_pending_history_commands(&mut self) -> bool {
        let answered = self.service_history_own_controls();
        let commands = self
            .registered_history_mut()
            .map_or_else(Vec::new, |history| history.drain_pending_control_commands());
        let embedded = crate::history_mode::embedded::drain_pending_commands(self.host_root_mut());
        let asked = answered || !commands.is_empty() || !embedded.is_empty();
        if asked {
            self.history_commands_arrived();
        }
        for command in commands {
            let token = match command {
                ContinuationCommand::Review(token) => token,
                ContinuationCommand::Cancel(token) => {
                    if let Some(history) = self.registered_history_mut() {
                        history.cancel_pending_control(&token);
                    }
                    continue;
                }
            };
            let Some(prepared) = self
                .registered_history_mut()
                .and_then(|history| history.prepare_pending_control(&token))
            else {
                continue;
            };
            self.settle_history_control(prepared);
        }
        self.service_embedded_history_commands(embedded);
        asked
    }

    /// Serve what History surfaces embedded in the app asked of their kept-back controls: continue
    /// or cancel each.
    #[cfg(feature = "model")]
    pub(crate) fn service_embedded_history_commands(&mut self, embedded: Vec<PendingCommand>) {
        use crate::history_mode::embedded as surfaces;
        for pending in embedded {
            let token = match pending.command {
                ContinuationCommand::Review(token) => token,
                ContinuationCommand::Cancel(token) => {
                    surfaces::cancel_pending_command(self.host_root_mut(), pending.surface, &token);
                    continue;
                }
            };
            let Some(prepared) =
                surfaces::prepare_pending_command(self.host_root_mut(), pending.surface, &token)
            else {
                continue;
            };
            let id = prepared.id;
            let outcome = match self.dispatch_prepared_history_control(prepared) {
                Ok(_) => PendingCommandOutcome::Consumed,
                Err(error) => PendingCommandOutcome::Refused(error.to_string()),
            };
            surfaces::finish_pending_command(self.host_root_mut(), pending.surface, id, &outcome);
        }
    }
}

/// Where the person acts with the pointer, followed through each input event a host receives.
#[derive(Default)]
pub(crate) struct PointerPlace {
    /// The pointer buttons held down, one bit each. Motion with a button held is a drag, which may move
    /// what a widget declares (a selection, a split) without marking each move handled, so it is never
    /// inert.
    pub(crate) buttons: u32,
    /// Where the pointer is, in logical pixels of the host's surface.
    pub(crate) at: Option<vello::kurbo::Point>,
    /// Where the person last pressed, while a press (not a key) is the last thing they did: what they
    /// pressed is in the window there, which is the window that asked for whatever the press opens.
    pub(crate) pressed_at: Option<vello::kurbo::Point>,
}

impl PointerPlace {
    /// Follow which pointer buttons are down.
    pub(crate) fn track_buttons(&mut self, event: &winit::event::WindowEvent) {
        use winit::event::{ElementState, MouseButton, WindowEvent};
        if let WindowEvent::MouseInput { state, button, .. } = event {
            let bit = match button {
                MouseButton::Left => 1,
                MouseButton::Right => 1 << 1,
                MouseButton::Middle => 1 << 2,
                MouseButton::Back => 1 << 3,
                MouseButton::Forward => 1 << 4,
                MouseButton::Other(n) => 1 << (5 + u32::from(*n) % 27),
            };
            match state {
                ElementState::Pressed => self.buttons |= bit,
                ElementState::Released => self.buttons &= !bit,
            }
        }
    }

    /// Follow where the person acts: the pointer's place, and where the last press landed until a key
    /// is pressed. `scale` turns the event's physical pixels into the surface's logical ones.
    pub(crate) fn track_place(&mut self, event: &winit::event::WindowEvent, scale: f64) -> bool {
        use winit::event::{ElementState, TouchPhase, WindowEvent};
        let logical = |x: f64, y: f64| vello::kurbo::Point::new(x / scale, y / scale);
        match event {
            WindowEvent::CursorMoved { position, .. } => {
                self.at = Some(logical(position.x, position.y));
                tilo_ui_base::part_paint::backdrop::set_pointer(Some((position.x, position.y)));
                false
            }
            WindowEvent::CursorLeft { .. } => {
                self.at = None;
                tilo_ui_base::part_paint::backdrop::set_pointer(None);
                false
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                ..
            } => {
                self.pressed_at = self.at;
                true
            }
            WindowEvent::Touch(touch) if touch.phase == TouchPhase::Started => {
                let at = logical(touch.location.x, touch.location.y);
                self.at = Some(at);
                self.pressed_at = Some(at);
                true
            }
            WindowEvent::KeyboardInput { event: key, .. } if key.state == ElementState::Pressed => {
                self.pressed_at = None;
                true
            }
            _ => false,
        }
    }

    /// Whether `event` is pointer motion with no button held: hover.
    pub(crate) fn is_bare_motion(&self, event: &winit::event::WindowEvent) -> bool {
        use winit::event::WindowEvent;
        match event {
            WindowEvent::CursorMoved { .. } => self.buttons == 0,
            WindowEvent::CursorEntered { .. } | WindowEvent::CursorLeft { .. } => true,
            _ => false,
        }
    }

    /// Input that activates nothing by itself: hover, a key's release, a modifier key's press, a
    /// modifier change and a wheel.
    pub(crate) fn is_inert(&self, event: &winit::event::WindowEvent) -> bool {
        use winit::event::{ElementState, WindowEvent};
        use winit::keyboard::{Key, NamedKey};
        match event {
            WindowEvent::KeyboardInput { event, .. } => {
                event.state == ElementState::Released
                    || matches!(
                        event.logical_key,
                        Key::Named(
                            NamedKey::Shift
                                | NamedKey::Control
                                | NamedKey::Alt
                                | NamedKey::AltGraph
                                | NamedKey::Super
                                | NamedKey::Meta
                                | NamedKey::Hyper
                        )
                    )
            }
            WindowEvent::ModifiersChanged(_) | WindowEvent::MouseWheel { .. } => true,
            _ => self.is_bare_motion(event),
        }
    }
}

/// Whether `target` names `widget` itself: the action target its own accessibility node
/// publishes, so an action aimed at it is the widget's own, not a child's.
pub(crate) fn names_the_widget(widget: &dyn tilo_ui_base::widget::Widget, target: &str) -> bool {
    widget
        .accessibility()
        .and_then(|access| access.action_target)
        .is_some_and(|own| own == target)
}
