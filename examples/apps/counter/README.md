# Counter

An example of **resources and actions**.

A number that changes only through actions. `Counter` is a type with one field, `count`, and the
app's root is one counter per workspace. `add` and `reset` are its actions: each has typed
parameters, a label, the words history says it in (`did:`), and `require` lines that refuse a
call that would take the count past a million either way. The buttons are bound to the actions,
never to click handlers: `button(label: "+10", on: add(c, 10))` is one action with its own
arguments.

That one decision gives the app validation for every caller, undo (so the destructive reset
runs at once from the API and is one undo step), a refusal for a viewer, and a surface the
palette, agents and scripts use exactly as the buttons do. The count is `merge counter`, so two
people pressing +1 at once count two.

Read:

- `app.tl`: the type, its actions and their rules, the window that binds buttons to the actions,
  and a scenario that stages a count through `add`.
- `crates/lang/tilolang-tilo/tests/example_counter.rs`: the same actions called as a person, an
  agent and a viewer; each press one undo step; what history says.

Start your own app from it:

```bash
tilolang new my-app --from-example counter
```

Run and verify it in the Tilo checkout:

```bash
tilolang run examples/apps/counter
tilolang check examples/apps/counter
```

`tilolang examples` lists every example.
