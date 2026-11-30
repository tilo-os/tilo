//! [`Spinner`] as a described component.

use tilo_ui_base::tokens::TextRole;
use tilo_ui_base::{component::Builders, component::Component, component::Described};

use super::{DEFAULT_SIZE_PX, Spinner};

/// Something under way whose length is not known, four dots turning and holding still under
/// reduced motion; a progress bar or ring says how far when the share is known.
#[derive(Component, Builders)]
#[component(name = "Spinner", role = "Spinner", label = "label")]
#[builders(widget = Spinner, touch = "self.drawn_step = None")]
pub struct SpinnerProps {
    /// What is under way ("Loading messages"), as assistive technology names it.
    #[component(positional)]
    #[builders(into, setter = "with_label")]
    pub label: Option<String>,
    /// Size it to one line of this text, for a spinner beside a status line; alone at its full
    /// size unless said.
    #[builders(keep)]
    pub beside: Option<TextRole>,
    /// Its own diameter in logical pixels, where it stands on its own.
    #[component(skip)]
    #[builders(setter = "with_size", no_builder)]
    pub size: f32,
}

impl Default for SpinnerProps {
    fn default() -> Self {
        Self {
            label: None,
            beside: None,
            size: DEFAULT_SIZE_PX,
        }
    }
}

impl Described for Spinner {
    type Props = SpinnerProps;

    fn from_props(_key: &str, props: SpinnerProps) -> Self {
        Self {
            props,
            ..Self::new()
        }
    }

    /// Only its name changes in place; it keeps turning from where it was.
    fn set_props(&mut self, props: SpinnerProps) -> bool {
        if props.beside != self.props.beside {
            return false;
        }
        self.props.label = props.label;
        self.props.size = props.size;
        true
    }
}
