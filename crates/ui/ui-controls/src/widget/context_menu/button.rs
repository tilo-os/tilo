//! The button that opens a menu ([`ContextMenu`]) anchored to its own rect:
//! a header's More button, a toolbar's sort menu. It is a button a menu is
//! attached to, so it reads as expanded while the menu is open, and the menu
//! it opens is the one every other menu is.

use taffy::{NodeId, TaffyTree};
use vello::kurbo::{Point, Rect};
use winit::event::WindowEvent;

use tilo_ui_base::platform::PlatformConventions;

use tilo_ui_base::theme::Theme;
use tilo_ui_base::{widget::AppModel, widget::ModelPath, widget::Widget};

use super::{ContextMenu, MenuItem, PanelAlign};

/// A button that opens a menu anchored to its own rect
/// ([`crate::widget::Button::with_menu`]): a header's More button, a
/// toolbar's sort menu. The menu opens under the button, lines up with
/// whichever of its edges keeps it in the window, and flips above near the
/// bottom; Enter, Space or a click opens it, and the button reads as
/// expanded while it is open.
pub struct MenuButton {
    pub(super) button: crate::widget::Button,
    pub(super) menu: ContextMenu,
    /// Set by the button's click; the menu opens on the next turn.
    request: std::rc::Rc<std::cell::Cell<bool>>,
    /// Pointer opening leaves selection under the pointer; keyboard and
    /// semantic activation start at the first action.
    request_keyboard: bool,
    /// The window the top layer last painted over.
    window: Option<Rect>,
    align: PanelAlign,
}

impl crate::widget::Button {
    /// Make this button open `items` as a menu anchored to its own rect.
    #[must_use]
    pub fn with_menu(mut self, items: Vec<MenuItem>) -> MenuButton {
        self.opens_menu = true;
        let request = std::rc::Rc::new(std::cell::Cell::new(false));
        let flag = std::rc::Rc::clone(&request);
        MenuButton {
            button: self.on_open(move || flag.set(true)),
            menu: ContextMenu::with_items(items),
            request,
            request_keyboard: true,
            window: None,
            align: PanelAlign::Leading,
        }
    }
}

impl MenuButton {
    /// Line the menu up with the button's trailing edge (a button at the
    /// end of a header row) instead of its leading edge.
    #[must_use]
    pub fn aligned(mut self, align: PanelAlign) -> Self {
        self.align = align;
        self.menu.set_align(align);
        self
    }

    /// Replace the menu's rows (a state row's check, a disabled command).
    pub fn set_items(&mut self, items: Vec<MenuItem>) {
        self.menu.set_items(items);
    }

    /// The rows the menu lists: a row that folds the button names the same rows, each running
    /// what it runs here.
    #[must_use]
    pub fn items(&self) -> &[MenuItem] {
        self.menu.items()
    }

    /// The menu, for its selection channel
    /// ([`ContextMenu::take_selection`]).
    pub fn menu_mut(&mut self) -> &mut ContextMenu {
        &mut self.menu
    }

    pub fn button(&self) -> &crate::widget::Button {
        &self.button
    }

    pub fn button_mut(&mut self) -> &mut crate::widget::Button {
        &mut self.button
    }

    pub fn is_open(&self) -> bool {
        self.menu.is_open()
    }

    /// Open the menu at the button (a stage hook, a shortcut).
    pub fn open(&mut self, keyboard: bool) {
        let anchor = Widget::get_rect(&self.button);
        let viewport = self
            .window
            .unwrap_or(Rect::new(-1.0e6, -1.0e6, 1.0e6, 1.0e6));
        self.menu.set_align(self.align);
        self.menu.open_anchored(anchor, viewport);
        if keyboard {
            self.menu.focus_first_action();
        }
    }

    pub fn close(&mut self) {
        self.menu.close();
    }

    /// The menu's switch: what a press on the button and a reader's Activate both run.
    fn switch(&mut self) {
        if self.menu.is_open() {
            self.menu.close();
        } else {
            self.open(true);
        }
    }

    fn take_request(&mut self, keyboard: bool) {
        if self.request.replace(false) {
            if self.menu.is_open() {
                self.menu.close();
            } else {
                self.open(keyboard);
            }
            // A later admitted semantic action has no raw pointer event.
            self.request_keyboard = true;
        }
    }
}

impl tilo_ui_base::widget::Decorator for MenuButton {
    type Inner = crate::widget::Button;

    fn inner(&self) -> &crate::widget::Button {
        &self.button
    }

    fn inner_mut(&mut self) -> &mut crate::widget::Button {
        &mut self.button
    }

    fn sync(&mut self, state: &AppModel, path: &ModelPath) {
        Widget::sync(&mut self.button, state, path);
        // Admitted view actions execute after event dispatch. Consume their
        // one-shot request on the same real sync path as the next frame.
        self.take_request(self.request_keyboard);
    }

    fn set_platform_conventions(&mut self, conventions: PlatformConventions) {
        Widget::set_platform_conventions(&mut self.button, conventions);
        Widget::set_platform_conventions(&mut self.menu, conventions);
    }

    // The menu is a child only while it is open, so it hears the host's
    // input capabilities whenever they change, closed or not: its rows are
    // the size of a target the next time it opens.
    fn set_interaction_environment(
        &mut self,
        environment: tilo_ui_base::interaction::InteractionEnvironment,
    ) {
        self.button.set_interaction_environment(environment);
        self.menu.set_interaction_environment(environment);
    }

    fn build_layout(
        &mut self,
        taffy: &mut TaffyTree<()>,
        theme: &Theme,
        node_map: &mut std::collections::HashMap<NodeId, *mut dyn Widget>,
    ) -> NodeId {
        let node = Widget::build_layout(&mut self.button, taffy, theme, node_map);
        // Focus and keyboard activation reach the menu button, not the
        // button inside it.
        tilo_ui_base::widget::register_node(node_map, node, self);
        node
    }

    fn handle_event(&mut self, event: &WindowEvent, ctx: &mut tilo_ui_base::widget::EventCtx<'_>) {
        if self.menu.is_open() {
            self.menu.handle_event(event, ctx);
            // The press that closed the menu on the button itself must not
            // open it again.
            if !self.menu.is_open() {
                self.request.set(false);
            }
            return;
        }
        match event {
            WindowEvent::CursorMoved { .. }
            | WindowEvent::MouseInput { .. }
            | WindowEvent::Touch(_) => self.request_keyboard = false,
            WindowEvent::KeyboardInput { .. } => self.request_keyboard = true,
            _ => {}
        }
        Widget::handle_event(&mut self.button, event, ctx);
        // The button publishes its press as its own verb; the menu button answers it here, as a
        // popover's button does, so the menu opens on the press wherever the button is drawn
        // (an app's window, a sheet the page draws) rather than on a later frame nothing may
        // draw.
        let path = ctx.path;
        crate::widget::resources::start_pending_control_invocations(
            &mut self.button,
            &mut ctx.edits(),
            path,
        );
        self.take_request(self.request_keyboard);
    }

    fn perform_action(
        &mut self,
        action: &tilo_ui_base::a11y::Action,
        _key_path: &[u64],
        state: &mut tilo_ui_base::widget::Edits<'_>,
        root: &ModelPath,
    ) -> bool {
        if matches!(action, tilo_ui_base::a11y::Action::Activate)
            && Widget::is_enabled(&self.button)
        {
            self.switch();
            return true;
        }
        Widget::perform_action(&mut self.button, action, &[], state, root)
    }

    // The menu stands against the button, not in the button's box: the pass
    // places it too, so its edges land on the display's pixels.
    fn apply_layout(&mut self, taffy: &TaffyTree<()>, node: NodeId, origin: Point) {
        Widget::apply_layout(&mut self.button, taffy, node, origin);
        if self.menu.is_open()
            && let Some(window) = self.window
        {
            self.menu.reanchor(Widget::get_rect(&self.button), window);
        }
    }

    /// The button shows held while its menu stands open, whatever opened or closed it.
    #[expect(
        clippy::disallowed_methods,
        reason = "a decorator is the widget it wraps: that widget draws under the decorator's key"
    )]
    fn draw(&mut self, ctx: &mut tilo_ui_base::draw::DrawCtx<'_>) {
        self.button.menu_open = self.menu.is_open();
        Widget::draw(&mut self.button, ctx);
    }

    fn draw_overlay(&mut self, ctx: &mut tilo_ui_base::draw::DrawCtx<'_>) {
        #[allow(
            unused_variables,
            unused_mut,
            reason = "a draw binds only the parts it uses"
        )]
        let (scene, transform, text_renderer, theme, mut env) = ctx.parts();
        Widget::draw_overlay(
            &mut self.button,
            &mut tilo_ui_base::draw::DrawCtx::new(
                scene,
                transform,
                text_renderer,
                theme,
                env.clone(),
            ),
        );
        if let Some(window) = env.viewport {
            self.window = Some(window);
        }
        if self.menu.is_open()
            && let Some(window) = self.window
        {
            self.menu.reanchor(Widget::get_rect(&self.button), window);
        }
        self.menu
            .draw_overlay(&mut tilo_ui_base::draw::DrawCtx::new(
                scene,
                transform,
                text_renderer,
                theme,
                env.clone(),
            ));
    }

    // A host reaches its menu button in a tree it does not own (a shell
    // header) to refresh the rows or open it from a stage hook.

    fn modal_capture(&self) -> Option<Rect> {
        self.menu.modal_capture()
    }

    fn traps_focus(&self) -> bool {
        self.menu.is_open()
    }

    fn wants_pointer_capture(&self) -> bool {
        self.menu.is_open() || Widget::wants_pointer_capture(&self.button)
    }

    /// The menu asks for a frame when what it paints changes or while it moves, not for as long
    /// as it stands open.
    fn needs_redraw(&self) -> bool {
        self.button.menu_open != self.menu.is_open()
            || Widget::needs_redraw(&self.menu)
            || Widget::needs_redraw(&self.button)
    }

    fn needs_animation_frame(&self) -> bool {
        Widget::needs_animation_frame(&self.menu) || Widget::needs_animation_frame(&self.button)
    }

    fn mark_drawn(&mut self) {
        Widget::mark_drawn(&mut self.button);
        Widget::mark_drawn(&mut self.menu);
    }

    fn overlay_surface(&self) -> Option<&dyn Widget> {
        self.menu.is_open().then_some(&self.menu as &dyn Widget)
    }

    fn accessibility(&self) -> Option<tilo_ui_base::a11y::AccessNode> {
        let mut node = Widget::accessibility(&self.button)?;
        // The button's own press is the menu's switch, and its node names it: a reader's
        // Activate — a window's, or a page's press on the element the page numbers — runs that
        // action where it stands, as the person's click does, rather than falling back to a
        // press at a point that a page has no pointer for.
        if let Some(key) = node.semantic_key.clone() {
            node.action_target = Some(key);
        }
        node.state.expanded = Some(self.menu.is_open());
        if self.menu.is_open()
            && let Some(menu) = Widget::accessibility(&self.menu)
        {
            node.children.push(menu);
        }
        Some(node)
    }

    fn perform_semantic_action(
        &mut self,
        target: &str,
        action: &tilo_ui_base::a11y::Action,
        state: &mut tilo_ui_base::widget::Edits<'_>,
        path: &ModelPath,
    ) -> bool {
        // Its own button's Activate is its menu's switch: the action a click runs, run where the
        // reader aimed it, so a window and a page open the menu the same way.
        let own = target.is_empty()
            || Widget::accessibility(&self.button).is_some_and(|node| {
                node.action_target.as_deref() == Some(target)
                    || node.semantic_key.as_deref() == Some(target)
            });
        if own
            && matches!(action, tilo_ui_base::a11y::Action::Activate)
            && Widget::is_enabled(&self.button)
        {
            self.switch();
            return true;
        }
        self.menu
            .perform_semantic_action(target, action, state, path)
            || Widget::perform_semantic_action(&mut self.button, target, action, state, path)
    }

    fn name(&self) -> &str {
        "MenuButton"
    }

    /// The menu button answers for the button's own press and for every row its menu offers,
    /// open or closed: a row runs the action the view bound to it as the button runs its own,
    /// and the rows it publishes reach the host through the button that stands in the tree.
    fn provide<'a>(&'a self, request: &mut tilo_ui_base::widget::capability::Request<'a, '_>) {
        if request.wants::<dyn tilo_ui_base::widget::controls::ActionControls>() {
            request.provide::<dyn tilo_ui_base::widget::controls::ActionControls>(self);
        } else if request.wants::<dyn crate::widget::resources::PublishesResources>() {
            request.provide::<dyn crate::widget::resources::PublishesResources>(self);
        } else {
            Widget::provide(&self.button, request);
        }
    }

    fn provide_mut<'a>(
        &'a mut self,
        request: &mut tilo_ui_base::widget::capability::RequestMut<'a, '_>,
    ) {
        if request.wants::<dyn tilo_ui_base::widget::controls::ActionControls>() {
            request.provide::<dyn tilo_ui_base::widget::controls::ActionControls>(self);
        } else if request.wants::<dyn crate::widget::resources::PublishesResources>() {
            request.provide::<dyn crate::widget::resources::PublishesResources>(self);
        } else if request.wants::<dyn tilo_ui_base::widget::ResourceOperations>() {
            request.provide::<dyn tilo_ui_base::widget::ResourceOperations>(self);
        } else {
            Widget::provide_mut(&mut self.button, request);
        }
    }
}

/// The menu is drawn over the button and stands against it, not in the button's subtree, so
/// the rows it publishes are the button's to publish and its rows' operations the button's to
/// start.
impl crate::widget::resources::PublishesResources for MenuButton {
    fn resources(&self, doc: &automerge::AutoCommit) -> Vec<tilo_actions::ResourceSpec> {
        let mut resources = crate::widget::resources::resources(&self.button, doc);
        resources.extend(crate::widget::resources::resources(&self.menu, doc));
        resources
    }
}

impl tilo_ui_base::widget::ResourceOperations for MenuButton {
    fn resource_operation_handlers(&self) -> std::collections::HashSet<String> {
        let mut handlers =
            tilo_ui_base::widget::resource_operation::resource_operation_handlers(&self.button);
        handlers.extend(
            tilo_ui_base::widget::resource_operation::resource_operation_handlers(&self.menu),
        );
        handlers
    }

    fn start_operation(
        &mut self,
        op: &tilo_ui_base::widget::ResourceOperation<'_>,
        doc: &mut tilo_ui_base::widget::Edits<'_>,
        path: &automerge::ObjId,
    ) -> Result<Option<tilo_ui_base::widget::ResourceOperationStart>, String> {
        if let Some(started) = tilo_ui_base::widget::resource_operation::start_operation(
            &mut self.button,
            op,
            doc,
            path,
        )? {
            return Ok(Some(started));
        }
        tilo_ui_base::widget::resource_operation::start_operation(&mut self.menu, op, doc, path)
    }

    fn poll_resource_operation(
        &mut self,
        invocation: tilo_actions::InvocationId,
        cancellation_requested: bool,
        doc: &automerge::AutoCommit,
        path: &automerge::ObjId,
    ) -> Option<tilo_actions::InvocationUpdate> {
        tilo_ui_base::widget::resource_operation::poll_resource_operation(
            &mut self.button,
            invocation,
            cancellation_requested,
            doc,
            path,
        )
        .or_else(|| {
            tilo_ui_base::widget::resource_operation::poll_resource_operation(
                &mut self.menu,
                invocation,
                cancellation_requested,
                doc,
                path,
            )
        })
    }
}

impl tilo_ui_base::widget::controls::ActionControls for MenuButton {
    fn attach_controls(
        &mut self,
        domain: &tilo_ui_base::ControlDomain,
        attachment: tilo_ui_base::control_domain::DomainAttachment,
    ) {
        tilo_ui_base::widget::controls::attach_controls(&mut self.button, domain, attachment);
        tilo_ui_base::widget::controls::attach_controls(&mut self.menu, domain, attachment);
    }

    /// A press reaches the row of the open menu under it, which stands outside the button's
    /// rect, and on the button itself only what the button runs: opening the menu runs none of
    /// the actions its rows hold. Between the rows (a separator, the menu's edge) it reaches
    /// nothing.
    fn action_addresses_at(&self, point: Point) -> Option<Vec<tilo_actions::ActionAddress>> {
        if self.menu.is_open()
            && let Some(row) = tilo_ui_base::widget::controls::ActionControls::action_addresses_at(
                &self.menu, point,
            )
        {
            return Some(row);
        }
        Widget::get_rect(&self.button).contains(point).then(|| {
            tilo_ui_base::widget::controls::bound_actions_at(&self.button, point)
                .unwrap_or_default()
        })
    }

    /// The button answers where it stands and the menu's rows where the open menu draws them
    /// ([`Self::action_addresses_at`]): none of its bindings is a press anywhere else.
    fn held_action_bindings(&self) -> Vec<tilo_ui_base::widget::ControlBindingMetadata> {
        tilo_ui_base::widget::controls::ActionControls::action_control_bindings(self)
    }

    /// Enter on the shut button opens the menu, which runs none of its rows; on the open menu,
    /// the row the keyboard is on.
    fn focused_action_addresses(
        &self,
        key: tilo_ui_base::widget::controls::ActivationKey,
    ) -> Option<Vec<tilo_actions::ActionAddress>> {
        Some(if self.menu.is_open() {
            tilo_ui_base::widget::controls::focused_action_addresses(&self.menu, key)
        } else {
            tilo_ui_base::widget::controls::focused_action_addresses(&self.button, key)
        })
    }

    fn take_control_invocation(&mut self) -> Option<tilo_actions::ControlInvocation> {
        tilo_ui_base::widget::controls::take_control_invocation(&mut self.button)
            .or_else(|| tilo_ui_base::widget::controls::take_control_invocation(&mut self.menu))
    }

    fn control_action_bindings(&self) -> Vec<tilo_ui_base::widget::ControlBindingMetadata> {
        let mut bindings = tilo_ui_base::widget::controls::control_action_bindings(&self.button);
        bindings.extend(tilo_ui_base::widget::controls::control_action_bindings(
            &self.menu,
        ));
        bindings
    }

    fn refresh_control_action_availability(
        &mut self,
        allowed: &std::collections::HashSet<tilo_actions::ActionAddress>,
    ) {
        tilo_ui_base::widget::controls::refresh_control_action_availability(
            &mut self.button,
            allowed,
        );
        tilo_ui_base::widget::controls::refresh_control_action_availability(
            &mut self.menu,
            allowed,
        );
    }
}
