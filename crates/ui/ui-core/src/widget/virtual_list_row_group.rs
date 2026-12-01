//! What a row's group is: the heading a run of rows stands under, and the tone it reads in.

use tilo_ui_base::widget::Tone;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RowGroup {
    Heading {
        text: String,
        tone: Tone,
        /// The day the heading stands for, as a stored date, where it is a day: the list marks
        /// it in the accent, as the timeline marks today.
        date: Option<String>,
    },
    Tail,
}

impl RowGroup {
    #[must_use]
    pub fn heading(text: impl Into<String>) -> Self {
        Self::Heading {
            text: text.into(),
            tone: Tone::Neutral,
            date: None,
        }
    }
}
