//! The menu a [`VirtualList`]'s rows open: one context menu the list owns, as a tree's rows
//! have, or the report of it to the host, which opens and paints its own.
//!
//! A list owns one of the two ([`RowMenus`]): a row's menu (a secondary click, the Menu key,
//! Shift+F10, or assistive technology) is either built from what the model says of that row —
//! the list itself has one too, for a press on the space its rows leave, and the chosen item
//! comes back with the row's key, `None` for the list's own — or reported to the host with the
//! row and the point the host anchors its menu at.

use vello::kurbo::{Point, Rect};
use winit::event::WindowEvent;

use super::{AnyModel, ListKey, VirtualRows};
use tilo_ui_base::a11y::AccessNode;

use tilo_ui_base::{widget::Edits, widget::Widget};
use tilo_ui_controls::{widget::context_menu::ContextMenu, widget::context_menu::MenuItem};

/// The prefix a list's menu targets carry, namespacing them into the list's own semantics.
pub(super) const MENU_TARGET: &str = "menu:";

type MenuItems = Box<dyn FnMut(&dyn AnyModel, Option<&ListKey>) -> Vec<MenuItem>>;
type MenuChosen<K> = Box<dyn FnMut(Option<K>, usize)>;

/// The list's open menu: what its rows offer, the one it shows, and what it is about.
pub(super) struct ListMenu {
    items: MenuItems,
    chosen: MenuChosen<ListKey>,
    /// Which rows offer the menu, when not every row does
    /// ([`VirtualList::with_context_menu_offered_by`]): assistive technology announces a menu
    /// only where one opens.
    offers: Option<RowOffersMenu>,
    pub(super) menu: ContextMenu,
    /// The row the menu is about: its row's key, or `None` for the list itself.
    target: Option<ListKey>,
}

impl ListMenu {
    /// The menu this list paints, as it stands.
    #[cfg(test)]
    pub(super) fn context_menu(&self) -> &ContextMenu {
        &self.menu
    }

    /// The menu this list paints, to choose one of its rows.
    #[cfg(test)]
    pub(super) fn context_menu_mut(&mut self) -> &mut ContextMenu {
        &mut self.menu
    }
}

/// Where a host opens its own menu for a row: the row's key, its box on screen, and the point
/// the menu opens at.
pub(super) type RowMenuReport<K> = Box<dyn FnMut(K, Rect, Point)>;

/// What a list offers when a row's menu is asked for: a menu it owns and paints, or a report to
/// the host, which opens its own. One list has one of them.
pub(super) enum RowMenus {
    /// No row offers a menu.
    None,
    /// The list builds one menu from its model and paints it over the rows
    /// ([`VirtualList::with_context_menu`]).
    Owned(ListMenu),
    /// The host opens its own menu where the list reports a row
    /// ([`VirtualList::with_row_menu_reporter`]).
    Reported(RowMenuReport<ListKey>),
    /// A [`ContextMenuArea`](crate::widget::ContextMenuArea) around the list opens the menu
    /// where a secondary click lands; the list says which rows offer one
    /// ([`VirtualList::with_menu_around`]).
    Around(RowOffersMenu),
}

/// Whether the row of a key offers a menu, read off the model.
pub(super) type RowOffersMenu = Box<dyn Fn(&dyn AnyModel, &ListKey) -> bool>;

impl RowMenus {
    /// Whether a row offers a menu: the list owns one, or reports it to the host.
    pub(super) fn offers_row_menu(&self) -> bool {
        matches!(self, Self::Owned(_) | Self::Reported(_))
    }

    /// Whether the row `key` of `model` offers a menu, whoever opens it: assistive technology and
    /// a tool may ask that row for it.
    pub(super) fn row_offers(&self, model: &dyn AnyModel, key: &ListKey) -> bool {
        match self {
            Self::None => false,
            Self::Owned(menu) => menu.offers.as_ref().is_none_or(|offers| offers(model, key)),
            Self::Reported(_) => true,
            Self::Around(offers) => offers(model, key),
        }
    }

    /// The menu the list owns, while it owns one.
    pub(super) fn owned(&self) -> Option<&ListMenu> {
        match self {
            Self::Owned(menu) => Some(menu),
            _ => None,
        }
    }

    /// The menu the list owns, while it owns one.
    pub(super) fn owned_mut(&mut self) -> Option<&mut ListMenu> {
        match self {
            Self::Owned(menu) => Some(menu),
            _ => None,
        }
    }
}

impl VirtualRows {
    /// The menu a press, the Menu key or assistive technology opens: `items` says what a row
    /// (`Some`) or the list's empty space (`None`) offers, and `chosen` hears the item the
    /// person took, with the row it was for. A list offers its rows one menu: this replaces the
    /// menu the host opens ([`Self::with_row_menu_reporter`]).
    #[must_use]
    pub fn with_context_menu(
        mut self,
        items: impl FnMut(&dyn AnyModel, Option<&ListKey>) -> Vec<MenuItem> + 'static,
        chosen: impl FnMut(Option<ListKey>, usize) + 'static,
    ) -> Self {
        self.menus = RowMenus::Owned(ListMenu {
            items: Box::new(items),
            chosen: Box::new(chosen),
            offers: None,
            menu: ContextMenu::new(),
            target: None,
        });
        self
    }

    /// Say which rows offer the menu the list owns
    /// ([`Self::with_context_menu`]): a row `offers` does not name opens none, and assistive
    /// technology announces none for it. A list with no menu of its own keeps none.
    #[must_use]
    pub fn offering_rows(
        mut self,
        offers: impl Fn(&dyn AnyModel, &ListKey) -> bool + 'static,
    ) -> Self {
        if let RowMenus::Owned(menu) = &mut self.menus {
            menu.offers = Some(Box::new(offers));
        }
        self
    }

    /// Report a row's menu to the host, which opens and paints its own: `report` hears the
    /// row's key, the row's box on screen and the point its menu opens at, when a secondary
    /// click, the Menu key, Shift+F10 or assistive technology asks for the row's menu. The row
    /// takes the keyboard first, and the list changes no selection: what the menu acts on is
    /// the host's. A list offers its rows one menu: this replaces the menu the list builds
    /// ([`Self::with_context_menu`]).
    #[must_use]
    pub fn with_row_menu_reporter(
        mut self,
        report: impl FnMut(ListKey, Rect, Point) + 'static,
    ) -> Self {
        self.menus = RowMenus::Reported(Box::new(report));
        self
    }

    /// Say which rows offer the menu a [`ContextMenuArea`](crate::widget::ContextMenuArea)
    /// around the list opens: the list opens none itself, and a row's menu asked for by assistive
    /// technology or a tool is a secondary click where the row stands, as a person's is.
    #[must_use]
    pub fn with_menu_around(
        mut self,
        offers: impl Fn(&dyn AnyModel, &ListKey) -> bool + 'static,
    ) -> Self {
        self.menus = RowMenus::Around(Box::new(offers));
        self
    }

    /// Whether the rows' menu is open.
    #[must_use]
    pub fn context_menu_is_open(&self) -> bool {
        self.menus.owned().is_some_and(|menu| menu.menu.is_open())
    }

    /// Close the rows' menu, its chosen item unheard. A list that reports its row menus to the
    /// host has none of its own to close.
    pub fn close_context_menu(&mut self) {
        if let Some(menu) = self.menus.owned_mut() {
            menu.menu.close();
            menu.target = None;
        }
    }

    /// Open the list's own menu for `key`'s row (or the list, `None`) with its corner at `at`.
    /// The row is chosen and given the keyboard first, as a secondary click does. Whether a
    /// menu opened: none is offered, or it has no items for that row.
    pub fn open_context_menu(&mut self, key: Option<&ListKey>, at: Point) -> bool {
        let Some(menu) = self.menus.owned_mut() else {
            return false;
        };
        let items = (menu.items)(&*self.model, key);
        if items.is_empty() {
            return false;
        }
        let mut opened = ContextMenu::new();
        for item in items {
            opened.push(item);
        }
        // What the menu is about is the row's item under the press, which the window names.
        opened.open_at([
            tilo_ui_base::num::f32_of_f64(at.x),
            tilo_ui_base::num::f32_of_f64(at.y),
        ]);
        menu.menu = opened;
        menu.target = key.cloned();
        true
    }

    /// Open the menu on the row of `key`, with its corner at `at`: what a host's row action
    /// does, and what a secondary click does. A list that owns its menu makes the row its
    /// selection and focus first; one that reports its row menus gives the row the keyboard and
    /// hands its host the box and the point. Whether a menu opened.
    pub fn open_row_menu(&mut self, key: ListKey, at: Point) -> bool {
        if matches!(self.menus, RowMenus::Reported(_)) {
            let Some(row) = self
                .model
                .index_of(&key)
                .and_then(|index| self.row_box(index))
            else {
                return false;
            };
            self.focus_row(key.clone());
            if let RowMenus::Reported(report) = &mut self.menus {
                report(key, row, at);
            }
            return true;
        }
        if self.menus.owned().is_none() {
            return false;
        }
        if !self.selection.is_selected(&key) {
            // The menu's row is marked without being chosen: selecting a row opens it where the
            // list shows it, and opening the menu is not that act, so the row a person opens a
            // menu on never opens under the menu.
            self.choose_quietly(key.clone());
        }
        self.focus_row(key.clone());
        self.open_context_menu(Some(&key), at)
    }

    /// Route `event` to the open menu. Returns whether it consumed it; a press outside closes
    /// the menu and falls through to the rows.
    pub(super) fn route_menu(
        &mut self,
        event: &WindowEvent,
        ctx: &mut tilo_ui_base::widget::EventCtx<'_>,
    ) -> bool {
        let Some(menu) = self.menus.owned_mut() else {
            return false;
        };
        if !menu.menu.is_open() {
            return false;
        }
        let mut consumed = false;
        menu.menu.handle_event(
            event,
            &mut tilo_ui_base::widget::EventCtx {
                handled: &mut consumed,
                ..ctx.reborrow(ctx.path, ctx.node_id)
            },
        );
        self.drain_menu_selection();
        if !self.context_menu_is_open()
            && let Some(menu) = self.menus.owned_mut()
        {
            menu.target = None;
        }
        if consumed {
            *ctx.handled = true;
        }
        consumed
    }

    /// Report the item the person took, if the menu closed on one.
    pub(super) fn drain_menu_selection(&mut self) {
        let Some(menu) = self.menus.owned_mut() else {
            return;
        };
        let Some(index) = menu.menu.take_selection() else {
            return;
        };
        let target = menu.target.clone();
        if !menu.menu.is_open() {
            menu.target = None;
        }
        (menu.chosen)(target, index);
    }

    /// Paint the open menu over the rows.
    pub(super) fn paint_menu(&mut self, ctx: &mut tilo_ui_base::draw::DrawCtx<'_>) {
        #[allow(
            unused_variables,
            unused_mut,
            reason = "a draw binds only the parts it uses"
        )]
        let (scene, transform, text_renderer, theme, mut env) = ctx.parts();
        if let Some(menu) = self.menus.owned_mut() {
            menu.menu
                .draw_overlay(&mut tilo_ui_base::draw::DrawCtx::new(
                    scene,
                    transform,
                    text_renderer,
                    theme,
                    env.clone(),
                ));
        }
    }

    /// Whether the open menu needs a frame: it arrives, leaves, a key moved its highlight, or
    /// the box beside it changed. A closed menu paints nothing, so it asks for none.
    pub(super) fn menu_needs_redraw(&self) -> bool {
        self.menus
            .owned()
            .is_some_and(|menu| menu.menu.is_open() && menu.menu.needs_redraw())
    }

    /// The semantics of the open menu, its targets namespaced into the list's.
    pub(super) fn menu_node(&self) -> Option<AccessNode> {
        let menu = self.menus.owned()?;
        if !menu.menu.is_open() {
            return None;
        }
        let mut node = Widget::accessibility(&menu.menu)?;
        namespace(&mut node);
        Some(node)
    }

    /// Handle a semantic action addressed to the open menu's item, namespaced into the list's.
    /// `None` when the target is not one of the menu's.
    pub(super) fn perform_menu_action(
        &mut self,
        target: &str,
        action: &tilo_ui_base::a11y::Action,
        state: &mut Edits<'_>,
        path: &tilo_ui_base::widget::ModelPath,
    ) -> Option<bool> {
        let target = target.strip_prefix(MENU_TARGET)?;
        let menu = self.menus.owned_mut()?;
        let performed = menu
            .menu
            .perform_semantic_action(target, action, state, path);
        if performed {
            self.drain_menu_selection();
        }
        Some(performed)
    }

    /// The rect the open menu takes, as the modal capture a host checks before it places
    /// anything over the list.
    pub(super) fn menu_capture(&self) -> Option<Rect> {
        self.menus
            .owned()
            .and_then(|menu| menu.menu.modal_capture())
    }
}

fn namespace(node: &mut AccessNode) {
    if let Some(target) = node.action_target.take() {
        let target = format!("{MENU_TARGET}{target}");
        node.semantic_key = Some(target.clone());
        node.action_target = Some(target);
    }
    for child in &mut node.children {
        namespace(child);
    }
}

impl ListMenu {
    /// The menu was drawn: its arrival, its highlight and its layout are on screen.
    pub(super) fn menu_drawn(&mut self) {
        tilo_ui_base::widget::Widget::mark_drawn(&mut self.menu);
    }
}
