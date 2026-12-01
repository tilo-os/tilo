# Repository examples

These demonstrate public Tilo interfaces without being production services or
desktop applications.

## Apps

Complete tilolang packages, each teaching one idea of the app language:
resources, actions on them, and views bound to both
([docs/designs/app-language/README.md](../docs/designs/app-language/README.md)).
Read one, run it with `tilolang run examples/apps/NAME`, or start your own app
from it with `tilolang new my-app --from-example NAME`. `tilolang examples`
lists them. Their tests are in `crates/lang/tilolang-tilo/tests/example_*.rs`.

- [`counter`](apps/counter/): a number changed only by actions that refuse what would pass its limit: undo, a reset Undo takes back, a viewer role.
- [`bound-controls`](apps/bound-controls/): text, toggle, number, slider and dropdown, each bound to a field.
- [`virtual-list`](apps/virtual-list/): a hundred-million-row list that builds only the rows in view.
- [`data-table`](apps/data-table/): text and widget columns over a sparse table.
- [`tree-browser`](apps/tree-browser/): tree navigation in an adaptive master-detail window.
- [`background-task`](apps/background-task/): cancellable work run in batches as a job of the app's own action.
- [`shared-checklist`](apps/shared-checklist/): what merges when two people edit at once, what undo takes back, and a draft for the next item.
- [`localized`](apps/localized/): English and German words, arguments, plurals and the pseudo-locale.
- [`graph-screens`](apps/graph-screens/): places a window, a link and an agent open alike, and a component view composed into them.
- [`qr-code`](apps/qr-code/): a generated visual with alternative text that starts empty.

## A package written in Rust

[`rust-tally`](rust-tally/) is a tilolang package whose type, preferences, actions and view are
Rust, on the `tilolang-rust` SDK: what `tilolang new NAME --rust` starts, grown into a board with
a chart and a preference. It keeps everything a tilolang app has: history, undo, grants, presses,
agents' calls and translations.

## Agent trials

Trial packs an operator installs on a hosted desktop for someone else's AI
agent to work through with semantic actions, each with its documents, task
cards and a checker.

- [`agent-trials/documents-and-forms`](agent-trials/documents-and-forms/): fill and arrange PDFs, correct a letter, and complete a multi-step application on a mock portal.

## Packaging

- `packaging/hello` exercises the native application runtime, sandbox, portals,
  package installation, and optional thin-runtime linkage.
- `packaging/notes-cli` is the reference command-line application and package
  manifest used by the CLI packaging walkthrough.

Keeping examples outside `crates/` and `apps/` makes the production crate map
and the default apps describe what ships only. The packaging examples remain
workspace members, and `tilolang check` covers the app examples, so normal
checks still compile them.
