app so.tilo.template.rust "Tally" (icon: .hash, category: .utility, rust: "rust")

// A tilolang package that carries its own Rust crate (`rust: "rust"` above).
//
// The types, their actions and the window are tilolang, as in every Tilo app: the system stores,
// syncs and versions the tally, and every change is one of its actions, with history, undo and
// permissions. The crate in `rust/` adds what tilolang leaves to code: an op the actions ask
// (`engine.call`), and a board drawn by hand from Tilo's own components (`engine.view`), whose
// buttons run the actions this file hands it. `tilolang build` compiles the crate to wasm and
// carries it in the package; it runs in the package's sandbox with nothing to reach.

/// A count that several people can bump at once, and what it reads as in words.
type Tally {
    /// The current count.
    count: Int merge counter
    /// The count in words, as the package's Rust spelled it last.
    words: Text
}

root Tally

default view tally for Tally

/// The Rust op that spells a count in words.
op "spell"

/// Add one to the count.
primary action increment(t: Tally) (icon: .plus, did: "added one") {
    t.count += 1
}

/// Set the count back to zero.
action reset(t: Tally) (icon: .rotate_ccw, did: "reset the count") {
    t.count -= t.count
}

/// Spell the count in words, as the package's Rust does.
action spell(t: Tally) (icon: .file_text, did: "spelled the count") {
    match engine.call("spell", "{t.count}") {
        .ok(words) => {
            t.words = words
        }
        .err(why) => {
            t.words = why
        }
    }
}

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
