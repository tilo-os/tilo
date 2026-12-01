# Tally

A tilolang package that carries its own Rust crate.

- `rust/`: the package's Rust, built against the `tilolang-rust` SDK. Its `#[tilolang_rust::package]`
  module declares the `Tally` type and its actions (`increment`, `add`, `reset`, `spell`), and
  declares the `board` view, drawn from Tilo's own components: its buttons run those actions and
  its field writes the tally's words.
- `rust.tl`: what the Rust declares, as tilolang. `tilolang build` writes it; change the Rust.
  Every change is one of the package's actions, so history, undo, permissions, sync and agents
  work on it as on any Tilo app.
- `app.tl`: the window, which shows the board.

`tilolang build` compiles `rust/` to `wasm32-unknown-unknown` and carries the module in the
package, so the one package runs on Linux, macOS, Android and the web. The runtime runs it in the
package's sandbox and links it nothing: no clock, files, network or store. It needs the target
once: `rustup target add wasm32-unknown-unknown`.

```bash
tilolang check .
tilolang run .
cargo test --manifest-path rust/Cargo.toml
```
