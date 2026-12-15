//! The overflow button: the named place a control goes when the row it belongs to is too small.

use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;
use tilo_ui_base::i18n::widget_text;

use taffy::{NodeId, Style, TaffyTree};
use vello::kurbo::{Point, Rect};
use winit::event::WindowEvent;

use tilo_ui_base::icons::Icon;

use tilo_ui_base::control_domain::{DomainAttachment, WeakControlDomain};
use tilo_ui_base::theme::Theme;
use tilo_ui_base::widget::DrawChild;
use tilo_ui_base::widget::controls::{self, ActionControls};
use tilo_ui_base::{widget::AppModel, widget::ModelPath, widget::TaffyTreeExt, widget::Widget};
use tilo_ui_controls::widget::Button;
use tilo_ui_controls::{widget::context_menu::ContextMenu, widget::context_menu::MenuItem};

/// The toolkit's one overflow rule: which of a row's `count` items give way to its button.
pub(crate) fn give_way(
    count: usize,
    width: f64,
    button: f64,
    used: impl Fn(&[bool]) -> f64,
    priority: impl Fn(usize) -> Option<i32>,
    group: impl Fn(usize) -> Vec<usize>,
) -> Vec<bool> {
    let mut hidden = vec![false; count];
    if fits_in(used(&hidden), width) {
        return hidden;
    }
    // Each pass hides at least one more item, so this ends.
    loop {
        if fits_in(with_button(used(&hidden), button), width) {
            break;
        }
        let Some(index) = next_to_give_way(&hidden, &priority) else {
            break;
        };
        for member in group(index) {
            if let Some(slot) = hidden.get_mut(member) {
                *slot = true;
            }
        }
    }
    hidden
}

/// What a row's shown items take with its overflow button beside them: the one sum a row that
/// reserves room for a strip and the strip that folds in it both make.
pub(crate) fn with_button(used: f64, button: f64) -> f64 {
    used + button
}

/// Whether what a row's items take fits the length it was given, in the single precision a
/// laid-out rect carries: a length reserved for exactly what the items take still holds them
/// once the layout hands it back.
pub(crate) fn fits_in(needs: f64, length: f64) -> bool {
    tilo_ui_base::num::f32_of_f64(needs) <= tilo_ui_base::num::f32_of_f64(length)
}

/// The item that gives way next among those `hidden` still shows: the least important, and of
/// equals the last.
pub(crate) fn next_to_give_way(
    hidden: &[bool],
    priority: impl Fn(usize) -> Option<i32>,
) -> Option<usize> {
    (0..hidden.len())
        .filter(|index| !hidden.get(*index).copied().unwrap_or(true))
        .filter_map(|index| priority(index).map(|rank| (rank, index)))
        .min_by(|a, b| a.0.cmp(&b.0).then(b.1.cmp(&a.1)))
        .map(|(_, index)| index)
}

/// How many of a row's items, `widths` wide in the row's order with `gap` between them, stand
/// in `width` beside an overflow button `button` wide ([`give_way`]); the rest are behind the
/// button, in the same order.
#[must_use]
pub fn plan(width: f64, widths: impl IntoIterator<Item = f64>, gap: f64, button: f64) -> usize {
    let widths: Vec<f64> = widths.into_iter().collect();
    let gap = gap.max(0.0);
    let used = |hidden: &[bool]| {
        let shown: Vec<f64> = widths
            .iter()
            .zip(hidden)
            .filter(|(_, hidden)| !**hidden)
            .map(|(width, _)| *width)
            .collect();
        shown.iter().sum::<f64>()
            + gap * tilo_ui_base::num::f64_of_usize(shown.len().saturating_sub(1))
    };
    let hidden = give_way(widths.len(), width, button, used, |_| Some(0), |i| vec![i]);
    hidden.iter().take_while(|hidden| !**hidden).count()
}

/// The trailing "More actions" API: a button holding the menu of what did not fit. The host
/// lays it out where the row ends and hides it ([`Self::set_shown`]) when nothing is behind it.
#[tilo_ui_base::component::not_a_component(shell, "the strip's overflow")]
pub struct OverflowButton {
    button: Button,
    menu: ContextMenu,
    /// The window owns the commands, including the ones built only when More opens.
    domain: WeakControlDomain,
    requested: Rc<Cell<bool>>,
    chosen: Option<usize>,
    /// What each row of the open menu stands for: a command, or the run of commands a group
    /// row opens (`MenuItem::fold_numbered`).
    picks: Vec<tilo_ui_controls::widget::MenuPick>,
    /// The rows before the folded commands: the app's own menu, and a separator where both the
    /// app's menu and the row's overflow have rows.
    app_rows: usize,
    /// A row of the app's own menu was chosen and has run: the shell hears it happened so what it
    /// changed is drawn.
    app_chosen: bool,
    rect: Rect,
    viewport: Rect,
    /// Some items did not fit: the button stands in the row. Otherwise it is
    /// laid out at nothing and the host meets no button.
    shown: bool,
}

impl OverflowButton {
    /// A shut API with `id` on its button, named by the toolkit's own
    /// `window-toolbar-more` message, so the API reads in the window's
    /// language like the rest of the chrome and the commands behind it.
    #[must_use]
    pub fn new(id: &str) -> Self {
        Self::with_label(id, &widget_text("window-toolbar-more"))
    }

    /// [`Self::new`] with the name assistive technology reads, and the
    /// tooltip and overflow row show.
    #[must_use]
    pub fn with_label(id: &str, label: &str) -> Self {
        let requested = Rc::new(Cell::new(false));
        let button = Button::icon_only(id, Icon::MoreHorizontal, label).on_open({
            let requested = Rc::clone(&requested);
            move || requested.set(true)
        });
        Self {
            button,
            menu: ContextMenu::new(),
            domain: WeakControlDomain::default(),
            requested,
            chosen: None,
            picks: Vec::new(),
            app_rows: 0,
            app_chosen: false,
            rect: Rect::ZERO,
            viewport: Rect::ZERO,
            shown: false,
        }
    }

    /// Whether anything is behind the API: it shows, and takes its place in
    /// the row. `false` closes it and lays the button out at nothing.
    pub fn set_shown(&mut self, shown: bool) {
        self.shown = shown;
        if !shown {
            self.menu.close();
        }
    }

    #[must_use]
    pub fn rect(&self) -> Rect {
        self.rect
    }

    /// Where a press reaches the button: its rect, grown to the least target a pointer or a
    /// finger needs.
    #[must_use]
    pub fn target_rect(&self) -> Rect {
        self.button.hit_rect()
    }

    /// Whether anything is behind the API, so it stands in the row.
    #[must_use]
    pub fn is_shown(&self) -> bool {
        self.shown
    }

    pub fn take_open_request(&self) -> bool {
        self.requested.replace(false)
    }

    /// Ask the API to open, as a press on it does: what an assistive technology's or an agent's
    /// activation runs.
    pub fn request_open(&self) {
        self.requested.set(true);
    }

    /// Open the menu with `items` — one per control that did not fit, in the
    /// row's order — anchored at the button, inside `viewport`.
    pub fn open(&mut self, items: Vec<MenuItem>, viewport: Rect) {
        let rows = items.into_iter().enumerate().collect();
        self.open_with(Vec::new(), rows, viewport);
    }

    /// Open the menu with `rows`, each for the action numbered with it, as
    /// [`MenuItem::fold_numbered`] folds them: a row of a group opens its run's actions.
    pub fn open_numbered(&mut self, rows: Vec<(usize, MenuItem)>, viewport: Rect) {
        self.open_with(Vec::new(), rows, viewport);
    }

    /// Open the menu with the app's own `app` rows first, then a separator where the row also
    /// folds commands, then `rows` numbered as [`MenuItem::fold_numbered`] folds them: one More
    /// per window, the app's actions before the ones that did not fit.
    pub fn open_with(&mut self, app: Vec<MenuItem>, rows: Vec<(usize, MenuItem)>, viewport: Rect) {
        let (folded, picks) = MenuItem::fold_numbered(rows);
        self.picks = picks;
        self.app_rows = app.len();
        let mut items = app;
        if self.app_rows > 0 && !folded.is_empty() {
            items.push(MenuItem::Separator);
            self.app_rows += 1;
        }
        items.extend(folded);
        self.menu = ContextMenu::new();
        for item in items {
            self.menu.push(item);
        }
        if let Some(domain) = self.domain.upgrade() {
            self.menu
                .attach_controls(&domain, DomainAttachment::Dynamic);
        }
        self.viewport = viewport;
        self.menu.open_anchored(self.rect, viewport);
    }

    /// Whether a row of the app's own menu ran: the shell draws what it changed.
    pub fn take_app_choice(&mut self) -> bool {
        std::mem::take(&mut self.app_chosen)
    }

    pub fn close(&mut self) {
        self.menu.close();
    }

    #[must_use]
    pub fn is_open(&self) -> bool {
        self.menu.is_open()
    }

    pub fn take_choice(&mut self) -> Option<usize> {
        self.chosen.take()
    }

    /// The menu's labels, in order, while it is open: what the person can
    /// reach behind the API.
    #[must_use]
    pub fn menu_labels(&self) -> Vec<String> {
        if !self.menu.is_open() {
            return Vec::new();
        }
        self.menu
            .items()
            .iter()
            .filter_map(|item| item.label().map(str::to_owned))
            .collect()
    }

    /// Choose `row`, as a click on it does. For a test (a capture, a drive)
    /// that drives the API without a pointer.
    pub fn choose(&mut self, row: usize) {
        if row < self.app_rows {
            // The app's rows run the press or callback they carry, as the menu does on a click.
            self.menu.click_item(row);
            self.app_chosen = true;
            return;
        }
        self.menu.close();
        self.chosen = self.pick_of(row, usize::MAX);
    }

    /// The action index the picked row stands for: the row's own, or the run member at
    /// `nested` for a row that opened a run. A row of the app's own menu stands for none: its
    /// action has run.
    fn pick_of(&self, row: usize, nested: usize) -> Option<usize> {
        let row = row.checked_sub(self.app_rows)?;
        match self.picks.get(row) {
            Some(tilo_ui_controls::widget::MenuPick::One(index)) => Some(*index),
            Some(tilo_ui_controls::widget::MenuPick::Group(indices)) => {
                indices.get(nested).copied()
            }
            None => Some(row),
        }
    }

    /// What a row chosen in the menu does: the app's own row runs its command, a folded row
    /// answers the index it stands for.
    fn take_row_choice(&mut self) -> Option<usize> {
        if let Some((row, nested)) = self.menu.take_submenu_selection() {
            // A row that stands for one action and opens rows of its own folds a button's menu:
            // the row chosen in it ran what it runs, and stands for no action of the row.
            let folded_menu = row.checked_sub(self.app_rows).is_some_and(|row| {
                matches!(
                    self.picks.get(row),
                    Some(tilo_ui_controls::widget::MenuPick::One(_))
                )
            });
            if row < self.app_rows || folded_menu {
                self.app_chosen = true;
                return None;
            }
            return self.pick_of(row, nested);
        }
        let row = self.menu.take_selection()?;
        if row < self.app_rows {
            // The menu ran the app's row itself when it was clicked: it stands for no action of
            // the row's overflow.
            self.app_chosen = true;
            return None;
        }
        self.pick_of(row, usize::MAX)
    }
}

/// The button only opens the menu. A command in it belongs to its own row,
/// even where that row floats outside the button's layout rectangle.
impl ActionControls for OverflowButton {
    fn attach_controls(
        &mut self,
        domain: &tilo_ui_base::ControlDomain,
        attachment: DomainAttachment,
    ) {
        self.domain = domain.downgrade();
        self.menu.attach_controls(domain, attachment);
    }

    fn action_addresses_at(&self, point: Point) -> Option<Vec<tilo_actions::ActionAddress>> {
        self.menu.action_addresses_at(point)
    }

    fn focused_action_addresses(
        &self,
        key: controls::ActivationKey,
    ) -> Option<Vec<tilo_actions::ActionAddress>> {
        if self.menu.is_open() {
            self.menu.focused_action_addresses(key)
        } else {
            Some(Vec::new())
        }
    }

    fn held_action_bindings(&self) -> Vec<tilo_ui_base::widget::ControlBindingMetadata> {
        self.menu.action_control_bindings()
    }

    fn control_action_bindings(&self) -> Vec<tilo_ui_base::widget::ControlBindingMetadata> {
        let mut bindings = controls::default_bindings(self);
        bindings.extend(self.menu.action_control_bindings());
        bindings
    }

    fn take_control_invocation(&mut self) -> Option<tilo_actions::ControlInvocation> {
        self.menu.take_control_invocation()
    }

    fn refresh_control_action_availability(
        &mut self,
        allowed: &std::collections::HashSet<tilo_actions::ActionAddress>,
    ) {
        self.menu.refresh_control_action_availability(allowed);
    }
}

impl Widget for OverflowButton {
    tilo_ui_base::provides!(dyn ActionControls);

    fn build_layout(
        &mut self,
        taffy: &mut TaffyTree<()>,
        theme: &Theme,
        node_map: &mut HashMap<NodeId, *mut dyn Widget>,
    ) -> NodeId {
        let child = self.button.build_layout(taffy, theme, node_map);
        taffy.widget_node(Style::default(), &[child], node_map, self)
    }

    fn apply_layout(&mut self, taffy: &TaffyTree<()>, node: NodeId, origin: Point) {
        self.rect = tilo_ui_base::widget::layout_rect(taffy, node, origin);
        if let Some(child) = taffy.children(node).ok().and_then(|c| c.first().copied()) {
            self.button
                .apply_layout(taffy, child, Point::new(self.rect.x0, self.rect.y0));
        }
        if self.menu.is_open() {
            self.menu.reanchor(self.rect, self.viewport);
        }
    }

    fn draw(&mut self, ctx: &mut tilo_ui_base::draw::DrawCtx<'_>) {
        #[allow(
            unused_variables,
            unused_mut,
            reason = "a draw binds only the parts it uses"
        )]
        let (scene, transform, text, theme, mut env) = ctx.parts();
        if self.menu.is_open() {
            self.menu.layout_within(text, theme);
        }
        self.button.draw_child(scene, transform, text, theme, &env);
    }

    fn draw_overlay(&mut self, ctx: &mut tilo_ui_base::draw::DrawCtx<'_>) {
        #[allow(
            unused_variables,
            unused_mut,
            reason = "a draw binds only the parts it uses"
        )]
        let (scene, transform, text, theme, mut env) = ctx.parts();
        self.menu
            .draw_overlay(&mut tilo_ui_base::draw::DrawCtx::new(
                scene,
                transform,
                text,
                theme,
                env.clone(),
            ));
    }

    fn handle_event(&mut self, event: &WindowEvent, ctx: &mut tilo_ui_base::widget::EventCtx<'_>) {
        if self.menu.is_open() {
            self.menu
                .handle_event(event, &mut ctx.reborrow(ctx.path, ctx.node_id));
            let choice = self.take_row_choice();
            if choice.is_some() || self.app_chosen {
                self.chosen = choice.or(self.chosen);
                *ctx.handled = true;
            }
            return;
        }
        let child = ctx
            .taffy
            .children(ctx.node_id)
            .ok()
            .and_then(|c| c.first().copied());
        if let Some(child) = child {
            let path = ctx.path;
            self.button
                .handle_event(event, &mut ctx.reborrow(path, child));
        }
    }

    fn sync(&mut self, state: &AppModel, path: &ModelPath) {
        self.button.sync(state, path);
    }

    fn update(&mut self, state: &AppModel, path: &ModelPath) -> bool {
        self.button.update(state, path)
    }

    fn modal_capture(&self) -> Option<Rect> {
        self.menu.modal_capture()
    }

    fn traps_focus(&self) -> bool {
        self.menu.is_open()
    }

    fn wants_pointer_capture(&self) -> bool {
        self.menu.is_open()
    }

    /// The button, and while its menu is up, the commands behind it: the menu paints its rows
    /// itself, so a person using a screen reader reaches those commands here rather than
    /// nowhere.
    fn accessibility(&self) -> Option<tilo_ui_base::a11y::AccessNode> {
        if !self.shown {
            return None;
        }
        let mut node = Widget::accessibility(&self.button)?;
        node.state.expanded = Some(self.menu.is_open());
        if self.menu.is_open()
            && let Some(menu) = Widget::accessibility(&self.menu)
        {
            node.children.push(menu);
        }
        Some(node)
    }

    /// The API's node is its button's, so the button is not exported again
    /// beside it: assistive technology hears "More actions" once.
    fn accessibility_represents_child(&self, child_index: usize) -> bool {
        child_index == 0
    }

    /// A command chosen from the menu by assistive technology, which sends no
    /// pointer event: the row is the API's choice, as a click on it is.
    fn perform_semantic_action(
        &mut self,
        target: &str,
        action: &tilo_ui_base::a11y::Action,
        state: &mut tilo_ui_base::widget::Edits<'_>,
        path: &ModelPath,
    ) -> bool {
        if self
            .menu
            .perform_semantic_action(target, action, state, path)
        {
            let choice = self.take_row_choice();
            self.chosen = choice.or(self.chosen);
            return true;
        }
        Widget::perform_semantic_action(&mut self.button, target, action, state, path)
    }

    fn children(&self) -> Vec<&dyn Widget> {
        if self.shown {
            vec![&self.button]
        } else {
            Vec::new()
        }
    }

    fn for_each_child(&self, visitor: &mut dyn FnMut(&dyn Widget)) {
        if self.shown {
            visitor(&self.button);
        }
    }

    /// Laid out also while hidden: the row that hides the API still has to
    /// know where the next control after it would stand.
    fn for_each_layout_child(&self, visitor: &mut dyn FnMut(&dyn Widget)) -> bool {
        visitor(&self.button);
        true
    }

    fn children_mut(&mut self) -> Vec<&mut (dyn Widget + '_)> {
        if self.shown {
            vec![&mut self.button]
        } else {
            Vec::new()
        }
    }

    /// Its button takes the person's input also while hidden: it is laid
    /// out then too, and shows at the size that input needs when the row
    /// overflows.
    fn set_interaction_environment(
        &mut self,
        environment: tilo_ui_base::interaction::InteractionEnvironment,
    ) {
        Widget::set_interaction_environment(&mut self.button, environment);
        Widget::set_interaction_environment(&mut self.menu, environment);
    }

    fn is_layout_dirty(&self) -> bool {
        self.shown && self.button.is_layout_dirty()
    }

    fn layout_needs_measure(&self) -> bool {
        self.shown && self.button.layout_needs_measure()
    }

    fn name(&self) -> &'static str {
        "OverflowButton"
    }

    /// Its menu asks for a frame when what it paints changes or while it moves, not for as long
    /// as it stands open.
    fn needs_redraw(&self) -> bool {
        Widget::needs_redraw(&self.menu)
            || self.menu.needs_animation_frame()
            || (self.shown && Widget::needs_redraw(&self.button))
    }

    fn mark_drawn(&mut self) {
        self.menu.mark_drawn();
        tilo_ui_base::widget::defaults::mark_drawn(self.children_mut());
    }

    fn get_rect(&self) -> Rect {
        self.rect
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    tilo_test_env::scenario! {
        fn what_does_not_fit_a_row_waits_behind_its_button;

        phase a_row_that_holds_them_all_shows_no_button;
        {
            assert_eq!(plan(400.0, [40.0, 40.0, 40.0], 8.0, 40.0), 3);
        }

        phase what_does_not_fit_is_named_behind_the_button_not_dropped;
        {
            // Four 40 px controls and their gaps want 184 px; a 170 px row has
            // fits two of them beside the API's own 40 px, so the last two
            // move behind it.
            assert_eq!(plan(170.0, [40.0, 40.0, 40.0, 40.0], 8.0, 40.0), 2);
        }

        phase a_row_too_narrow_for_one_control_still_offers_it;
        {
            assert_eq!(plan(30.0, [40.0, 40.0], 8.0, 40.0), 0);
        }

        phase the_button_holds_the_ones_after_the_last_that_fits;
        {
            // 40 + 8 + 40 + 8 + 40 = 136 fits in 200 - 40 = 160; the fourth does not.
            assert_eq!(plan(200.0, [40.0, 40.0, 40.0, 60.0], 8.0, 40.0), 3);
        }

        phase an_empty_row_has_no_button;
        {
            assert_eq!(plan(0.0, [], 8.0, 40.0), 0);
        }

        // The rows a header keeps behind the API read as the menu of the run they came from:
        // a run of three stands as one row, and choosing its second member chooses the second
        // action behind the API, not the row.
        phase a_run_behind_the_button_is_one_row_that_picks_its_own_member;
        {
            let mut button = OverflowButton::new("more");
            let rows = vec![
                (0, MenuItem::selection("Complete")),
                (1, MenuItem::selection("Today").with_group("Due")),
                (2, MenuItem::selection("Tomorrow").with_group("Due")),
                (3, MenuItem::selection("Delete")),
            ];
            button.open_numbered(rows, Rect::new(0.0, 0.0, 800.0, 600.0));
            assert_eq!(
                button.menu_labels(),
                ["Complete", "Due", "Delete"],
                "the two of one run fold into its row"
            );
            button.choose(0);
            assert_eq!(button.take_choice(), Some(0), "a row on its own");
            button.open_numbered(
                vec![
                    (0, MenuItem::selection("Complete")),
                    (1, MenuItem::selection("Today").with_group("Due")),
                    (2, MenuItem::selection("Tomorrow").with_group("Due")),
                    (3, MenuItem::selection("Delete")),
                ],
                Rect::new(0.0, 0.0, 800.0, 600.0),
            );
            button.choose(1);
            assert_eq!(button.take_choice(), None, "a run's own row runs nothing");
            assert_eq!(
                button.pick_of(1, 1),
                Some(2),
                "the run's second member is the second action behind the button"
            );
            assert_eq!(
                button.pick_of(2, 0),
                Some(3),
                "the row after it keeps its place"
            );
        }

        // The app's own rows stand before the ones that did not fit, a divider between them: one
        // More per window. Choosing one of the app's rows runs it and says so, and a menu of the
        // app's rows alone opens too.
        phase the_app_s_own_rows_stand_before_the_ones_that_did_not_fit;
        {
            use std::cell::Cell;
            use std::rc::Rc;
            let mut button = OverflowButton::new("more");
            let ran = Rc::new(Cell::new(0));
            let flag = Rc::clone(&ran);
            button.open_with(
                vec![
                    MenuItem::action("Copy link", move || flag.set(flag.get() + 1)),
                    MenuItem::selection("Settings"),
                ],
                vec![(0, MenuItem::selection("Archive"))],
                Rect::new(0.0, 0.0, 800.0, 600.0),
            );
            assert_eq!(
                button.menu_labels(),
                ["Copy link", "Settings", "Archive"],
                "the app's rows first, then the row's own"
            );
            button.choose(0);
            assert_eq!(ran.get(), 1, "an app row runs its own command");
            assert!(button.take_app_choice(), "the shell hears it happened");
            assert_eq!(button.take_choice(), None, "and it stands for no action behind");
            button.open_with(
                vec![MenuItem::action("Copy link", || {})],
                Vec::new(),
                Rect::new(0.0, 0.0, 800.0, 600.0),
            );
            assert_eq!(
                button.menu_labels(),
                ["Copy link"],
                "an app's rows alone open with no divider"
            );
            button.choose(0);
            assert!(button.take_app_choice());
        }

        phase a_command_built_on_open_reaches_the_window_once_after_the_menu_closes;
        {
            let domain = tilo_ui_base::ControlDomain::outer();
            let mut button = OverflowButton::new("more");
            button.set_shown(true);
            controls::attach_controls(&mut button, &domain, DomainAttachment::Initial);
            for name in ["new_page", "new_private_page"] {
                let press = tilo_ui_controls::testing::bound_press("test:menu", name);
                button.open_with(
                    vec![MenuItem::selection("Another page").for_press(press)],
                    Vec::new(),
                    Rect::new(0.0, 0.0, 800.0, 600.0),
                );
                assert_eq!(controls::action_control_bindings(&button).len(), 1);
                button.choose(0);
                assert!(!button.is_open());
                assert!(controls::action_control_bindings(&button).is_empty());
                let sent = domain.drain_live();
                assert_eq!(sent.len(), 1);
                assert_eq!(sent[0].invocation.address.action, name);
                assert!(controls::take_control_invocation(&mut button).is_none());
            }
        }

        phase the_commands_behind_the_button_are_named_to_assistive_technology;
        {
            let mut button = OverflowButton::new("more");
            button.set_shown(true);
            let shut = button.accessibility().expect("the button names itself");
            assert_eq!(shut.role, tilo_ui_base::a11y::Role::Button);
            assert_eq!(shut.name.as_deref(), Some("More actions"));
            assert_eq!(shut.state.expanded, Some(false));
            assert!(shut.children.is_empty(), "a shut button names no command");
            assert!(
                button.accessibility_represents_child(0),
                "the button is the button: the button is not named again beside it"
            );

            button.open(
                vec![
                    MenuItem::selection("Snooze until…"),
                    MenuItem::selection("Remove"),
                ],
                Rect::new(0.0, 0.0, 1280.0, 800.0),
            );
            let open = button.accessibility().expect("the button names itself");
            assert_eq!(open.state.expanded, Some(true));
            let menu = open.children.first().expect("the menu is named while up");
            let rows: Vec<Option<&str>> = menu
                .children
                .iter()
                .map(|row| row.name.as_deref())
                .collect();
            assert_eq!(rows, [Some("Snooze until…"), Some("Remove")]);
        }
    }
}
