//! The package's own Rust: the op its actions ask and the board its window shows.
//!
//! `tilolang build` compiles this crate to wasm and carries it in the package. It runs in the
//! package's sandbox with nothing to reach, so it only computes from what the package hands it.

use tilolang_rust::{Package, ui};

/// What the package's tilolang asks of its Rust.
struct Tally;

impl Package for Tally {
    fn call(&self, op: &str, input: &str) -> Result<String, String> {
        match op {
            "spell" => count(input).map(spell),
            _ => Err(format!("`{op}` is no op of this package")),
        }
    }

    fn view(&self, name: &str, input: &str) -> Result<ui::Node, String> {
        match name {
            "board" => count(input).map(board),
            _ => Err(format!("`{name}` is no view of this package")),
        }
    }
}

tilolang_rust::export!(Tally);

/// The count the package hands over as text.
fn count(input: &str) -> Result<i64, String> {
    input
        .trim()
        .parse()
        .map_err(|_| format!("{input:?} is no count"))
}

/// The board: the count large, and the buttons that run the package's actions by name.
fn board(count: i64) -> ui::Node {
    ui::section("Count").child(
        ui::stack()
            .child(
                ui::text(count.to_string())
                    .prop("role", "display")
                    .prop("numeric", true),
            )
            .child(
                ui::row()
                    .child(
                        ui::button("Add one")
                            .prop("role", "primary")
                            .on("press", "increment")
                            .key("add"),
                    )
                    .child(ui::button("Spell it").on("press", "spell").key("spell"))
                    .child(ui::button("Reset").on("press", "reset").key("reset")),
            ),
    )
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
        assert_eq!(Tally.call("spell", "42"), Ok("forty-two".to_owned()));
        assert_eq!(Tally.call("spell", "100"), Ok("one hundred".to_owned()));
        assert!(Tally.call("spell", "many").is_err());
    }

    #[test]
    fn the_board_s_buttons_run_the_package_s_actions() {
        let board = Tally.view("board", "3").unwrap().to_json();
        for action in ["increment", "spell", "reset"] {
            assert!(
                board.contains(&format!("\"press\":\"{action}\"")),
                "{board}"
            );
        }
    }
}
