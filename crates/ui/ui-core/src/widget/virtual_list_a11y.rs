//! The accessibility tree of a [`super::VirtualList`]: its mounted rows, and the heading
//! before each group of them.
use std::collections::HashMap;
use std::sync::Arc;
use tilo_ui_base::i18n::widget_text;

use super::edit::RenameStamp;
use super::groups::{Band, HEADING_TARGET};
use super::jump::PILL_TARGET;
use super::open::first_page_title;
use super::{ListKey, VirtualRows};
use super::{MountedRow, MountedRowState};
use tilo_ui_base::widget::Widget;
use tilo_ui_base::{a11y::AccessNode, a11y::AccessState, a11y::Role};
use vello::kurbo::Rect;

pub(super) struct KeptAccessRows<K> {
    rows: HashMap<K, KeptRow>,
    /// Ordinal in the last [`VirtualRows::accessibility_children`] vector for each mounted row,
    /// so [`Widget::accessibility_child_path`] and [`Widget::accessibility_child_node`] attach
    /// every mounted row's controls to its actual synthetic node even when earlier rows are
    /// unmounted, unnamed, folded, or outside `NAMED_PAST_VIEW`.
    mounted_ordinals: HashMap<K, usize>,
    walk: u64,
}

impl<K> Default for KeptAccessRows<K> {
    fn default() -> Self {
        Self {
            rows: HashMap::new(),
            mounted_ordinals: HashMap::new(),
            walk: 0,
        }
    }
}

/// How many rows past the ones laid out a list names to assistive technology: a row a person has
/// not scrolled to is still found, read and pressed by name, while a list of ten thousand names
/// the rows near the viewport rather than every one of them.
const NAMED_PAST_VIEW: usize = 128;

struct KeptRow {
    inputs: RowAccessInputs,
    node: Arc<AccessNode>,
    walk: u64,
}

#[derive(PartialEq)]
struct RowAccessInputs {
    stamp: u64,
    index: usize,
    count: usize,
    bounds: Option<Rect>,
    /// Where the row's own widget stands: the controls it publishes (a task's box) are placed by
    /// it, so a row laid out since its node was kept is published again.
    placed: Rect,
    focused: bool,
    selected: bool,
    menu: bool,
    disabled: bool,
    level: Option<usize>,
    expanded: Option<bool>,
    semantic: Option<String>,
    /// What the row is showing instead of the delegate's own row, if anything.
    state: RowStateStamp,
    renaming: Option<RenameStamp>,
}

#[derive(PartialEq)]
enum RowStateStamp {
    Ready,
    Pending,
    Failed(String),
}

impl From<&MountedRowState> for RowStateStamp {
    fn from(state: &MountedRowState) -> Self {
        match state {
            MountedRowState::Ready => Self::Ready,
            MountedRowState::Pending => Self::Pending,
            MountedRowState::Failed(message, _) => Self::Failed(message.clone()),
        }
    }
}

impl VirtualRows {
    /// Run `walk` with no row kept, as a list that keeps none walks, and
    /// keep the rows kept before it again afterwards.
    #[cfg(any(test, feature = "test-support"))]
    pub fn walk_keeping_nothing<R>(&self, walk: impl FnOnce() -> R) -> R {
        let kept = self.access_rows.replace(KeptAccessRows::default());
        let walked = walk();
        *self.access_rows.borrow_mut() = kept;
        walked
    }

    /// Whether `row`'s own widget tree is handed to a reader under the row's node: the item it
    /// stands open into, whose document holds the fields that edit it, and any row whose widget
    /// carries a control of its own (a box to tick, a field, a button) that the row's state
    /// alone does not reach. A row of words stays summarized: the row states it, and its words
    /// are not read twice.
    pub(super) fn handing_controls(&self, row: &MountedRow<ListKey>) -> bool {
        self.held_open(row) || holds_controls(row.widget.as_ref())
    }

    fn held_open(&self, row: &MountedRow<ListKey>) -> bool {
        self.open.as_ref() == Some(&row.key)
    }

    pub(super) fn row_node(
        &self,
        row: &MountedRow<ListKey>,
        enabled: bool,
    ) -> tilo_ui_base::a11y::AccessNode {
        let count = self.model.len();
        let mut child = tilo_ui_base::a11y::stated_node(row.widget.as_ref());
        // A row the list holds but did not lay out stands nowhere: the controls it publishes (a
        // task's box) would read at the window's origin, so they carry no place.
        if !tilo_ui_base::a11y::is_placed(row.widget.as_ref())
            && let Some(node) = &mut child
        {
            tilo_ui_base::a11y::unplace(node);
        }
        // The item held open in its row is still the row: it is named by the title its
        // document states, never by the name of the field the document happens to begin with.
        let held_title = self
            .held_open(row)
            .then(|| first_page_title(row.widget.as_ref()))
            .flatten();
        let name = held_title
            .clone()
            .or_else(|| child.as_ref().and_then(|node| node.name.clone()))
            .or_else(|| {
                matches!(&row.state, MountedRowState::Pending)
                    .then(|| widget_text("arriving-loading"))
            });
        let mut item = AccessNode::new(if self.tree.is_some() {
            Role::TreeItem
        } else {
            Role::ListItem
        })
        .with_optional_name(name)
        .with_position(row.index.saturating_add(1), count)
        .with_state(
            AccessState::new()
                .focusable(true)
                .focused(self.is_focused && self.focused_key.as_ref() == Some(&row.key))
                .selected(self.selection.is_selected(&row.key))
                .context_menu(self.menus.row_offers(&*self.model, &row.key))
                .disabled(!enabled),
        );
        // The row's own title, the line it is found by, beside the name that says all of it.
        item.title = held_title.or_else(|| child.as_ref().and_then(|node| node.title.clone()));
        // A row that is a control of its own — a task's box, say — keeps its state and what it
        // explains of itself on the node the list gives it, so a reader hears one row rather
        // than a row and an unnamed child of it.
        if let Some(node) = child.as_ref()
            && let Some(checked) = node.state.checked
        {
            item.state.checked = Some(checked);
            if node.role == Role::Checkbox && self.tree.is_none() {
                item.role = Role::Checkbox;
                item.action.clone_from(&node.action);
            }
        }
        if let Some(description) = child.as_ref().and_then(|node| node.description.clone()) {
            item.description = Some(description);
        }
        // What the row says it does (a sidebar's place, a row the view answers itself) is said
        // on the node a reader and an agent press, as its name is. A row that is a control of
        // its own (a task's box) keeps what that control does on the control.
        if let Some(action) = child
            .as_ref()
            .filter(|node| !tilo_ui_base::a11y::is_control(node.role))
            .and_then(|node| node.action.clone())
        {
            item.action = Some(action);
        }
        if let Some(own) = child.as_ref().filter(|node| node.level.is_some()) {
            item.role = Role::TreeItem;
            item.level = own.level;
            item.state.expanded = own.state.expanded;
            item.value.clone_from(&own.value);
        }
        if let Some(marks) = &self.tree {
            item = item.with_level(marks.depth(&row.key).saturating_add(1) as usize);
            if marks.is_branch(&row.key) {
                item.state.expanded = Some(!marks.is_folded(&row.key));
            }
        }
        if self.held_open(row) {
            item.state.expanded = Some(true);
        }
        match &row.state {
            MountedRowState::Ready => {}
            MountedRowState::Pending => item.state.busy = true,
            MountedRowState::Failed(message, _) => {
                item.state.invalid = true;
                item.description = Some(message.clone());
            }
        }
        if let Some(row_box) = self.row_reach(row.index) {
            item = item.with_bounds(row_box);
        }
        if let Some(encode) = &self.semantic_key {
            // The row keeps the name its host gave it across rebuilds, so a
            // reader, an agent and a control find it however the rows moved.
            let key = encode(&row.key);
            item = item
                .with_action_target(format!("key:{key}"))
                .with_semantic_key(key);
        }
        let owns_the_row = child.as_ref().is_some_and(|node| node.level.is_some());
        if (owns_the_row || self.semantic_key.is_none())
            && let Some(semantic) = child.as_ref().and_then(|node| node.semantic_key.clone())
        {
            item.key = Some(tilo_ui_base::a11y::hash_key(&semantic));
            item.semantic_key = Some(semantic);
        }
        let field = self
            .rename
            .as_ref()
            .filter(|field| field.key == row.key)
            .and_then(|field| {
                Widget::accessibility(&field.input).map(|mut input| {
                    input.name = Some(widget_text("tree-rename-field"));
                    input.bounds = Some(field.input.get_rect().into());
                    input
                })
            });
        let mut children: Vec<AccessNode> = Vec::new();
        if let Some(node) = child {
            if item.value.is_none() {
                item.value = node.value;
            }
            if item.item.is_none() {
                item.item = node.item;
            }
            if item.icon.is_none() {
                item.icon = node.icon;
            }
            children = node.children;
        }
        // A row that is a view of several parts publishes the rest of them after the part it is
        // named by: a person's row, then the picture of their screen under it. A row handing over
        // its controls has every part of it walked under its node already.
        if !self.handing_controls(row) {
            let mut beside = tilo_ui_base::a11y::beside_stated(row.widget.as_ref());
            if !tilo_ui_base::a11y::is_placed(row.widget.as_ref()) {
                beside.iter_mut().for_each(tilo_ui_base::a11y::unplace);
            }
            children.extend(beside);
        }
        children.splice(0..0, field);
        // A tree row holding others offers the disclosure its chevron stands for: a control of
        // its own, where the chevron is drawn, so a reader or a page folds the notes under the
        // row without opening the row itself.
        if let Some(marks) = &self.tree
            && marks.is_branch(&row.key)
            && row.state == MountedRowState::Ready
            && let Some(encode) = &self.semantic_key
        {
            let folded = marks.is_folded(&row.key);
            let name = widget_text(if folded {
                "tree-branch-expand"
            } else {
                "tree-branch-collapse"
            });
            let mut disclosure = AccessNode::new(Role::Button)
                .with_name(name)
                .with_state(AccessState::new().expanded(!folded))
                .with_action_target(format!("fold:{}", encode(&row.key)));
            if let Some(rect) = self.disclosure_rect(&row.key) {
                disclosure = disclosure.with_bounds(rect);
            }
            children.push(disclosure);
        }
        if !children.is_empty() {
            item = item.with_children(children);
        }
        item
    }

    pub(super) fn perform_a11y_action(
        &mut self,
        target: &str,
        action: &tilo_ui_base::a11y::Action,
        state: &mut tilo_ui_base::widget::Edits<'_>,
        path: &tilo_ui_base::widget::ModelPath,
    ) -> bool {
        use tilo_ui_base::a11y::Action;

        if let Some(performed) = self.perform_menu_action(target, action, state, path) {
            return performed;
        }

        // The way back over the rows: one control, wherever it stands, read by the words it says
        // and pressed to go where it offers.
        if target == PILL_TARGET {
            return match action {
                Action::Focus => self.focus_pill(),
                Action::Activate => self.press_pill(),
                _ => false,
            };
        }

        // A heading's group, as its node in the accessibility tree names it: read, folded and
        // unfolded by something that is not the keyboard.
        if let Some(heading) = target.strip_prefix(super::groups::HEADING_TARGET) {
            let heading = heading.to_owned();
            return match action {
                Action::Focus => self.focus_heading(&heading),
                Action::Activate => self.focus_heading(&heading) && self.toggle_heading(&heading),
                Action::Expand => self.set_heading_open(&heading, true),
                Action::Collapse => self.set_heading_open(&heading, false),
                Action::ScrollIntoView => self.heading_start(&heading).is_some_and(|index| {
                    self.scroll_to_index(index);
                    true
                }),
                _ => false,
            };
        }
        // A tree row's disclosure, where the painted chevron is: pressing it folds the
        // row's notes away or shows them again, where a press on the row itself opens the item
        // it stands for.
        if let Some(encoded) = target.strip_prefix("fold:") {
            let Some(key) = self.key_for_name(encoded) else {
                return false;
            };
            if self.tree.is_none() {
                return false;
            }
            return match action {
                Action::Activate => {
                    let folded = self
                        .tree
                        .as_ref()
                        .is_some_and(|marks| marks.is_folded(&key));
                    self.fold_row(&key, !folded)
                }
                Action::Expand => self.fold_row(&key, false),
                Action::Collapse => self.fold_row(&key, true),
                _ => false,
            };
        }
        if let Some(key) = self.key_for_name(target.strip_prefix("key:").unwrap_or(target))
            && let Some(index) = self.model.index_of(&key)
        {
            return match action {
                Action::Focus => {
                    self.focus_row(key.clone());
                    self.select_focused(key, false);
                    self.scroll_to_index(index);
                    true
                }
                Action::Activate => {
                    if !matches!(
                        self.model.row_state(index),
                        tilo_ui_base::arriving::Arrival::Ready(())
                    ) {
                        return false;
                    }
                    self.focus_row(key.clone());
                    // A row below the edge is brought into view before it runs, so the list a
                    // caller pressed by name shows where it went.
                    self.scroll_to_index(index);
                    // A row whose own view says what activating it opens — a list row with its
                    // `on activate` — answers before the list does: the list's own press answers
                    // where the row says nothing (the list's `activate`, or only a selection),
                    // and a row that opens would otherwise be left to it.
                    if !self.opens_here(index)
                        && self.run_rows_own_activate(&key, action, state, path)
                    {
                        return true;
                    }
                    self.activate_key(key);
                    true
                }
                Action::ScrollIntoView => {
                    self.scroll_to_index(index);
                    true
                }
                Action::Expand | Action::Collapse if self.tree.is_some() => {
                    if matches!(action, Action::Collapse) && self.open.as_ref() == Some(&key) {
                        self.open_where_it_stands(key);
                        true
                    } else {
                        self.fold_row(&key, matches!(action, Action::Collapse))
                    }
                }
                Action::ShowContextMenu if self.menus.offers_row_menu() => {
                    let point = self
                        .row_box(index)
                        .map_or(self.rect.center(), |row| row.center());
                    self.open_row_menu(key, point)
                }
                // The list exposes the row under its stable key. The control
                // inside it may use its own target, just as for activation.
                Action::ToggleCheck => self.run_rows_own_activate(&key, action, state, path),
                _ => false,
            };
        }
        for row in &mut self.mounted {
            if row
                .widget
                .perform_semantic_action(target, action, state, path)
            {
                return true;
            }
            if let Some(stated) = tilo_ui_base::a11y::stated_widget_mut(row.widget.as_mut())
                && stated.perform_semantic_action(target, action, state, path)
            {
                return true;
            }
        }
        false
    }

    /// Run what the row `key`'s own view says activating it does, where it says one — a list
    /// row's `on activate`, a library row opening its document. The list answers only where the
    /// row says nothing, so an app that writes the handler on the row is not silently ignored.
    /// Whether the row answered.
    pub(super) fn run_rows_own_activate(
        &mut self,
        key: &ListKey,
        action: &tilo_ui_base::a11y::Action,
        state: &mut tilo_ui_base::widget::Edits<'_>,
        path: &tilo_ui_base::widget::ModelPath,
    ) -> bool {
        self.mounted
            .iter_mut()
            .find(|row| row.key == *key)
            .is_some_and(|row| {
                let own = row
                    .widget
                    .accessibility()
                    .and_then(|node| node.action_target);
                own.is_some_and(|own| {
                    row.widget
                        .perform_semantic_action(&own, action, state, path)
                })
            })
    }

    /// A row the list did not lay out, as a reader, an agent or a keyboard meets it: its name, its
    /// place in the list, and — where its host names rows — the target that scrolls it into view
    /// and runs it, so a row below the edge is pressed without scrolling to it first.
    fn unmounted_row_node(&self, index: usize, enabled: bool) -> Option<AccessNode> {
        let key = self.model.key_at(index)?;
        let name = self.model.label(index)?;
        if name.trim().is_empty() {
            return None;
        }
        let mut item = AccessNode::new(if self.tree.is_some() {
            Role::TreeItem
        } else {
            Role::ListItem
        })
        .with_name(name)
        .with_position(index.saturating_add(1), self.model.len())
        .with_state(
            AccessState::new()
                .focusable(true)
                .focused(self.is_focused && self.focused_key.as_ref() == Some(&key))
                .selected(self.selection.is_selected(&key))
                .context_menu(self.menus.row_offers(&*self.model, &key))
                .disabled(!enabled),
        );
        if let Some(marks) = &self.tree {
            item = item.with_level(marks.depth(&key).saturating_add(1) as usize);
            if marks.is_branch(&key) {
                item.state.expanded = Some(!marks.is_folded(&key));
            }
        }
        if let Some(reach) = self.row_reach(index) {
            item = item.with_bounds(reach);
        }
        if let Some(encode) = &self.semantic_key {
            // The row keeps the name its host gave it, as the rows it laid out do, so a reader
            // and a caller find the row wherever the list has scrolled.
            let key = encode(&key);
            item = item
                .with_action_target(format!("key:{key}"))
                .with_semantic_key(key);
        }
        Some(item)
    }

    pub(super) fn accessibility_children(&self, enabled: bool) -> Vec<Arc<AccessNode>> {
        let count = self.model.len();
        let mut kept = self.access_rows.borrow_mut();
        let walk = kept.walk.wrapping_add(1);
        kept.walk = walk;
        kept.mounted_ordinals.clear();
        let mut children = Vec::new();
        let mut reached = 0_usize;
        let mut bands = self.tree_bands().into_iter().peekable();
        // The rows past the ones laid out, as far as they are named: a row farther than this is
        // named once the list scrolls near it.
        let named = self.viewport.range_around(
            NAMED_PAST_VIEW as f64 * self.viewport.estimated_height(),
            NAMED_PAST_VIEW as f64 * self.viewport.estimated_height(),
        );
        let mut mounted = self.mounted.iter().peekable();
        for index in 0..count {
            while bands.peek().is_some_and(|band| band.index <= index) {
                if let Some(band) = bands.next() {
                    children.push(Arc::new(self.heading_node(band, enabled)));
                }
            }
            while mounted.peek().is_some_and(|row| row.index < index) {
                mounted.next();
            }
            // A row under a folded branch is not among the rows the tree shows, so assistive
            // technology hears of the fold by its absence, not a row that is gone from the frame.
            let hidden = self
                .model
                .key_at(index)
                .is_some_and(|key| self.tree_hidden.contains(&key));
            let Some(row) = mounted.next_if(|row| row.index == index) else {
                if !hidden
                    && named.contains(&index)
                    && let Some(node) = self.unmounted_row_node(index, enabled)
                {
                    children.push(Arc::new(node));
                }
                continue;
            };
            if hidden {
                continue;
            }
            kept.mounted_ordinals
                .insert(row.key.clone(), children.len());
            // Whether a row offers a menu is read off its model row, which a row built since
            // changed: a row built as it was when it was kept offers what it offered then.
            let menu = kept
                .rows
                .get(&row.key)
                .filter(|kept_row| kept_row.inputs.stamp == row.stamp)
                .map(|kept_row| kept_row.inputs.menu);
            let inputs = self.row_access_inputs(row, enabled, count, menu);
            reached = reached.saturating_add(1);
            if let Some(kept_row) = kept
                .rows
                .get_mut(&row.key)
                .filter(|kept_row| kept_row.inputs == inputs)
            {
                kept_row.walk = walk;
                children.push(Arc::clone(&kept_row.node));
                continue;
            }
            let node = self.row_node(row, enabled);
            if let Some(kept_row) = kept.rows.get_mut(&row.key)
                && *kept_row.node == node
            {
                kept_row.inputs = inputs;
                kept_row.walk = walk;
                children.push(Arc::clone(&kept_row.node));
                continue;
            }
            let node = Arc::new(node);
            children.push(Arc::clone(&node));
            kept.rows
                .insert(row.key.clone(), KeptRow { inputs, node, walk });
        }
        for band in bands {
            children.push(Arc::new(self.heading_node(band, enabled)));
        }
        if let Some(pill) = self.pill_node(enabled) {
            children.push(Arc::new(pill));
        }
        children.extend(self.menu_node().map(Arc::new));
        if kept.rows.len() != reached {
            kept.rows.retain(|_, row| row.walk == walk);
        }
        children
    }

    fn row_access_inputs(
        &self,
        row: &MountedRow<ListKey>,
        enabled: bool,
        count: usize,
        menu: Option<bool>,
    ) -> RowAccessInputs {
        let (level, folded) = match &self.tree {
            Some(marks) => (
                Some(marks.depth(&row.key).saturating_add(1) as usize),
                marks
                    .is_branch(&row.key)
                    .then(|| !marks.is_folded(&row.key)),
            ),
            None => (None, None),
        };
        let expanded = if self.held_open(row) {
            Some(true)
        } else {
            folded
        };
        RowAccessInputs {
            stamp: row.stamp,
            index: row.index,
            count,
            bounds: self.row_reach(row.index),
            placed: row.widget.get_rect(),
            focused: self.is_focused && self.focused_key.as_ref() == Some(&row.key),
            selected: self.selection.is_selected(&row.key),
            menu: menu.unwrap_or_else(|| self.menus.row_offers(&*self.model, &row.key)),
            disabled: !enabled,
            level,
            expanded,
            semantic: self.semantic_key.as_ref().map(|encode| encode(&row.key)),
            state: RowStateStamp::from(&row.state),
            renaming: self
                .rename
                .as_ref()
                .filter(|field| field.key == row.key)
                .map(|field| field.stamp()),
        }
    }

    pub(super) fn access_root(&self, enabled: bool) -> AccessNode {
        let role = if self.tree.is_some() {
            Role::Tree
        } else {
            Role::List
        };
        AccessNode::new(role)
            .with_optional_name(
                self.accessible_name
                    .as_deref()
                    .map(tilo_ui_base::i18n::I18nManager::lookup_plain),
            )
            .with_state(
                AccessState::new()
                    .focusable(true)
                    .focused(self.is_focused)
                    .disabled(!enabled),
            )
    }

    /// The ordinal of `self.mounted[child_index]` in [`Self::accessibility_children`]: read in
    /// O(1) from the table recorded during the last accessibility walk, or computed with the same
    /// rule if queried before any walk.
    pub(super) fn mounted_access_ordinal(&self, child_index: usize) -> Option<usize> {
        let row = self.mounted.get(child_index)?;
        if self.tree_hidden.contains(&row.key) {
            return None;
        }
        let kept = self.access_rows.borrow();
        if kept.walk != 0 {
            return kept.mounted_ordinals.get(&row.key).copied();
        }
        drop(kept);
        let named = self.viewport.range_around(
            NAMED_PAST_VIEW as f64 * self.viewport.estimated_height(),
            NAMED_PAST_VIEW as f64 * self.viewport.estimated_height(),
        );
        let mut ordinal = self.headings_before(child_index);
        let mut mounted = self.mounted.iter().peekable();
        for index in 0..row.index {
            while mounted.peek().is_some_and(|m| m.index < index) {
                mounted.next();
            }
            let hidden = self
                .model
                .key_at(index)
                .is_some_and(|key| self.tree_hidden.contains(&key));
            if hidden {
                continue;
            }
            if mounted.next_if(|m| m.index == index).is_some()
                || (named.contains(&index)
                    && self
                        .model
                        .label(index)
                        .is_some_and(|label| !label.trim().is_empty()))
            {
                ordinal = ordinal.saturating_add(1);
            }
        }
        Some(ordinal)
    }

    pub(super) fn headings_before(&self, child_index: usize) -> usize {
        let Some(row) = self.mounted.get(child_index) else {
            return 0;
        };
        self.tree_bands()
            .iter()
            .filter(|band| band.index <= row.index)
            .count()
    }

    fn tree_bands(&self) -> Vec<&Band> {
        let mut bands: Vec<&Band> = self.groups.bands.iter().collect();
        bands.sort_by_key(|band| band.index);
        bands
    }

    /// The pill as a reader, an agent or a keyboard meets it: one button saying the words it
    /// shows, where it is drawn, so the way back a list offers over its rows is reached
    /// by something that is not a pointer.
    fn pill_node(&self, enabled: bool) -> Option<AccessNode> {
        let (jump, _) = self.pill_rect_for(self.rect)?;
        let rect = self.pill_target()?;
        Some(
            AccessNode::new(Role::Button)
                .with_name(jump.label())
                .with_interface_name(true)
                .with_action_target(PILL_TARGET)
                .with_bounds(rect)
                .with_state(
                    AccessState::new()
                        .focusable(true)
                        .focused(self.jump_focused)
                        .disabled(!enabled),
                ),
        )
    }

    fn heading_node(&self, band: &Band, enabled: bool) -> AccessNode {
        let focused = self
            .focused_group
            .as_ref()
            .is_some_and(|(heading, _)| *heading == band.heading);
        let mut node = AccessNode::new(Role::Button)
            .with_name(super::groups::heading_words(
                &band.heading,
                band.date.as_deref(),
            ))
            .with_action_target(format!("{HEADING_TARGET}{}", band.heading));
        if let Some(count) = self.shown_heading_count(band) {
            node = node.with_value(count.to_string());
        }
        node.with_bounds(self.band_rect(band.top)).with_state(
            AccessState::new()
                .focusable(true)
                .focused(self.is_focused && focused)
                .disabled(!enabled)
                .expanded(!band.closed),
        )
    }
}

fn holds_controls(widget: &dyn Widget) -> bool {
    let mut holds = false;
    widget.for_each_child(&mut |child| {
        holds = holds || child.is_focusable() || holds_controls(child);
    });
    holds
}

#[cfg(test)]
mod tests {
    use super::super::open::first_page_title;
    use crate::widget::arrange::Row;
    use tilo_ui_base::tokens::TextRole;
    use tilo_ui_base::widget::Element;
    use tilo_ui_controls::widget::Text;

    #[test]
    fn a_documents_title_is_the_title_it_states() {
        let document: Element = Box::new(Row::row().push(Box::new(Text::new("Title"))).push(
            Box::new(Text::new("ring the plumber").with_role(TextRole::Title)),
        ));
        assert_eq!(
            first_page_title(document.as_ref()).as_deref(),
            Some("ring the plumber")
        );
        let untitled: Element = Box::new(Text::new("Title"));
        assert_eq!(first_page_title(untitled.as_ref()), None);
    }

    /// A row made of a list row and a line under it is named by the row and reads the line too.
    #[test]
    fn a_row_of_several_views_reads_each_of_them() {
        let view = crate::widget::arrange::Stack::stack()
            .push(Box::new(crate::widget::ListRow::new("ada", "Ada")))
            .push(Box::new(tilo_ui_controls::widget::Text::new(
                "Keeps their place private",
            )));
        assert_eq!(
            tilo_ui_base::a11y::stated_node(&view).and_then(|node| node.name),
            Some("Ada".to_owned()),
            "named by its row"
        );
        let beside: Vec<Option<String>> = tilo_ui_base::a11y::beside_stated(&view)
            .into_iter()
            .map(|node| node.name)
            .collect();
        assert_eq!(beside, [Some("Keeps their place private".to_owned())]);
        let row = crate::widget::ListRow::new("ada", "Ada");
        assert!(
            tilo_ui_base::a11y::beside_stated(&row).is_empty(),
            "a row alone is read whole by its own node"
        );
        let row = crate::widget::ListRow::new("ada", "Ada").below(Box::new(
            tilo_ui_controls::widget::Text::new("Keeps their place private"),
        ));
        let held: Vec<Option<String>> = tilo_ui_base::a11y::beside_stated(&row)
            .into_iter()
            .map(|node| node.name)
            .collect();
        assert_eq!(
            held,
            [Some("Keeps their place private".to_owned())],
            "a row reads the part under its text"
        );
    }

    /// When a scrolled list unmounts earlier rows that export no unmounted node (such as unnamed
    /// chat/assistant message rows, or rows beyond `NAMED_PAST_VIEW` in a 100k-row list), every
    /// mounted row's `accessibility_child_path` and `accessibility_child_node` still point to its
    /// actual ordinal in `accessibility().children`, never shifted by unmounted rows or out of
    /// bounds.
    #[test]
    fn scrolled_mounted_rows_attach_controls_at_their_actual_accessibility_ordinal() {
        use super::super::test_support::lay_out;
        use super::super::{VecListModel, VirtualList};
        use tilo_ui_base::widget::Widget;
        use tilo_ui_controls::widget::Button;

        let keys: Vec<u64> = (0..40).collect();
        let model = VecListModel::new(keys, |key| *key).expect("unique keys");
        let mut list = VirtualList::new(model, 40.0, |_, _, key| {
            let author = format!("Author {key}");
            let btn_id = format!("open-{key}");
            let btn_label = format!("Open {key}");
            Box::new(
                Row::row()
                    .push(Box::new(Text::new(&author)))
                    .push(Box::new(Button::new(&btn_id, &btn_label))),
            )
        })
        .with_viewport_height(160.0)
        .with_semantic_key(|key| format!("row-{key}"));

        list.set_scroll_offset(1440.0);
        let _ = lay_out(&mut list, 400.0);

        let semantics = Widget::accessibility(&list).expect("list semantics");
        let mounted_count = Widget::children(&list).len();
        assert!(
            mounted_count > 0 && mounted_count < 40,
            "scrolled list mounts only rows near the bottom, got {mounted_count}"
        );
        assert_eq!(
            semantics.children.len(),
            mounted_count,
            "unnamed unmounted rows are omitted from accessibility children"
        );
        for child_index in 0..mounted_count {
            let path = Widget::accessibility_child_path(&list, child_index)
                .expect("row with button hands controls");
            let node_path = Widget::accessibility_child_node(&list, child_index)
                .expect("mounted row has an accessibility node");
            assert_eq!(path, node_path);
            let [ordinal] = path.as_slice() else {
                panic!("expected single ordinal path, got {path:?}");
            };
            assert!(
                *ordinal < semantics.children.len(),
                "child {child_index} ordinal {ordinal} must be in bounds of {} children",
                semantics.children.len()
            );
            assert_eq!(
                *ordinal, child_index,
                "child {child_index} must attach to its own synthetic node, not shift by unmounted rows"
            );
        }
    }
}

/// What an activation key does on the list, as [`VirtualRows::key_activation`] decides it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum KeyActivation {
    /// The jump pill has the keyboard: the key takes the person back, and runs no row.
    Pill,
    /// A heading has the keyboard: the key folds or unfolds its group. A heading whose rows
    /// moved away folds nothing, and the key does nothing either way.
    Heading,
    /// The row at this index is activated.
    Row(usize),
    /// Nothing happens to a row: no key that activates, no row the keyboard is on, Space on a
    /// list whose rows open where they stand (it pages), or a row still arriving (it waits).
    Nothing,
}

impl VirtualRows {
    /// What `key` does on the list: the one answer its key handler acts on and the person's
    /// press of a row is credited by, so the two never part.
    pub(super) fn key_activation(
        &self,
        key: tilo_ui_base::widget::controls::ActivationKey,
    ) -> KeyActivation {
        if !key.activates() {
            return KeyActivation::Nothing;
        }
        if self.jump_focused {
            return KeyActivation::Pill;
        }
        if self.focused_group.is_some() {
            return KeyActivation::Heading;
        }
        let Some(index) = self
            .focused_key
            .as_ref()
            .and_then(|focused| self.model.index_of(focused))
        else {
            return KeyActivation::Nothing;
        };
        // Space keeps its page-down of a list whose rows open where they stand. A row that
        // opens elsewhere takes Space as its activation, as it takes Enter: the keyboard reaches
        // what the row does without a second gesture.
        if key == tilo_ui_base::widget::controls::ActivationKey::Space && self.opens_here(index) {
            return KeyActivation::Nothing;
        }
        if !matches!(
            self.model.row_state(index),
            tilo_ui_base::arriving::Arrival::Ready(())
        ) {
            return KeyActivation::Nothing;
        }
        KeyActivation::Row(index)
    }

    /// The row `key` activates ([`Self::key_activation`]): its own mounted view where that says
    /// what activating it does, or the list's own answer (`Err` with the row's index).
    fn activated_row(
        &self,
        key: tilo_ui_base::widget::controls::ActivationKey,
    ) -> Option<Result<&MountedRow<ListKey>, usize>> {
        let KeyActivation::Row(index) = self.key_activation(key) else {
            return None;
        };
        let focused = self.focused_key.as_ref()?;
        Some(
            self.mounted
                .iter()
                .find(|row| {
                    row.key == *focused
                        && row
                            .widget
                            .accessibility()
                            .is_some_and(|node| node.action_target.is_some())
                })
                .ok_or(index),
        )
    }
}

impl tilo_ui_base::widget::controls::ActionControls for VirtualRows {
    /// The rows answer for themselves where they are drawn: the list binds nothing of its own.
    fn held_action_bindings(&self) -> Vec<tilo_ui_base::widget::ControlBindingMetadata> {
        tilo_ui_base::widget::controls::ActionControls::control_action_bindings(self)
    }

    /// Enter on the list runs what the row the keyboard is on runs when it is activated, where
    /// its own view says; never the actions of the rows around it.
    fn focused_action_addresses(
        &self,
        key: tilo_ui_base::widget::controls::ActivationKey,
    ) -> Option<Vec<tilo_actions::ActionAddress>> {
        Some(match self.activated_row(key) {
            Some(Ok(row)) => tilo_ui_base::widget::controls::focused_action_addresses(
                row.widget.as_ref(),
                tilo_ui_base::widget::controls::ActivationKey::Enter,
            ),
            Some(Err(_)) | None => Vec::new(),
        })
    }

    /// Where the row says nothing of its own, the list answers: it opens a row that opens where
    /// it stands, else reports the activation where something listens, else chooses the row.
    fn fires_event_on_activation(
        &self,
        event: &str,
        key: tilo_ui_base::widget::controls::ActivationKey,
    ) -> bool {
        let Some(Err(index)) = self.activated_row(key) else {
            return false;
        };
        if self.opens_here(index) {
            event == super::component::OPENED_EVENT
        } else if self.on_activate.is_some() {
            event == super::component::ACTIVATE_EVENT
        } else {
            // Choosing reports through whichever of these the component declares, each bound to
            // the one choice: a component that declares two of them reaches both.
            super::component::CHOOSING_EVENTS.contains(&event)
        }
    }
}
