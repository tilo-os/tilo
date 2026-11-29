# Tree Browser

An example of **navigation and master-detail**.

A `ui.TreeView` in the sidebar of a `ui.NavShell` picks a section of a
notebook, and the content beside it edits that section. A wide window shows
both side by side. A narrow one shows one at a time, the tree first, and
choosing a section brings its page forward with a Back to the tree. The
shell does that layout itself; the view says which part is the sidebar and
which is the content.

Which section is chosen is the window's own state (`state chosen`), never
stored, synced or undone. What is written in a section is resource state:
the notebook's tree and its sections are made with it by an
`initial action`, empty, and every edit is undoable. A group is a node with
no section, so there is nothing of a group to write in or share.

Read:

- `app.tl`: the tree's nodes and sections, the shell, the section's page.
- `crates/lang/tilolang-tilo/tests/example_tree_browser.rs`: the page
  follows the choice, sections keep their own fields, edits undo, a group
  has no page, and a narrow window brings the content forward.

Start your own app from it:

```bash
tilolang new my-app --from-example tree-browser
```

Run and verify it in the Tilo checkout:

```bash
tilolang run examples/apps/tree-browser
tilolang check examples/apps/tree-browser
```

`tilolang examples` lists every example.
