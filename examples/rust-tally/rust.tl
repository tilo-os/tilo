// Written by `tilolang build` from the package's Rust, in `rust/`: change the Rust, not this file.

/// A count that several people can bump at once, what it reads as in words, and where it
/// stood after each addition.
type Tally {
    /// The current count.
    count: Int merge counter
    /// The count in words, as it was spelled last.
    words: Text
    /// The count after each addition, oldest first.
    marks: List<Float>
}

root Tally

/// What the person keeps for the tally on every device.
prefs Preferences {
    /// The board's Add counts in tens.
    in_tens: Bool = false
}

op "increment"

/// Add one to the count.
action increment(t: Tally) (icon: .plus, did: "added one") {
    match engine.call("increment", "[[{json.encode(t.count)},{json.encode(t.words)},{json.encode(t.marks)}]]") {
        .ok(answer) => {
            match json.decode<Map<Text>>(answer) {
                .ok(changed) => {
                    match changed.get("t.count") {
                        .some(text) => match json.decode<Int>(text) {
                            .ok(value) => {
                                t.count += value - t.count
                            }
                            .err(why) => {
                                std.refuse(why)
                            }
                        }
                        .none => {}
                    }
                    match changed.get("t.words") {
                        .some(text) => match json.decode<Text>(text) {
                            .ok(value) => {
                                t.words = value
                            }
                            .err(why) => {
                                std.refuse(why)
                            }
                        }
                        .none => {}
                    }
                    match changed.get("t.marks") {
                        .some(text) => match json.decode<List<Float>>(text) {
                            .ok(value) => {
                                t.marks = value
                            }
                            .err(why) => {
                                std.refuse(why)
                            }
                        }
                        .none => {}
                    }
                }
                .err(why) => {
                    std.refuse(why)
                }
            }
        }
        .err(why) => {
            std.refuse(why)
        }
    }
}

op "add"

/// Add an amount to the count; a negative one takes it away.
action add(t: Tally, amount: Int) (icon: .plus, did: "added {amount}") {
    match engine.call("add", "[[{json.encode(t.count)},{json.encode(t.words)},{json.encode(t.marks)}],{json.encode(amount)}]") {
        .ok(answer) => {
            match json.decode<Map<Text>>(answer) {
                .ok(changed) => {
                    match changed.get("t.count") {
                        .some(text) => match json.decode<Int>(text) {
                            .ok(value) => {
                                t.count += value - t.count
                            }
                            .err(why) => {
                                std.refuse(why)
                            }
                        }
                        .none => {}
                    }
                    match changed.get("t.words") {
                        .some(text) => match json.decode<Text>(text) {
                            .ok(value) => {
                                t.words = value
                            }
                            .err(why) => {
                                std.refuse(why)
                            }
                        }
                        .none => {}
                    }
                    match changed.get("t.marks") {
                        .some(text) => match json.decode<List<Float>>(text) {
                            .ok(value) => {
                                t.marks = value
                            }
                            .err(why) => {
                                std.refuse(why)
                            }
                        }
                        .none => {}
                    }
                }
                .err(why) => {
                    std.refuse(why)
                }
            }
        }
        .err(why) => {
            std.refuse(why)
        }
    }
}

op "reset"

/// Set the count back to zero.
destructive action reset(t: Tally) (icon: .rotate_ccw, did: "reset the count") {
    match engine.call("reset", "[[{json.encode(t.count)},{json.encode(t.words)},{json.encode(t.marks)}]]") {
        .ok(answer) => {
            match json.decode<Map<Text>>(answer) {
                .ok(changed) => {
                    match changed.get("t.count") {
                        .some(text) => match json.decode<Int>(text) {
                            .ok(value) => {
                                t.count += value - t.count
                            }
                            .err(why) => {
                                std.refuse(why)
                            }
                        }
                        .none => {}
                    }
                    match changed.get("t.words") {
                        .some(text) => match json.decode<Text>(text) {
                            .ok(value) => {
                                t.words = value
                            }
                            .err(why) => {
                                std.refuse(why)
                            }
                        }
                        .none => {}
                    }
                    match changed.get("t.marks") {
                        .some(text) => match json.decode<List<Float>>(text) {
                            .ok(value) => {
                                t.marks = value
                            }
                            .err(why) => {
                                std.refuse(why)
                            }
                        }
                        .none => {}
                    }
                }
                .err(why) => {
                    std.refuse(why)
                }
            }
        }
        .err(why) => {
            std.refuse(why)
        }
    }
}

op "spell"

/// Spell the count in words.
action spell(t: Tally) (icon: .file_text, did: "spelled the count") {
    match engine.call("spell", "[[{json.encode(t.count)},{json.encode(t.words)},{json.encode(t.marks)}]]") {
        .ok(answer) => {
            match json.decode<Map<Text>>(answer) {
                .ok(changed) => {
                    match changed.get("t.count") {
                        .some(text) => match json.decode<Int>(text) {
                            .ok(value) => {
                                t.count += value - t.count
                            }
                            .err(why) => {
                                std.refuse(why)
                            }
                        }
                        .none => {}
                    }
                    match changed.get("t.words") {
                        .some(text) => match json.decode<Text>(text) {
                            .ok(value) => {
                                t.words = value
                            }
                            .err(why) => {
                                std.refuse(why)
                            }
                        }
                        .none => {}
                    }
                    match changed.get("t.marks") {
                        .some(text) => match json.decode<List<Float>>(text) {
                            .ok(value) => {
                                t.marks = value
                            }
                            .err(why) => {
                                std.refuse(why)
                            }
                        }
                        .none => {}
                    }
                }
                .err(why) => {
                    std.refuse(why)
                }
            }
        }
        .err(why) => {
            std.refuse(why)
        }
    }
}

/// The board: the count large, the buttons that run the tally's actions, its words, the
/// count over time, and the person's choice of step.
view board(t: Tally, p: Preferences) {
    engine.view("board", "[[{json.encode(t.count)},{json.encode(t.words)},{json.encode(t.marks)}],[{json.encode(p.in_tens)}]]", places: [t, p], words: ["Add ten", "Add one", "Spell it", "Reset", "Count in tens", "The count in words", "Count", "Add to the count to see it climb.", "Over time"])
}
