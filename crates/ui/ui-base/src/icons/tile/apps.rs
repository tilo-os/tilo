//! Application illustrations for the dock and launcher. Work at the size of
//! the mark inside a tile, with a strong outline and one identifying detail.

use super::{CORAL, FOLD, GOLD, INK, Layer, MINT, NAVY, PAPER, SHADE, SKY, SUN};

pub(super) const DATABASE: &[Layer] = &[
    (SHADE, "M3 6H21V19C21 25 3 25 3 19Z"),
    (FOLD, "M3 6H21V18C21 24 3 24 3 18Z"),
    (
        INK,
        "M3 10C6 14 18 14 21 10V12C18 16 6 16 3 12ZM3 15C6 19 18 19 21 15V17C18 21 6 21 3 17Z",
    ),
    (PAPER, "M3 6C3 0 21 0 21 6S3 12 3 6Z"),
    (SKY, "M7 6C7 3.5 17 3.5 17 6S7 8.5 7 6Z"),
];

pub(super) const GIT: &[Layer] = &[
    (
        PAPER,
        "M5 5H8V13Q10 11 13 11Q15 11 15 8H18Q18 14 13 14Q8 14 8 19V20H5Z",
    ),
    (
        PAPER,
        "M3 5A3.5 3.5 0 1 0 10 5A3.5 3.5 0 1 0 3 5M3 19A3.5 3.5 0 1 0 10 19A3.5 3.5 0 1 0 3 19",
    ),
    (
        NAVY,
        "M5 5A1.5 1.5 0 1 0 8 5A1.5 1.5 0 1 0 5 5M5 19A1.5 1.5 0 1 0 8 19A1.5 1.5 0 1 0 5 19",
    ),
    (GOLD, "M12.5 8A4 4 0 1 0 20.5 8A4 4 0 1 0 12.5 8"),
    (NAVY, "M15 8A1.5 1.5 0 1 0 18 8A1.5 1.5 0 1 0 15 8"),
];

pub(super) const COMPARE: &[Layer] = &[
    (
        NAVY,
        "M1 5Q1 3 3 3H21Q23 3 23 5V19Q23 21 21 21H3Q1 21 1 19Z",
    ),
    (
        FOLD,
        "M4 6H10V8H4ZM14 6H20V8H14ZM4 16H9V18H4ZM14 16H20V18H14Z",
    ),
    (CORAL, "M2 10H11V14H2Z"),
    (MINT, "M13 10H22V14H13Z"),
    (PAPER, "M11 2H13V22H11Z"),
];

pub(super) const CHIP: &[Layer] = &[
    (
        GOLD,
        "M6 1H8V23H6ZM11 1H13V23H11ZM16 1H18V23H16ZM1 6H23V8H1ZM1 11H23V13H1ZM1 16H23V18H1Z",
    ),
    (
        NAVY,
        "M4 6Q4 4 6 4H18Q20 4 20 6V18Q20 20 18 20H6Q4 20 4 18Z",
    ),
    (MINT, "M8 8H16V16H8Z"),
    (FOLD, "M8 8H16L8 16Z"),
];

pub(super) const CONTAINERS: &[Layer] = &[
    (SHADE, "M2 8L12 3L22 8V18L12 24L2 18Z"),
    (PAPER, "M2 7L12 1L22 7L12 13Z"),
    (FOLD, "M2 7L12 13V23L2 17Z"),
    (GOLD, "M12 13L22 7V17L12 23Z"),
    (INK, "M6 4.6L8 3.4L18 9.4V14L16 15.2V10.6Z"),
];

pub(super) const MONITOR: &[Layer] = &[
    (
        FOLD,
        "M1 5Q1 3 3 3H21Q23 3 23 5V17Q23 19 21 19H3Q1 19 1 17ZM7 20H17V22H7Z",
    ),
    (NAVY, "M3 5H21V17H3Z"),
    (
        MINT,
        "M3 11H7L10 6L13 13L15 9L17 11H21V13H16L15.5 12.5L13 16H12L9.7 10.5L8.2 13H3Z",
    ),
];

pub(super) const PASSWORDS: &[Layer] = &[
    (SHADE, "M2 18L10 10A7 7 0 1 1 15 15L13 17H10V20H7V23H2Z"),
    (GOLD, "M2 17L10 9A7 7 0 1 1 15 14L13 16H10V19H7V22H2Z"),
    (PAPER, "M2 17L10 9L11 10L2 19Z"),
    (NAVY, "M14.5 7A2.5 2.5 0 1 1 19.5 7A2.5 2.5 0 1 1 14.5 7"),
];

const SHIELD: &str = "M12 1Q16 4 22 4V10Q22 19 12 23Q2 19 2 10V4Q8 4 12 1Z";
pub(super) const AUTHENTICATOR: &[Layer] = &[
    (PAPER, SHIELD),
    (FOLD, "M12 1Q16 4 22 4V10Q22 19 12 23Z"),
    (NAVY, "M5.5 12L7.6 9.9L10.5 12.8L16.8 6.5L19 8.7L10.5 17.2Z"),
];

pub(super) const FIREWALL: &[Layer] = &[
    (NAVY, SHIELD),
    (CORAL, "M4 6H10V10H4ZM12 6H20V10H12Z"),
    (
        GOLD,
        "M4 12H7V16Q5 15 4 12ZM9 12H15V16H9ZM17 12H20Q19 15 17 16Z",
    ),
    (PAPER, "M8 18H16L12 21Z"),
];

pub(super) const SHORTCUTS: &[Layer] = &[
    (SHADE, "M14 2L3 15H10L8 24L22 10H14Z"),
    (PAPER, "M13 1H18L13 10H21L7 23L10 14H3Z"),
    (GOLD, "M10 14L21 10L7 23Z"),
];

pub(super) const CARDS: &[Layer] = &[
    (NAVY, "M1 8Q0 6 2 5L15 1Q17 0 18 3L21 15L5 20Z"),
    (GOLD, "M3 6Q3 4 5 4H20V19H3Z"),
    (
        PAPER,
        "M5 9Q5 7 7 7H21Q23 7 23 9V20Q23 22 21 22H7Q5 22 5 20Z",
    ),
    (INK, "M8 11H18V13H8ZM8 16H15V18H8Z"),
];

pub(super) const PUBLISH: &[Layer] = &[
    (FOLD, "M2 14H6V18H18V14H22V19Q22 22 19 22H5Q2 22 2 19Z"),
    (PAPER, "M3 10L12 1L21 10H15V16H9V10Z"),
    (GOLD, "M12 1L21 10H15V16H12Z"),
];

pub(super) const PDF: &[Layer] = &[
    (SHADE, "M4 3H15L20 8V23H4Z"),
    (PAPER, "M4 3Q4 1 6 1H14L20 7V20Q20 22 18 22H6Q4 22 4 20Z"),
    (FOLD, "M14 1L20 7H14Z"),
    (CORAL, "M1 10H22V19H1Z"),
    (
        PAPER,
        "M3 17V12H7V15H4.5V17ZM4.5 13V14H5.8V13ZM9 12H12Q14 12 14 14.5T12 17H9ZM10.5 13V16H11.5Q12.5 16 12.5 14.5T11.5 13ZM16 12H20V13.3H17.5V14H19.5V15.3H17.5V17H16Z",
    ),
];

pub(super) const TODAY: &[Layer] = &[
    (SUN, "M5 11A7 7 0 1 1 19 11A7 7 0 1 1 5 11"),
    (PAPER, "M1 12Q6 10 12 13T23 12V16Q18 19 12 16T1 16Z"),
    (FOLD, "M4 18Q8 17 12 19T20 19Q17 23 12 22T4 18Z"),
];

pub(super) const VIEWS: &[Layer] = &[
    (PAPER, "M0 12Q12 -5 24 12Q12 29 0 12Z"),
    (SKY, "M5 12A7 7 0 1 0 19 12A7 7 0 1 0 5 12"),
    (NAVY, "M8 12A4 4 0 1 0 16 12A4 4 0 1 0 8 12"),
    (PAPER, "M8 9A2 2 0 1 0 12 9A2 2 0 1 0 8 9"),
];

pub(super) const MIGRATIONS: &[Layer] = &[
    (GOLD, "M14 7H19L23 12V18H14Z"),
    (NAVY, "M16 9H18L21 13H16Z"),
    (PAPER, "M1 5Q1 3 3 3H13Q15 3 15 5V18H1Z"),
    (SKY, "M3 9H8V6L13 10.5L8 15V12H3Z"),
    (
        NAVY,
        "M3 18A3 3 0 1 0 9 18A3 3 0 1 0 3 18M15 18A3 3 0 1 0 21 18A3 3 0 1 0 15 18",
    ),
    (
        FOLD,
        "M5 18A1 1 0 1 0 7 18A1 1 0 1 0 5 18M17 18A1 1 0 1 0 19 18A1 1 0 1 0 17 18",
    ),
];

pub(super) const SETUP: &[Layer] = &[
    (SHADE, "M1 21Q1 14 10 14T19 21V23H1Z"),
    (FOLD, "M1 20Q1 13 10 13T19 20V22H1Z"),
    (PAPER, "M5 7A5 5 0 1 0 15 7A5 5 0 1 0 5 7"),
    (NAVY, "M15 17A4 4 0 1 0 23 17A4 4 0 1 0 15 17"),
    (MINT, "M13 15A5 5 0 1 0 23 15A5 5 0 1 0 13 15"),
    (NAVY, "M14.5 15L16 13.5L17.5 15L20 12.5L21.5 14L17.5 18Z"),
];

pub(super) const POKER: &[Layer] = &[
    (
        GOLD,
        "M1 5H23Q23 14 12 14T1 5ZM4 7Q4 12 12 12T20 7ZM10 14H14V19H10Z",
    ),
    (SUN, "M5 2H19Q19 16 12 16T5 2Z"),
    (PAPER, "M5 2H19V4H5Z"),
    (
        NAVY,
        "M12 5C10 7 7 9 10 11Q11 11.5 12 10L11 12H13L12 10Q13 11.5 14 11C17 9 14 7 12 5ZM6 20Q6 18 8 18H16Q18 18 18 20V22H6Z",
    ),
    (GOLD, "M9 19H15V21H9Z"),
];

pub(super) const WINDOW: &[Layer] = &[
    (SHADE, "M1 6H23V19Q23 22 20 22H4Q1 22 1 19Z"),
    (
        PAPER,
        "M1 6Q1 3 4 3H20Q23 3 23 6V18Q23 20 21 20H3Q1 20 1 18Z",
    ),
    (NAVY, "M1 6Q1 3 4 3H20Q23 3 23 6V9H1Z"),
    (MINT, "M4 5H6V7H4Z"),
    (GOLD, "M8 5H10V7H8Z"),
    (FOLD, "M1 9H8V20H3Q1 20 1 18Z"),
    (SKY, "M10 12H20V14H10ZM10 16H17V18H10Z"),
];

pub(super) const DEVICES: &[Layer] = &[
    (
        PAPER,
        "M1 5Q1 3 3 3H18Q20 3 20 5V16Q20 18 18 18H3Q1 18 1 16ZM6 19H15V21H6Z",
    ),
    (NAVY, "M3 5H18V15H3Z"),
    (SKY, "M3 15L12 6V15Z"),
    (SHADE, "M11 10H20V21H11Z"),
    (
        NAVY,
        "M13 10Q13 8 15 8H21Q23 8 23 10V21Q23 23 21 23H15Q13 23 13 21Z",
    ),
    (MINT, "M15 10H21V19H15Z"),
    (PAPER, "M17 20H19V21H17Z"),
];
