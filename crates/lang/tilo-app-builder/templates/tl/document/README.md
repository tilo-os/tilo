# Document

Collaborative text with a live preview.

The title and the body are `Text`, so concurrent typing merges character by character. The
preview reads the same fields the inputs bind, so it follows every edit with no notification
code. `clear` is destructive: it runs at once from the API and every surface offers Undo for it.
Storage, sync, collaboration, history, undo, permissions and search come from the system.

Read:

- `app.tl`: the document type, its destructive action, the editor and preview, and a scenario
  that stages a written document.

Run and check it in a Tilo checkout:

```bash
tilolang run .
tilolang check .
```

A screenshot of the scenario:

```bash
tilolang shot --scenario written
```

`tilolang new NAME --from-example EXAMPLE` copies a complete example, and `tilolang examples`
lists them.
