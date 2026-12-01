//! [`Readout`] as a described component.

use tilo_ui_base::icons::Icon;
use tilo_ui_base::motion::Feel;
use tilo_ui_base::{component::Component, component::Described};

use super::Readout;

/// How a readout's glyph is inked.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum GlyphInk {
    /// Lit: the thing it names is on.
    #[default]
    Lit,
    /// Dimmed: the thing it names is off.
    Dim,
    /// Warning: it asks for the person's attention.
    Warn,
}

tilo_ui_base::choice!(GlyphInk, "GlyphInk", {
    Lit => "lit",
    Dim => "dim",
    Warn => "warn",
});

/// A transient pill that answers something that just changed: the level a key set, the mode a
/// chord switched, the track a transport key moved. It leads with a glyph and shows an amount as a
/// bar with its value in a column of its own. It takes no focus and no pointer, comes in and goes
/// on one spring, and tells its line politely while it stands. It stands the `s16` inset clear of
/// the edge its layer rests at, above or below, and the `s4` gutter clear of the sides.
#[derive(Component, Default, Clone, Debug, PartialEq)]
#[component(name = "Readout", role = "Label", label = "name")]
pub struct ReadoutProps {
    /// What it reads, in words: the device a level is about, or what a mode now is.
    #[component(required, positional)]
    pub name: String,
    /// The value, in a column of its own.
    pub value: Option<String>,
    /// The widest the value column reads, so 9% and 100% are one shape.
    pub value_widest: Option<String>,
    /// The level, 0 to 1, as a bar under the words; none when it reads words only. A muted level
    /// keeps the bar and empties its fill.
    pub level: Option<f64>,
    /// The glyph it leads with: a speaker, headphones, a display, a keyboard, or what a mode is.
    pub glyph: Option<Icon>,
    /// How the glyph is inked: on, off or warning.
    pub glyph_ink: GlyphInk,
    /// What it reads stands for nothing (a muted output): its value is drawn dimmed.
    pub value_dim: bool,
    /// The chord that asked for it, as the keys a person presses (modifiers first), drawn as the
    /// shared keycaps after the words.
    pub chord: Option<Vec<String>>,
    /// Whether it stands now: one spring in and out, a reversal going on from where it is drawn.
    pub visible: bool,
    /// What a person who cannot see it is told instead of the words.
    pub spoken: Option<String>,
    /// The pace it comes and goes at.
    pub motion: Feel,
}

impl Described for Readout {
    type Props = ReadoutProps;

    fn from_props(_key: &str, props: ReadoutProps) -> Self {
        Self::take(props)
    }

    /// A new reading changes the pill in place: its coming and going and its bar go on from where
    /// they are drawn, so a burst of presses is one motion.
    fn set_props(&mut self, props: ReadoutProps) -> bool {
        let changed = self.props != props;
        if changed {
            // A reading made of other pieces (a level replaced by a mode, a glyph appearing) is
            // built again; one that only says something new keeps its pieces and their springs.
            // So is a reading of something else (another kind or device): its bar fills where the
            // new reading stands rather than easing over from the old one's level.
            let reshaped = self.props.glyph.is_some() != props.glyph.is_some()
                || self.props.level.is_some() != props.level.is_some()
                || self.props.chord.as_ref().is_some_and(|c| !c.is_empty())
                    != props.chord.as_ref().is_some_and(|c| !c.is_empty())
                || self.props.name != props.name
                || self.props.glyph != props.glyph;
            if reshaped {
                self.child = None;
            }
            self.props = props;
            self.revision = self.revision.wrapping_add(1);
            // The pill is as wide as what it reads: new words or a value in a new column measure
            // it again, so the shape follows the reading rather than the first one it drew.
            self.laid_out = false;
        }
        true
    }
}

impl Readout {
    /// The props the pill draws from.
    #[must_use]
    pub fn props(&self) -> &ReadoutProps {
        &self.props
    }
}
