# QR Code

An example of **generated visuals**.

A QR code drawn from a resource's text. The view reads the payload, so the code is drawn again
whenever the payload changes, from the field, another member or an undo; nothing copies it into
the picture. The image carries alternative text naming what it encodes, for screen readers,
agents and tests, and until there is a payload the window shows an empty state saying what to do
instead of a code for sample text.

Read:

- `app.tl`: the resource, the field that edits it, the code with its alternative text, the empty
  state, and a scenario that stages a link.
- `crates/lang/tilolang-tilo/tests/example_qr_code.rs`: it starts empty, the code follows the
  payload and names it, and clearing is undoable.

Start your own app from it:

```bash
tilolang new my-app --from-example qr-code
```

Run and verify it in the Tilo checkout:

```bash
tilolang run examples/apps/qr-code
tilolang check examples/apps/qr-code
```

`tilolang examples` lists every example.
