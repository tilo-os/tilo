# Tally

A tilolang package that carries its own Rust crate.

- `app.tl`: the `Tally` type, its actions and its window. Every change is one of these actions,
  so history, undo, permissions, sync and agents work on it as on any Tilo app.
- `rust/`: the package's Rust, built against the `tilolang-rust` SDK. It answers the op `spell`
  (`engine.call` in the `spell` action) and draws the `board` view (`engine.view` in the window)
  from Tilo's own components; the board's buttons run the actions `app.tl` hands it.

`tilolang build` compiles `rust/` to `wasm32-unknown-unknown` and carries the module in the
package, so the one package runs on Linux, macOS, Android and the web. The runtime runs it in the
package's sandbox and links it nothing: no clock, files, network or store. It needs the target
once: `rustup target add wasm32-unknown-unknown`.

```bash
tilolang check .
tilolang run .
cargo test --manifest-path rust/Cargo.toml
```
