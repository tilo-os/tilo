# Bound Controls

An example of **bound controls**.

Every standard control bound to a field with `bind:`: `ui.TextInput` for text, `ui.Checkbox` for
a flag, `ui.NumberInput` and `ui.Slider` for numbers, and `ui.EnumField` for a case of an enum.
A bound control shows what the resource holds in that field and changes it there with each value
the person commits, so it follows changes made by other members, agents and undo with no code of
its own.

A field whose value has rules names the action that sets it with `settles:`. Every write of it
from outside the app's own code runs that action: the control's, an agent's field edit and a
script's. So the refresh interval and the volume are kept in range in one place, and a region is
an enum, so a value that is no region is refused before anything is written. Someone who may only
read sees the controls disabled.

Read:

- `app.tl`: one field per control, the settling actions with their `require` lines, and the
  window that binds each control.
- `crates/lang/tilolang-tilo/tests/example_bound_controls.rs`: out-of-range values are refused
  however they are written, each control edits its field, controls follow changes made elsewhere,
  and a viewer cannot change anything.

Start your own app from it:

```bash
tilolang new my-app --from-example bound-controls
```

Run and verify it in the Tilo checkout:

```bash
tilolang run examples/apps/bound-controls
tilolang check examples/apps/bound-controls
```

`tilolang examples` lists every example.
