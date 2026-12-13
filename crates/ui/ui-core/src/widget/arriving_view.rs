//! Contracts for widgets whose content arrives asynchronously: reserved skeleton geometry,
//! held-input readiness, and arrival display state.

use tilo_ui_base::widget::SkeletonShape;

/// The box a widget fills when it is the answer of a read: what a placeholder showing it must
/// reserve.
pub trait ReservedShape {
    fn reserved_shape(&self) -> SkeletonShape;
}

/// A widget standing in a window for content that has not arrived yet: the keys a person types
/// meanwhile wait for it, instead of reaching a placeholder that cannot take them, and go to the
/// content once it stands.
pub trait AwaitsContent {
    /// Whether the content is still on its way.
    fn awaits_content(&self) -> bool;

    /// Whether what it shows is about to change: a press its app runs has not been answered, so
    /// what the shell presses into it waits for what that press opens.
    fn awaits_answer(&self) -> bool {
        false
    }
}

/// What an arriving row or view shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Showing {
    /// The reserved space, and the placeholder steps in it.
    Placeholder,
    /// The answer.
    Answer,
    /// Why it could not be read.
    Failure,
}
