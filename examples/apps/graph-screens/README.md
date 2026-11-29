# Graph Screens

An example of **screens, places and views that compose**.

The window has two screens, the projects and About. Each is a place of the
window (`on show about "About"`), and places are the window's router: a
press of the About link, the palette and an agent all reach a screen the
same way. Opening the window at `about` is a published way in, so an agent
asked to show About takes the window there as the link does, and the
shell's Back returns.

A piece of a screen that stands on its own is a view of its own, called by
name with its arguments: the project summary here. Views compose like
functions and can be shown again anywhere, inside another app's window too.

What is durable goes through the resource. The draft name and the projects
made from it are stored, synced and undoable, and `create` is an action
anyone can invoke.

Read:

- `app.tl`: the places, the summary view, the draft and `create`.
- `crates/lang/tilolang-tilo/tests/example_graph_screens.rs`: create needs
  a name and clears the draft, the field and its preview share the
  resource, every place builds, and the link and the place reach About
  alike.

Start your own app from it:

```bash
tilolang new my-app --from-example graph-screens
```

Run and verify it in the Tilo checkout:

```bash
tilolang run examples/apps/graph-screens
tilolang check examples/apps/graph-screens
```

`tilolang examples` lists every example.
