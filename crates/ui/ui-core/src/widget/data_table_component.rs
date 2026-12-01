//! [`DataTable`] as a described component: columns and rows as parts, each row holding its cells' text
//! by the column it belongs to, or a control in a column of controls, and selecting or activating a
//! row reported with the resource or the value it stands for. Rows a loop gives are rendered by the
//! host as the table shows them, so a table over a hundred million rows builds the rows in view.

use std::cell::RefCell;
use std::collections::HashMap;
use std::ops::Range;
use std::rc::Rc;

use crate::widget::data_table::{ColumnDef, ColumnWidth, DataTable, TableModel, TableModelChange};
use tilo_ui_base::arriving::Arrival;
use tilo_ui_base::selection::SelectionModel;
use tilo_ui_base::text_render::TextKind;
use tilo_ui_base::widget::{Element, Widget};
use tilo_ui_base::{
    component::Accepts, component::Component, component::Described, component::Event,
    component::PartType, component::ResourceId, component::SharedRows, component::Source,
    component::Value,
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TableColumnWidth {
    #[default]
    Auto,
    Flex,
    Fixed,
}

tilo_ui_base::choice!(TableColumnWidth, "TableColumnWidth", {
    Auto => "auto",
    Flex => "flex",
    Fixed => "fixed",
});

/// One column of a table: what it is called, how wide it is, and how its cells read.
#[derive(Clone, Component, Debug, Default, PartialEq)]
#[component(name = "DataTableColumn", role = "Cell", label = "header")]
pub struct DataTableColumnProps {
    /// What the column is called, as its header, and the key its cells are held under in a row.
    #[component(required, positional)]
    pub header: String,
    /// How wide it is: as wide as its content, one share of the spare width, or `pixels` wide.
    pub width: Option<TableColumnWidth>,
    /// Its width in pixels, when `width` is `fixed`.
    pub pixels: Option<f64>,
    /// How its cells read: prose unless said.
    pub kind: Option<TextKind>,
    /// How many lines a cell's text wraps to before it is elided; the row grows to hold them.
    pub lines: Option<i64>,
    /// Whether pressing its header sorts the table by it.
    pub sortable: bool,
    /// Which columns give way first when the table is narrow: `0` never hides, higher numbers hide before
    /// lower ones.
    pub priority: i64,
    /// What an empty cell reads as, dimmed.
    pub absent: Option<String>,
    /// Its cells hold controls (a button that acts on the row) rather than text: each cell's
    /// `control` is built as its row is shown.
    pub controls: bool,
}

/// One cell of a row: what its column reads in this row.
#[derive(Clone, Component, Default, PartialEq)]
#[component(name = "DataTableCell", role = "Cell")]
pub struct DataTableCellProps {
    /// The header of the column it stands under.
    #[component(required, positional)]
    pub column: String,
    /// What it reads: absent (dimmed) when not given. In a column of controls it is what the cell
    /// says to assistive technology beside its control.
    pub value: Option<String>,
    /// The control the cell holds, in a column of controls (`controls`): built when its row is
    /// shown, so each row's control is its own and acts on its own row.
    #[component(part)]
    pub control: CellControl,
}

/// Whether a cell holds a control: the control itself is built from the row when the table shows
/// it, never kept with the row's text.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CellControl {
    held: bool,
}

impl CellControl {
    /// Whether the cell holds a control.
    #[must_use]
    pub fn held(&self) -> bool {
        self.held
    }
}

impl PartType for CellControl {
    const MANY: bool = false;

    fn accepts() -> Accepts {
        Accepts::View
    }

    fn fill(&mut self, source: &mut dyn Source, part: &str) -> Result<(), String> {
        self.held = source.holds(part);
        Ok(())
    }
}

/// One row of a table: the resource or the value it stands for, and the cells its columns read in it.
#[derive(Clone, Component, Default)]
#[component(name = "DataTableRow", role = "Row", presents = "item")]
pub struct DataTableRowProps {
    /// The row's key as its host names it: where its cells' controls are read from.
    #[component(key)]
    pub key: String,
    /// The resource the row stands for: its stable key, and what selecting or activating it reports.
    #[component(positional)]
    pub item: Option<ResourceId>,
    /// What the row stands for when it stands for no resource of the workspace (a row of a
    /// database, a line of a log): its stable key, what the table's `select_value` and
    /// `activate_value` report of it, and what its `chosen_values` names it by.
    pub value: Option<String>,
    /// The cells, in the order of the table's columns.
    #[component(part(default))]
    pub cells: Vec<DataTableCellProps>,
}

impl DataTableRowProps {
    /// What the row stands for: the resource's id, or its value.
    #[must_use]
    pub fn identity(&self) -> Option<&str> {
        self.item
            .as_ref()
            .map(|item| item.0.as_str())
            .or(self.value.as_deref())
    }

    /// What pressing the row reports of it: the resource it shows, or none for a row of a value.
    fn reported(&self) -> Option<Value> {
        self.item
            .as_ref()
            .map(|item| Value::Resource(item.0.clone()))
    }

    #[must_use]
    pub fn cell(&self, header: &str) -> Option<&str> {
        self.cells
            .iter()
            .find(|cell| cell.column == header)
            .and_then(|cell| cell.value.as_deref())
    }
}

impl PartialEq for DataTableRowProps {
    fn eq(&self, other: &Self) -> bool {
        self.item == other.item && self.value == other.value && self.cells == other.cells
    }
}

/// The rows of a table: given whole, or rendered by a host as the table shows them.
#[derive(Default)]
pub struct TableRows {
    held: RowsHeld,
}

#[derive(Default)]
enum RowsHeld {
    #[default]
    Nothing,
    /// Rows a host renders as they are shown.
    Rendered(SharedRows),
    /// Rows given whole, in order.
    Given(Vec<DataTableRowProps>),
}

impl PartType for TableRows {
    const MANY: bool = true;

    fn accepts() -> Accepts {
        Accepts::Component(DataTableRowProps::NAME.into())
    }

    fn fill(&mut self, source: &mut dyn Source, part: &str) -> Result<(), String> {
        if let Some(rows) = source.rows(part) {
            self.held = RowsHeld::Rendered(rows);
            return Ok(());
        }
        let mut rows = Vec::new();
        source.components(part, &mut |child| {
            let row = DataTableRowProps::from_source(child).map_err(|error| error.to_string())?;
            // A control is built from its row each time the row is shown, which a row given
            // once cannot be: controls stand in rows a loop gives.
            if row.cells.iter().any(|cell| cell.control.held()) {
                return Err(format!(
                    "the row `{}` holds a control in a cell: a table's controls stand in rows a \
                     loop gives",
                    row.key
                ));
            }
            rows.push(row);
            Ok(())
        })?;
        self.held = RowsHeld::Given(rows);
        Ok(())
    }
}

impl TableRows {
    /// The rows given whole, in order: empty for rows a host renders.
    #[must_use]
    pub fn given(&self) -> &[DataTableRowProps] {
        match &self.held {
            RowsHeld::Given(rows) => rows,
            RowsHeld::Nothing | RowsHeld::Rendered(_) => &[],
        }
    }

    /// Rows a host renders as the table shows them, for a test.
    #[cfg(any(test, feature = "test-support"))]
    #[must_use]
    pub fn rendered(rows: SharedRows) -> Self {
        Self {
            held: RowsHeld::Rendered(rows),
        }
    }

    fn host(&self) -> Option<&SharedRows> {
        match &self.held {
            RowsHeld::Rendered(rows) => Some(rows),
            RowsHeld::Nothing | RowsHeld::Given(_) => None,
        }
    }
}

/// The rows a host renders as a table's model: each row read as the host renders it, and asked for
/// by the range the table shows.
struct HostModel {
    rows: SharedRows,
    /// The rows read, by their place: the ones the host rendered for the range shown.
    read: HashMap<usize, DataTableRowProps>,
    /// The same rows, as the table's presses read them to say which row they landed on.
    pressed: Rc<RefCell<HashMap<usize, DataTableRowProps>>>,
    /// The host's key of each row key the table was given, so the table finds the row again.
    keys: RefCell<HashMap<u64, String>>,
    /// The range the table shows now.
    shown: Range<usize>,
}

fn key_of(key: &str) -> u64 {
    use std::hash::{Hash as _, Hasher as _};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    key.hash(&mut hasher);
    hasher.finish()
}

impl HostModel {
    /// How many rows the host lists, and the key of each row in the range shown.
    fn shown_keys(&self) -> (usize, Vec<Option<String>>) {
        let Ok(rows) = self.rows.try_borrow() else {
            return (0, Vec::new());
        };
        let keys = self.shown.clone().map(|index| rows.key_at(index)).collect();
        (rows.len(), keys)
    }

    /// Read again the rows of the range shown the host has rendered, and forget the others.
    fn read_shown(&mut self) {
        let Ok(mut rows) = self.rows.try_borrow_mut() else {
            return;
        };
        let read = &mut self.read;
        read.retain(|index, _| self.shown.contains(index));
        for index in self.shown.clone() {
            let Some(key) = rows.key_at(index) else {
                continue;
            };
            if !rows.rendered(&key) {
                read.remove(&index);
                continue;
            }
            let mut found = None;
            let answer = rows.read_props(&key, &mut |source| {
                found = Some(
                    DataTableRowProps::from_source(source).map_err(|error| error.to_string())?,
                );
                Ok(())
            });
            match (answer, found) {
                (Ok(true), Some(row)) => {
                    read.insert(index, row);
                }
                (Err(error), _) => {
                    tracing::warn!(%error, key, "a row of the table did not read");
                }
                _ => {}
            }
        }
        drop(rows);
        self.pressed.borrow_mut().clone_from(&self.read);
    }
}

impl TableModel for HostModel {
    type Row = DataTableRowProps;

    fn len(&self) -> usize {
        self.rows.borrow().len()
    }

    fn key_at(&self, index: usize) -> Option<u64> {
        let key = self.rows.borrow().key_at(index)?;
        let hashed = key_of(&key);
        self.keys.borrow_mut().insert(hashed, key);
        Some(hashed)
    }

    fn index_of(&self, key: u64) -> Option<usize> {
        let key = self.keys.borrow().get(&key)?.clone();
        self.rows.borrow().index_of(&key)
    }

    /// A row the host has not rendered yet is on its way from this device: the table keeps its
    /// place and paints its placeholder until it arrives.
    fn row_state(&self, index: usize) -> Arrival<&DataTableRowProps, &str> {
        match self.read.get(&index) {
            Some(row) => Arrival::Ready(row),
            None => Arrival::local(),
        }
    }

    fn request_range(&mut self, range: Range<usize>) {
        self.shown = range.clone();
        if let Ok(mut rows) = self.rows.try_borrow_mut() {
            rows.request_range(range, None);
        }
        self.read_shown();
    }

    /// What the host changed, where it changed what the table shows: the rows a table was made
    /// with arrive as changes too, and a table that already reads them changes nothing.
    fn poll_changes(&mut self) -> Vec<TableModelChange> {
        let arrived = self
            .rows
            .try_borrow_mut()
            .is_ok_and(|mut rows| !rows.take_changes().is_empty());
        if !arrived {
            return Vec::new();
        }
        let before = (self.shown_keys(), std::mem::take(&mut self.read));
        self.read_shown();
        if (self.shown_keys(), &self.read) == (before.0, &before.1) {
            return Vec::new();
        }
        vec![TableModelChange::Reset]
    }

    fn needs_poll(&self) -> bool {
        self.rows.try_borrow().is_ok_and(|rows| rows.has_changes())
    }
}

tilo_ui_base::part_type!(DataTableColumnProps);
tilo_ui_base::part_type!(DataTableRowProps);
tilo_ui_base::part_type!(DataTableCellProps);

/// A table of resources as columns and rows: the attributes of a device, the songs in a library, the
/// rules of a firewall.
#[derive(Component, Default)]
#[component(name = "DataTable", role = "Table", label = "name")]
pub struct DataTableProps {
    /// What the table is, for assistive technology.
    pub name: Option<String>,
    /// The table takes the height its parent gives it and scrolls inside itself, rather than being as tall
    /// as its rows inside another scroll.
    pub fill: bool,
    /// Rows a finger's target tall, rather than a pointer target and a step.
    pub reserved: bool,
    /// Whether pressing a row picks it.
    pub selectable: bool,
    /// The columns, in order.
    #[component(part)]
    pub columns: Vec<DataTableColumnProps>,
    /// The rows, in order: given whole, or, from a loop, rendered by the host as the table shows
    /// them, so a table over a source of any length builds the rows in view.
    #[component(part(default))]
    pub rows: TableRows,
    /// The selected rows, by the resource each stands for.
    #[component(state)]
    pub selection: Option<Vec<ResourceId>>,
    /// The rows selected, by the values they stand for (`DataTableRow.value`), among rows given
    /// whole: a selection the view keeps, given back whole. Rows a host renders keep their
    /// selection by their keys as they come and go.
    pub chosen_values: Option<Vec<String>>,
    /// A row was selected: carries the resource it shows.
    #[component(event(value = ResourceId))]
    pub select: Event,
    /// A row was activated (a double click, Enter, an assistive technology): carries the resource it shows.
    #[component(event(value = ResourceId))]
    pub activate: Event,
    /// A row that stands for a value was selected: carries its value.
    #[component(event(value = String))]
    pub select_value: Event,
    /// A row that stands for a value was activated: carries its value.
    #[component(event(value = String))]
    pub activate_value: Event,
}

/// The rows a table shows now, as its events read them: the closures a built table keeps find the
/// row a press landed on by its index among the rows the view gives, so a changed list keeps
/// reporting the right resource.
type GivenRows = Rc<RefCell<Rc<Vec<DataTableRowProps>>>>;

/// Where a table's presses read the row they landed on: among the rows given, or among the rows
/// the host rendered for the range shown.
#[derive(Clone)]
enum Pressed {
    Given(GivenRows),
    Host(Rc<RefCell<HashMap<usize, DataTableRowProps>>>),
}

impl Pressed {
    fn row(&self, index: usize) -> Option<DataTableRowProps> {
        match self {
            Self::Given(rows) => rows.borrow().get(index).cloned(),
            Self::Host(rows) => rows.borrow().get(&index).cloned(),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
struct ColumnFace {
    header: String,
    width: Option<TableColumnWidth>,
    pixels: Option<f64>,
    kind: Option<TextKind>,
    lines: Option<i64>,
    sortable: bool,
    priority: i64,
    absent: Option<String>,
    controls: bool,
}

impl ColumnFace {
    fn of(column: &DataTableColumnProps) -> Self {
        Self {
            header: column.header.clone(),
            width: column.width,
            pixels: column.pixels,
            kind: column.kind,
            lines: column.lines,
            sortable: column.sortable,
            priority: column.priority,
            absent: column.absent.clone(),
            controls: column.controls,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
struct Face {
    name: Option<String>,
    fill: bool,
    reserved: bool,
    selectable: bool,
    columns: Vec<ColumnFace>,
}

pub struct DescribedTable {
    table: DataTable<DataTableRowProps>,
    rows: Pressed,
    /// The host's rows, for a table whose rows the host renders: a table given other rows is
    /// built again.
    host: Option<SharedRows>,
    face: Face,
}

impl DescribedTable {
    #[must_use]
    pub fn table(&self) -> &DataTable<DataTableRowProps> {
        &self.table
    }
}

fn width_of(column: &DataTableColumnProps) -> ColumnWidth {
    match column.width.unwrap_or_default() {
        TableColumnWidth::Auto => ColumnWidth::Auto,
        TableColumnWidth::Flex => ColumnWidth::Flex(1.0),
        TableColumnWidth::Fixed => ColumnWidth::Fixed(tilo_ui_base::num::f32_of_f64(
            column.pixels.unwrap_or(120.0).max(1.0),
        )),
    }
}

/// The control the cell under `header` holds in the row `key` the host renders, built now.
fn control_of(rows: &SharedRows, key: &str, header: &str) -> Option<Element> {
    let mut rows = rows.try_borrow_mut().ok()?;
    let mut built = None;
    let answer = rows.read(key, &mut |row| {
        row.components("cells", &mut |cell| {
            let column = cell.prop("column");
            if matches!(column, Some(Value::Text(ref column)) if column == header) {
                built = cell.children("control").pop();
            }
            Ok(())
        })?;
        Ok(())
    });
    if let Err(error) = answer {
        tracing::warn!(%error, key, "a cell's control did not build");
    }
    built
}

/// The table's columns as the core reads them: each column's cell text read from a row by the
/// column's header, and a column of controls built from the row `host` renders as it is shown.
fn columns_of(
    columns: &[DataTableColumnProps],
    host: Option<&SharedRows>,
) -> Vec<ColumnDef<DataTableRowProps>> {
    columns
        .iter()
        .map(|column| {
            let key = column.header.clone();
            let absent = column.absent.clone().unwrap_or_else(|| "—".to_owned());
            let mut def = ColumnDef::new(key.clone(), column.header.clone(), width_of(column))
                .with_optional_text(
                    move |row: &DataTableRowProps| row.cell(&key).map(str::to_owned),
                    absent,
                );
            if column.controls
                && let Some(rows) = host
            {
                let rows = Rc::clone(rows);
                let header = column.header.clone();
                def = def.with_widget(move |row: &DataTableRowProps, _| {
                    control_of(&rows, &row.key, &header).unwrap_or_else(|| {
                        Box::new(tilo_ui_base::widget::Spacer::fixed(0.0)) as Element
                    })
                });
            }
            if let Some(kind) = column.kind {
                def = def.with_kind(kind);
            }
            if let Some(lines) = column.lines {
                def = def.wrapping(usize::try_from(lines).unwrap_or(1));
            }
            if column.sortable {
                def = def.sortable(true);
            }
            def.priority = u8::try_from(column.priority.clamp(0, i64::from(u8::MAX))).unwrap_or(0);
            def
        })
        .collect()
}

/// Where the selected rows stand among `rows`, by what each stands for, in display order, and the
/// first of them.
fn selection_indices<'a>(
    keys: impl IntoIterator<Item = &'a str>,
    rows: impl IntoIterator<Item = (usize, &'a DataTableRowProps)>,
) -> (Vec<usize>, Option<usize>) {
    let at: HashMap<&str, usize> = rows
        .into_iter()
        .filter_map(|(index, row)| Some((row.identity()?, index)))
        .collect();
    let mut indices: Vec<usize> = keys
        .into_iter()
        .filter_map(|key| at.get(key).copied())
        .collect();
    indices.sort_unstable();
    indices.dedup();
    let primary = indices.first().copied();
    (indices, primary)
}

fn row_key(row: &DataTableRowProps) -> u64 {
    key_of(row.identity().unwrap_or(&row.key))
}

/// Report a press on the row at `index`: the resource it shows on `item`, or the value it stands
/// for on `value`.
fn report(rows: &Pressed, index: usize, item: &Event, value: &Event) {
    let Some(row) = rows.row(index) else {
        return;
    };
    if let Some(shown) = row.reported() {
        item.fire(Some(shown));
    } else if let Some(stands) = row.value {
        value.fire(Some(Value::Text(stands)));
    }
}

/// The selection the view gives: the resources selected, then the values.
fn wanted<'a>(
    selection: Option<&'a Vec<ResourceId>>,
    chosen_values: Option<&'a Vec<String>>,
) -> Option<Vec<&'a str>> {
    if selection.is_none() && chosen_values.is_none() {
        return None;
    }
    Some(
        selection
            .into_iter()
            .flatten()
            .map(|key| key.0.as_str())
            .chain(chosen_values.into_iter().flatten().map(String::as_str))
            .collect(),
    )
}

impl Described for DescribedTable {
    type Props = DataTableProps;

    fn from_props(key: &str, props: DataTableProps) -> Self {
        let DataTableProps {
            name,
            fill,
            reserved,
            selectable,
            columns,
            rows,
            selection,
            chosen_values,
            select,
            activate,
            select_value,
            activate_value,
        } = props;
        let host = rows.host().cloned();
        let defs = columns_of(&columns, host.as_ref());
        let (mut table, pressed) = if let Some(shared) = &host {
            let pressed = Rc::new(RefCell::new(HashMap::new()));
            let model = HostModel {
                rows: Rc::clone(shared),
                read: HashMap::new(),
                pressed: Rc::clone(&pressed),
                keys: RefCell::new(HashMap::new()),
                shown: 0..0,
            };
            (DataTable::from_model(defs, model), Pressed::Host(pressed))
        } else {
            let given = Rc::new(rows.given().to_vec());
            let mut table = DataTable::new(defs).with_row_key(row_key);
            table.set_rows((*given).clone());
            (table, Pressed::Given(Rc::new(RefCell::new(given))))
        };
        table = table.with_id(key.to_owned());
        if let Some(name) = &name {
            table = table.with_accessible_name(name.clone());
        }
        if fill {
            table = table.fill_height();
        }
        if !reserved {
            table = table.compact();
        }
        if selectable || !select.is_none() || !select_value.is_none() {
            table = table.selectable(true);
        }
        if !select.is_none() || !select_value.is_none() {
            let reading = pressed.clone();
            table = table.on_row_click(move |index, _, _| {
                report(&reading, index, &select, &select_value);
            });
        }
        if !activate.is_none() || !activate_value.is_none() {
            let reading = pressed.clone();
            table = table.on_activate(move |index| {
                report(&reading, index, &activate, &activate_value);
            });
        }
        if let (Some(keys), Pressed::Given(given)) =
            (wanted(selection.as_ref(), chosen_values.as_ref()), &pressed)
        {
            let given = Rc::clone(&*given.borrow());
            let (indices, primary) = selection_indices(keys, given.iter().enumerate());
            let mut chosen = SelectionModel::new();
            chosen.replace_indices(indices, primary);
            table = table.with_selection(chosen);
        }
        Self {
            table,
            rows: pressed,
            host,
            face: Face {
                name,
                fill,
                reserved,
                selectable,
                columns: columns.iter().map(ColumnFace::of).collect(),
            },
        }
    }

    /// Changed rows, a changed selection and a changed name are taken in place, so the scroll, the row
    /// under the pointer and the column widths a person set stay; the sort the table keeps re-applies
    /// to the new rows. Rows a host renders change in the host, which tells the table.
    fn set_props(&mut self, props: DataTableProps) -> bool {
        let DataTableProps {
            name,
            fill,
            reserved,
            selectable,
            columns,
            rows,
            selection,
            chosen_values,
            select: _,
            activate: _,
            select_value: _,
            activate_value: _,
        } = props;
        let face = Face {
            name,
            fill,
            reserved,
            selectable,
            columns: columns.iter().map(ColumnFace::of).collect(),
        };
        if face.columns != self.face.columns
            || face.fill != self.face.fill
            || face.reserved != self.face.reserved
        {
            return false;
        }
        if face.name != self.face.name {
            return false;
        }
        let same_host = match (rows.host(), &self.host) {
            (Some(now), Some(was)) => Rc::ptr_eq(now, was),
            (None, None) => true,
            _ => false,
        };
        if !same_host {
            return false;
        }
        let Pressed::Given(given) = &self.rows else {
            return true;
        };
        let next = Rc::new(rows.given().to_vec());
        let changed = **given.borrow() != *next;
        *given.borrow_mut() = Rc::clone(&next);
        if changed {
            self.table.set_rows((*next).clone());
        }
        if let Some(keys) = wanted(selection.as_ref(), chosen_values.as_ref()) {
            let current: Vec<&str> = self
                .table
                .selected_rows()
                .into_iter()
                .filter_map(|index| next.get(index).and_then(DataTableRowProps::identity))
                .collect();
            if current != keys {
                let (indices, primary) = selection_indices(keys, next.iter().enumerate());
                let mut chosen = SelectionModel::new();
                chosen.replace_indices(indices, primary);
                self.table.set_selection(chosen);
            }
        }
        true
    }
}

impl tilo_ui_base::widget::Decorator for DescribedTable {
    type Inner = dyn Widget;

    fn inner(&self) -> &(dyn Widget + 'static) {
        &self.table
    }

    fn inner_mut(&mut self) -> &mut (dyn Widget + 'static) {
        &mut self.table
    }

    fn name(&self) -> &'static str {
        "DataTable"
    }

    fn take_structure_change(&mut self) -> tilo_ui_base::widget::StructureChange {
        self.table.take_structure_change()
    }
}
