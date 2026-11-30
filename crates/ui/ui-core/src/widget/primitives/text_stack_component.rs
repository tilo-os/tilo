//! [`TextStack`] as a described component.

use tilo_ui_base::widget::Tone;
use tilo_ui_base::{component::Builders, component::Component, component::Described};

use super::TextStack;

/// A title over a secondary line and an optional third (a file's name over its folder, a person
/// over their role), each one line cut short with an ellipsis.
#[derive(Component, Default, Builders)]
#[component(name = "TextStack", role = "Group", label = "title")]
#[builders(widget = TextStack, touch = "self.mark_dirty()")]
pub struct TextStackProps {
    /// The first line, in the body's medium weight.
    #[component(required, positional)]
    pub title: String,
    /// The line under the title, in secondary ink.
    #[builders(keep)]
    pub secondary: Option<String>,
    /// A third line, in tertiary ink.
    #[builders(keep)]
    pub tertiary: Option<String>,
    /// A status the secondary line means, in its colour: "Failed" in danger.
    pub tone: Option<Tone>,
    /// A dense row's or a bar's stack: a smaller title.
    #[builders(keep)]
    pub dense: bool,
}

impl Described for TextStack {
    type Props = TextStackProps;

    fn from_props(_key: &str, props: TextStackProps) -> Self {
        let TextStackProps {
            title,
            secondary,
            tertiary,
            tone,
            dense,
        } = props;
        let mut stack = Self::new(title)
            .secondary(secondary.unwrap_or_default())
            .tertiary(tertiary.unwrap_or_default());
        if dense {
            stack = stack.dense();
        }
        stack.props.tone = tone;
        stack
    }

    fn set_props(&mut self, props: TextStackProps) -> bool {
        if props.dense != self.props.dense {
            return false;
        }
        self.set_lines(
            &props.title,
            props.secondary.as_deref().unwrap_or_default(),
            props.tertiary.as_deref().unwrap_or_default(),
        );
        if self.props.tone != props.tone {
            self.props.tone = props.tone;
            self.dirty = true;
        }
        true
    }
}
