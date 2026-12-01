# Rust Tally

A tilolang package written in Rust: the top of the ladder, where an app keeps every property a
tilolang app has (history, undo, permissions, sync, agents' calls, translations) while its types,
actions and views are Rust.

- `rust/`: the package's crate, on the `tilolang-rust` SDK. Its `#[tilolang_rust::package]`
  module declares the `Tally` type, the person's `Preferences` (`#[prefs]`, each changed through
  its own `set-<field>` setter), the actions `increment`, `add`, `reset` and `spell`, and the
  `board` view drawn from Tilo's components: its buttons run those actions, its field writes the
  tally's words, its toggle the person's preference, and its chart shows the count over time.
- `rust.tl`: what the Rust declares, as tilolang. `tilolang build` writes it; change the Rust.
- `app.tl`: the window, which shows the board.

```bash
tilolang check examples/rust-tally
tilolang shot examples/rust-tally      # its scenarios at a phone's and a laptop's size, light and dark
tilolang run examples/rust-tally
cargo test --manifest-path examples/rust-tally/rust/Cargo.toml
```

Its tests are in `crates/lang/tilolang-tilo/tests/example_rust_tally.rs`. Its walk in a Tilo
session (`scripts/headless-examples/app-walks/rust-tally.json`, `t test app-walk/rust-tally`)
installs the package `package-build/examples/rust-tally` built and signed, as a device installs
what ships.
