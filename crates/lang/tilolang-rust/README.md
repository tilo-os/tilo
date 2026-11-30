# tilolang-rust

The Rust a [tilolang](https://code.tilo.so/tilo/tilo) package carries: the ops its engine
answers and the views it draws from Tilo's own components.

A package names its crate in its `app` header:

```
app com.example.hello "Hello" (icon: .hash, rust: "rust")
```

`tilolang build` compiles the crate to `wasm32-unknown-unknown` and carries the module inside
the package, so one package runs on Linux, macOS, Android and the web. The runtime runs it in the
package's own wasm sandbox and links it nothing: no clock, files, network or store. Its views
are Tilo's components; their controls run the package's actions, so every change has history,
undo and permissions like any other.

`tilolang new NAME --rust` makes such a package.
