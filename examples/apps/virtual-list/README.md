# Virtual List

An example of **lists and virtualization**.

A `ui.VirtualList` over `for i in 0..activity_count()` holds a hundred
million rows without building them. The runtime builds the row of an
activity only when the list shows it, the rows in view and a little
overscan, and forgets it when it scrolls away. Rows are keyed by their
number, so a chosen row stays chosen when it is built again, and they differ
in height: every fifth row says more, and the list measures each row it
builds. Each row's Open button is a control of its own that calls the feed's
action. The rows are not resource state; what the person did with them is.

Read:

- `app.tl`: the range the list stands on, the row view, the feed's action.
- `crates/lang/tilolang-tilo/tests/example_virtual_list.rs`: only the rows
  shown are built, keys are stable, rows differ, a row's button opens its
  activity, and the open is undoable.

Start your own app from it:

```bash
tilolang new my-app --from-example virtual-list
```

Run and verify it in the Tilo checkout:

```bash
tilolang run examples/apps/virtual-list
tilolang check examples/apps/virtual-list
```

`tilolang examples` lists every example.
