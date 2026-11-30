//! The vocabulary a view and its host share: the arguments every node of a UI graph takes, which
//! the language checks a view against and the host reads its props by. One table, so a new
//! argument written in a view is one the host takes the day it is added.

/// The sizing and placement arguments every node takes (`fill`, `min: 12.rem`, `at`): what a
/// view writes and the host reads by name, each as the type it takes.
pub const NODE_ARGS: &[&str] = &[
    "fill", "min", "max", "height", "aspect", "span", "lines", "truncate", "at", "lead", "x", "y",
];
