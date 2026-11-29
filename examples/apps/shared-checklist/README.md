# Shared Checklist

An example of **collaboration and undo**.

What collaboration means for an app's state, shown by tests that make a second device, change
both at once and sync them. Text fields merge character by character, a flag settles on one
value everywhere, items of a collection have ids of their own so concurrent adds keep both, each
edit and action is a version attributed to whoever made it, and undo takes back only your own
steps. The next item's title is the window's own state until it is added as one call of `add`.
The app has no networking, locking or undo code.

Read:

- `crates/lang/tilolang-tilo/tests/example_shared_checklist.rs`: the lesson; each test is one
  rule of the merge.
- `app.tl`: an ordinary package; nothing in it is about collaboration except the types of its
  fields.

Start your own app from it:

```bash
tilolang new my-app --from-example shared-checklist
```

Run and verify it in the Tilo checkout:

```bash
tilolang run examples/apps/shared-checklist
tilolang check examples/apps/shared-checklist
```

`tilolang examples` lists every example.
