//! The package's Rust: the tally, the person's preferences, the actions on them and the board
//! that shows them.
//!
//! `tilolang build` compiles this crate to wasm and carries it in the package, and declares what
//! the `tally` module declares as the package's own (`rust.tl`, which it writes). It runs in the
//! package's sandbox with nothing to reach: an action is handed the fields it reads and answers
//! what it changed, which the system writes, and a view is handed what it shows.

#[tilolang_rust::package]
pub mod tally {
    use tilolang_rust::ui::{self, Viewed, say};

    /// A count that several people can bump at once, what it reads as in words, and where it
    /// stood after each addition.
    #[resource(root)]
    pub struct Tally {
        /// The current count.
        #[field(merge = counter)]
        pub count: i64,
        /// The count in words, as it was spelled last.
        pub words: String,
        /// The count after each addition, oldest first.
        pub marks: Vec<f64>,
    }

    /// What the person keeps for the tally on every device.
    #[prefs]
    pub struct Preferences {
        /// The board's Add counts in tens.
        #[field(default = false)]
        pub in_tens: bool,
    }

    /// Add one to the count.
    #[action(icon = plus, did = "added one")]
    pub fn increment(t: &mut Tally) -> Result<(), String> {
        add(t, 1)
    }

    /// Add an amount to the count; a negative one takes it away.
    #[action(icon = plus, did = "added {amount}")]
    pub fn add(t: &mut Tally, amount: i64) -> Result<(), String> {
        t.count = t
            .count
            .checked_add(amount)
            .ok_or("The count would be too large to keep.")?;
        #[allow(clippy::cast_precision_loss, reason = "a chart's point, not the count")]
        t.marks.push(t.count as f64);
        Ok(())
    }

    /// Set the count back to zero.
    #[action(destructive, icon = rotate_ccw, did = "reset the count")]
    pub fn reset(t: &mut Tally) -> Result<(), String> {
        if t.count == 0 {
            return Err("The count is zero already.".to_owned());
        }
        t.count = 0;
        t.marks.clear();
        Ok(())
    }

    /// Spell the count in words.
    #[action(icon = file_text, did = "spelled the count")]
    pub fn spell(t: &mut Tally) {
        t.words = super::spell(t.count);
    }

    /// The board: the count large, the buttons that run the tally's actions, its words, the
    /// count over time, and the person's choice of step.
    #[view]
    pub fn board(t: &Viewed<Tally>, p: &Viewed<Preferences>) -> ui::Node {
        let step = if p.in_tens { 10 } else { 1 };
        let adds = if p.in_tens {
            say("Add ten")
        } else {
            say("Add one")
        };
        let count = ui::stack()
            .child(
                ui::Text::new(t.count.to_string())
                    .role(ui::TextRole::Display)
                    .numeric(true),
            )
            .child(
                ui::row()
                    .child(
                        ui::Button::new(adds)
                            .icon("plus")
                            .role(ui::ButtonRole::Primary)
                            .on_press(run::add(t, step))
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
                ui::Toggle::new()
                    .label(say("Count in tens"))
                    .bind(&p.bind(Preferences::IN_TENS))
                    .keyed("tens"),
            )
            .child(
                ui::TextInput::new()
                    .placeholder(say("The count in words"))
                    .bind(&t.bind(Tally::WORDS))
                    .keyed("words"),
            );
        let over_time = ui::Chart::new([ui::Series::new(t.marks.clone()).label(say("Count"))])
            .empty(say("Add to the count to see it climb."))
            .keyed("chart");
        ui::stack()
            .child(ui::Section::new().title(say("Count")).child(count))
            .child(ui::Section::new().title(say("Over time")).child(over_time))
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
    use super::*;

    #[test]
    fn the_count_is_spelled_in_words() {
        assert_eq!(spell(42), "forty-two");
        assert_eq!(spell(100), "one hundred");
        assert_eq!(spell(-3), "minus three");
    }
}
