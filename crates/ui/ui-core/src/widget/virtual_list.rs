//! A sparse, variable-height list: only the rows near the viewport own widgets, and
//! those survive a reorder while their key stays visible.

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::hash::Hash;
use std::ops::Range;
use tilo_process_services::time::Instant;
use tilo_ui_base::{widget::AppModel, widget::ModelPath};

use taffy::style_helpers::percent;
use taffy::{Dimension, NodeId, Size, Style, TaffyTree};
use vello::kurbo::{Point, Rect};
use winit::event::{ElementState, MouseButton, WindowEvent};
use winit::keyboard::{Key, NamedKey};

use std::cell::Cell;
use std::rc::Rc;

use tilo_ui_base::arriving::Arrival;
use tilo_ui_base::collection_transition::ListModelChange;

use crate::widget::ArrivingRows;
use crate::widget::rows::RowStep;
use tilo_ui_base::scroll::scrollbar::{PressOutcome, Scrollbar};
use tilo_ui_base::selection::KeySelection;
use tilo_ui_base::theme::Theme;
use tilo_ui_base::widget::ScrollMetrics;
use tilo_ui_base::{
    reorder::DropCandidate, reorder::DropPlacement, reorder::DropTarget,
    reorder::ReorderController, reorder::ReorderDrop,
};
use tilo_ui_base::{
    virtual_viewport::DragScroller, virtual_viewport::ScrollAlignment,
    virtual_viewport::SparseAnchor, virtual_viewport::SparseVirtualViewport,
    virtual_viewport::WheelStep,
};
use tilo_ui_base::{widget::Element, widget::TaffyTreeExt, widget::Widget};

#[path = "virtual_list_groups.rs"]
mod groups;
#[path = "virtual_list_typed.rs"]
mod typed;
pub use typed::{AnyModel, ListKey, VirtualList};

#[path = "virtual_list_vec_model.rs"]
mod vec_model;
use groups::Groups;
pub use vec_model::VecListModel;
#[path = "virtual_list_grid.rs"]
mod grid;
#[path = "virtual_list_remount.rs"]
mod remount;
pub use grid::GridColumns;

#[path = "virtual_list_choice.rs"]
mod choice;
#[path = "virtual_list_reconcile.rs"]
mod reconcile;
#[path = "virtual_list_shown.rs"]
mod shown;
use shown::ListShown;
#[path = "virtual_list_tree.rs"]
mod tree;
pub use tree::{TREE_INDENT, TreeMarks, TreeMove, TreeRow};
#[path = "virtual_list_menu.rs"]
mod menu;
use menu::RowMenus;
#[path = "virtual_list_edit.rs"]
mod edit;
pub use edit::RowRenameField;
#[path = "virtual_list_jump.rs"]
mod jump;
#[path = "virtual_list_reorder.rs"]
mod reordering;
use edit::{RenameCallback, RenameField};
#[path = "virtual_list_lift.rs"]
pub(super) mod lift;
#[path = "virtual_list_press.rs"]
mod press;
#[path = "virtual_list_row_group.rs"]
mod row_group;
pub use row_group::RowGroup;

const DEFAULT_VIEWPORT_HEIGHT: f64 = 320.0;
/// The tallest a list that fills its parent says its rows come to where the parent has no height
/// to give ([`VirtualList::natural_style`]), in logical pixels: a tall screen's height. Past it the
/// list scrolls in whatever room it is given, and a list never says a height that would have every
/// one of thousands of rows mounted.
const NATURAL_MOST: f64 = tilo_ui_base::tokens::Layout::BASE.natural_most as f64;
const END_SLACK: f64 = 0.5;
/// How much of the last screen counts as the end of a list, in viewport heights: the person is
/// read to its end while a page that would follow it is still worth asking for.
const END_REACH_SCREENS: f64 = 1.0;
/// How far from the end the person reads away before the list says the end again, in viewport
/// heights: more than the reach that told it, so a step around the boundary tells once.
const END_REARM_SCREENS: f64 = 2.0;

/// What a list as tall as its rows shows of them, in its own coordinates.
#[derive(Clone, Copy, Debug, PartialEq)]
enum FitShown {
    /// Not laid out yet, or laid out where no view clips it (a widget outside an app host):
    /// the rows of a tall screen from its top.
    Unplaced,
    /// The band of it the view around it shows: a scroll view, or the host's window.
    Band(f64, f64),
}

/// The least height the list measures a row at, and lays it out at
/// ([`VirtualRows::place_rows`]): a row that draws nothing yet still has a place in the column.
pub(super) const ROW_FLOOR: f64 = 1.0;

/// How far over a floor a row measured on its device pixels may stand and still be one the floor
/// held up rather than one as tall as what it holds.
pub(super) const FLOORED_EPSILON: f64 = 1.0;

fn px(value: f64) -> f32 {
    #[allow(
        clippy::cast_possible_truncation,
        reason = "screen-space logical pixels are bounded far below f32::MAX"
    )]
    let value = value as f32;
    value
}

/// A collection a [`VirtualList`] reads rows from. Keys are unique and stay stable
/// while they name the same item.
pub trait ListModel {
    type Key: Clone + Eq + Hash + 'static;

    fn len(&self) -> usize;
    fn key_at(&self, index: usize) -> Option<Self::Key>;
    fn index_of(&self, key: &Self::Key) -> Option<usize>;

    fn is_empty(&self) -> bool {
        self.len() == 0
    }

    fn row_state(&self, _index: usize) -> Arrival<(), &str> {
        Arrival::Ready(())
    }

    fn can_retry(&self, _index: usize) -> bool {
        false
    }

    fn retry(&mut self, _index: usize) {}

    fn request_range(&mut self, _range: Range<usize>, _open: Option<&Self::Key>) {}

    fn poll_changed(&mut self) -> bool {
        false
    }

    fn poll_changes(&mut self) -> Vec<ListModelChange<Self::Key>> {
        Vec::new()
    }

    fn needs_poll(&self) -> bool {
        false
    }

    fn label(&self, _index: usize) -> Option<String> {
        None
    }

    fn key_presenting(&self, _id: &str) -> Option<Self::Key> {
        None
    }

    fn item_presented(&self, _key: &Self::Key) -> Option<String> {
        None
    }

    fn group_at(&self, _index: usize) -> Option<RowGroup> {
        None
    }

    fn done(&self, _index: usize) -> bool {
        false
    }

    fn tree_at(&self, _index: usize) -> Option<TreeRow<Self::Key>> {
        None
    }

    fn accepts_children(&self, _index: usize) -> bool {
        false
    }

    fn renames(&self, _index: usize) -> bool {
        true
    }

    fn has_subtasks(&self, _index: usize) -> bool {
        false
    }

    fn discloses(&self) -> bool {
        false
    }

    fn opens_in_place(&self, _index: usize) -> bool {
        false
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DuplicateListKey;

impl fmt::Display for DuplicateListKey {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("list model keys must be unique")
    }
}

impl std::error::Error for DuplicateListKey {}

/// What a list tells of the rows on screen: the first and the last, by key.
type InViewCallback = Box<dyn FnMut(Option<(ListKey, ListKey)>)>;

/// What a list last told of the rows on screen.
#[derive(Clone, PartialEq)]
enum InViewTold {
    /// Nothing yet: the first frame tells what it shows.
    Untold,
    /// The first and last row on screen, by key; `None` when none was.
    Told(Option<(ListKey, ListKey)>),
}
type RowBuilder = Box<dyn FnMut(&dyn AnyModel, usize, &ListKey, RowBuild) -> Element>;
type KeyCallback<K> = Box<dyn FnMut(K)>;
type ShortcutCallback<K> = Box<dyn FnMut(&K, &tilo_ui_base::platform::Shortcut) -> bool>;
type FoldCallback<K> = Box<dyn FnMut(&K, bool)>;
type SemanticKey<K> = Box<dyn Fn(&K) -> String>;
type RowPresence =
    Box<dyn Fn(&dyn AnyModel, usize, &ListKey) -> Option<tilo_ui_base::presence::PresenceKey>>;
type SelectCallback<K> = Box<dyn FnMut(K, bool)>;
type SelectedCallback<K> = Box<dyn FnMut(&[K])>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Choosing {
    ByHand,
    Following,
}
type ReorderValidator = Box<dyn FnMut(&dyn AnyModel, &ListKey, &DropTarget<ListKey>) -> bool>;
type ReorderCommit = Box<dyn FnMut(&mut dyn AnyModel, ReorderDrop<ListKey>) -> bool>;
use super::row_selection::selection_sink;
pub use super::row_selection::{
    PaintedRowChevrons, PaintedRowLifts, RowBuild, RowChevron, RowContentBox, RowLift,
    RowSelection, RowSelectionSink, row_content_box,
};

struct MountedRow<K> {
    key: K,
    index: usize,
    stamp: u64,
    state: MountedRowState,
    selection: RowSelection,
    widget: Element,
    node: Option<NodeId>,
    replacing: Option<LaidOutRow>,
}

struct LaidOutRow {
    widget: Element,
    node: NodeId,
}

impl<K> MountedRow<K> {
    fn laid_out(self) -> Option<LaidOutRow> {
        match self.node {
            Some(node) => Some(LaidOutRow {
                widget: self.widget,
                node,
            }),
            None => self.replacing,
        }
    }

    fn laid_out_node(&self) -> Option<NodeId> {
        self.node
            .or_else(|| self.replacing.as_ref().map(|row| row.node))
    }

    fn laid_out_widget(&self) -> &dyn Widget {
        match (&self.node, &self.replacing) {
            (None, Some(row)) => row.widget.as_ref(),
            _ => self.widget.as_ref(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum MountedRowState {
    Ready,
    Pending,
    Failed(String, bool),
}

pub trait ListEdges {
    fn theme(&mut self, theme: &Theme);

    fn edges(&mut self, width: f64) -> (f64, f64);
}

pub trait RowActionRects {
    fn row_action_rects(&self) -> Vec<Rect>;
}

/// Where a list stands its rows, and who keeps the edge they start on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum RowStance {
    /// A list inside a page: the page keeps the edge, so the rows' words start on the list's own
    /// edge, where the words over and under it start, and a row's lift hangs a bleed past it,
    /// into the page's margin.
    Bleed,
    /// Rows edge to edge, lifted inside their box.
    Flush,
    /// A column's whole body: the list keeps the column's gutter itself, at its sides and over
    /// its first row.
    Column,
}

#[allow(
    clippy::struct_excessive_bools,
    reason = "focus, drag threshold, fetch, structural, and layout invalidation are independent widget states"
)]
#[tilo_ui_base::component::not_a_component(
    part,
    "the rows of a `VirtualList`, which reads them as its model's"
)]
pub struct VirtualRows {
    test_id: Option<String>,
    model: Box<dyn AnyModel>,
    row_builder: RowBuilder,
    selection_aware: bool,
    row_presence: Option<RowPresence>,
    tooltips_suppressed: bool,
    delegate_selection: bool,
    /// Each row draws its own focus ring, around the selection it draws itself: the list draws
    /// none of its own around the row's whole box, which would be a second outline beside it.
    rows_paint_focus: bool,
    viewport: SparseVirtualViewport<ListKey>,
    mounted: Vec<MountedRow<ListKey>>,
    /// Rows let go of whose nodes the retained layout still holds: they keep its walk's
    /// place, and their widgets alive, until a remount unmounts them.
    letting_go: Vec<(usize, LaidOutRow)>,
    selection: KeySelection<ListKey>,
    multi_select: bool,
    /// The person chose rows by choosing a mode: a plain click takes a row into the choice or
    /// out of it, and none is opened until the mode is left. `x` turns it on and off in a
    /// multi-selecting list.
    selecting: bool,
    /// `j` steps a row down and `k` up, as a mail list's keys, in place of the type-ahead those
    /// letters would start.
    j_k_steps: bool,
    reading: bool,
    follow_focus: bool,
    focused_key: Option<ListKey>,
    /// The row the keyboard went to (End, a page down) that has not arrived from the host: the
    /// list scrolled there, which asks for it, and the keyboard lands on it as it arrives. Whether
    /// the move extends the selection goes with it.
    focus_arriving: Option<(usize, bool)>,
    /// The group's heading holding the keyboard, with the index of the first row under it.
    focused_group: Option<(String, usize)>,
    typing: tilo_ui_base::type_ahead::TypeAhead,
    on_select: Option<SelectCallback<ListKey>>,
    on_selected: Option<SelectedCallback<ListKey>>,
    reported_many: bool,
    /// Whether the person chose a row by hand since the shell last asked: what a narrow window
    /// reads to bring what it opened in front of the list, as a sidebar's destinations do.
    navigated: bool,
    view: Option<KeyCallback<ListKey>>,
    on_activate: Option<KeyCallback<ListKey>>,
    open_on_press: bool,
    on_fold: Option<FoldCallback<ListKey>>,
    on_opened: Option<KeyCallback<ListKey>>,
    /// The row a view asked the list to show, once it has moved to it: the view takes back the
    /// ask on it, so the same row can be asked for again after a person scrolled away.
    on_revealed: Option<KeyCallback<ListKey>>,
    on_closed: Option<Box<dyn FnMut()>>,
    /// The person read the list to its end: told once each time they arrive there, and not
    /// again until they read away and come back, so a list that shows one page of a longer
    /// thing asks for the next page once per arrival.
    on_end_reached: Option<Box<dyn FnMut()>>,
    /// The end was told and the person has not read away from it since.
    end_told: bool,
    /// Told the first and last row on screen, by key, when a frame shows other rows than the
    /// last one told of; `None` when the list shows none.
    on_in_view: Option<InViewCallback>,
    /// The rows last told as on screen: a frame that shows the same ones tells nothing.
    in_view_told: InViewTold,
    open: Option<ListKey>,
    rereading_open: Option<ListKey>,
    held_open: Option<String>,
    /// The items a host chose for its person, held while the rows cannot answer for every one
    /// of them: a row that arrives selects its item then, as a row the host holds open opens.
    held_chosen: Option<Vec<String>>,
    growth: Vec<(ListKey, tilo_ui_base::motion::MotionValue<f64>)>,
    growing: HashSet<ListKey>,
    menus: RowMenus,
    clicks: super::rows::Clicks<ListKey>,
    semantic_key: Option<SemanticKey<ListKey>>,
    accessible_name: Option<String>,
    rect: Rect,
    last_cursor: Option<Point>,
    is_focused: bool,
    drag_scroll: DragScroller,
    pressed_row: Option<(usize, ListKey)>,
    /// The row press this list took, carried to an equivalent list built in its place before the
    /// release ([`crate::pointer_replay`]).
    held_row: tilo_ui_controls::pointer_replay::HeldPress,
    reorder: ReorderController<ListKey>,
    reorder_validator: Option<ReorderValidator>,
    reorder_commit: Option<ReorderCommit>,
    scroll: super::rows::RowScroll,
    indent_guides: bool,
    motion: tilo_ui_base::tokens::EffectiveMotion,
    feel: tilo_ui_base::motion::Feel,
    reduce_motion: bool,
    vbar: Scrollbar,
    bar_reveal: tilo_ui_base::scroll::scrollbar::ThumbReveal,
    bar_dirty: bool,
    overlay_bar: Option<crate::widget::OverlayScrollbar>,
    gutter: f64,
    corners: tilo_ui_base::scroll::scrollbar::SurfaceCorners,
    bleed: f64,
    /// The column's content gutter at a wide and at a narrow column
    /// ([`tilo_ui_base::chrome::column_gutter`]): a list takes the narrow one when it stands at
    /// [`Metrics::list_min_width`] or under, where the words need the pixels.
    wide_gutter: f64,
    narrow_gutter: f64,
    /// Where the narrow gutter starts: a column this wide or narrower takes it.
    narrow_at: f64,
    /// Whether the list stands at the narrow gutter now.
    narrow_column: bool,
    /// The room the first group's band keeps over the list's own top, as a page keeps it over
    /// its first block: the heading starts a page's content gutter below the edge, and the row
    /// it heads follows it.
    band_lead: f64,
    lead: f64,
    chevron_column: f64,
    disclosure: f64,
    lift: f64,
    painted_lifts: Vec<crate::widget::RowLift>,
    painted_chevrons: Vec<crate::widget::virtual_list::RowChevron>,
    in_place: bool,
    row_line: f64,
    stance: RowStance,
    edges: Option<Box<dyn ListEdges>>,
    content_gutter: f64,
    rows_beside_bar: bool,
    // Requested outer height stays stable when navigation takes a row.
    fixed_height: f64,
    fill_height: bool,
    /// Where the rows a list as tall as them comes to end: an empty node after the mounted rows,
    /// which stand in its layout's flow, that carries the list on from the last of them to the end
    /// of the rows it does not mount (up to [`NATURAL_MOST`] for one that fills its parent's
    /// height). A row that turns out taller or shorter than it was thought moves it with it, so
    /// the list's own height follows its rows in the solve that lays them out. Under a parent
    /// with a height the list takes that height and the node is only inside it.
    natural: Option<NodeId>,
    /// Where the last mounted row was expected to end, in the list's layout, when the rows were
    /// placed ([`Self::place_rows`]): the end node stands on from there.
    laid_bottom: f64,
    /// The columns a list whose rows stand in a grid holds ([`Self::in_grid`]).
    grid: Option<grid::ListGrid>,
    fit_rows: bool,
    /// The most room a list as tall as its rows takes, in logical pixels
    /// ([`Self::most_height`]): past it the list scrolls what it does not show, so a place that
    /// hugs what it holds (a panel, a picker) never grows with every row it lists.
    most: Option<f64>,
    /// What of a list as tall as its rows ([`Self::fitting_rows`]) the scroll view around it
    /// shows, as its last layout found.
    fit_shown: FitShown,
    follow_end: bool,
    writing: Option<(ListKey, f64, f64)>,
    at_end: bool,
    /// The reader asked for the live end. Its offset can still change
    /// as the jump row goes away or the next lines arrive.
    returning: bool,
    last_tick: Option<Instant>,
    last_anchor: Option<SparseAnchor<ListKey>>,
    requested_range: Option<Range<usize>>,
    requested_open: Option<ListKey>,
    request_dirty: bool,
    /// The list asked its model for no rows while its layout had not placed it
    /// ([`VirtualRows::reconcile_mounted`]): it asks once it is placed.
    request_deferred: bool,
    structure_dirty: bool,
    box_dirty: bool,
    layout_dirty: bool,
    scroll_dirty: bool,
    interaction: tilo_ui_base::interaction::InteractionEnvironment,
    /// The scroll offset the rows' layout was built at: a scroll that brings no row near
    /// moves them without a rebuild.
    layout_offset: f64,
    mounted_range: Range<usize>,
    remount: bool,
    invalidated: HashSet<ListKey>,
    row_builds: u64,
    access_rows: std::cell::RefCell<a11y::KeptAccessRows<ListKey>>,
    layout_node: Option<NodeId>,
    shown: tilo_ui_base::scroll_copy::ShownFrames<ListShown>,
    row_motion: tilo_ui_base::collection_transition::RowMotions<ListKey>,
    arrivals: ArrivingRows<ListKey>,
    retry_asked: Rc<Cell<Option<usize>>>,
    placed: Option<Range<usize>>,
    near_placed: Range<usize>,
    unread: Option<String>,
    jump_hovered: bool,
    jump_pressed: bool,
    /// Whether the pill is the control the keyboard or a reader is on, rather than a row: the way
    /// back is pressed with Return or Space, as it is with a pointer.
    jump_focused: bool,
    pill_height: f64,
    /// The pill's width for each way back ([`crate::widget::jump::Jump::slot`]): the words
    /// measured at the face they are drawn in, so a narrow list shows them whole.
    pill_widths: [f64; crate::widget::jump::JUMPS],
    names_item: std::cell::RefCell<Option<Box<dyn Fn(&str) -> Option<ListKey>>>>,
    groups: Groups,
    tail_title: Option<String>,
    view_title: Option<String>,
    view_count: Option<usize>,
    heads_nothing: std::cell::Cell<Option<bool>>,
    row_groups: HashMap<ListKey, Option<groups::Group>>,
    tree: Option<Rc<tree::Marks>>,
    tree_rows: HashMap<ListKey, TreeRow<ListKey>>,
    tree_hidden: HashSet<ListKey>,
    first_level_branch: Option<bool>,
    column_rows: HashSet<ListKey>,
    rename: Option<Box<RenameField<ListKey>>>,
    on_rename: Option<RenameCallback<ListKey>>,
    rename_on_double_click: bool,
    tab_indents: bool,
    on_delete: Option<KeyCallback<ListKey>>,
    /// The edit key was pressed on the focused row. What editing means is the host's: it opens
    /// what it edits, or renames the row where it stands ([`Self::on_rename`]).
    on_edit: Option<KeyCallback<ListKey>>,
    /// A key the focused row's own commands declare (`Ctrl+Enter`) was pressed while the list
    /// holds the keyboard: the host runs the command, on the row, whichever way it is drawn.
    on_row_shortcut: Option<ShortcutCallback<ListKey>>,
    /// The row a view asks the list to show, read at every sync: what a press in the view
    /// made of the rows.
    reveal_asked: Option<Box<dyn FnMut() -> Option<ListKey>>>,
    /// The row last asked for that the model does not hold yet: shown as soon as it does.
    reveal_pending: Option<ListKey>,
    /// The item a view asked the list to show, by the id its model presents it as: resolved to a
    /// row as the rows are there, so an ask made before they arrived is still shown.
    reveal_item: Option<String>,
    /// The next reveal scrolls the row into view without choosing it: what a view asks when it
    /// shows the list a row of its own (the first card under a letter), not a row a press made.
    reveal_without_choosing: bool,
}

impl VirtualRows {
    /// The menu the list owns and paints, for a test of what a row offers.
    #[cfg(any(test, feature = "test-support"))]
    pub fn menu_owned(&self) -> Option<&tilo_ui_controls::widget::ContextMenu> {
        self.menus.owned().map(|menu| &menu.menu)
    }

    /// The menu the list owns and paints, for a test that chooses one of its commands.
    #[cfg(any(test, feature = "test-support"))]
    pub fn menu_owned_mut(&mut self) -> Option<&mut tilo_ui_controls::widget::ContextMenu> {
        self.menus.owned_mut().map(|menu| &mut menu.menu)
    }

    /// Take what the model says changed since it was last asked, and follow it. Whether
    /// anything did.
    fn take_model_changes(&mut self) -> bool {
        let legacy_wakeup = self.model.poll_changed();
        if legacy_wakeup {
            self.notify_model_changed();
        }
        let model_changes = self.model.poll_changes();
        let received_changes = !model_changes.is_empty();
        if received_changes {
            self.notify_model_changes(&model_changes);
        }
        if legacy_wakeup || received_changes {
            self.open_held();
            self.chosen_held();
        }
        legacy_wakeup || received_changes
    }

    pub(super) fn build(
        model: Box<dyn AnyModel>,
        estimated_row_height: f32,
        row_builder: RowBuilder,
        selection_aware: bool,
    ) -> Self {
        let mut viewport = SparseVirtualViewport::new(f64::from(estimated_row_height));
        viewport.set_viewport(DEFAULT_VIEWPORT_HEIGHT);
        viewport.set_overscan(viewport.estimated_height() * 2.0);
        viewport.reconcile(model.len(), |key| model.index_of(key), None);
        let mut list = Self {
            test_id: None,
            model,
            row_builder,
            selection_aware,
            row_presence: None,
            tooltips_suppressed: false,
            delegate_selection: false,
            rows_paint_focus: false,
            viewport,
            mounted: Vec::new(),
            letting_go: Vec::new(),
            selection: KeySelection::new(),
            multi_select: false,
            selecting: false,
            j_k_steps: false,
            reading: false,
            follow_focus: false,
            focused_key: None,
            focus_arriving: None,
            focused_group: None,
            typing: tilo_ui_base::type_ahead::TypeAhead::default(),
            on_select: None,
            on_selected: None,
            reported_many: false,
            navigated: false,
            view: None,
            on_activate: None,
            open_on_press: false,
            on_fold: None,
            on_opened: None,
            on_revealed: None,
            on_closed: None,
            on_end_reached: None,
            end_told: false,
            on_in_view: None,
            in_view_told: InViewTold::Untold,
            open: None,
            rereading_open: None,
            held_open: None,
            held_chosen: None,
            growth: Vec::new(),
            growing: HashSet::new(),
            menus: RowMenus::None,
            row_builds: 0,
            access_rows: std::cell::RefCell::default(),
            indent_guides: false,
            clicks: super::rows::Clicks::default(),
            semantic_key: None,
            accessible_name: None,
            rect: Rect::ZERO,
            last_cursor: None,
            is_focused: false,
            drag_scroll: DragScroller::new(),
            pressed_row: None,
            held_row: tilo_ui_controls::pointer_replay::HeldPress::default(),
            reorder: ReorderController::new(),
            reorder_validator: None,
            reorder_commit: None,
            scroll: super::rows::RowScroll::default(),
            motion: tilo_ui_base::tokens::EffectiveMotion::default(),
            feel: tilo_ui_base::motion::Feel::Standard,
            reduce_motion: false,
            vbar: Scrollbar::vertical(),
            bar_reveal: Default::default(),
            bar_dirty: false,
            overlay_bar: None,
            gutter: f64::from(tilo_ui_base::tokens::Metrics::BASE.scrollbar_gutter),
            corners: tilo_ui_base::scroll::scrollbar::SurfaceCorners::default(),
            bleed: f64::from(tilo_ui_base::tokens::Spacing::BASE.s2),
            wide_gutter: f64::from(tilo_ui_base::tokens::Spacing::BASE.rhythm.group),
            narrow_gutter: f64::from(tilo_ui_base::tokens::Spacing::BASE.rhythm.group)
                - f64::from(tilo_ui_base::tokens::Spacing::BASE.s1) / 2.0,
            narrow_at: f64::from(tilo_ui_base::tokens::Metrics::BASE.list_min_width),
            narrow_column: false,
            band_lead: 0.0,
            lead: 0.0,
            chevron_column: 0.0,
            disclosure: f64::from(
                tilo_ui_base::tokens::Metrics::BASE.icon_sm
                    + tilo_ui_base::tokens::Spacing::BASE.rhythm.related,
            ),
            lift: f64::from(tilo_ui_base::tokens::Spacing::BASE.s2),
            painted_lifts: Vec::new(),
            painted_chevrons: Vec::new(),
            in_place: true,
            row_line: f64::from(tilo_ui_base::tokens::Metrics::BASE.row_single),
            stance: RowStance::Bleed,
            edges: None,
            content_gutter: 0.0,
            rows_beside_bar: false,
            fixed_height: DEFAULT_VIEWPORT_HEIGHT,
            fill_height: false,
            natural: None,
            laid_bottom: 0.0,
            grid: None,
            fit_rows: false,
            most: None,
            fit_shown: FitShown::Unplaced,
            follow_end: false,
            writing: None,
            at_end: false,
            returning: false,
            last_tick: None,
            last_anchor: None,
            requested_range: None,
            requested_open: None,
            request_dirty: true,
            request_deferred: false,
            structure_dirty: true,
            box_dirty: false,
            layout_dirty: true,
            interaction: tilo_ui_base::interaction::InteractionEnvironment::default(),
            layout_offset: 0.0,
            mounted_range: 0..0,
            remount: false,
            invalidated: HashSet::new(),
            scroll_dirty: false,
            layout_node: None,
            shown: tilo_ui_base::scroll_copy::ShownFrames::default(),
            row_motion: tilo_ui_base::collection_transition::RowMotions::default(),
            arrivals: ArrivingRows::new(),
            retry_asked: Rc::new(Cell::new(None)),
            placed: None,
            near_placed: 0..0,
            unread: None,
            jump_hovered: false,
            jump_pressed: false,
            jump_focused: false,
            reveal_asked: None,
            reveal_pending: None,
            reveal_item: None,
            reveal_without_choosing: false,
            pill_height: 0.0,
            pill_widths: [0.0; crate::widget::jump::JUMPS],
            names_item: std::cell::RefCell::new(None),
            groups: Groups::default(),
            tail_title: None,
            view_title: None,
            view_count: None,
            heads_nothing: std::cell::Cell::new(None),
            row_groups: HashMap::new(),
            tree: None,
            tree_rows: HashMap::new(),
            tree_hidden: HashSet::new(),
            first_level_branch: None,
            column_rows: HashSet::new(),
            rename: None,
            on_rename: None,
            rename_on_double_click: false,
            tab_indents: false,
            on_delete: None,
            on_edit: None,
            on_row_shortcut: None,
        };
        list.refresh_anchor();
        list
    }

    pub fn reveal(&mut self, key: &ListKey) -> bool {
        let shown = self.scroll_to_key(key);
        if shown {
            self.focus_row(key.clone());
        }
        shown
    }

    /// Scroll `key`'s row into view, leaving the keyboard where it is; whether the model
    /// holds the row.
    pub(super) fn scroll_to_key(&mut self, key: &ListKey) -> bool {
        let Some(index) = self.model.index_of(key) else {
            return false;
        };
        let now = tilo_ui_base::motion::frame_now();
        let width = self.rect.width();
        let before = self.viewport.offset();
        self.returning = false;
        let index = self.reveal_index(index);
        match self
            .scroll
            .reveal(&mut self.viewport, index, width, self.motion, now)
        {
            Some(target) => self.set_scroll_offset(target),
            None => self.follow_scroll_to(now),
        }
        // A row already in view moves nothing: the press that chose it is drawn, not laid out.
        if (self.viewport.offset() - before).abs() > f64::EPSILON || self.reveal_in_progress(now) {
            self.visible_window_changed();
        }
        true
    }

    /// Show the row `asked` names whenever it names one, without taking the keyboard:
    /// what a view asks when a press made an item the list should show (the row scrolls
    /// into view and stands chosen). A row the model does not hold yet is shown as soon
    /// as it does.
    #[must_use]
    pub fn following_reveal(
        mut self,
        asked: Box<dyn FnMut() -> Option<ListKey>>,
        initial: Option<ListKey>,
    ) -> Self {
        self.reveal_asked = Some(asked);
        self.reveal_pending = initial;
        self
    }

    /// Land the keyboard on the row it went to once that row has arrived; whether it did. A list
    /// that no longer reaches the row lets the move go.
    fn take_focus_arriving(&mut self) -> bool {
        let Some((index, extend)) = self.focus_arriving else {
            return false;
        };
        if index >= self.model.len() {
            self.focus_arriving = None;
            return false;
        }
        let Some(key) = self.model.key_at(index) else {
            return false;
        };
        self.focus_row(key.clone());
        self.select_focused(key, extend);
        true
    }

    /// Take the row the view asked to show, and show it; whether it did.
    fn take_reveal_asked(&mut self) -> bool {
        // What a view asked for by id, resolved against the rows as they are now: a row whose
        // page is still arriving is shown when it comes.
        if let Some(item) = self.reveal_item.clone() {
            match self.key_of_item(&item) {
                Some(key) => {
                    self.reveal_item = None;
                    self.reveal_pending = Some(key);
                }
                None if self.model.len() > 0 && self.model.key_at(0).is_none() => return false,
                None => self.reveal_item = None,
            }
        }
        if let Some(asked) = self.reveal_asked.as_mut()
            && let Some(key) = asked()
        {
            self.reveal_pending = Some(key);
        }
        let Some(key) = self.reveal_pending.clone() else {
            return false;
        };
        if self.model.index_of(&key).is_none() {
            return false;
        }
        self.reveal_pending = None;
        let choosing = !std::mem::take(&mut self.reveal_without_choosing);
        if choosing {
            self.choose_quietly(key.clone());
        }
        let moved = self.scroll_to_key(&key);
        if moved && let Some(told) = self.on_revealed.as_mut() {
            told(key);
        }
        moved
    }

    /// Whether the row of the item `item` names stands in the window now.
    #[must_use]
    pub fn row_is_visible(&self, item: &str) -> bool {
        let Some(key) = self.key_of_item(item) else {
            return false;
        };
        let Some(index) = self.model.index_of(&key) else {
            return false;
        };
        self.visible_range().contains(&index)
    }

    /// The row of the item `item` names: as its model presents it, or as the list's own naming
    /// does (a view's items, whose keys are their ids).
    pub(super) fn key_of_item(&self, item: &str) -> Option<ListKey> {
        self.model.key_presenting(item).or_else(|| {
            self.names_item
                .borrow()
                .as_ref()
                .and_then(|names| names(item))
        })
    }

    /// The rows of the items a host chose for its person, each selected: what a list shows while
    /// the view keeps one of them open beside it. An item the rows cannot answer for yet — the
    /// app is reading them, or its row has not arrived — is held and selects its row as it
    /// arrives, as a row a host holds open opens. `None` leaves the list's own choice.
    pub(super) fn set_chosen(&mut self, items: Option<&[String]>) {
        self.held_chosen = None;
        let Some(items) = items else {
            return;
        };
        if items.is_empty() {
            self.choose(KeySelection::new());
            return;
        }
        match self.chosen_rows(items) {
            Some(chosen) => self.choose(chosen),
            None => self.held_chosen = Some(items.to_vec()),
        }
    }

    /// Select the rows the host chose, once the rows answer for every item it named.
    fn chosen_held(&mut self) {
        let Some(items) = self.held_chosen.take() else {
            return;
        };
        match self.chosen_rows(&items) {
            Some(chosen) => self.choose(chosen),
            None => self.held_chosen = Some(items),
        }
    }

    /// The selection of the rows presenting `items`, when the rows present every one of them.
    fn chosen_rows(&self, items: &[String]) -> Option<KeySelection<ListKey>> {
        let mut chosen = KeySelection::new();
        for item in items {
            chosen.toggle(self.key_of_item(item)?);
        }
        Some(chosen)
    }

    /// Choose `chosen`, as a host's choice is taken: the rows it names stand selected, and a
    /// choice of several rows is reported with what a person's own is.
    fn choose(&mut self, chosen: KeySelection<ListKey>) {
        self.reported_many = chosen.is_select_all() || chosen.stored_keys().count() > 1;
        self.selection = chosen;
    }

    /// Show the row of the item `item` names, as its model presents it: it scrolls into view at
    /// the list's motion, without taking the keyboard or the selection. An item the model does
    /// not hold yet is shown as soon as it does, so a row that arrives with its page is still
    /// brought up.
    pub fn scroll_reveal(&mut self, item: impl Into<String>) {
        self.reveal_item = Some(item.into());
        self.reveal_without_choosing = true;
    }

    /// A value-backed row already resolved to its stable list key. Defer
    /// the scroll until layout just like a reveal by resource id.
    fn scroll_reveal_key(&mut self, key: ListKey) {
        self.reveal_item = None;
        self.reveal_pending = Some(key);
        self.reveal_without_choosing = true;
    }

    fn follow_scroll_to(&mut self, now: Instant) {
        if let Some(at) = self.scroll.follow(now) {
            self.apply_scroll_offset(at);
            if self.returning && self.scroll.to.target().is_none() {
                self.returning = false;
                self.set_scroll_offset(self.viewport.max_offset());
            }
        }
    }

    fn reveal_in_progress(&self, now: Instant) -> bool {
        self.scroll.to.target().is_some()
            || self.scroll.to.is_moving(now)
            || self.shown.drawing().is_some_and(|shown| shown.in_motion)
    }

    #[must_use]
    pub fn with_id(mut self, id: impl Into<String>) -> Self {
        self.test_id = Some(id.into());
        self
    }

    #[must_use]
    pub fn with_feel(mut self, feel: tilo_ui_base::motion::Feel) -> Self {
        self.feel = feel;
        self
    }

    pub fn set_feel(&mut self, feel: tilo_ui_base::motion::Feel) {
        if self.feel != feel {
            self.feel = feel;
            self.layout_dirty = true;
        }
    }

    #[must_use]
    pub fn with_viewport_height(mut self, height: f32) -> Self {
        self.set_viewport_height(height);
        self
    }

    pub fn set_viewport_height(&mut self, height: f32) {
        self.fixed_height = f64::from(height);
        self.viewport.set_viewport(self.fixed_height);
        self.keep_end();
        self.visible_window_changed();
    }

    #[must_use]
    pub fn overlay_scrollbar(mut self) -> Self {
        self.overlay_bar = Some(crate::widget::OverlayScrollbar::vertical());
        self
    }

    #[must_use]
    pub const fn flush(mut self) -> Self {
        self.stance = RowStance::Flush;
        self
    }

    #[must_use]
    pub const fn in_column(mut self) -> Self {
        self.stance = RowStance::Column;
        self
    }

    #[must_use]
    pub fn with_edges(mut self, edges: impl ListEdges + 'static) -> Self {
        self.edges = Some(Box::new(edges));
        self
    }

    /// The column's content gutter at the width the list stands at: the theme's, or the tightened
    /// one where the column is as narrow as [`Metrics::list_min_width`].
    fn column_gutter(&self) -> f64 {
        if self.narrow_column {
            self.narrow_gutter
        } else {
            self.wide_gutter
        }
    }

    fn update_edges(&mut self) -> bool {
        let width = (self.rect.width() - self.lead - self.trailing_inset()).max(0.0);
        // In a short column give four standard rows priority over the top
        // margin. Keep spacing independent of item count and measurements so
        // adding a row or wrapping its title never moves the rows above it.
        let top =
            if self.fill_height && self.stance == RowStance::Column && self.rect.height() > 0.0 {
                let row = self.row_line.max(self.viewport.minimum_height());
                (self.rect.height() - 4.0 * row).clamp(0.0, self.content_gutter)
            } else {
                self.content_gutter
            };
        let (lead, trail) = self
            .edges
            .as_mut()
            .map_or((top, 0.0), |edges| edges.edges(width));
        self.viewport.set_edges(lead, trail)
    }

    /// Everything the list draws: its box, and the bleed a row's lift hangs past either side of
    /// it where the page around the list keeps the edge ([`RowStance::Bleed`]).
    pub(super) fn drawn(&self) -> Rect {
        let hang = match self.stance {
            RowStance::Bleed => self.bleed,
            RowStance::Flush | RowStance::Column => 0.0,
        };
        self.rect.inflate(hang, 0.0)
    }

    /// Whether the rows stand clear of the scroll bar's gutter: while the content overflows,
    /// beside a bar in its own gutter, and beside an overlay bar that never fades (reduced
    /// motion), which would otherwise rest over the rows' trailing edge. A list that fills its
    /// place and is not held to a height keeps the gutter whether or not it overflows this frame:
    /// it is as tall as its rows where the place hugs it and scrolls where the place bounds it,
    /// and asking which makes the width, the rows' heights and the extent chase each other, so
    /// the frame never rests.
    pub(super) fn keeps_bar_gutter(&self) -> bool {
        if self.fill_height && self.most.is_none() {
            return self
                .overlay_bar
                .as_ref()
                .is_none_or(crate::widget::OverlayScrollbar::shown_at_rest);
        }
        self.scroll_metrics().overflows()
            && self
                .overlay_bar
                .as_ref()
                .is_none_or(crate::widget::OverlayScrollbar::shown_at_rest)
    }

    fn trailing_inset(&self) -> f64 {
        let bar = if self.rows_beside_bar {
            self.gutter
        } else {
            0.0
        };
        match self.stance {
            RowStance::Column => self.bleed.max(bar + self.lift),
            RowStance::Bleed | RowStance::Flush => bar,
        }
    }

    /// Where a list as tall as its rows says they end.
    fn natural_end(&self) -> f64 {
        if self.fit_rows {
            self.viewport.content_extent()
        } else {
            (self.viewport.content_extent() + self.content_gutter).clamp(0.0, NATURAL_MOST)
        }
    }

    /// The empty node after the rows ([`Self::natural`]): no size of its own, and standing where
    /// the rows end: all of them for a list as tall as its rows, and up to [`NATURAL_MOST`] for
    /// one that fills its parent. The list's own height is its parent's whenever the parent has
    /// one; where it has none (a place hugging what it holds is measured with no height to fill),
    /// the list is as tall as its rows come to, so the place hugs them.
    pub(super) fn natural_style(&self) -> taffy::Style {
        let rows = self.natural_end();
        if self.grid.is_some() {
            // A grid's rows stand in its cells: this node is the room below the mounted lines,
            // from where their kept heights end.
            return Self::spanning_style(rows - self.mounted_bottom());
        }
        taffy::Style {
            size: taffy::Size {
                width: taffy::Dimension::length(0.0),
                height: taffy::Dimension::length(0.0),
            },
            margin: taffy::Rect {
                top: taffy::LengthPercentageAuto::length(px(rows - self.laid_bottom)),
                ..taffy::Rect::zero()
            },
            flex_shrink: 0.0,
            ..taffy::Style::default()
        }
    }

    #[must_use]
    pub fn filling(mut self) -> Self {
        self.fill_height = true;
        self
    }

    #[must_use]
    pub fn fitting_rows(mut self) -> Self {
        self.fill_height = false;
        self.fit_rows = true;
        self
    }

    /// Be as tall as the rows come to, but no taller than `height` logical pixels: past it the
    /// list shows that much and scrolls the rest, so a place that hugs what it holds stays as
    /// short as the person wants it however many rows there are.
    #[must_use]
    pub fn most_height(mut self, height: f64) -> Self {
        self.most = Some(height.max(0.0));
        self
    }

    /// [`Self::most_height`] after construction.
    pub fn set_most_height(&mut self, height: Option<f64>) {
        let most = height.map(|height| height.max(0.0));
        if most.map(f64::to_bits) != self.most.map(f64::to_bits) {
            self.most = most;
            self.box_dirty = true;
            self.layout_dirty = true;
        }
    }

    #[must_use]
    pub fn multi_select(mut self, enabled: bool) -> Self {
        self.multi_select = enabled;
        self
    }

    pub fn set_multi_select(&mut self, enabled: bool) {
        self.multi_select = enabled;
    }

    #[must_use]
    pub fn j_k_steps(mut self, enabled: bool) -> Self {
        self.j_k_steps = enabled;
        self
    }

    pub fn set_j_k_steps(&mut self, enabled: bool) {
        self.j_k_steps = enabled;
    }

    /// Whether the list is in the choice mode `x` toggles.
    #[must_use]
    pub fn choosing(&self) -> bool {
        self.selecting
    }

    pub fn set_on_selected(&mut self, callback: impl FnMut(&[ListKey]) + 'static) {
        self.on_selected = Some(Box::new(callback));
    }

    /// Each row draws its own focus ring where it draws its selection: the list draws none.
    #[must_use]
    pub const fn rows_paint_focus(mut self) -> Self {
        self.rows_paint_focus = true;
        self
    }

    #[must_use]
    pub fn selection_follows_focus(mut self) -> Self {
        self.follow_focus = true;
        self
    }

    /// The rows are read, not chosen: a press or a tap gives a row the keyboard and
    /// chooses nothing, and a conversation's messages are read this way.
    #[must_use]
    pub const fn reading(mut self) -> Self {
        self.reading = true;
        self
    }

    pub fn set_selection(&mut self, mut selection: KeySelection<ListKey>) {
        selection.reconcile(|key| self.model.index_of(key).is_some());
        self.reported_many = selection.is_select_all() || selection.stored_keys().count() > 1;
        self.selection = selection;
    }

    pub fn selection_len(&self) -> usize {
        self.selection.len(self.model.len())
    }

    #[must_use]
    pub fn with_accessible_name(mut self, name: impl Into<String>) -> Self {
        self.accessible_name = Some(name.into());
        self
    }

    #[must_use]
    pub fn with_row_presence(
        mut self,
        presence: impl Fn(&dyn AnyModel, usize, &ListKey) -> Option<tilo_ui_base::presence::PresenceKey>
        + 'static,
    ) -> Self {
        self.row_presence = Some(Box::new(presence));
        self
    }

    pub fn set_on_select(&mut self, callback: impl FnMut(ListKey, bool) + 'static) {
        self.on_select = Some(Box::new(callback));
    }

    pub fn set_on_activate(&mut self, callback: impl FnMut(ListKey) + 'static) {
        self.on_activate = Some(Box::new(callback));
    }

    /// Receive the edit key on the focused row: the host decides what editing means, and the
    /// list removes or changes nothing itself.
    pub fn set_on_edit(&mut self, callback: impl FnMut(ListKey) + 'static) {
        self.on_edit = Some(Box::new(callback));
    }

    /// Receive `Delete` on the focused row: the host decides what deleting means.
    pub fn set_on_delete(&mut self, callback: impl FnMut(ListKey) + 'static) {
        self.on_delete = Some(Box::new(callback));
    }

    /// Run a command the focused row declares (`Ctrl+Enter`), answering whether one did: the
    /// row answers the key however it is drawn, a list row and any other view alike. The typed
    /// list hands it the key its model wrote ([`typed::VirtualList::set_on_row_shortcut`]).
    pub(super) fn set_on_row_shortcut(
        &mut self,
        callback: impl FnMut(&ListKey, &tilo_ui_base::platform::Shortcut) -> bool + 'static,
    ) {
        self.on_row_shortcut = Some(Box::new(callback));
    }

    pub fn set_on_opened(&mut self, callback: impl FnMut(ListKey) + 'static) {
        self.on_opened = Some(Box::new(callback));
    }

    /// Tell the view the row it asked to show has been brought up: it takes the ask back on it,
    /// so the same row can be asked for again after a person scrolled away.
    pub fn set_on_revealed(&mut self, callback: impl FnMut(ListKey) + 'static) {
        self.on_revealed = Some(Box::new(callback));
    }

    #[must_use]
    pub fn on_closed(mut self, callback: impl FnMut() + 'static) -> Self {
        self.set_on_closed(callback);
        self
    }

    pub fn set_on_closed(&mut self, callback: impl FnMut() + 'static) {
        self.on_closed = Some(Box::new(callback));
    }

    /// Tell the view the person read the list to its end: the last rows of a list that shows one
    /// page of a longer thing came into view, and the page after them is the view's to ask for.
    /// It is told once per arrival, not again while the person stays at the end.
    pub fn set_on_end_reached(&mut self, callback: Option<Box<dyn FnMut()>>) {
        self.on_end_reached = callback;
    }

    /// Tell the view which rows are on screen, by the keys of the first and the last: once a
    /// frame at most, and only when they are other rows than the ones last told. A row inserted
    /// or removed above them moves every index but tells nothing, since the person still sees
    /// the same rows. A view built again hands the list its callback again, and the rows it was
    /// told stay told.
    pub fn set_on_in_view(&mut self, callback: Option<InViewCallback>) {
        self.on_in_view = callback;
    }

    /// The rows the frame shows, as the indexes of the first and the last: the rows the list's
    /// own view shows, or the band of a list as tall as its rows that the view around it shows.
    /// `None` while that is not known yet.
    fn rows_in_view(&self) -> Option<std::ops::Range<usize>> {
        /// A row showing less of itself than this is not on screen.
        const SLIVER: f64 = 0.5;
        let count = self.model.len();
        let (top, bottom) = if self.scrolls_itself() {
            let top = self.viewport.offset() + self.give();
            (top, top + self.viewport.viewport())
        } else {
            match self.fit_shown {
                FitShown::Unplaced => return None,
                FitShown::Band(top, bottom) => (top, bottom),
            }
        };
        if bottom - top <= SLIVER {
            return Some(0..0);
        }
        let range = self.viewport.range_between(top + SLIVER, bottom - SLIVER);
        Some(self.whole_lines(range.start.min(count)..range.end.min(count)))
    }

    /// Tell the view the rows this frame shows, when they are not the ones it was last told.
    fn tell_in_view(&mut self) {
        if self.on_in_view.is_none() {
            return;
        }
        let Some(range) = self.rows_in_view() else {
            return;
        };
        let shown = if range.is_empty() {
            None
        } else {
            self.model
                .key_at(range.start)
                .zip(self.model.key_at(range.end - 1))
        };
        let told = InViewTold::Told(shown.clone());
        if self.in_view_told == told {
            return;
        }
        self.in_view_told = told;
        if let Some(told) = self.on_in_view.as_mut() {
            told(shown);
        }
    }

    #[must_use]
    pub fn on_fold(mut self, callback: impl FnMut(&ListKey, bool) + 'static) -> Self {
        self.on_fold = Some(Box::new(callback));
        self
    }

    /// Encodes a key as an opaque, stable string for accessibility and headless row
    /// actions; it must not change while the key names the same item.
    #[must_use]
    pub fn with_semantic_key(mut self, encode: impl Fn(&ListKey) -> String + 'static) -> Self {
        self.semantic_key = Some(Box::new(encode));
        self
    }

    fn key_for_name(&self, encoded: &str) -> Option<ListKey> {
        let encode = self.semantic_key.as_ref()?;
        (0..self.model.len())
            .filter_map(|index| self.model.key_at(index))
            .find(|key| encode(key) == encoded)
    }

    #[must_use]
    pub fn with_reorder(
        mut self,
        validate: impl FnMut(&dyn AnyModel, &ListKey, &DropTarget<ListKey>) -> bool + 'static,
        commit: impl FnMut(&mut dyn AnyModel, ReorderDrop<ListKey>) -> bool + 'static,
    ) -> Self {
        self.reorder_validator = Some(Box::new(validate));
        self.reorder_commit = Some(Box::new(commit));
        self
    }

    pub fn suppress_tooltips(&mut self, suppressed: bool) {
        if self.tooltips_suppressed == suppressed {
            return;
        }
        self.tooltips_suppressed = suppressed;
        self.apply_row_tooltips();
    }

    fn apply_row_tooltips(&mut self) {
        let suppressed = self.tooltips_suppressed;
        for row in &mut self.mounted {
            if let Some(list_row) = row
                .widget
                .as_any_mut()
                .and_then(|any| any.downcast_mut::<crate::widget::ListRow>())
            {
                list_row.suppress_tooltips(suppressed);
            }
        }
    }
    pub fn reorder_target(&self) -> Option<&DropTarget<ListKey>> {
        self.reorder.target()
    }

    #[must_use]
    pub fn reorder_preview(&self) -> Option<Rect> {
        self.reorder.preview()
    }

    #[must_use]
    pub fn model(&self) -> &dyn AnyModel {
        &*self.model
    }

    /// Give `key`'s row the keyboard, and bring it into view: a row focused by an action or
    /// another window's step is one the person then types into, so it stands in the window
    /// however far down the list it was.
    pub fn focus_row(&mut self, key: ListKey) {
        self.focus_arriving = None;
        self.focused_group = None;
        self.focused_key = Some(key.clone());
        self.jump_focused = false;
        self.scroll_to_key(&key);
    }

    fn focused_row_node(&self) -> Option<NodeId> {
        self.mounted
            .iter()
            .find(|row| Some(&row.key) == self.focused_key.as_ref() && row.widget.is_focusable())
            .and_then(|row| row.node)
    }

    fn note_scrolled(&mut self) {
        if self.follow_end {
            self.at_end = self.viewport.max_offset() - self.viewport.offset() <= END_SLACK;
        }
    }

    /// Tell the view the person read to the end of the list, once per arrival: the last screen
    /// of rows is where a page after them is asked for, and staying there tells nothing more
    /// until they read away by more than that screen and come back. A list that asks for a page
    /// as its end comes into view therefore asks for one page per reading, never once a frame.
    fn note_end_reached(&mut self) {
        if self.on_end_reached.is_none() || self.model.is_empty() {
            return;
        }
        let screen = self.viewport.viewport().max(0.0);
        let remaining = (self.viewport.max_offset() - self.viewport.offset()).max(0.0);
        if remaining > screen * END_REARM_SCREENS {
            self.end_told = false;
            return;
        }
        if self.end_told || remaining > screen * END_REACH_SCREENS {
            return;
        }
        self.end_told = true;
        if let Some(told) = self.on_end_reached.as_mut() {
            told();
        }
    }

    fn keep_end(&mut self) -> bool {
        if self.returning {
            let end = self.viewport.max_offset();
            if !self.motion.reduced()
                && self
                    .scroll
                    .to
                    .target()
                    .is_some_and(|target| (target.y - end).abs() < END_SLACK)
            {
                return false;
            }
            let before = self.viewport.offset();
            self.return_to_end();
            return self.viewport.offset().to_bits() != before.to_bits();
        }
        if !(self.follow_end && self.at_end) {
            return false;
        }
        let end = self.viewport.max_offset();
        if self.viewport.offset().to_bits() == end.to_bits() {
            return false;
        }
        self.viewport.set_offset(end);
        true
    }

    /// A grid splits one line's height among its cards. Nearest must see the
    /// leading share when scrolling up and the trailing share when scrolling
    /// down, whichever column the reader asked for.
    fn reveal_index(&self, index: usize) -> usize {
        if self.grid_columns() == 1 {
            return index;
        }
        let line = self.whole_lines(index..index.saturating_add(1));
        if self.row_top(index) < self.viewport.offset() {
            line.start
        } else {
            line.end.saturating_sub(1)
        }
    }

    fn scroll_to_index(&mut self, index: usize) {
        // A list as tall as its rows does not scroll: the view around it shows the row.
        if !self.scrolls_itself() {
            self.reveal_row(index);
            self.visible_window_changed();
            return;
        }
        let edge = self.reveal_index(index);
        self.viewport
            .scroll_to_index(edge, ScrollAlignment::Nearest);
        self.note_scrolled();
        self.visible_window_changed();
        self.note_end_reached();
        // One held to its most height scrolls the row into its own view, and the view around it,
        // which it hugs, shows where it stands there.
        if self.fit_rows {
            self.reveal_row(index);
        }
    }

    /// Whether a list filling its place stands in a page: the place gave it no height, so it ends
    /// where its rows do, and the view around it shows only a band of it.
    fn in_a_page(&self, taffy: &TaffyTree<()>) -> bool {
        let Some(clip) = tilo_ui_base::widget::layout_clip() else {
            return false;
        };
        let ends_with_rows = (self.natural.and_then(|natural| taffy.layout(natural).ok()))
            .is_some_and(|laid| {
                let end = f64::from(laid.location.y + laid.size.height);
                (self.rect.height() - end).abs() < 1.0
            });
        ends_with_rows && (clip.y0 > self.rect.y0 + 0.5 || clip.y1 < self.rect.y1 - 0.5)
    }

    /// Whether the list scrolls its own rows: one as tall as its rows leaves that to the view
    /// around it, unless it is held to a most height.
    fn scrolls_itself(&self) -> bool {
        !self.fit_rows || self.most.is_some()
    }

    /// Ask the views that scroll around this list to show the row at `index`, where it is laid
    /// out ([`tilo_ui_base::widget::reveal`]).
    fn reveal_row(&self, index: usize) {
        let line = self.whole_lines(index..index.saturating_add(1));
        let Some(top) = self.viewport.item_top(line.start) else {
            return;
        };
        let bottom = self
            .viewport
            .item_top(line.end)
            .unwrap_or_else(|| self.viewport.content_extent() - self.viewport.edges().1);
        let height = bottom - top;
        let y = self.rect.y0 + self.end_slack() + top - self.viewport.offset();
        tilo_ui_base::widget::reveal(
            std::ptr::from_ref::<dyn Widget>(self),
            Rect::new(self.rect.x0, y, self.rect.x1, y + height),
        );
    }

    /// The row a page from `current` reaches in a list as tall as its rows: as far as the view
    /// around it shows of it, less a little to read on from.
    fn fit_page_from(&self, current: usize, forward: bool) -> Option<usize> {
        let count = self.model.len();
        let top = self.viewport.item_top(current)?;
        let page = match self.fit_shown {
            FitShown::Band(top, bottom) => bottom - top,
            FitShown::Unplaced => tilo_ui_base::virtual_viewport::UNPLACED_VIEWPORT,
        } * tilo_ui_base::virtual_viewport::PAGE_FRACTION;
        let at = if forward { top + page } else { top - page };
        if at <= 0.0 {
            return Some(0);
        }
        let reached = self.viewport.range_between(at, at).start;
        Some(reached.min(count.saturating_sub(1)))
    }

    #[must_use]
    pub fn selection(&self) -> &KeySelection<ListKey> {
        &self.selection
    }

    pub fn selection_mut(&mut self) -> &mut KeySelection<ListKey> {
        &mut self.selection
    }

    #[must_use]
    pub fn focused_key(&self) -> Option<&ListKey> {
        self.focused_key.as_ref()
    }

    #[must_use]
    pub fn mounted_len(&self) -> usize {
        self.mounted.len()
    }

    pub fn mounted_rows(&self) -> impl Iterator<Item = usize> + '_ {
        self.mounted.iter().map(|row| row.index)
    }

    #[must_use]
    pub fn visible_range(&self) -> std::ops::Range<usize> {
        self.whole_lines(self.viewport.visible_range())
    }

    fn rows_to_hold(&self) -> std::ops::Range<usize> {
        let count = self.model.len();
        let near = if self.fit_rows {
            // A list as tall as its rows shows what the view around it shows of it: the tall
            // screen it can show from its top until its first layout says where it stands. The
            // host clips its root to the window, so every view that clips a list sets the band.
            let (top, bottom) = match self.fit_shown {
                FitShown::Unplaced => (0.0, tilo_ui_base::virtual_viewport::UNPLACED_VIEWPORT),
                FitShown::Band(top, bottom) => (top, bottom),
            };
            let overscan = self.viewport.overscan();
            self.viewport
                .range_between(top - overscan, bottom + overscan)
        } else {
            self.first_rows(self.viewport.visible_range())
        };
        near.start.min(count)..near.end.min(count)
    }

    /// `near`, before any row was measured, stretched to as many rows as fit at the least height
    /// a row has: the rows mounted first cover the view however short they turn out, so measuring
    /// them mounts none after them.
    fn first_rows(&self, near: std::ops::Range<usize>) -> std::ops::Range<usize> {
        let least = self.viewport.minimum_height();
        if self.viewport.resident_measurements() > 0 || least <= 1.0 {
            return near;
        }
        let reach = self.viewport.viewport() + 2.0 * self.viewport.overscan();
        #[allow(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "a count of rows a view holds, finite and non-negative"
        )]
        let fit = (reach / least).ceil().max(0.0) as usize;
        near.start..near.end.max(near.start.saturating_add(fit))
    }

    pub fn set_scroll_offset(&mut self, offset: f64) {
        if self.returning {
            self.returning = false;
            let _ = self.scroll.to.take_over(tilo_ui_base::motion::frame_now());
        }
        self.apply_scroll_offset(offset);
    }

    fn apply_scroll_offset(&mut self, offset: f64) {
        let before = self.viewport.offset();
        self.viewport.set_offset(offset);
        if (self.viewport.offset() - before).abs() <= f64::EPSILON {
            return;
        }
        self.note_scrolled();
        self.scroll_dirty = true;
        self.refresh_anchor();
        self.note_end_reached();
    }

    fn chrome_fingerprint(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        self.is_focused.hash(&mut hasher);
        if self.follow_end {
            self.jump()
                .map(crate::widget::jump::Jump::slot)
                .hash(&mut hasher);
            self.jump_hovered.hash(&mut hasher);
            self.jump_focused.hash(&mut hasher);
        }
        self.focused_key.hash(&mut hasher);
        self.delegate_selection.hash(&mut hasher);
        self.reorder.is_active().hash(&mut hasher);
        self.selection.is_select_all().hash(&mut hasher);
        let selected = self.selection.stored_keys().fold(0_u64, |combined, key| {
            let mut one = std::collections::hash_map::DefaultHasher::new();
            key.hash(&mut one);
            combined ^ one.finish()
        });
        selected.hash(&mut hasher);
        hasher.finish()
    }

    fn key_hash(key: &ListKey) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        key.hash(&mut hasher);
        hasher.finish()
    }

    fn first_shown_row(&self) -> Option<(usize, u64, f64)> {
        let give = self.give();
        self.mounted.iter().find_map(|row| {
            let top = self.viewport.item_view_top(row.index)? - give;
            let height = self.viewport.item_height(row.index)?;
            (top + height > 0.0).then(|| (row.index, Self::key_hash(&row.key), top))
        })
    }

    fn places_near(&self) -> Vec<(u64, f64, f64)> {
        self.mounted
            .get(self.mounted_near())
            .unwrap_or_default()
            .iter()
            .filter_map(|row| {
                let top = self.viewport.item_top(row.index)?;
                let height = self.viewport.item_height(row.index)?;
                Some((Self::key_hash(&row.key), top, height))
            })
            .collect()
    }

    fn headings_drawn(&self) -> Vec<(String, Option<usize>, bool)> {
        self.groups
            .bands
            .iter()
            .map(|band| {
                (
                    band.heading.clone(),
                    self.shown_heading_count(band),
                    band.closed,
                )
            })
            .collect()
    }

    fn moved_since_presented(&self) -> Option<f64> {
        let (index, key, top) = self.shown.presented()?.first_shown?;
        let still = self
            .model
            .key_at(index)
            .is_some_and(|at| Self::key_hash(&at) == key);
        if !still {
            return None;
        }
        Some(self.viewport.item_view_top(index)? - self.give() - top)
    }

    fn give(&self) -> f64 {
        self.scroll.momentum.give(tilo_ui_base::motion::frame_now())
    }

    #[must_use]
    pub fn scroll_offset(&self) -> f64 {
        self.viewport.offset()
    }

    #[must_use]
    pub fn max_scroll_offset(&self) -> f64 {
        self.viewport.max_offset()
    }

    fn scroll_metrics(&self) -> ScrollMetrics {
        ScrollMetrics::new(
            self.viewport.content_extent(),
            self.viewport.viewport(),
            self.viewport.offset(),
        )
    }

    fn scrollbar_track(&self) -> Option<Rect> {
        if !self.scroll_metrics().overflows() {
            return None;
        }
        if let Some(bar) = &self.overlay_bar {
            return Some(bar.track(self.rect));
        }
        let track = self.corners.clear(
            tilo_ui_base::scroll::scrollbar::vertical_track(self.rect, self.gutter),
            true,
        );
        (track.y1 > track.y0).then_some(track)
    }

    #[must_use]
    pub fn scrollbar_thumb(&self) -> Option<Rect> {
        self.vbar
            .thumb_rect(self.scrollbar_track()?, self.scroll_metrics())
    }

    pub fn set_row_height(&mut self, index: usize, height: f32) -> bool {
        let Some(key) = self.model.key_at(index) else {
            return false;
        };
        let changed = self.viewport.measure(index, key, f64::from(height));
        if changed {
            self.visible_window_changed();
        }
        changed
    }

    fn row_at_cursor(&self) -> Option<(usize, ListKey)> {
        self.row_at(self.last_cursor?)
    }

    /// What names the row of `key` across a rebuild of the list: the list's id with the row's
    /// stable key. Empty, carrying no press, when the list has no id or its keys no stable name.
    fn carried_row_key(&self, key: &ListKey) -> String {
        match (self.test_id.as_deref(), self.semantic_key.as_ref()) {
            (Some(id), Some(encode)) if !id.is_empty() => format!("{id}\u{1f}{}", encode(key)),
            _ => String::new(),
        }
    }

    /// The row under the pointer as a target its press is held on: its key and where it stands.
    fn row_press_at_cursor(&self) -> Option<(ListKey, String, Rect)> {
        let (index, key) = self.row_at_cursor()?;
        let rect = self.row_box(index)?;
        let carried = self.carried_row_key(&key);
        Some((key, carried, rect))
    }

    pub fn key_at_point(&self, point: Point) -> Option<ListKey> {
        self.row_at(point).map(|(_, key)| key)
    }

    fn row_at(&self, cursor: Point) -> Option<(usize, ListKey)> {
        if !self.rows_rect().contains(cursor) {
            return None;
        }
        if self.grid.is_some() {
            let row = self
                .mounted
                .iter()
                .find(|row| row.laid_out_widget().get_rect().contains(cursor))?;
            return matches!(self.model.row_state(row.index), Arrival::Ready(()))
                .then(|| (row.index, row.key.clone()));
        }
        let index = self
            .viewport
            .hit_test(cursor.y - self.rect.y0 - self.end_slack())?;
        let row = self.row_box(index)?;
        if cursor.y < row.y0 || cursor.y >= row.y1 {
            return None;
        }
        matches!(self.model.row_state(index), Arrival::Ready(()))
            .then(|| self.model.key_at(index).map(|key| (index, key)))
            .flatten()
    }

    fn reorder_candidate(&mut self, cursor: Point) -> Option<DropCandidate<ListKey>> {
        if self.model.is_empty() || self.rect.height() <= 0.0 {
            return None;
        }
        let local_y =
            (cursor.y - self.shown_top(0.0)).clamp(0.0, self.rect.height() - f64::EPSILON);
        let index = self.viewport.hit_test(local_y)?;
        if !matches!(self.model.row_state(index), Arrival::Ready(())) {
            return None;
        }
        let key = self.model.key_at(index)?;
        if self.tree.is_some() {
            let row = self.row_box(index)?;
            return self.tree_candidate(index, &key, row, cursor);
        }
        let top = self.viewport.item_view_top(index)?;
        let height = self.viewport.item_height(index)?.max(1.0);
        let before = local_y < top + height / 2.0;
        let y = self.shown_top(if before { top } else { top + height });
        Some(DropCandidate {
            target: DropTarget::new(
                key,
                if before {
                    DropPlacement::Before
                } else {
                    DropPlacement::After
                },
            ),
            preview: Rect::new(self.rect.x0, y - 1.0, self.rect.x1, y + 1.0),
            can_hover_expand: false,
        })
    }

    fn focus_index(&mut self, index: usize, extend: bool) -> bool {
        let Some(key) = self.model.key_at(index) else {
            // A row the host has not sent yet: the list goes there, which asks for it, and the
            // keyboard lands on it when it comes.
            if index >= self.model.len() {
                return false;
            }
            self.focused_group = None;
            self.jump_focused = false;
            self.focus_arriving = Some((index, extend));
            self.scroll_to_index(index);
            return true;
        };
        self.focus_row(key.clone());
        self.select_focused(key, extend);
        self.scroll_to_index(index);
        true
    }

    fn select_focused(&mut self, key: ListKey, extend: bool) {
        if extend {
            self.apply_selection(key, false, true, Choosing::ByHand);
        } else if self.follow_focus && !self.selection.is_selected(&key) {
            self.apply_selection(key, false, false, Choosing::Following);
        }
    }

    fn page_focus(&mut self, forward: bool, extend: bool) -> bool {
        let count = self.model.len();
        let current = self
            .focused_key
            .as_ref()
            .and_then(|key| self.model.index_of(key))
            .unwrap_or_else(|| if forward { 0 } else { count.saturating_sub(1) });
        let (index, scrolled) = if self.scrolls_itself() {
            let Some(paged) = self.viewport.page_from(current, forward) else {
                return false;
            };
            paged
        } else {
            let Some(index) = self.fit_page_from(current, forward) else {
                return false;
            };
            self.reveal_row(index);
            (index, false)
        };
        let Some(key) = self.model.key_at(index) else {
            // The page it reached has not arrived: the keyboard lands on its row when it comes.
            self.focused_group = None;
            self.jump_focused = false;
            self.focus_arriving = Some((index, extend));
            self.visible_window_changed();
            return true;
        };
        self.focus_row(key.clone());
        self.select_focused(key, extend);
        self.visible_window_changed();
        scrolled || index != current
    }

    /// The key `key` on the list, as a press on it: `state` and `path` are the document an
    /// activation may change, reached by a row whose own view says what activating it does.
    fn on_key(
        &mut self,
        key: &Key,
        toggle: bool,
        extend: bool,
        state: Option<&mut tilo_ui_base::widget::Edits<'_>>,
        path: Option<&tilo_ui_base::widget::ModelPath>,
    ) -> bool {
        // The pill, while it is the control the keyboard is on: the way back is taken by Return
        // or Space, and any other key goes back to the rows.
        let activation = tilo_ui_base::widget::controls::ActivationKey::of(key)
            .map(|key| self.key_activation(key));
        if self.jump_focused {
            self.jump_focused = false;
            if activation == Some(a11y::KeyActivation::Pill) {
                return self.press_pill();
            }
            if key == &Key::Named(NamedKey::Escape) {
                return true;
            }
        }
        let count = self.model.len();
        if count == 0 {
            return false;
        }
        let current = self.keyboard_row();
        // A multi-selecting list takes `x` as the choice mode: a plain click then takes a row
        // into the choice or out of it, as a mail list's X did, and none is opened until it is
        // left. The row the keyboard is on is taken in as the mode starts, so what the choice
        // is shows at once.
        if self.multi_select
            && !toggle
            && !extend
            && let Key::Character(text) = key
            && text.as_str().eq_ignore_ascii_case("x")
        {
            self.selecting = !self.selecting;
            if self.selecting {
                if let Some(row) = self.focused_row_key() {
                    self.apply_selection(row, true, false, Choosing::ByHand);
                }
            } else {
                self.report_selection(Choosing::ByHand);
            }
            return true;
        }
        if self.selecting && matches!(key, Key::Named(NamedKey::Escape)) {
            self.selecting = false;
            self.selection.clear();
            self.report_selection(Choosing::ByHand);
            return true;
        }
        if !toggle && let Some(moved) = self.grid_step(key, extend) {
            return moved;
        }
        if let Some(moved) = self.move_stop(key, extend) {
            return moved;
        }
        if let Some(RowStep::Page(forward)) = super::rows::row_step(key, current, count) {
            return self.page_focus(forward, extend);
        }
        if !toggle && !extend {
            match key {
                Key::Named(NamedKey::ArrowRight) => return self.fold_step(true),
                Key::Named(NamedKey::ArrowLeft) => return self.fold_step(false),
                _ => {}
            }
        }
        match key {
            Key::Named(NamedKey::Enter | NamedKey::Space) => match activation {
                Some(a11y::KeyActivation::Heading) => self
                    .heading_keyboard()
                    .is_some_and(|heading| self.toggle_heading(&heading)),
                Some(a11y::KeyActivation::Row(_)) => {
                    let Some(row) = self.focused_key.clone() else {
                        return false;
                    };
                    // A row whose own view says what activating it opens answers first, as a
                    // press on it does; the list answers where the row says nothing.
                    let answered = match (state, path) {
                        (Some(state), Some(path)) => self.run_rows_own_activate(
                            &row,
                            &tilo_ui_base::a11y::Action::Activate,
                            state,
                            path,
                        ),
                        _ => false,
                    };
                    if !answered {
                        self.activate_key(row);
                    }
                    true
                }
                Some(a11y::KeyActivation::Pill | a11y::KeyActivation::Nothing) | None => false,
            },
            Key::Named(NamedKey::F2) if self.on_rename.is_some() => self
                .focused_row_key()
                .is_some_and(|key| self.begin_rename(&key)),
            Key::Named(NamedKey::F2) if self.on_edit.is_some() => {
                let Some(key) = self.focused_row_key() else {
                    return false;
                };
                if let Some(callback) = &mut self.on_edit {
                    callback(key);
                }
                true
            }
            // The host decides what deleting a row means; the list removes nothing itself.
            Key::Named(NamedKey::Delete) if self.on_delete.is_some() => {
                let Some(key) = self.focused_row_key() else {
                    return false;
                };
                if let Some(callback) = &mut self.on_delete {
                    callback(key);
                }
                true
            }
            _ if self.multi_select && super::rows::is_select_all(key, toggle) => {
                self.selection.select_all();
                self.report_selection(Choosing::ByHand);
                true
            }
            Key::Named(NamedKey::Escape) if self.open.is_some() => self.close_open(),
            Key::Named(NamedKey::Escape)
                if self.multi_select && !self.selection.is_empty(self.model.len()) =>
            {
                self.selection.clear();
                self.report_selection(Choosing::ByHand);
                true
            }
            Key::Character(text)
                if !toggle && !text.is_empty() && text.chars().all(|c| !c.is_control()) =>
            {
                self.type_ahead(text.as_str(), current)
            }
            _ => false,
        }
    }

    fn type_ahead(&mut self, text: &str, current: Option<usize>) -> bool {
        if text == " " && !self.typing.is_typing(tilo_process_services::time::now()) {
            return false;
        }
        self.typing
            .type_text(text, tilo_process_services::time::now());
        let model = &*self.model;
        let mut named = false;
        let target = self.typing.target_at(model.len(), current, |index| {
            let label = model.label(index);
            named |= label.is_some();
            label.map(std::borrow::Cow::Owned)
        });
        if !named {
            self.typing.reset();
            return false;
        }
        if let Some(index) = target {
            self.focus_index(index, false);
        }
        true
    }

    fn scroll_by(&mut self, delta: f64) -> bool {
        let before = self.viewport.offset();
        self.set_scroll_offset(before + delta);
        self.viewport.offset().to_bits() != before.to_bits()
    }

    fn bar_near(&self) -> bool {
        self.vbar.is_active()
            || self.last_cursor.is_some_and(|point| {
                self.scrollbar_track()
                    .is_some_and(|track| track.inflate(self.gutter / 4.0, 0.0).contains(point))
            })
    }

    fn bar_moving(&self) -> bool {
        self.bar_reveal.needs_frame()
            || self
                .overlay_bar
                .as_ref()
                .is_some_and(crate::widget::OverlayScrollbar::needs_animation_frame)
    }

    fn update_bar_hover(&mut self) {
        if let (Some(track), Some(point)) = (self.scrollbar_track(), self.last_cursor) {
            self.bar_dirty |= self.vbar.update_hover(track, self.scroll_metrics(), point);
        } else {
            self.bar_dirty |= self.vbar.set_hover(false);
        }
    }

    fn handle_scrollbar_event(&mut self, event: &WindowEvent, scale_factor: f64) -> bool {
        if let Some(mut bar) = self.overlay_bar.take() {
            let handled = self.handle_overlay_bar_event(&mut bar, event, scale_factor);
            self.overlay_bar = Some(bar);
            return handled;
        }
        match event {
            WindowEvent::CursorMoved { position, .. } => {
                let point = Point::new(position.x / scale_factor, position.y / scale_factor);
                let near = self.bar_near();
                self.last_cursor = Some(point);
                self.bar_dirty |= near != self.bar_near();
                if self.vbar.is_dragging() {
                    if let Some(track) = self.scrollbar_track() {
                        let metrics = self.scroll_metrics();
                        if let Some(offset) = self.vbar.drag_to(track, metrics, point) {
                            self.set_scroll_offset(offset);
                        }
                    }
                    return true;
                }
                self.update_bar_hover();
                false
            }
            WindowEvent::CursorLeft { .. } | WindowEvent::Focused(false) => {
                self.bar_dirty |= self.bar_near();
                self.last_cursor = None;
                if matches!(event, WindowEvent::Focused(false)) {
                    self.vbar.release();
                }
                self.update_bar_hover();
                false
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Left,
                ..
            } => {
                let (Some(point), Some(track)) = (self.last_cursor, self.scrollbar_track()) else {
                    return false;
                };
                let metrics = self.scroll_metrics();
                match self.vbar.press(track, metrics, point) {
                    PressOutcome::Thumb => true,
                    PressOutcome::Page(offset) => {
                        self.set_scroll_offset(offset);
                        true
                    }
                    PressOutcome::Miss => false,
                }
            }
            WindowEvent::MouseInput {
                state: ElementState::Released,
                button: MouseButton::Left,
                ..
            } => {
                let released = self.vbar.release();
                if released {
                    self.bar_dirty = true;
                    self.update_bar_hover();
                }
                released
            }
            _ => false,
        }
    }

    fn handle_overlay_bar_event(
        &mut self,
        bar: &mut crate::widget::OverlayScrollbar,
        event: &WindowEvent,
        scale_factor: f64,
    ) -> bool {
        let metrics = self.scroll_metrics();
        match event {
            WindowEvent::CursorMoved { position, .. } => {
                let point = Point::new(position.x / scale_factor, position.y / scale_factor);
                self.last_cursor = Some(point);
                if bar.is_dragging() {
                    if let Some(offset) = bar.drag_to(self.rect, metrics, point) {
                        self.set_scroll_offset(offset);
                    }
                    return true;
                }
                self.bar_dirty |= bar.update_pointer(self.rect, metrics, point);
                false
            }
            WindowEvent::CursorLeft { .. } | WindowEvent::Focused(false) => {
                self.last_cursor = None;
                if matches!(event, WindowEvent::Focused(false)) {
                    self.bar_dirty |= bar.release();
                }
                self.bar_dirty |= bar.pointer_left();
                false
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Left,
                ..
            } => {
                let Some(point) = self.last_cursor else {
                    return false;
                };
                match bar.press(self.rect, metrics, point) {
                    PressOutcome::Thumb => true,
                    PressOutcome::Page(offset) => {
                        self.set_scroll_offset(offset);
                        true
                    }
                    PressOutcome::Miss => false,
                }
            }
            WindowEvent::MouseInput {
                state: ElementState::Released,
                button: MouseButton::Left,
                ..
            } => {
                let released = bar.release();
                if released {
                    self.bar_dirty = true;
                    if let Some(point) = self.last_cursor {
                        bar.update_pointer(self.rect, metrics, point);
                    }
                }
                released
            }
            _ => false,
        }
    }
}

impl crate::widget::virtual_list::PaintedRowChevrons for VirtualRows {
    fn painted_row_chevrons(&self) -> Vec<crate::widget::virtual_list::RowChevron> {
        self.painted_chevrons.clone()
    }
}

impl crate::widget::PaintedRowLifts for VirtualRows {
    fn painted_row_lifts(&self) -> Vec<crate::widget::RowLift> {
        self.painted_lifts.clone()
    }
}

impl crate::widget::nav_list::NavigationSource for VirtualRows {
    fn take_navigation(&mut self) -> bool {
        std::mem::take(&mut self.navigated)
    }
}

impl Widget for VirtualRows {
    tilo_ui_base::provides!(
        dyn tilo_ui_base::widget::controls::ActionControls,
        dyn crate::widget::PaintedRowLifts,
        dyn crate::widget::virtual_list::PaintedRowChevrons,
        dyn crate::widget::nav_list::NavigationSource
    );

    fn set_interaction_environment(
        &mut self,
        environment: tilo_ui_base::interaction::InteractionEnvironment,
    ) {
        if self.interaction == environment {
            return;
        }
        self.interaction = environment;
        let least = f64::from(environment.minimum_collection_row());
        let floor = self.viewport.minimum_height();
        self.viewport.set_minimum_height(least);
        // Rows were laid at least as tall as the floor, and one that came to no more was
        // measured at it: under a lower floor it comes to what it holds, measured again as it is
        // laid out. A row taller than the floor was measured at its own height and keeps it. A
        // row a closed group folds under its heading was measured as the band alone, and one
        // opening or closing is on its way to a height of its own: both keep theirs.
        if least < floor {
            let floored: HashSet<ListKey> = self
                .viewport
                .measured()
                .filter(|(key, index)| {
                    self.row_open(*index)
                        && !self.growing.contains(*key)
                        && !self.growth.iter().any(|(grown, _)| grown == *key)
                        && self.viewport.item_height(*index).is_some_and(|height| {
                            height - self.band_gap(*index) <= floor + FLOORED_EPSILON
                        })
                })
                .map(|(key, _)| key.clone())
                .collect();
            self.viewport.forget_measured(|key| floored.contains(key));
        }
        self.viewport
            .set_overscan(self.viewport.estimated_height() * 2.0);
        for row in &mut self.mounted {
            row.widget.set_interaction_environment(environment);
        }
        self.visible_window_changed();
    }

    fn sync(&mut self, state: &AppModel, path: &ModelPath) {
        // A model that follows the app's state has its changes in the pass that changed it:
        // taken here, the rows it moved are placed in this frame, not the next.
        self.take_model_changes();
        // The rows a host renders may arrive with no change to report (its first page of them
        // fills the model): a choice held for a row that is not there yet is taken here, as
        // soon as the model can answer for every item it names.
        self.chosen_held();
        self.take_reveal_asked();
        self.take_focus_arriving();
        let scrolled_only = !self.structure_dirty
            && !self.request_dirty
            && !self.mounted_covers(&self.rows_to_hold());
        if !scrolled_only {
            self.reconcile_mounted();
        }
        for row in &mut self.mounted {
            row.widget.sync(state, path);
        }
    }

    fn update(&mut self, state: &AppModel, path: &ModelPath) -> bool {
        // A glide steps on the frame's instant, the one its layout and paint read the list at: on
        // the clock, a frame that came late moved the rows past where its layout had mounted them.
        let now = tilo_ui_base::motion::frame_now();
        let elapsed = self
            .last_tick
            .replace(now)
            .map_or(tilo_process_services::time::Duration::ZERO, |last| {
                now.saturating_duration_since(last)
            });
        let mut changed = self.take_model_changes();
        changed |= self.take_reveal_asked();
        changed |= self.take_focus_arriving();
        changed |= self.take_retry();
        let offset = self.viewport.offset();
        if self.scroll.momentum.is_active() {
            let delta = self.scroll.momentum.advance(now);
            if !self.scroll_by(delta) {
                self.scroll.momentum.stop();
            }
        }
        self.follow_scroll_to(tilo_ui_base::motion::frame_now());
        if self.viewport.offset().to_bits() != offset.to_bits() {
            tilo_ui_base::widget::note_layout_moved();
        }
        if self.reorder.is_active() {
            let motion = self.reorder.tick(self.rect, elapsed, now);
            if let Some(key) = motion.hover_expand {
                changed |= self.unfold_for_drop(&key);
            }
            if motion.scroll_delta != 0.0 && self.scroll_by(motion.scroll_delta) {
                changed = true;
                if let Some(cursor) = self.last_cursor {
                    self.update_reorder_pointer(cursor, now);
                }
            }
        }
        for row in &mut self.mounted {
            changed |= row.widget.update(state, path);
        }
        changed
    }

    fn build_layout(
        &mut self,
        taffy: &mut TaffyTree<()>,
        theme: &Theme,
        node_map: &mut HashMap<NodeId, *mut dyn Widget>,
    ) -> NodeId {
        self.reduce_motion = theme.reduce_motion;
        if self.reduce_motion {
            self.scroll.momentum.stop();
        }
        self.gutter = f64::from(theme.tokens.metrics.scrollbar_gutter);
        if let Some(bar) = &mut self.overlay_bar {
            bar.set_theme(theme);
        }
        self.wide_gutter = tilo_ui_base::chrome::column_gutter(theme);
        self.narrow_gutter = tilo_ui_base::chrome::narrow_column_gutter(theme);
        self.narrow_at = f64::from(theme.tokens.metrics.list_min_width);
        self.narrow_column = self.rect.width() > 0.0 && self.rect.width() <= self.narrow_at + 0.5;
        self.bleed = match self.stance {
            RowStance::Flush => 0.0,
            RowStance::Bleed => tilo_ui_base::chrome::row_bleed(theme),
            RowStance::Column => self.column_gutter(),
        };
        self.lift = tilo_ui_base::chrome::row_bleed(theme);
        // Narrowing a column saves horizontal room only. Keep its vertical
        // inset stable, including when a group heading disappears.
        self.content_gutter = match self.stance {
            RowStance::Column => self.wide_gutter,
            RowStance::Bleed | RowStance::Flush => 0.0,
        };
        let disclosure = tilo_ui_base::chrome::disclosure_gutter(theme);
        if (disclosure - self.disclosure).abs() > 0.5 {
            let mounted: Vec<ListKey> = self.mounted.iter().map(|row| row.key.clone()).collect();
            self.invalidate_rows(mounted);
        }
        self.disclosure = disclosure;
        // A tree's rows stand as an outline's ([`crate::widget::ListRow::set_outline`]).
        self.row_line = if self.tree.is_some() {
            f64::from(crate::widget::TREE_ROW_HEIGHT)
        } else {
            f64::from(theme.tokens.metrics.row_single)
        };
        self.settle_lead();
        self.pill_height = tilo_ui_controls::widget::ButtonFace::height(
            tilo_ui_controls::widget::ControlSize::Regular,
            theme,
        );
        // Give the navigation button the width its words need: measured
        // here, where the face's theme is known, so a list laid out and never drawn offers the
        // words whole.
        self.pill_widths = tilo_ui_base::text_render::with_layout_renderer(theme, |text| {
            crate::widget::jump::Jump::ALL.map(|jump| jump.width(text, theme))
        });
        // A way back the list no longer offers keeps no focus: what was the keyboard's is gone.
        self.jump_focused &= self.jump().is_some();
        self.motion = self.feel.over(theme.motion());
        self.groups.theme(theme, self.interaction);
        // A column's first band sits below its toolbar and already has a
        // top inset. Keep a full page gutter only inside a flowing page.
        self.band_lead = match self.stance {
            RowStance::Bleed => tilo_ui_base::chrome::column_gutter(theme),
            RowStance::Column | RowStance::Flush => 0.0,
        };
        if let Some(edges) = self.edges.as_mut() {
            edges.theme(theme);
        }
        self.update_edges();
        if self.keep_end() {
            self.refresh_anchor();
        }
        // One held to a most height keeps the band its height gives it, and where it scrolled to.
        if !self.scrolls_itself() {
            self.viewport.set_viewport(self.viewport.content_extent());
        }
        self.reconcile_mounted();
        // A grid's cells stand where its lines are, from the top of its rows.
        self.layout_offset = if self.grid.is_some() {
            0.0
        } else {
            self.viewport.offset()
        };
        let mut child_nodes = Vec::with_capacity(self.mounted.len() + 2);
        if let Some(grid) = self.grid.as_mut() {
            let above = taffy.new_leaf(Self::spanning_style(0.0)).ok();
            grid.above = above;
            child_nodes.extend(above);
        }
        for row in &mut self.mounted {
            let child = row.widget.build_layout(taffy, theme, node_map);
            row.node = Some(child);
            row.replacing = None;
            child_nodes.push(child);
        }
        self.place_rows(taffy);
        // A list that fills its parent says how tall its rows come to, for a parent that has no
        // height to give and asks what it holds (`natural_style`).
        self.natural = (self.fill_height || self.fit_rows)
            .then(|| taffy.new_leaf(self.natural_style()).ok())
            .flatten();
        child_nodes.extend(self.natural);
        let columns = self.grid_columns();
        let style = self.grid_style(
            Style {
                // The mounted rows stand in a column, in the flow: a row that turns out taller or
                // shorter than it was thought moves the rows after it and the end of the list in
                // the solve that lays it out ([`Self::place_rows`]). A block lays each row once,
                // at the list's width, and stands each on the device pixels it is drawn at, so
                // the list's height is what its rows are drawn at in that same solve.
                display: taffy::Display::Block,
                pitch_on_grid: true,
                size: Size {
                    width: percent(1.0_f32),
                    height: if self.fit_rows || self.fill_height {
                        Dimension::auto()
                    } else {
                        Dimension::length(px(self.fixed_height))
                    },
                },
                // Taking its parent's height, it can always be as short as the parent leaves it:
                // what its rows come to (`natural`) is what it says only where the parent has no
                // height to offer, never a least height it holds a pane open to.
                min_size: Size {
                    width: Dimension::auto(),
                    height: Dimension::auto(),
                },
                // A list that fills its place takes at most the height the place gives it (a
                // percent height, which resolves only where the place has one: a bare `height`
                // would leave the box taller than the place when the place sizes itself from the
                // list). A list that hugs its rows keeps them all in its height, but never takes
                // more room than the place it stands in was allowed: past that it scrolls.
                max_size: Size {
                    width: Dimension::auto(),
                    height: self.most.map_or_else(
                        || {
                            if self.fill_height {
                                percent(1.0_f32)
                            } else {
                                Dimension::auto()
                            }
                        },
                        |most| Dimension::length(px(most)),
                    ),
                },
                overflow: taffy::Point {
                    x: taffy::Overflow::Clip,
                    y: taffy::Overflow::Clip,
                },
                ..Default::default()
            },
            columns,
        );
        let node = taffy.parent_node(style, &child_nodes);
        let _ = taffy.set_restyled_for_width(node, !self.fit_rows || self.grid.is_some());
        node_map.insert(node, std::ptr::from_mut::<dyn Widget>(self));
        self.structure_dirty = false;
        self.remount = false;
        self.letting_go.clear();
        self.layout_node = Some(node);
        node
    }

    /// A grid holds the columns its width holds, styled within the solve that lays it out there.
    fn style_for_width(
        &mut self,
        styles: &mut taffy::Restyle<'_>,
        width: taffy::AvailableSpace,
        _text: &mut tilo_ui_base::text_render::TextRenderer,
    ) {
        self.style_grid_for_width(styles, width);
    }

    /// Rows laid out for the first time are measured as the list is solved, and every row is
    /// placed where the measured rows above it put it, in the same solve. A list as tall as its
    /// rows is not: its own height follows from them, which its parent has read already.
    fn style_laid_out(
        &mut self,
        styles: &mut taffy::Restyle<'_>,
        _laid: &taffy::LayoutOutput,
    ) -> bool {
        // A grid takes its cards' heights by the line they stand in, once they are placed.
        if self.grid.is_some() {
            return false;
        }
        let mut measured = Vec::new();
        for at in 0..self.mounted.len() {
            let Some(row) = self.mounted.get(at) else {
                continue;
            };
            let Some(child) = row.node else {
                continue;
            };
            if self.viewport.is_measured(&row.key) {
                continue;
            }
            let (index, key) = (row.index, row.key.clone());
            let laid = tilo_ui_base::widget::layout::snap_to_device_pixels(f64::from(
                styles.laid(child).size.height,
            ));
            let height = self.grouped_height(index, laid);
            let shown = self.grown_height(index, &key, height.max(ROW_FLOOR), true);
            measured.push((index, key, shown));
        }
        self.viewport.measure_all(measured);
        // The rows stand in the flow: the solve placed each where the heights above it put it,
        // and the list ends where they do. Nothing is styled again.
        false
    }

    fn remount_children(&mut self, remount: &mut tilo_ui_base::widget::Remount<'_>) -> bool {
        if self.remount || self.structure_dirty {
            return self.remount_rows(remount);
        }
        self.mounted
            .iter_mut()
            .all(|row| row.widget.remount_children(remount))
    }

    fn apply_layout(&mut self, taffy: &TaffyTree<()>, node: NodeId, origin: Point) {
        self.rect = tilo_ui_base::widget::layout_rect(taffy, node, origin);
        // A grid laid out at other columns than its heights were kept for takes them anew; cards
        // that do not start a line at those columns are laid out again.
        if self.keep_columns() {
            let columns = self.grid_columns();
            if self
                .mounted
                .first()
                .is_some_and(|row| row.index % columns != 0)
            {
                self.visible_window_changed();
            }
        }
        // A column that crossed into the narrow gutter places its rows again, where the new
        // gutter lets them stand.
        let narrow = self.rect.width() > 0.0 && self.rect.width() <= self.narrow_at + 0.5;
        if narrow != self.narrow_column {
            self.narrow_column = narrow;
            if self.stance == RowStance::Column {
                self.bleed = self.column_gutter();
            }
            self.layout_dirty = true;
        }
        if !self.in_place {
            self.set_open(None);
        }
        if self.grid.is_some() && self.fill_height && self.most.is_none() && self.in_a_page(taffy) {
            // A grid in a page is as tall as its rows: the page scrolls it, and it mounts the
            // band the page shows of it.
            self.fill_height = false;
            self.fit_rows = true;
            self.remount = true;
        }
        let rows_height = self.available_rows().height();
        if (self.fill_height || self.most.is_some() || self.follow_end)
            && rows_height > 0.0
            && (rows_height - self.viewport.viewport()).abs() > 0.5
        {
            // Rows stand at offsets from the list's top: only a scroll or a bar the height brings
            // (or rows it shows, below) lays them out again.
            let offset = self.viewport.offset();
            self.viewport.set_viewport(rows_height);
            self.keep_end();
            let beside_bar = self.keeps_bar_gutter();
            if self.viewport.offset().to_bits() != offset.to_bits()
                || beside_bar != self.rows_beside_bar
            {
                self.visible_window_changed();
            } else {
                self.refresh_anchor();
            }
        }
        if self.request_deferred && self.rect.height() > 0.0 {
            self.request_deferred = false;
            // Placed, it asks its model for the rows it shows. Where those are the rows it mounted
            // before it knew its height, it mounts nothing again for them, and the window is laid
            // out once.
            let window = self.mount_window();
            if window == self.mounted_range {
                self.request_rows(&window);
            } else {
                self.visible_window_changed();
            }
        }
        let slack = self.end_slack();
        let content = tilo_ui_base::widget::layout::snap_to_device_pixels(
            slack + self.layout_offset - self.viewport.offset(),
        );
        let child_origin = Point::new(self.rect.x0, self.rect.y0 + content);
        if self.fit_rows {
            // In the rows' own coordinates: they stand from where the list last laid them out.
            let shift = self.layout_offset - child_origin.y;
            let shown =
                tilo_ui_base::widget::layout_clip().map(|clip| (clip.y0 + shift, clip.y1 + shift));
            self.fit_shown = if self.most.is_some() {
                // One held to its most height shows no more than its own view of them.
                let (top, bottom) = (
                    self.viewport.offset(),
                    self.viewport.offset() + self.viewport.viewport(),
                );
                let (above, below) = shown.unwrap_or((top, bottom));
                FitShown::Band(above.max(top), below.min(bottom))
            } else {
                shown.map_or(FitShown::Unplaced, |(top, bottom)| {
                    FitShown::Band(top, bottom)
                })
            };
            // The rows mounted are exactly the band the view shows: the ones mounted before the
            // band was known are trimmed to it, and a wider or narrower band mounts its own. A
            // grid mounts whole lines, so it compares the lines it would mount, not the band.
            let near = self.whole_lines(self.rows_to_hold());
            if !near.is_empty() && self.mounted_range != near {
                self.remount = true;
            }
        }
        let near = self.mounted_near();
        let again = tilo_ui_base::widget::placing_again(taffy);
        let before = std::mem::replace(&mut self.near_placed, near.clone());
        let placing: Vec<usize> = if again {
            near.clone()
                .chain(before.filter(|index| !near.contains(index)))
                .collect()
        } else {
            (0..self.mounted.len()).collect()
        };
        self.placed = (again && !near.is_empty()).then_some(near);
        let mut measurements = Vec::with_capacity(placing.len());
        for at in placing {
            let Some(row) = self.mounted.get_mut(at) else {
                continue;
            };
            let Some(child) = row.node else {
                continue;
            };
            row.widget.apply_layout(taffy, child, child_origin);
            if !again {
                // A row is as tall as the device pixels its laid height comes to: the pitch the
                // list keeps it at, in its heights and in its column ([`Self::place_rows`]).
                let laid = f64::from(taffy.unrounded_layout(child).size.height);
                measurements.push((row.index, row.key.clone(), laid));
            }
        }
        // A grid line stands where the grid lays it: its cards are not pitched onto the device
        // pixels as a list's rows are, so its height is the line's own laid height, not that
        // rounded. A grid that kept the rounded height saw a fraction of a pixel a line between
        // its rows and its end, and asked to lay out again on every pass.
        let grid = self.grid.is_some();
        let measurements = measurements
            .into_iter()
            .map(|(index, key, laid)| {
                if grid {
                    (index, key, laid)
                } else {
                    (
                        index,
                        key,
                        tilo_ui_base::widget::layout::snap_to_device_pixels(laid),
                    )
                }
            })
            .collect::<Vec<_>>();
        // The rows stood in the flow, so the solve already moved the rows after one measured
        // anew, and the list's end with them. Only what the flow does not carry lays them out
        // again: a row opening or closing, the edges, and a scroll the heights bring.
        let mut remeasured = self.update_edges();
        let measurements = if self.grid.is_some() {
            self.measure_lines(measurements);
            Vec::new()
        } else {
            measurements
        };
        // A row the list opens or closes stands at a height on its way to what it holds: where
        // that moves what the rows come to, the list is laid out again at it.
        let mut growing = Vec::new();
        let mut shown_rows = Vec::with_capacity(measurements.len());
        for (index, key, height) in measurements {
            let height = self.grouped_height(index, height);
            let first = !self.viewport.is_measured(&key);
            let shown = self.grown_height(index, &key, height.max(ROW_FLOOR), first);
            if (shown - height).abs() > 0.25 {
                growing.push(index);
            }
            shown_rows.push((index, key, shown));
        }
        let geometry = |viewport: &SparseVirtualViewport<ListKey>| {
            (
                growing
                    .iter()
                    .map(|index| viewport.item_height(*index).map(f64::to_bits))
                    .collect::<Vec<_>>(),
                viewport.offset().to_bits(),
                viewport.content_extent().to_bits(),
            )
        };
        let before = geometry(&self.viewport);
        self.viewport.measure_all(shown_rows);
        remeasured |= !growing.is_empty() && geometry(&self.viewport) != before;
        remeasured |= self.keep_end();
        if self.follow_end && !again {
            remeasured |= self.keep_writing_visible();
        }
        // Measuring a message can bring the unread boundary into view.
        remeasured |= self.follow_end && (self.available_rows().height() - rows_height).abs() > 0.5;
        remeasured |= (self.end_slack() - slack).abs() > 0.5;
        // Rows measured above the one the person reads keep it in place: the list scrolled by
        // what they came to, and its rows stand that much higher in this frame.
        let content = tilo_ui_base::widget::layout::snap_to_device_pixels(
            self.end_slack() + self.layout_offset - self.viewport.offset(),
        );
        let child_origin = Point::new(self.rect.x0, self.rect.y0 + content);
        // Stand every row where its own measured height puts it, in this frame: one placed before
        // its height was measured, or whose place the last solve left behind, would stand over
        // the row after it in what is drawn and read now. The next solve takes these tops as the
        // rows' own places.
        {
            let children: Vec<(usize, NodeId)> = self
                .mounted
                .iter()
                .filter_map(|row| Some((row.index, row.node?)))
                .collect();
            for (index, child) in children {
                let top = if self.grid.is_some() {
                    self.row_top(index)
                } else {
                    self.viewport.item_top(index).unwrap_or_default() + self.band_gap(index)
                } - self.layout_offset;
                let top = tilo_ui_base::widget::layout::snap_to_device_pixels(top);
                // Its own place in the tree stands on where it was laid: shift it so its box
                // lands where the heights just measured put it.
                let (laid_x, laid_y) = taffy.layout(child).map_or((0.0, 0.0), |laid| {
                    (f64::from(laid.location.x), f64::from(laid.location.y))
                });
                let at = Point::new(child_origin.x, child_origin.y + top - laid_y);
                if let Some(row) = self.mounted.iter_mut().find(|row| row.index == index) {
                    let placed = row.widget.get_rect();
                    if (placed.y0 - (at.y + laid_y)).abs() > 0.01
                        || (placed.x0 - (at.x + laid_x)).abs() > 0.5
                    {
                        row.widget.apply_layout(taffy, child, at);
                    }
                }
            }
        }
        let extent = self.viewport.content_extent();
        // A list that hugs its rows inside a scroll view around it gives that view every row: it
        // is not the scroller. One held to its own most height is the scroller, and its height is
        // the band it shows.
        if self.fit_rows && self.most.is_none() && (self.viewport.viewport() - extent).abs() > 0.5 {
            self.viewport.set_viewport(extent);
        }
        if remeasured {
            self.visible_window_changed();
        } else {
            self.layout_dirty = false;
            self.refresh_anchor();
        }
        // A list as tall as its rows ends where the flow ended them, unless they come to more
        // than a fill list says it holds ([`NATURAL_MOST`]): then it says so again.
        if let Some(laid) = self.natural.and_then(|natural| taffy.layout(natural).ok()) {
            // Past the most a fill list says it holds, the rows coming to a little more or less
            // changes nothing it shows.
            let at = f64::from(laid.location.y + laid.size.height);
            let past_most =
                !self.fit_rows && self.natural_end() >= NATURAL_MOST && at >= NATURAL_MOST - 0.5;
            // The list's own end and the room its natural node ends on are one end rounded two
            // ways: on the device pixel grid they sit a pixel apart, which is no disagreement. A
            // line the solve measured taller than the height it was kept at leaves the two further
            // apart than that, and the grid is laid out again at its rows.
            let rounded_apart = 1.0 / f64::from(tilo_ui_base::widget::layout::device_scale()) + 0.5;
            if (self.rect.height() - at).abs() < rounded_apart && !past_most {
                if (at - self.natural_end()).abs() > rounded_apart {
                    self.remount = true;
                } else if self.grid.is_some()
                    && self.most.is_none()
                    && (rows_height - extent).abs() < rounded_apart
                {
                    // The grid ends at its last row. Its lines keep fractional
                    // heights but the box lands on device pixels. Leave the
                    // whole wheel step to the page around it.
                    self.viewport.set_viewport(extent);
                }
            }
        }
        if !self.mounted_covers(&self.rows_to_hold()) {
            self.remount = true;
        }
        self.scroll_dirty = false;
    }

    fn draw(&mut self, ctx: &mut tilo_ui_base::draw::DrawCtx<'_>) {
        #[allow(
            unused_variables,
            unused_mut,
            reason = "a draw binds only the parts it uses"
        )]
        let (scene, transform, text_renderer, theme, mut env) = ctx.parts();
        self.paint(&mut tilo_ui_base::draw::DrawCtx::new(
            scene,
            transform,
            text_renderer,
            theme,
            env.clone(),
        ));
    }

    #[allow(
        clippy::too_many_lines,
        reason = "keeps child, scrollbar, reorder, scroll, selection, and keyboard precedence explicit"
    )]
    fn handle_event(&mut self, event: &WindowEvent, ctx: &mut tilo_ui_base::widget::EventCtx<'_>) {
        self.scroll.momentum.set_device_scale(ctx.scale_factor);
        self.scroll.device_scale = ctx.scale_factor;
        if self.route_menu(event, ctx) {
            return;
        }
        if matches!(
            event,
            WindowEvent::MouseWheel { .. }
                | WindowEvent::KeyboardInput { .. }
                | WindowEvent::Touch(_)
                | WindowEvent::MouseInput {
                    state: ElementState::Pressed,
                    ..
                }
        ) && self
            .scroll
            .to
            .take_over(tilo_ui_base::motion::frame_now())
            .is_some()
        {
            if self.returning {
                self.returning = false;
                self.layout_dirty = true;
            }
            self.refresh_anchor();
        }
        if self.handle_scrollbar_event(event, ctx.scale_factor) {
            *ctx.handled = true;
            return;
        }
        if self.route_rename(event, ctx) {
            return;
        }
        match event {
            WindowEvent::CursorLeft { .. } | WindowEvent::Focused(false) => {
                self.groups.release();
                self.update_band_hover();
            }
            WindowEvent::CursorMoved { .. } => self.update_band_hover(),
            _ => {}
        }
        if let Some(cursor) = self.last_cursor
            && match event {
                WindowEvent::MouseInput {
                    state: ElementState::Pressed,
                    button: MouseButton::Left,
                    ..
                } => self.hold_band(cursor),
                WindowEvent::MouseInput {
                    state: ElementState::Released,
                    button: MouseButton::Left,
                    ..
                } => self.release_band(cursor),
                _ => false,
            }
        {
            if matches!(
                event,
                WindowEvent::MouseInput {
                    state: ElementState::Pressed,
                    ..
                }
            ) {
                *ctx.focus_target = Some(ctx.node_id);
            }
            *ctx.handled = true;
            return;
        }
        let taking_press = self.takes_row_press(event);
        let pressed = match event {
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Left,
                ..
            } => {
                let inside = self
                    .last_cursor
                    .is_some_and(|point| self.rect.contains(point));
                self.pressed_row = if inside { self.row_at_cursor() } else { None };
                None
            }
            WindowEvent::MouseInput {
                state: ElementState::Released,
                button: MouseButton::Left,
                ..
            } => self.pressed_row.take(),
            _ => None,
        };
        if !taking_press
            && !self.drag_scroll.is_tracking()
            && !self.reorder.is_tracking()
            && self.pointer_reaches_rows(event, ctx)
        {
            let reached = self.rows_reached(event);
            if let Some(rows) = self.mounted.get_mut(reached) {
                tilo_ui_base::widget::route_to_mounted(
                    rows,
                    |mounted| (&mut mounted.widget, mounted.node),
                    event,
                    ctx,
                );
            }
        }
        if *ctx.handled {
            return;
        }
        match event {
            WindowEvent::CursorMoved { position, .. } => {
                let point = ctx.logical(position);
                self.jump_hovered = self.pill_target().is_some_and(|rect| rect.contains(point));
                if self.reorder.is_tracking() {
                    self.scroll.momentum.stop();
                    self.update_reorder_pointer(point, tilo_process_services::time::now());
                    self.last_tick = Some(tilo_process_services::time::now());
                    *ctx.handled = self.reorder.is_active();
                } else if self.drag_scroll.is_tracking() {
                    let now = tilo_process_services::time::now();
                    let update = self.drag_scroll.update(point.y, now);
                    self.scroll.momentum.stop();
                    if let Some(update) = update {
                        self.set_scroll_offset(update.target_offset);
                        self.last_tick = Some(now);
                        *ctx.handled = true;
                    }
                }
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Left,
                ..
            } if self
                .last_cursor
                .is_some_and(|point| self.rect.contains(point)) =>
            {
                let cursor = self.last_cursor.unwrap_or_default();
                if self.pill_target().is_some_and(|rect| rect.contains(cursor)) {
                    self.jump_pressed = true;
                    *ctx.handled = true;
                    return;
                }
                // The row is the press's target even when the list is built again before the
                // release (a page beside it arriving): the list in its place completes it.
                if let Some((_, carried, rect)) = self.row_press_at_cursor() {
                    self.held_row
                        .press(tilo_ui_controls::pointer_replay::PressAt::one(
                            &carried, rect,
                        ));
                }
                if self.reorder_validator.is_some()
                    && self.reorder_commit.is_some()
                    && let Some((_, key)) = self.row_at_cursor()
                {
                    self.reorder.begin(key, cursor);
                    self.last_tick = Some(tilo_process_services::time::now());
                } else {
                    self.drag_scroll.begin(
                        cursor.y,
                        self.viewport.offset(),
                        tilo_process_services::time::now(),
                    );
                }
                self.scroll.momentum.stop();
                *ctx.focus_target = Some(ctx.node_id);
                *ctx.handled = true;
            }
            WindowEvent::MouseInput {
                state: ElementState::Released,
                button: MouseButton::Left,
                ..
            } => {
                if std::mem::take(&mut self.jump_pressed) {
                    if self.last_cursor.is_some_and(|point| {
                        self.pill_target().is_some_and(|rect| rect.contains(point))
                    }) {
                        self.follow_pill();
                    }
                    *ctx.handled = true;
                    return;
                }
                let over = self.row_press_at_cursor();
                let carried = self
                    .held_row
                    .release(over.as_ref().map(|(_, carried, rect)| {
                        tilo_ui_controls::pointer_replay::PressAt::one(carried, *rect)
                    }));
                if self.reorder.is_tracking() {
                    let source = self.reorder.source().cloned();
                    let active = self.reorder.is_active();
                    if let Some(dropped) = self.reorder.finish() {
                        self.commit_reorder(dropped);
                    } else if !active && let Some(key) = source {
                        self.press_row(key, *ctx.modifiers);
                    }
                    *ctx.handled = true;
                } else if let Some(drag) =
                    self.drag_scroll.finish(tilo_process_services::time::now())
                {
                    if drag.dragged {
                        if self.reduce_motion {
                            self.scroll.momentum.stop();
                        } else {
                            self.scroll.momentum.fling(drag.velocity);
                            self.last_tick = Some(tilo_process_services::time::now());
                        }
                    } else if let Some((_, key)) = self.row_at_cursor() {
                        self.press_row(key, *ctx.modifiers);
                    } else {
                        self.close_open();
                    }
                    *ctx.handled = true;
                } else if let Some((_, key)) = pressed
                    && self.row_at_cursor().is_some_and(|(_, at)| at == key)
                {
                    self.press_row(key, *ctx.modifiers);
                    *ctx.handled = true;
                } else if carried == tilo_ui_controls::pointer_replay::Release::Click(())
                    && let Some((key, ..)) = over
                {
                    // A press the list built before this one took on the same row.
                    self.press_row(key, *ctx.modifiers);
                    *ctx.handled = true;
                }
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Right,
                ..
            } if self.menus.offers_row_menu() => {
                if let (Some((_, key)), Some(point)) = (self.row_at_cursor(), self.last_cursor) {
                    self.open_row_menu(key, point);
                    *ctx.focus_target = Some(ctx.node_id);
                    *ctx.handled = true;
                } else if let Some(point) =
                    self.last_cursor.filter(|point| self.rect.contains(*point))
                    && self.open_context_menu(None, point)
                {
                    *ctx.focus_target = Some(ctx.node_id);
                    *ctx.handled = true;
                }
            }
            WindowEvent::MouseWheel { delta, phase, .. }
                if self
                    .last_cursor
                    .is_some_and(|point| self.rect.contains(point))
                    && !tilo_ui_controls::content_zoom::is_zoom_scroll(event, ctx.modifiers) =>
            {
                self.last_tick = Some(tilo_process_services::time::now());
                *ctx.handled = match self
                    .scroll
                    .momentum
                    .wheel(delta, *phase, self.reduce_motion)
                {
                    WheelStep::Scroll(delta) => {
                        let before = self.viewport.offset();
                        self.scroll_by(delta);
                        let moved = self.viewport.offset() - before;
                        self.scroll.momentum.wheel_applied(delta, moved)
                    }
                    WheelStep::Fling => true,
                    WheelStep::Ignored => false,
                };
                if *ctx.handled {
                    tilo_ui_base::widget::note_view_only_pan();
                }
            }
            WindowEvent::KeyboardInput { event, .. }
                if (self.is_focused || self.mounted.iter().any(|row| row.widget.is_focused()))
                    && event.state == ElementState::Pressed =>
            {
                self.scroll.momentum.stop();
                if event.logical_key == Key::Named(NamedKey::Escape) && self.reorder.cancel() {
                    *ctx.handled = true;
                } else if self.take_menu_key(&event.logical_key, ctx.modifiers.state()) {
                    *ctx.focus_target = Some(ctx.node_id);
                    *ctx.handled = true;
                } else if let Some(movement) =
                    self.tree_move_chord(&event.logical_key, ctx.modifiers.state())
                {
                    let moved = self.move_focused_step(movement);
                    *ctx.handled = moved;
                    if moved
                        && self.is_focused
                        && let Some(node) = self.focused_row_node()
                    {
                        *ctx.focus_target = Some(node);
                    }
                } else if let Some(up) =
                    self.reorder_chord(&event.logical_key, ctx.modifiers.state())
                {
                    let moved = if self.tree.is_some() {
                        self.move_focused_step(if up { TreeMove::Up } else { TreeMove::Down })
                    } else {
                        self.move_focused(up)
                    };
                    *ctx.handled = true;
                    if moved
                        && self.is_focused
                        && let Some(node) = self.focused_row_node()
                    {
                        *ctx.focus_target = Some(node);
                    }
                } else {
                    // A command the focused row declares answers before the list's own keys, so a
                    // plain letter a row names is that row's and no type-ahead, whichever way the
                    // row is drawn. A field in a row that holds the keyboard keeps its keys: the
                    // list is not the one the keyboard is on, and its row's commands wait.
                    let mut answered = false;
                    if self.is_focused
                        && let Some(pressed) = tilo_ui_base::platform::Shortcut::pressed(
                            &event.logical_key,
                            ctx.modifiers.state(),
                            tilo_ui_base::platform::PlatformConventions::default(),
                        )
                        && let Some(row) = self.focused_row_key()
                        && let Some(run) = self.on_row_shortcut.as_mut()
                    {
                        answered = run(&row, &pressed);
                    }
                    if answered {
                        *ctx.handled = true;
                    } else {
                        let toggle = ctx.modifiers.state().control_key()
                            || ctx.modifiers.state().super_key();
                        let extend = ctx.modifiers.state().shift_key();
                        let path = ctx.path.clone();
                        let handled = {
                            let mut edits = ctx.edits();
                            self.on_key(
                                &event.logical_key,
                                toggle,
                                extend,
                                Some(&mut edits),
                                Some(&path as &tilo_ui_base::widget::ModelPath),
                            )
                        };
                        *ctx.handled = handled;
                        if handled && !self.is_focused {
                            *ctx.focus_target = Some(ctx.node_id);
                        }
                    }
                }
            }
            _ => {}
        }
    }

    fn children(&self) -> Vec<&dyn Widget> {
        self.mounted.iter().map(|row| row.widget.as_ref()).collect()
    }

    /// A row is called by its key where the list words its keys: a row still on its way and the
    /// row that arrives in its place are one element of a page, and the rows after it keep theirs.
    fn child_path_name(&self, child_index: usize) -> Option<String> {
        let encode = self.semantic_key.as_ref()?;
        let row = self.mounted.get(child_index)?;
        Some(format!("row[{}]", path_safe(&encode(&row.key))))
    }

    fn for_each_child(&self, visitor: &mut dyn FnMut(&dyn Widget)) {
        for row in &self.mounted {
            visitor(row.widget.as_ref());
        }
    }

    fn for_each_layout_child(&self, visitor: &mut dyn FnMut(&dyn Widget)) -> bool {
        if self.letting_go.is_empty() {
            for row in &self.mounted {
                visitor(row.laid_out_widget());
            }
            return true;
        }
        let mut rows = self
            .mounted
            .iter()
            .map(|row| (row.index, row.laid_out_widget()))
            .chain(
                self.letting_go
                    .iter()
                    .map(|(place, row)| (*place, row.widget.as_ref() as &dyn Widget)),
            )
            .collect::<Vec<_>>();
        rows.sort_by_key(|(place, _)| *place);
        for (_, widget) in rows {
            visitor(widget);
        }
        true
    }

    fn for_each_child_in_clip(&self, visitor: &mut dyn FnMut(&dyn Widget)) {
        for row in self.mounted.get(self.placed_near()).unwrap_or_default() {
            visitor(row.widget.as_ref());
        }
    }

    fn children_mut(&mut self) -> Vec<&mut (dyn Widget + '_)> {
        self.mounted
            .iter_mut()
            .map(|row| row.widget.as_mut() as &mut dyn Widget)
            .collect()
    }

    fn accessibility_represents_child(&self, child_index: usize) -> bool {
        child_index < self.mounted.len()
    }

    fn accessibility_child_path(&self, child_index: usize) -> Option<Vec<usize>> {
        let row = self.mounted.get(child_index)?;
        if !self.handing_controls(row) {
            return None;
        }
        self.mounted_access_ordinal(child_index)
            .map(|ordinal| vec![ordinal])
    }

    fn accessibility_child_node(&self, child_index: usize) -> Option<Vec<usize>> {
        // The row's node stands where the row does within the list's own columns, not where the
        // row widget it publishes for stands between the row's gutters: a page finds it by the
        // place the list gives its children.
        self.mounted_access_ordinal(child_index)
            .map(|ordinal| vec![ordinal])
    }

    fn focus_synthetic_accessibility(&mut self, path: &[usize]) -> bool {
        let [child] = path else {
            return false;
        };
        let Some(index) = (0..self.mounted.len())
            .find(|index| self.mounted_access_ordinal(*index) == Some(*child))
        else {
            return false;
        };
        let Some(key) = self.mounted.get(index).map(|row| row.key.clone()) else {
            return false;
        };
        self.focus_row(key.clone());
        self.select_focused(key.clone(), false);
        if let Some(at) = self.model.index_of(&key) {
            self.scroll_to_index(at);
        }
        true
    }

    fn name(&self) -> &'static str {
        "VirtualList"
    }

    fn test_id(&self) -> Option<&str> {
        self.test_id.as_deref()
    }

    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }

    fn as_any_mut(&mut self) -> Option<&mut dyn std::any::Any> {
        Some(self)
    }

    fn get_rect(&self) -> Rect {
        self.rect
    }

    // Overscan keeps rows mounted past the painted list. Only the part
    // inside its edges is a pointer target or a visible accessibility row.
    fn child_clip_rect(&self) -> Option<Rect> {
        Some(self.drawn())
    }

    fn paint_bounds(&self) -> Rect {
        self.drawn()
    }

    fn follows_end(&self) -> bool {
        self.follow_end
    }

    fn is_focusable(&self) -> bool {
        true
    }

    fn set_focus(&mut self, focused: bool) {
        // Focus leaving the list ends an inline rename, keeping the edit.
        if !focused && self.rename.is_some() {
            self.commit_rename();
        }
        self.is_focused = focused;
    }

    fn is_focused(&self) -> bool {
        self.is_focused
    }

    fn context_menu_anchor(&self) -> Option<Rect> {
        let focus_inside = self.is_focused
            || self
                .mounted
                .iter()
                .any(|row| crate::widget::context_menu_area::focus_within(row.widget.as_ref()));
        if !focus_inside {
            return None;
        }
        let key = self.focused_row_key()?;
        self.row_box(self.model.index_of(&key)?)
    }

    fn touch_claim(&self, point: vello::kurbo::Point) -> tilo_ui_base::interaction::TouchClaim {
        // A list whose rows reorder lifts a row under a held finger, as a pointer press does: the
        // finger then moves it, and a drag before the hold still scrolls.
        if self.reorder_validator.is_some()
            && self.reorder_commit.is_some()
            && self.row_at(point).is_some()
        {
            return tilo_ui_base::interaction::TouchClaim::HoldDrag;
        }
        self.mounted
            .iter()
            .find(|row| row.widget.get_rect().contains(point))
            .map_or(tilo_ui_base::interaction::TouchClaim::Pointer, |row| {
                row.widget.touch_claim(point)
            })
    }

    fn wants_pointer_capture(&self) -> bool {
        self.groups.held().is_some()
            || self.drag_scroll.is_tracking()
            || self.reorder.is_tracking()
            || self.vbar.is_dragging()
            || self
                .overlay_bar
                .as_ref()
                .is_some_and(crate::widget::OverlayScrollbar::is_dragging)
            || self
                .mounted
                .iter()
                .any(|row| row.widget.wants_pointer_capture())
    }

    fn needs_animation_frame(&self) -> bool {
        let now = tilo_ui_base::motion::frame_now();
        self.bar_moving()
            || self.scroll.momentum.is_active()
            || self
                .scroll
                .momentum
                .give_needs_frame(tilo_ui_base::motion::frame_now())
            || self.reveal_in_progress(tilo_ui_base::motion::frame_now())
            || self.growth.iter().any(|(_, growth)| growth.is_moving(now))
            || self.groups.turning()
            || self.row_motion.is_moving(now)
            || self.arrivals.is_moving(now)
            || self.reorder.is_active()
            || self.model.needs_poll()
            || self.rename_animating()
            || self
                .mounted
                .iter()
                .any(|row| row.widget.needs_animation_frame())
    }

    fn take_structure_dirty(&mut self) -> bool {
        let mut dirty = std::mem::take(&mut self.structure_dirty)
            | std::mem::take(&mut self.box_dirty)
            | std::mem::take(&mut self.remount);
        for row in &mut self.mounted {
            dirty |= row.widget.take_structure_dirty();
        }
        dirty
    }

    fn take_structure_change(&mut self) -> tilo_ui_base::widget::StructureChange {
        use tilo_ui_base::widget::StructureChange;
        let mut change = if std::mem::take(&mut self.box_dirty) {
            StructureChange::Rebuild
        } else if (self.structure_dirty || self.remount) && self.layout_node.is_some() {
            StructureChange::Children
        } else {
            StructureChange::None
        };
        for row in &mut self.mounted {
            change = change.join(row.widget.take_structure_change());
        }
        change
    }

    fn collect_damage(&self, regions: &mut Vec<Rect>) {
        regions.extend_from_slice(&self.groups.turn_damage);
        if (self.bar_dirty || self.bar_moving())
            && let Some(track) = self.scrollbar_track()
        {
            regions.push(track);
        }
        let in_motion = self.shown.drawing().is_some_and(|shown| shown.in_motion);
        let shown_changed = match (self.shown.drawing(), self.shown.presented()) {
            (Some(drawing), Some(presented)) => *drawing != *presented,
            (drawing, presented) => drawing.is_some() != presented.is_some(),
        };
        if in_motion {
            regions.push(self.drawn());
            return;
        }
        let now = tilo_ui_base::motion::frame_now();
        let own_redraw =
            self.scroll.momentum.give_needs_frame(now) || self.arrivals.needs_redraw(now);
        match self.shown.compare(self, regions) {
            tilo_ui_base::scroll_copy::Since::Copied => self.collect_row_damage(regions),
            tilo_ui_base::scroll_copy::Since::Still if !shown_changed && !own_redraw => {
                self.collect_row_damage(regions);
            }
            tilo_ui_base::scroll_copy::Since::Still | tilo_ui_base::scroll_copy::Since::Repaint => {
                if shown_changed || (self.needs_redraw() || self.needs_animation_frame()) {
                    regions.push(self.drawn());
                }
            }
        }
    }

    fn needs_redraw(&self) -> bool {
        self.groups.feedback_dirty
            || self.bar_dirty
            || self.bar_moving()
            || self
                .scroll
                .momentum
                .give_needs_frame(tilo_ui_base::motion::frame_now())
            || self
                .arrivals
                .needs_redraw(tilo_ui_base::motion::frame_now())
            || self.rename_needs_redraw()
            || self.menu_needs_redraw()
            || super::defaults::needs_redraw(&|visit| self.for_each_child(visit))
    }

    fn draw_overlay(&mut self, ctx: &mut tilo_ui_base::draw::DrawCtx<'_>) {
        #[allow(
            unused_variables,
            unused_mut,
            reason = "a draw binds only the parts it uses"
        )]
        let (scene, transform, text_renderer, theme, mut env) = ctx.parts();
        super::defaults::draw_overlay(
            self.children_mut(),
            &mut tilo_ui_base::draw::DrawCtx::new(
                scene,
                transform,
                text_renderer,
                theme,
                env.clone(),
            ),
        );
        self.paint_menu(&mut tilo_ui_base::draw::DrawCtx::new(
            scene,
            transform,
            text_renderer,
            theme,
            env.clone(),
        ));
    }

    fn modal_capture(&self) -> Option<Rect> {
        self.menu_capture()
    }

    fn traps_focus(&self) -> bool {
        self.context_menu_is_open()
    }

    fn next_wake_deadline(&self) -> Option<Instant> {
        let bar = self
            .overlay_bar
            .as_ref()
            .and_then(crate::widget::OverlayScrollbar::next_wake_deadline);
        match (self.arrivals_wake(), bar) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }
    }

    fn has_pending_visual_work(&self) -> bool {
        self.arrivals.revealing(tilo_process_services::time::now())
            || super::defaults::has_pending_visual_work(&|visit| {
                tilo_ui_base::widget::Widget::for_each_child(self, visit);
            })
    }

    fn mark_drawn(&mut self) {
        self.bar_dirty = false;
        self.groups.feedback_dirty = false;
        self.shown.present();
        if self.rename.is_some() {
            self.mark_rename_drawn();
        }
        if let Some(menu) = self.menus.owned_mut() {
            menu.menu_drawn();
        }
        for row in &mut self.mounted {
            row.widget.mark_drawn();
        }
    }

    fn is_layout_dirty(&self) -> bool {
        self.layout_dirty
            || self.scroll_dirty
            || !self.growth.is_empty()
            || self.mounted.iter().any(|row| row.widget.is_layout_dirty())
    }

    fn layout_needs_measure(&self) -> bool {
        self.layout_dirty
            || !self.growth.is_empty()
            || self
                .mounted
                .iter()
                .any(|row| row.widget.layout_needs_measure())
    }

    fn layout_info(&self) -> Option<tilo_ui_base::widget::LayoutInfo> {
        let heads_rows = groups::group_of(&*self.model, 0, self.tail_title.as_deref()).is_some();
        Some(tilo_ui_base::widget::LayoutInfo::List(
            tilo_ui_base::widget::ListLayout {
                heads_rows,
                lead: tilo_ui_base::num::f32_of_f64(self.viewport.edges().0),
                // The first row may be ungrouped even when later rows
                // have headings, such as a list ending in a Done section.
                heading_band: (heads_rows || !self.groups.bands.is_empty())
                    .then(|| tilo_ui_base::num::f32_of_f64(self.groups.height)),
                pill: self.pill_layout(),
            },
        ))
    }

    fn accessibility(&self) -> Option<tilo_ui_base::a11y::AccessNode> {
        let enabled = self.is_enabled();
        Some(
            tilo_ui_base::a11y::SharedAccessNode {
                node: self.access_root(enabled),
                children: self.accessibility_children(enabled),
            }
            .into_owned(),
        )
    }

    /// The list's own node, without reading a row: what a walk asking whether the list takes
    /// focus or hides from assistive technology needs of it.
    fn accessibility_root(&self) -> Option<tilo_ui_base::a11y::AccessNode> {
        Some(self.access_root(self.is_enabled()))
    }

    fn accessibility_hidden(&self) -> bool {
        self.access_root(self.is_enabled()).state.hidden
    }

    fn accessibility_shared(&self) -> Option<tilo_ui_base::a11y::SharedAccessNode> {
        let enabled = self.is_enabled();
        Some(tilo_ui_base::a11y::SharedAccessNode {
            node: self.access_root(enabled),
            children: self.accessibility_children(enabled),
        })
    }

    fn perform_semantic_action(
        &mut self,
        target: &str,
        action: &tilo_ui_base::a11y::Action,
        state: &mut tilo_ui_base::widget::Edits<'_>,
        path: &ModelPath,
    ) -> bool {
        self.perform_a11y_action(target, action, state, path)
    }
}

#[path = "virtual_list_a11y.rs"]
mod a11y;

#[path = "virtual_list_arrivals.rs"]
mod arrivals;

#[cfg(test)]
#[path = "virtual_list_arriving_tests.rs"]
mod arriving_tests;

#[cfg(test)]
#[path = "virtual_list_mount_tests.rs"]
mod mount_tests;

#[path = "virtual_list_choosing.rs"]
mod choosing;

#[path = "virtual_list_open.rs"]
mod open;
#[path = "virtual_list_paint.rs"]
mod paint;

#[path = "virtual_list_component.rs"]
pub(crate) mod component;
pub(crate) use component::by_hand;
pub use component::{DescribedList, DescribedRows, ItemRow, ListItemProps, VirtualListProps};

/// `key` as one part of a widget path: the characters that separate a path's parts (`/`, `#`) and
/// the one that escapes them stand as escapes.
fn path_safe(key: &str) -> String {
    key.replace('%', "%25")
        .replace('/', "%2F")
        .replace('#', "%23")
}

/// What a list's tests read of it, without widening what a view builds against.
#[cfg(feature = "test-support")]
impl VirtualRows {
    /// The viewport the rows are placed in.
    #[must_use]
    pub fn test_viewport(&self) -> &SparseVirtualViewport<ListKey> {
        &self.viewport
    }

    /// The headings of the groups the rows stand in, in order.
    #[must_use]
    pub fn test_group_headings(&self) -> Vec<String> {
        self.groups
            .bands
            .iter()
            .map(|band| band.heading.clone())
            .collect()
    }

    /// Where the row at `index` was placed.
    #[must_use]
    pub fn test_row_box(&self, index: usize) -> Option<Rect> {
        self.row_box(index)
    }
}

#[cfg(any(test, feature = "test-support"))]
pub mod test_support {
    #![allow(
        dead_code,
        clippy::expect_used,
        clippy::panic,
        clippy::unwrap_used,
        clippy::wildcard_imports,
        reason = "shared test-support helpers"
    )]
    use super::*;
    use automerge::AutoCommit;
    use std::cell::{Cell, RefCell};
    use std::collections::HashMap;
    use std::rc::Rc;
    use taffy::{NodeId, Style, TaffyTree};
    use tilo_ui_base::theme::Theme;
    use tilo_ui_base::widget::{Element, TaffyTreeExt, Widget};
    use tilo_ui_controls::testing::Dispatch;
    use vello::kurbo::Rect;
    use winit::event::{ElementState, MouseButton, WindowEvent};

    /// A row that opens in its place, over `inner`: what a tree's row draws for an item.
    pub fn row_open(
        inner: tilo_ui_base::widget::Element,
        tree: bool,
    ) -> tilo_ui_base::widget::Element {
        Box::new(super::open::RowOpen::new(inner, tree))
    }
    pub fn lay_out<M: ListModel + 'static>(
        list: &mut VirtualList<M>,
        width: f32,
    ) -> (TaffyTree<()>, NodeId) {
        let doc = AutoCommit::new();
        list.sync(&doc, &automerge::ROOT);
        let height = px(list.fixed_height);
        crate::test_support::lay_out_in(list, width, height)
    }
    pub fn cursor(y: f64) -> WindowEvent {
        tilo_ui_base::synthetic_input::cursor_moved(20.0, y)
    }
    pub fn left(state: ElementState) -> WindowEvent {
        tilo_ui_base::synthetic_input::mouse_input(state, MouseButton::Left)
    }
    pub fn dispatch<M: ListModel + 'static>(
        list: &mut VirtualList<M>,
        event: &WindowEvent,
        taffy: &TaffyTree<()>,
        node: NodeId,
    ) -> bool {
        Dispatch::new()
            .layout(taffy, node)
            .send(list, event)
            .handled
    }
    pub fn click_row(
        list: &mut VirtualList<VecListModel<u32, u32>>,
        key: u32,
        modifiers: winit::keyboard::ModifiersState,
    ) {
        let (taffy, node) = lay_out(list, 300.0);
        let at = list.row_rect(&key).expect("the row is placed").center();
        let dispatch = |list: &mut VirtualList<VecListModel<u32, u32>>, event: &WindowEvent| {
            Dispatch::new()
                .modifiers(modifiers)
                .layout(&taffy, node)
                .send(list, event)
        };
        dispatch(
            list,
            &WindowEvent::CursorMoved {
                device_id: winit::event::DeviceId::dummy(),
                position: (at.x, at.y).into(),
            },
        );
        dispatch(list, &tilo_ui_base::synthetic_input::mouse_press());
        dispatch(list, &tilo_ui_base::synthetic_input::mouse_release());
    }
    pub fn plain_rows(count: u32) -> VirtualList<VecListModel<u32, u32>> {
        VirtualList::from_items(
            (0..count).collect(),
            40.0,
            |item| *item,
            |item, _, _| {
                Box::new(tilo_ui_controls::widget::Text::new(&format!("row {item}"))) as Element
            },
        )
        .unwrap()
        .with_viewport_height(200.0)
    }
    pub fn right_click_row<M>(list: &mut VirtualList<M>, row: usize)
    where
        M: ListModel + 'static,
    {
        use winit::event::{ElementState, MouseButton};
        let (taffy, node) = lay_out(list, 300.0);
        let at = list.rect.y0
            + list.viewport.item_view_top(row).unwrap()
            + list.viewport.item_height(row).unwrap() / 2.0;
        let press =
            tilo_ui_base::synthetic_input::mouse_input(ElementState::Pressed, MouseButton::Right);
        tilo_ui_controls::widget::context_menu::note_input(&press);
        dispatch(list, &cursor(at), &taffy, node);
        dispatch(list, &press, &taffy, node);
        dispatch(
            list,
            &tilo_ui_base::synthetic_input::mouse_input(ElementState::Released, MouseButton::Right),
            &taffy,
            node,
        );
    }
    pub fn exported(
        nodes: &[(accesskit::NodeId, accesskit::Node)],
        id: accesskit::NodeId,
    ) -> accesskit::Node {
        nodes
            .iter()
            .find(|(each, _)| *each == id)
            .map(|(_, node)| node.clone())
            .unwrap_or_else(|| panic!("no node {id:?} in the export"))
    }
    pub fn inside(
        nodes: &[(accesskit::NodeId, accesskit::Node)],
        id: accesskit::NodeId,
    ) -> Vec<(accesskit::NodeId, accesskit::Node)> {
        let mut out = Vec::new();
        let mut frontier = vec![id];
        while let Some(next) = frontier.pop() {
            for child in exported(nodes, next).children() {
                out.push((*child, exported(nodes, *child)));
                frontier.push(*child);
            }
        }
        out
    }
    pub fn named(
        nodes: &[(accesskit::NodeId, accesskit::Node)],
        role: accesskit::Role,
        label: &str,
    ) -> (accesskit::NodeId, accesskit::Node) {
        nodes
            .iter()
            .find(|(_, node)| node.role() == role && node.label() == Some(label))
            .cloned()
            .unwrap_or_else(|| panic!("no {role:?} named {label:?}"))
    }
    pub fn within(within: accesskit::Rect, covered: accesskit::Rect) -> bool {
        covered.x0 >= within.x0
            && covered.y0 >= within.y0
            && covered.x1 <= within.x1
            && covered.y1 <= within.y1
    }
    pub struct HugeList {
        pub count: usize,
    }
    impl ListModel for HugeList {
        type Key = u64;

        fn len(&self) -> usize {
            self.count
        }

        fn key_at(&self, index: usize) -> Option<Self::Key> {
            (index < self.count)
                .then(|| u64::try_from(index).ok())
                .flatten()
        }

        fn index_of(&self, key: &Self::Key) -> Option<usize> {
            usize::try_from(*key)
                .ok()
                .filter(|index| *index < self.count)
        }
    }
    pub struct SharedOrder {
        pub keys: Rc<RefCell<Vec<u64>>>,
    }
    impl ListModel for SharedOrder {
        type Key = u64;

        fn len(&self) -> usize {
            self.keys.borrow().len()
        }

        fn key_at(&self, index: usize) -> Option<Self::Key> {
            self.keys.borrow().get(index).copied()
        }

        fn index_of(&self, key: &Self::Key) -> Option<usize> {
            self.keys
                .borrow()
                .iter()
                .position(|candidate| candidate == key)
        }
    }
    pub struct PagedList {
        pub count: usize,
        pub states: Rc<RefCell<HashMap<usize, u8>>>,
        pub requests: Rc<RefCell<Vec<Range<usize>>>>,
        pub changed: Rc<Cell<bool>>,
        pub pending: Rc<Cell<bool>>,
    }
    impl ListModel for PagedList {
        type Key = u64;

        fn len(&self) -> usize {
            self.count
        }

        fn key_at(&self, index: usize) -> Option<Self::Key> {
            (index < self.count)
                .then(|| u64::try_from(index).ok())
                .flatten()
        }

        fn index_of(&self, key: &Self::Key) -> Option<usize> {
            usize::try_from(*key)
                .ok()
                .filter(|index| *index < self.count)
        }

        fn row_state(&self, index: usize) -> Arrival<(), &str> {
            match self.states.borrow().get(&index).copied() {
                Some(1) => Arrival::Ready(()),
                Some(2) => Arrival::Failed("Fetch failed"),
                _ => Arrival::local(),
            }
        }

        fn request_range(&mut self, range: Range<usize>, _open: Option<&u64>) {
            self.requests.borrow_mut().push(range);
        }

        fn poll_changed(&mut self) -> bool {
            self.changed.replace(false)
        }

        fn needs_poll(&self) -> bool {
            self.pending.get()
        }
    }
    #[tilo_ui_base::component::not_a_component(framework, "a test's row that counts its presses")]
    pub struct ProbeRow {
        pub label: String,
        pub height: f32,
        pub consumes_press: bool,
        pub presses: Rc<Cell<usize>>,
        pub rect: Rect,
        pub trailing_actions: bool,
    }
    impl ProbeRow {
        pub fn new(
            label: impl Into<String>,
            height: f32,
            consumes_press: bool,
            presses: Rc<Cell<usize>>,
        ) -> Self {
            Self {
                label: label.into(),
                height,
                consumes_press,
                presses,
                rect: Rect::ZERO,
                trailing_actions: false,
            }
        }
    }
    impl crate::widget::RowActionRects for ProbeRow {
        fn row_action_rects(&self) -> Vec<Rect> {
            if !self.trailing_actions {
                return Vec::new();
            }
            let side = self.rect.height().min(20.0) - 4.0;
            let cy = self.rect.center().y;
            (0..2_u32)
                .map(|nth| {
                    let right = self.rect.x1 - 2.0 - f64::from(1 - nth) * (side + 2.0);
                    Rect::new(right - side, cy - side / 2.0, right, cy + side / 2.0)
                })
                .collect()
        }
    }
    impl Widget for ProbeRow {
        tilo_ui_base::provides!(dyn crate::widget::RowActionRects);

        fn build_layout(
            &mut self,
            taffy: &mut TaffyTree<()>,
            _theme: &Theme,
            node_map: &mut HashMap<NodeId, *mut dyn Widget>,
        ) -> NodeId {
            let style = Style {
                size: Size {
                    width: percent(1.0_f32),
                    height: Dimension::length(self.height),
                },
                ..Default::default()
            };
            taffy.widget_leaf(style, node_map, self)
        }

        tilo_ui_base::rect_geometry!();

        fn handle_event(
            &mut self,
            event: &WindowEvent,
            ctx: &mut tilo_ui_base::widget::EventCtx<'_>,
        ) {
            if self.consumes_press
                && matches!(
                    event,
                    WindowEvent::MouseInput {
                        state: ElementState::Pressed,
                        button: MouseButton::Left,
                        ..
                    }
                )
            {
                self.presses.set(self.presses.get().saturating_add(1));
                *ctx.handled = true;
            }
        }

        fn name(&self) -> &'static str {
            "ProbeRow"
        }

        fn accessibility(&self) -> Option<tilo_ui_base::a11y::AccessNode> {
            Some(
                tilo_ui_base::a11y::AccessNode::new(tilo_ui_base::a11y::Role::Button)
                    .with_name(&self.label),
            )
        }
    }
    /// A closed row of 20 px that grows to 120 px while it stands open, and reports what it is told.
    pub fn list(opened: Rc<RefCell<Vec<u64>>>) -> VirtualList<Opens> {
        VirtualList::with_selection_delegate(
            Opens {
                rows: (0..6_u64).collect(),
            },
            20.0,
            move |_, _, key, build| {
                let height = if build.expanded { 120.0 } else { 20.0 };
                Box::new(ProbeRow::new(
                    format!("row {key}"),
                    height,
                    false,
                    Rc::new(Cell::new(0)),
                )) as Element
            },
        )
        .with_viewport_height(200.0)
        .on_activate(move |key| opened.borrow_mut().push(key))
    }
    pub fn heard_list() -> (VirtualList<Opens>, Rc<RefCell<Vec<u64>>>, Rc<Cell<usize>>) {
        let opens: Rc<RefCell<Vec<u64>>> = Rc::new(RefCell::new(Vec::new()));
        let closes = Rc::new(Cell::new(0));
        let list = VirtualList::with_selection_delegate(
            Opens {
                rows: (0..6_u64).collect(),
            },
            20.0,
            |_, _, key, build| {
                let height = if build.expanded { 120.0 } else { 20.0 };
                Box::new(ProbeRow::new(
                    format!("row {key}"),
                    height,
                    false,
                    Rc::new(Cell::new(0)),
                )) as Element
            },
        )
        .with_viewport_height(200.0);
        let (heard, shut) = (Rc::clone(&opens), Rc::clone(&closes));
        let list = list
            .on_opened(move |key| heard.borrow_mut().push(key))
            .on_closed(move || shut.set(shut.get() + 1));
        (list, opens, closes)
    }
    pub fn renamed_list() -> (VirtualList<Renamed>, Rc<RefCell<Vec<u64>>>, Rc<Cell<usize>>) {
        let rows: Rc<RefCell<Vec<u64>>> = Rc::new(RefCell::new((0..6_u64).collect()));
        let closes = Rc::new(Cell::new(0));
        let shut = Rc::clone(&closes);
        let list = VirtualList::with_selection_delegate(
            Renamed {
                rows: Rc::clone(&rows),
            },
            20.0,
            |_, _, key, build| {
                let height = if build.expanded { 120.0 } else { 20.0 };
                Box::new(ProbeRow::new(
                    format!("row {key}"),
                    height,
                    false,
                    Rc::new(Cell::new(0)),
                )) as Element
            },
        )
        .with_viewport_height(200.0)
        .on_closed(move || shut.set(shut.get() + 1));
        (list, rows, closes)
    }
    pub fn opening_list() -> VirtualList<Opens> {
        VirtualList::with_selection_delegate(
            Opens {
                rows: (0..6_u64).collect(),
            },
            20.0,
            |_, _, key, build| {
                let document: Element = Box::new(ProbeRow::new(
                    format!("row {key}"),
                    120.0,
                    false,
                    Rc::new(Cell::new(0)),
                ));
                if build.expanded {
                    Box::new(super::open::RowOpen::new(document, false)) as Element
                } else {
                    document
                }
            },
        )
        .with_viewport_height(200.0)
    }
    pub fn document(saved: Rc<Cell<usize>>, done: tilo_ui_base::LocalState<bool>) -> Element {
        use tilo_ui_controls::{
            widget::Button, widget::Checkbox, widget::Column, widget::TextInput,
        };
        Box::new(
            Column::new()
                .push(Box::new(
                    TextInput::new(Vec::new())
                        .with_text_role(tilo_ui_base::tokens::TextRole::Title)
                        .with_id("title")
                        .with_accessible_name("Title")
                        .with_initial_value("Ring the plumber"),
                ))
                .push(Box::new(
                    TextInput::new(Vec::new())
                        .with_id("notes")
                        .multiline(true)
                        .with_accessible_name("Notes")
                        .with_initial_value("The tap drips"),
                ))
                .push(Box::new(
                    Checkbox::from_state(&done).with_accessible_name("Done"),
                ))
                .push(Box::new(
                    Button::new("save", "Save").on_open(move || saved.set(saved.get() + 1)),
                )),
        )
    }
    pub fn documented_list(
        saved: Rc<Cell<usize>>,
        done: tilo_ui_base::LocalState<bool>,
    ) -> VirtualList<Opens> {
        VirtualList::with_selection_delegate(
            Opens {
                rows: (0..6_u64).collect(),
            },
            20.0,
            move |_, _, key, build| {
                if build.expanded {
                    Box::new(super::open::RowOpen::new(
                        document(Rc::clone(&saved), done.clone()),
                        false,
                    )) as Element
                } else {
                    Box::new(ProbeRow::new(
                        format!("row {key}"),
                        20.0,
                        false,
                        Rc::new(Cell::new(0)),
                    )) as Element
                }
            },
        )
        .with_viewport_height(400.0)
    }
    pub struct Opens {
        pub rows: Vec<u64>,
    }
    impl ListModel for Opens {
        type Key = u64;

        fn len(&self) -> usize {
            self.rows.len()
        }

        fn key_at(&self, index: usize) -> Option<u64> {
            self.rows.get(index).copied()
        }

        fn index_of(&self, key: &u64) -> Option<usize> {
            self.rows.iter().position(|row| row == key)
        }

        fn opens_in_place(&self, index: usize) -> bool {
            index.is_multiple_of(2)
        }
    }
    pub struct Renamed {
        pub rows: Rc<RefCell<Vec<u64>>>,
    }
    impl ListModel for Renamed {
        type Key = u64;

        fn len(&self) -> usize {
            self.rows.borrow().len()
        }

        fn key_at(&self, index: usize) -> Option<u64> {
            self.rows.borrow().get(index).copied()
        }

        fn index_of(&self, key: &u64) -> Option<usize> {
            self.rows.borrow().iter().position(|row| row == key)
        }

        fn opens_in_place(&self, index: usize) -> bool {
            index.is_multiple_of(2)
        }
    }
    pub fn nested() -> VirtualList<Nested> {
        let model = Nested {
            keys: vec![0, 1, 2, 3, 4],
            parents: HashMap::from([(1, 0), (2, 1), (4, 0)]),
            groups: HashMap::new(),
        };
        VirtualList::new(model, 20.0, |_, _, key| {
            Box::new(ProbeRow::new(
                key.to_string(),
                20.0,
                false,
                Rc::new(Cell::new(0)),
            ))
        })
        .with_viewport_height(200.0)
    }
    pub fn shape(
        list: &VirtualList<Nested>,
        marks: &TreeMarks<u64>,
    ) -> Vec<(u64, u32, bool, bool)> {
        (0..list.model.len())
            .map(|index| {
                let key = list.model().key_at(index).expect("every row has a key");
                (
                    key,
                    marks.depth(&key),
                    marks.is_branch(&key),
                    marks.is_nested(&key),
                )
            })
            .collect()
    }
    pub fn press<M: ListModel + 'static>(
        list: &mut VirtualList<M>,
        x: f64,
        y: f64,
        taffy: &TaffyTree<()>,
        node: NodeId,
    ) {
        let at = tilo_ui_base::synthetic_input::cursor_moved(x, y);
        let _ = Dispatch::new().layout(taffy, node).send(list, &at);
        for state in [ElementState::Pressed, ElementState::Released] {
            let event = tilo_ui_base::synthetic_input::mouse_input(state, MouseButton::Left);
            let _ = Dispatch::new().layout(taffy, node).send(list, &event);
        }
    }
    pub fn stands_under(parents: &HashMap<u64, u64>, key: u64, ancestor: u64) -> bool {
        let mut cursor = key;
        for _ in 0..64 {
            let Some(parent) = parents.get(&cursor).copied() else {
                return false;
            };
            if parent == ancestor {
                return true;
            }
            cursor = parent;
        }
        false
    }
    pub fn land(model: &mut Movable, dropped: ReorderDrop<u64>) -> bool {
        if dropped.source == dropped.target.key {
            return false;
        }
        let Some(from) = model.index_of(&dropped.source) else {
            return false;
        };
        if model.index_of(&dropped.target.key).is_none() {
            return false;
        }
        let parent = match dropped.target.placement {
            DropPlacement::Inside => Some(dropped.target.key),
            DropPlacement::Before | DropPlacement::After => {
                model.parents.get(&dropped.target.key).copied()
            }
        };
        model.keys.remove(from);
        let at = model.index_of(&dropped.target.key).unwrap_or_default();
        let into = match dropped.target.placement {
            DropPlacement::Before => at,
            DropPlacement::Inside => {
                let mut into = at.saturating_add(1);
                while into < model.keys.len()
                    && stands_under(&model.parents, model.keys[into], dropped.target.key)
                {
                    into = into.saturating_add(1);
                }
                into
            }
            DropPlacement::After => at.saturating_add(1),
        };
        model
            .keys
            .insert(into.min(model.keys.len()), dropped.source);
        match parent {
            Some(parent) => {
                model.parents.insert(dropped.source, parent);
            }
            None => {
                model.parents.remove(&dropped.source);
            }
        }
        true
    }
    pub fn movable(keys: Vec<u64>, parents: &[(u64, u64)]) -> VirtualList<Movable> {
        let model = Movable {
            labels: keys
                .iter()
                .map(|key| (*key, format!("row {key}")))
                .collect(),
            keys: keys.clone(),
            parents: parents.iter().copied().collect(),
            takes_children: keys.into_iter().collect(),
        };
        VirtualList::new(model, 20.0, |_, _, key| {
            Box::new(ProbeRow::new(
                key.to_string(),
                20.0,
                false,
                Rc::new(Cell::new(0)),
            ))
        })
        .with_viewport_height(200.0)
    }
    pub fn send<M: ListModel + 'static>(
        list: &mut VirtualList<M>,
        event: &WindowEvent,
        laid_out: (&TaffyTree<()>, NodeId),
    ) -> bool {
        Dispatch::new()
            .layout(laid_out.0, laid_out.1)
            .send(list, event)
            .handled
    }
    pub fn send_with<M: ListModel + 'static>(
        list: &mut VirtualList<M>,
        event: &WindowEvent,
        modifiers: winit::keyboard::ModifiersState,
        laid_out: (&TaffyTree<()>, NodeId),
    ) -> bool {
        Dispatch::new()
            .modifiers(modifiers)
            .layout(laid_out.0, laid_out.1)
            .send(list, event)
            .handled
    }
    pub fn composed_at<'a>(
        node: &'a crate::composition::Composed,
        widget: &str,
    ) -> Vec<&'a crate::composition::Composed> {
        let mut found: Vec<&crate::composition::Composed> = node
            .children
            .iter()
            .flat_map(|child| composed_at(child, widget))
            .collect();
        if node.widget == widget {
            found.insert(0, node);
        }
        found
    }
    /// The row saying `text`: the list item that owns the words, not an outer row that holds it too.
    pub fn row_named<'a>(
        root: &'a crate::composition::Composed,
        text: &str,
    ) -> Option<&'a crate::composition::Composed> {
        composed_at(root, "ListRow").into_iter().find(|row| {
            row.semantics.as_ref().is_some_and(|access| {
                access.nodes().into_iter().any(|said| {
                    said.name.as_deref() == Some(text) || said.value.as_deref() == Some(text)
                })
            })
        })
    }
    /// A model whose rows name the row they stand under, as a list of subtasks does: the rows keep
    /// the model's order, and a parent need not be the row above. `groups` are the headings its rows
    /// stand under, as a list of tasks grouped by the day each is due is.
    pub struct Nested {
        pub keys: Vec<u64>,
        pub parents: HashMap<u64, u64>,
        pub groups: HashMap<u64, String>,
    }
    impl ListModel for Nested {
        type Key = u64;

        fn len(&self) -> usize {
            self.keys.len()
        }

        fn key_at(&self, index: usize) -> Option<u64> {
            self.keys.get(index).copied()
        }

        fn index_of(&self, key: &u64) -> Option<usize> {
            self.keys.iter().position(|candidate| candidate == key)
        }

        fn group_at(&self, index: usize) -> Option<RowGroup> {
            let key = self.key_at(index)?;
            self.groups
                .get(&key)
                .map(|heading| RowGroup::heading(heading.clone()))
        }

        fn tree_at(&self, index: usize) -> Option<TreeRow<u64>> {
            let key = self.key_at(index)?;
            let parent = self
                .parents
                .get(&key)
                .copied()
                .filter(|parent| self.keys.contains(parent));
            Some(TreeRow {
                parent,
                depth: None,
                above: None,
            })
        }
    }
    pub struct Movable {
        pub keys: Vec<u64>,
        pub parents: HashMap<u64, u64>,
        pub labels: HashMap<u64, String>,
        pub takes_children: HashSet<u64>,
    }
    impl ListModel for Movable {
        type Key = u64;

        fn len(&self) -> usize {
            self.keys.len()
        }

        fn key_at(&self, index: usize) -> Option<u64> {
            self.keys.get(index).copied()
        }

        fn index_of(&self, key: &u64) -> Option<usize> {
            self.keys.iter().position(|candidate| candidate == key)
        }

        fn label(&self, index: usize) -> Option<String> {
            self.labels.get(&self.key_at(index)?).cloned()
        }

        fn tree_at(&self, index: usize) -> Option<TreeRow<u64>> {
            let key = self.key_at(index)?;
            let parent = self
                .parents
                .get(&key)
                .copied()
                .filter(|parent| self.keys.contains(parent));
            Some(TreeRow {
                parent,
                depth: None,
                above: None,
            })
        }

        fn accepts_children(&self, index: usize) -> bool {
            self.key_at(index)
                .is_some_and(|key| self.takes_children.contains(&key))
        }
    }
    pub struct OpenableTree {
        pub keys: Vec<u64>,
        pub parents: HashMap<u64, u64>,
    }
    impl ListModel for OpenableTree {
        type Key = u64;

        fn len(&self) -> usize {
            self.keys.len()
        }

        fn key_at(&self, index: usize) -> Option<u64> {
            self.keys.get(index).copied()
        }

        fn index_of(&self, key: &u64) -> Option<usize> {
            self.keys.iter().position(|candidate| candidate == key)
        }

        fn tree_at(&self, index: usize) -> Option<TreeRow<u64>> {
            let key = self.key_at(index)?;
            Some(TreeRow {
                parent: self.parents.get(&key).copied(),
                depth: None,
                above: None,
            })
        }

        fn opens_in_place(&self, _index: usize) -> bool {
            true
        }
    }
    /// [`Nested`] whose first row is still on its way until `ready` says it arrived.
    pub struct ArrivingNested {
        pub rows: Nested,
        pub ready: Rc<Cell<bool>>,
    }
    impl ListModel for ArrivingNested {
        type Key = u64;

        fn len(&self) -> usize {
            self.rows.len()
        }

        fn key_at(&self, index: usize) -> Option<u64> {
            self.rows.key_at(index)
        }

        fn index_of(&self, key: &u64) -> Option<usize> {
            self.rows.index_of(key)
        }

        fn tree_at(&self, index: usize) -> Option<TreeRow<u64>> {
            self.rows.tree_at(index)
        }

        fn row_state(&self, index: usize) -> Arrival<(), &str> {
            if index == 0 && !self.ready.get() {
                Arrival::Pending {
                    from: tilo_ui_base::arriving::Source::Remote,
                }
            } else {
                Arrival::Ready(())
            }
        }
    }
}

#[cfg(test)]
#[path = "virtual_list_open_tests.rs"]
mod open_tests;
#[cfg(test)]
#[path = "virtual_list_tests.rs"]
mod tests;
#[cfg(test)]
#[path = "virtual_list_tree_tests.rs"]
mod tree_tests;
