# Collection

Items a person adds, edits, checks off and removes.

Items live in a `Collection`, so each has an id of its own: concurrent adds keep both items and
an edit follows its item wherever it moves. `add` is the primary action, so a button, the palette,
an agent and a test make an item the same way. A checked item is one edit of its field, one undo
step for whoever made it. Storage, sync, collaboration, history, undo, permissions and search
come from the system.

Read:

- `app.tl`: the item and list types, their actions, the window that binds them, and a scenario
  that stages a started list.

Run and check it in a Tilo checkout:

```bash
tilolang run .
tilolang check .
```

A screenshot of the scenario:

```bash
tilolang shot --scenario started
```

`tilolang new NAME --from-example EXAMPLE` copies a complete example, and `tilolang examples`
lists them.
