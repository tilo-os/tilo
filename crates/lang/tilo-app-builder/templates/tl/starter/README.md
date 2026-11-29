# Starter

One resource, one action and one bound field: the smallest correct Tilo app.

`Greeting` is the app's resource, and `name` is its field. The field is bound to the text input,
so typing is an edit at the field's typed path; `clear` is the app's action, and the button
invokes it. The preview reads the resource, so it follows every edit — this window's, a member's,
an undo — without notification code. Storage, sync, collaboration, history, undo, permissions,
search and the action palette come from the system.

Read:

- `app.tl`: the type, its action, the window that binds the field and the button, and a scenario
  that stages a greeting.

Run and check it in a Tilo checkout:

```bash
tilolang run .
tilolang check .
```

A screenshot of the scenario:

```bash
tilolang shot --scenario greeted
```

`tilolang new NAME --from-example EXAMPLE` copies a complete example when this shape is too
small, and `tilolang examples` lists them.
