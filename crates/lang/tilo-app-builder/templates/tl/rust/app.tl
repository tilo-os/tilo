app so.tilo.template.rust "Tally" (icon: .hash, category: .utility, rust: "rust")

// A tilolang package whose types and actions are written in Rust (`rust: "rust"` above).
//
// The crate in `rust/` declares the `Tally` type and its actions; `tilolang build` compiles it to
// wasm, carries it in the package, and declares them as the package's own in `rust.tl`. They are
// Tilo actions like any other: the system stores, syncs and versions the tally, and every change
// has history, undo and permissions, and is open to agents. This file adds the window: the board
// the crate draws, and the words it spelled.

default view tally for Tally

/// The tally's window: the board the package's Rust draws, and the words it spelled.
view tally(t: Tally) {
    std.page(t) {
        engine.view("board", "{t.count}", actions: [increment(t), reset(t), spell(t)])
        ui.Text(t.words, secondary: true) as words
    }
}

/// A tally after a busy morning.
scenario "a busy morning" {
    let t = root Tally
    t.count += 42
}
