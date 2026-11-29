# Keep collaboration, undo and history on the resource path

```bash
tilolang new shared-list --from-example shared-checklist
tilolang check apps/tl/shared-list
```

The app starts empty and uses shared controls, theme values and Fluent labels.
Read `app.tl` for the types and actions; nothing in it is about collaboration
except the types of its fields. Without creating an app, print just that file
with `tilolang examples shared-checklist --file app.tl --json`. This guide also
answers `tilolang guide undo`, `guide history` and `guide sync`, including
`--json`.

Put durable state in the fields of a `type` and changes in its `action`s. Bind
controls to those fields and actions in the view. An edit of a field is one
attributed version and one undo step, and so is each action; a bulk operation
belongs in one action. A `Collection` gives each item an id of its own, so an
edit follows its item and concurrent adds keep both. A `Text` field merges
concurrent typing character by character; a `Bool` or a number is a register
and settles on one value everywhere. What a window holds for itself (the title
of the item about to be added, a scroll position) stays in the view and is
nobody's change until an action records it. External effects need their own
effect contract; replaying a resource edit must not repeat a network request
or file write.

The example's tests (`crates/lang/tilolang-tilo/tests/example_shared_checklist.rs`)
show what to assert:

- `concurrent_adds_keep_both_items`: fork the replica, give each side its own
  member, add on both and `sync_with` the peer. Both items survive and both
  states agree.
- `concurrent_typing_in_one_title_merges`: two people type in the same title;
  the merged title keeps what each of them typed.
- `undo_takes_back_only_my_own_actions`: call the action, merge a peer's edit,
  undo. The local step goes and the peer's item stays.
- `history_is_attributed`: read the replica's versions and check who made each
  one and what it says it did.

The runtime supplies storage, history, per-member undo and merge semantics. On
Tilo, workspace members and roles govern access; agents use the same
permission-filtered resource and action API as other members. Device delivery
uses the host's collaboration transport. Replica tests prove merge behaviour;
sign-in, authorization and delivery between actual devices still need host
integration tests, such as
`crates/desktop/session/tests/shared_checklist_between_devices.rs`, which runs
the same example on two signed-in devices. None of this needs an app-local
database, undo stack, identity service or sync loop.

## Evolve an existing resource

Changing a field's type does not convert documents stored on other devices. A
field the type no longer declares is dropped once the workspace runs the
version that retired it, so to move data keep the old field declared and add a
`migration action` on the type. The platform runs it once on each resource of
that type, as an ordinary action in history that can be undone, and records in
the same change that it ran. A migration never deletes data or changes an id:
what it can't read it leaves where it stands. Test it against a resource an
earlier version wrote; a fresh empty app does not exercise an upgrade.

Next: `tilolang guide actions` to expose the capability or `guide verify` to
inspect its public surface.
More: [Build an app](../../app-development.md), the
[`shared-checklist` example](../../../examples/apps/shared-checklist),
[versions and migrations](../../designs/app-language/authority.md).
