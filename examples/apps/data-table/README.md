# Data Table

An example of **tables**.

A `ui.DataTable` is its columns and its rows. A text column reads each row's
cell by the column's header, and that text is also what the cell says to
assistive technology. A column of controls (`controls: true`) holds a live
control in each cell: here an Open button that acts on its own row.

The rows come from `for id in 0..row_count()`, a range of a hundred million
standing in for a database. The host renders the rows the table shows, so
opening the window builds a screen of rows. A row stands for its id
(`ui.DataTableRow(value: "{id}")`), which is what selecting it reports.

The rows are not resource state. What the person did with them, the rows
they opened, is: stored, synced and undoable. Open calls the review's own
action, so a press, the palette and an agent open a row the same way.

Read:

- `app.tl`: the columns, the rows over the range, the review's action.
- `crates/lang/tilolang-tilo/tests/example_data_table.rs`: only the rows
  shown are built, cells read their rows, each row's Open is its own, a row
  is selected by its value, and opening a row is undoable.

Start your own app from it:

```bash
tilolang new my-app --from-example data-table
```

Run and verify it in the Tilo checkout:

```bash
tilolang run examples/apps/data-table
tilolang check examples/apps/data-table
```

`tilolang examples` lists every example.
