# Start an app and reload it

```bash
tilolang new reading-list --id org.example.reading-list
cd reading-list
tilolang dev --timings
```

Replace the example id with a namespace you control before publishing.
Without an id, the generated `local.dev.*` id works for local development.
`tilolang new --list-templates` describes the four starting shapes; choose
`--template document`, `collection` or `graph` when it fits your app.
`tilolang examples` lists complete apps you can copy with `--from-example`.

Edit `app.tl`: its types are the durable resource, its actions are the only way to
change them, and its view binds shared controls to both. Words a person reads are the
declarations' text and labels, not a private key table. Keep sample data in capture
scenarios, so a real app starts empty.

An app that needs Rust takes the one starter crate instead:
`tilolang new reading-list --rust-framework`. It is built on the app framework's
`ApplicationDefinition` and `AppComponent`, launched by the SDK's shared launcher, and
publishes the same actions a tilolang app does.

Normal native dev builds reload in place and keep the open document; a failed
rebuild keeps the working app. Other Cargo profiles may restart it. `--timings`
reports where a reload spent time.

On a foreign desktop, launching an app's default view again asks its running
window to come forward through the runtime's `activate-window` action. The
existing process and document owner stay in place. The window manager decides
whether to focus the window or request attention. After the owner exits, the
next launch starts normally; a leftover launch-lock file is not a live owner.

An unready running app returns a bounded activation diagnostic rather than
starting a competing document writer. An instance that shows no window is not
one to bring forward: the launch shows a window of the app. App-specific
command arguments still go through the app's parser; this default-view
activation path does not discard or reinterpret them.

The generated package ships a scenario that stages its window for screenshots and
`tilolang check`. The Rust starter's generated tests cover action dispatch, undo,
persistence and headless interaction, and its own tests prove peer edits and
per-author undo. Transport, workspace membership and sign-in still need host
integration tests.

Next: `tilolang guide actions` or `tilolang guide verify`.
More: [Build an app](../../app-development.md).
