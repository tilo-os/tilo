# Places

Places and views composed into one window.

`on show pages "Pages"` makes a place of the window: a link, the palette, a press and an agent
open it alike, and the shell's Back returns. A view that stands on its own (`about`) is called by
name with its own arguments, so it composes like a function and can be shown again anywhere. The
pages live in the object, so they are stored, synced and undoable; which place the window shows is
the window's own state. Storage, sync, collaboration, history, undo, permissions and search come
from the system.

Read:

- `app.tl`: the page and notebook types, the action that starts a page, the window with its two
  places, the views it composes, and a scenario that stages two pages.

Run and check it in a Tilo checkout:

```bash
tilolang run .
tilolang check .
```

A screenshot of the scenario:

```bash
tilolang shot --scenario "two pages"
```

`tilolang new NAME --from-example EXAMPLE` copies a complete example, and `tilolang examples`
lists them.
