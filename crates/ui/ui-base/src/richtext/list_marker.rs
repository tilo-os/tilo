//! List numbering shared by the editor and its hosted document.

/// The ordinal of item `ordinal` (1-based) of a numbered list at `depth`,
/// as it is shown: TeX's `enumerate` labels, `1.` / `(a)` / `i.` / `A.`,
/// repeating past the fourth level. Markdown keeps the digits; this is only
/// what the page and a screen reader show.
#[must_use]
pub fn ordinal_label(ordinal: u32, depth: u8) -> String {
    let n = ordinal.max(1);
    match depth % 4 {
        0 => format!("{n}."),
        1 => format!("({})", alphabetic(n, b'a')),
        2 => format!("{}.", roman(n)),
        _ => format!("{}.", alphabetic(n, b'A')),
    }
}

/// Bijective base 26: 1 is `a`, 26 `z`, 27 `aa`.
fn alphabetic(mut n: u32, first: u8) -> String {
    let mut letters = Vec::new();
    while n > 0 {
        n = n.saturating_sub(1);
        let offset = u8::try_from(n % 26).unwrap_or(0);
        letters.push(char::from(first.saturating_add(offset)));
        n /= 26;
    }
    letters.iter().rev().collect()
}

/// Lower-case Roman numerals; past 3999, which they cannot write, digits.
fn roman(n: u32) -> String {
    if n >= 4000 {
        return n.to_string();
    }
    const STEPS: [(u32, &str); 13] = [
        (1000, "m"),
        (900, "cm"),
        (500, "d"),
        (400, "cd"),
        (100, "c"),
        (90, "xc"),
        (50, "l"),
        (40, "xl"),
        (10, "x"),
        (9, "ix"),
        (5, "v"),
        (4, "iv"),
        (1, "i"),
    ];
    let mut rest = n;
    let mut out = String::new();
    for (value, digits) in STEPS {
        while rest >= value {
            out.push_str(digits);
            rest = rest.saturating_sub(value);
        }
    }
    out
}
