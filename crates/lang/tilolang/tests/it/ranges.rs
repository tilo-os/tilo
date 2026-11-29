//! A `for` over a range of whole numbers (`for i in 0..n`): it counts its ends' numbers, in a
//! statement and in a view, and the checker holds its ends to whole numbers.

use crate::common::{codes, compile_body, validate};

tilo_test_env::scenario! {
    fn a_loop_counts_the_whole_numbers_of_a_range;

    phase a_range_loop_compiles_in_a_fn_an_action_and_a_view;
    {
        let compiled = compile_body(
            "type Tally {\n    total: Int merge counter\n}\n\nroot Tally\n\ndefault view card for Tally\n\n\
             fn sum(n: Int) -> Int {\n    let s = 0\n    for i in 0..n {\n        if i == 7 {\n            return s\n        }\n        s = s + i\n    }\n    s\n}\n\n\
             action add_up(t: Tally, n: Int) {\n    for i in 1..n + 1 {\n        t.total += i\n    }\n}\n\n\
             view card(t: Tally) {\n    row {\n        for i in 0..3 {\n            text(\"{i}\")\n        }\n    }\n    ui.VirtualList(name: \"All\") {\n        for i in 0..1000000 {\n            ui.ListItem(value: \"{i}\") {\n                text(\"{i}\")\n            }\n        }\n    }\n}\n",
        );
        validate(&compiled.wasm);
    }

    phase a_range_whose_ends_are_not_whole_numbers_is_refused;
    {
        let body = |ends: &str| {
            format!(
                "type T {{\n    n: Int merge counter\n}}\n\nroot T\n\ndefault view card for T\n\nview card(t: T) {{\n    text(\"{{t.n}}\")\n}}\n\naction go(t: T) {{\n    for i in {ends} {{\n        t.n += 1\n    }}\n}}\n"
            )
        };
        assert_eq!(codes(&body("0..3")), Vec::<String>::new());
        assert_eq!(codes(&body("0.5..3")), ["E020"], "a range counts whole numbers");
        assert_eq!(codes(&body("0..\"3\"")), ["E020"]);
    }
}
