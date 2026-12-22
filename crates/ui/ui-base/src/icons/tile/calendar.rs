//! A date printed on the calendar leaf. Short, open counters and a
//! two-unit stroke keep the numerals readable at small dock sizes.
use super::{Affine, BezPath, Color, Fill, NIGHT_INK, OnceLock, Scene, path_from_d};
use std::fmt::Write as _;

// Seven units wide by ten high. Counter contours wind against the outline.
const DIGITS: [&str; 10] = [
    "M3.5 0Q7 0 7 5T3.5 10T0 5T3.5 0ZM3.5 2Q2 2 2 5T3.5 8T5 5T3.5 2Z",
    "M.8 2L3.6 0H5V8H7V10H.6V8H2.9V2.8L.8 4Z",
    "M.1 3Q.3 0 3.6 0Q7 0 7 3Q7 4.6 5.3 6L3 8H7V10H0V8.3L4 4.6Q5 3.8 5 3Q5 1.9 3.5 1.9Q2.2 1.9 2.1 3.4Z",
    "M0 2.8Q.4 0 3.5 0Q6.8 0 6.8 2.7Q6.8 4.2 5.4 4.8Q7 5.3 7 7Q7 10 3.5 10Q.3 10 0 7L2 6.7Q2.1 8.2 3.5 8.2Q5 8.2 5 6.9Q5 5.8 3.3 5.8H2.4V4H3.3Q4.8 4 4.8 2.8Q4.8 1.8 3.5 1.8Q2.2 1.8 2 3.1Z",
    "M3.7 0H6V6H7V7.8H6V10H4V7.8H0V6ZM4 2.8L2 6H4Z",
    "M.7 0H6.6V1.9H2.4L2.2 3.6Q2.8 3.2 3.9 3.2Q7 3.2 7 6.5Q7 10 3.5 10Q.4 10 0 7.2L2 6.9Q2.3 8.2 3.5 8.2Q5 8.2 5 6.5Q5 5 3.5 5Q2.5 5 2 5.8L.2 5.5Z",
    "M6.9 2.5L5 3Q4.6 1.8 3.6 1.8Q2.1 1.8 2 4.2Q2.8 3.4 4 3.4Q7 3.4 7 6.6Q7 10 3.6 10Q0 10 0 5Q0 0 3.7 0Q6.4 0 6.9 2.5ZM3.5 5.2Q2 5.2 2 6.7T3.5 8.2T5 6.7T3.5 5.2Z",
    "M0 0H7V1.7L3.2 10H1L4.8 2H0Z",
    "M3.5 0Q6.8 0 6.8 2.7Q6.8 4.1 5.5 4.8Q7 5.5 7 7Q7 10 3.5 10T0 7Q0 5.5 1.5 4.8Q.2 4.1 .2 2.7Q.2 0 3.5 0ZM3.5 1.7Q2.2 1.7 2.2 2.9T3.5 4.1T4.8 2.9T3.5 1.7ZM3.5 5.7Q2 5.7 2 7T3.5 8.3T5 7T3.5 5.7Z",
    "M.1 7.5L2 7Q2.4 8.2 3.4 8.2Q4.9 8.2 5 5.8Q4.2 6.6 3 6.6Q0 6.6 0 3.4Q0 0 3.4 0Q7 0 7 5Q7 10 3.3 10Q.6 10 .1 7.5ZM3.5 4.8Q5 4.8 5 3.3T3.5 1.8T2 3.3T3.5 4.8Z",
];

fn digits(day: u8) -> impl Iterator<Item = (usize, f64)> {
    let day = usize::from(day);
    let tens = (day >= 10).then_some((day / 10, 4.0));
    tens.into_iter()
        .chain([(day % 10, if day < 10 { 8.5 } else { 13.0 })])
}

pub(super) fn paint(scene: &mut Scene, transform: Affine, day: u8) {
    static PATHS: [OnceLock<BezPath>; 10] = [const { OnceLock::new() }; 10];
    let [r, g, b, a] = NIGHT_INK;
    for (i, x) in digits(day) {
        scene.fill(
            Fill::NonZero,
            transform.pre_translate((x, 9.5).into()),
            Color::from_rgba8(r, g, b, a),
            None,
            PATHS[i].get_or_init(|| path_from_d(DIGITS[i])),
        );
    }
}

pub(super) fn write_svg(out: &mut String, day: u8) {
    let [r, g, b, _] = NIGHT_INK;
    for (i, x) in digits(day) {
        let _ = write!(
            out,
            r##"<path fill="#{r:02x}{g:02x}{b:02x}" transform="translate({x} 9.5)" d="{}"/>"##,
            DIGITS[i]
        );
    }
}
