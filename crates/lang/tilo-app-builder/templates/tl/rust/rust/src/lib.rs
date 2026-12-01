//! The package's own Rust: the tally's type, its actions and the board its window shows.
//!
//! `tilolang build` compiles this crate to wasm and carries it in the package, and declares what
//! the `tally` module declares as the package's own (`rust.tl`, which it writes): the `Tally`
//! type, and actions with history, undo, permissions and agents' calls as every Tilo action has.
//! It runs in the package's sandbox with nothing to reach: an action is handed the tally's fields
//! and answers what it changed, which the system writes.

#[tilolang_rust::package]
pub mod tally {
    use tilolang_rust::ui::{self, Viewed, say};

    /// A count that several people can bump at once, and what it reads as in words.
    #[resource(root)]
    pub struct Tally {
        /// The current count.
        #[field(merge = counter)]
        pub count: i64,
        /// The count in words, as it was spelled last.
        pub words: String,
    }

    /// Add one to the count.
    #[action(icon = plus, did = "added one")]
    pub fn increment(t: &mut Tally) {
        t.count += 1;
    }

    /// Add an amount to the count; a negative one takes it away.
    #[action(icon = plus, did = "added {amount}")]
    pub fn add(t: &mut Tally, amount: i64) -> Result<(), String> {
        t.count = t
            .count
            .checked_add(amount)
            .ok_or("The count would be too large to keep.")?;
        Ok(())
    }

    /// Set the count back to zero.
    #[action(destructive, icon = rotate_ccw, did = "reset the count")]
    pub fn reset(t: &mut Tally) -> Result<(), String> {
        if t.count == 0 {
            return Err("The count is zero already.".to_owned());
        }
        t.count = 0;
        Ok(())
    }

    /// Spell the count in words.
    #[action(icon = file_text, did = "spelled the count")]
    pub fn spell(t: &mut Tally) {
        t.words = super::spell(t.count);
    }

    /// The board: the count large, the buttons that run the tally's actions, and its words,
    /// which a person can also write themselves.
    #[view]
    pub fn board(t: &Viewed<Tally>) -> ui::Node {
        ui::Section::new()
            .title(say("Count"))
            .child(
                ui::stack()
                    .child(
                        ui::Text::new(t.count.to_string())
                            .role(ui::TextRole::Display)
                            .numeric(true),
                    )
                    .child(
                        ui::row()
                            .child(
                                ui::Button::new(say("Add one"))
                                    .icon("plus")
                                    .role(ui::ButtonRole::Primary)
                                    .on_press(run::increment(t))
                                    .keyed("add"),
                            )
                            .child(
                                ui::Button::new(say("Spell it"))
                                    .on_press(run::spell(t))
                                    .keyed("spell"),
                            )
                            .child(
                                ui::Button::new(say("Reset"))
                                    .role(ui::ButtonRole::Destructive)
                                    .enabled(t.count != 0)
                                    .on_press(run::reset(t))
                                    .keyed("reset"),
                            ),
                    )
                    .child(
                        ui::TextInput::new()
                            .placeholder(say("The count in words"))
                            .bind(&t.bind(Tally::WORDS))
                            .keyed("words"),
                    ),
            )
            .into()
    }
}

/// `count` in English words.
fn spell(count: i64) -> String {
    const SMALL: [&str; 20] = [
        "zero",
        "one",
        "two",
        "three",
        "four",
        "five",
        "six",
        "seven",
        "eight",
        "nine",
        "ten",
        "eleven",
        "twelve",
        "thirteen",
        "fourteen",
        "fifteen",
        "sixteen",
        "seventeen",
        "eighteen",
        "nineteen",
    ];
    const TENS: [&str; 10] = [
        "", "", "twenty", "thirty", "forty", "fifty", "sixty", "seventy", "eighty", "ninety",
    ];
    if count < 0 {
        return format!("minus {}", spell(count.saturating_neg()));
    }
    let small = |n: i64| SMALL[usize::try_from(n).unwrap_or(0)];
    match count {
        0..20 => small(count).to_owned(),
        20..100 => {
            let tens = TENS[usize::try_from(count / 10).unwrap_or(0)];
            match count % 10 {
                0 => tens.to_owned(),
                ones => format!("{tens}-{}", small(ones)),
            }
        }
        100..1000 => match count % 100 {
            0 => format!("{} hundred", small(count / 100)),
            rest => format!("{} hundred and {}", small(count / 100), spell(rest)),
        },
        _ => match count % 1000 {
            0 => format!("{} thousand", spell(count / 1000)),
            rest => format!("{} thousand {}", spell(count / 1000), spell(rest)),
        },
    }
}

#[cfg(test)]
mod tests {
    use tilolang_rust::Package as _;

    use super::*;

    #[test]
    fn the_count_is_spelled_in_words() {
        assert_eq!(spell(42), "forty-two");
        assert_eq!(spell(100), "one hundred");
        assert_eq!(spell(-3), "minus three");
    }

    /// An action is handed the tally's fields and answers the ones it changed.
    #[test]
    fn an_action_answers_what_it_changed() {
        assert_eq!(
            tally::Answers.call("spell", r#"[[42,""]]"#),
            Ok(r#"{"t.words":"\"forty-two\""}"#.to_owned())
        );
        assert_eq!(
            tally::Answers.call("add", r#"[[1,"one"],2]"#),
            Ok(r#"{"t.count":"3"}"#.to_owned())
        );
        assert_eq!(
            tally::Answers.call("reset", r#"[[0,""]]"#),
            Err("The count is zero already.".to_owned())
        );
    }

    /// The board draws the tally it is handed, and its controls run the tally's actions on it
    /// and write its words.
    #[test]
    fn the_board_s_controls_run_the_tally_s_actions() {
        fn walk(
            node: &tilolang_rust::serde_json::Value,
            found: &mut Vec<tilolang_rust::serde_json::Value>,
        ) {
            for key in ["on", "bind"] {
                if let Some(held) = node.get(key) {
                    found.push(held.clone());
                }
            }
            for child in node["children"].as_array().into_iter().flatten() {
                walk(child, found);
            }
        }
        let board = tally::Answers.view("board", r#"[[3,"three"]]"#).unwrap();
        let mut found = Vec::new();
        walk(&board.to_value(), &mut found);
        let on_the_tally = |action: &str| tilolang_rust::serde_json::json!({ "run": action, "args": [{ "place": 0 }] });
        for action in ["increment", "spell", "reset"] {
            assert!(
                found
                    .contains(&tilolang_rust::serde_json::json!({ "press": on_the_tally(action) })),
                "{action} in {found:?}"
            );
        }
        assert!(
            found.contains(&tilolang_rust::serde_json::json!({ "place": 0, "field": "words" })),
            "{found:?}"
        );
    }
}
