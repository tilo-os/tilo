app so.tilo.example.rust-tally "Rust Tally" (icon: .hash, category: .utility, rust: "rust")

// A tilolang package written in Rust (`rust: "rust"` above): the crate in `rust/` declares the
// `Tally` type, the person's preferences, the actions on them and the board that shows them.
// `tilolang build` compiles it to wasm, carries it in the package, and declares what it declares
// as the package's own in `rust.tl`. They are Tilo actions and views like any other: the system
// stores, syncs and versions the tally, every change has history, undo and permissions and is
// open to agents, and each preference changes through its own setter. This file adds the window.

default view tally for Tally

/// The tally's window: the board the package's Rust draws, with the person's preferences.
view tally(t: Tally) {
    std.page(t) {
        board(t, root Preferences)
    }
}

/// A tally after a busy morning.
scenario "a busy morning" {
    let t = root Tally
    t.count += 42
    t.marks = [3.0, 8.0, 12.0, 20.0, 31.0, 42.0]
    t.words = "forty-two"
}

/// A tally nobody has counted on yet.
scenario "a fresh tally" {
    let t = root Tally
}
