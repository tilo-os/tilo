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

/// A transient pill that answers something that just changed: the level a volume or brightness
/// key set, the mode a chord switched, the track a transport key moved.
///
/// It leads with a glyph, says what it read, and shows an amount as a bar with its value in a
/// column of its own, so a reading gaining a digit never changes the pill's shape. It takes no
/// focus and no pointer; it comes in and goes on one spring, and reduced motion draws it where it
/// belongs. A person who cannot see it is told its line politely while it stands.
#[derive(Component, Default, Clone, Debug, PartialEq)]
#[component(name = "Readout", role = "Label", label = "name")]
pub struct ReadoutProps {
    /// What it reads, in words: the device a level is about, or what a mode now is.
    #[component(required, positional)]
    pub name: String,
    /// The value where it reads one, kept in a column of its own: "65%", "Muted", "Off".
    pub value: Option<String>,
    /// The widest the value column ever reads ("100%"), so the pill keeps one shape from 9% to
    /// 10%: the column is as wide as this, whatever the reading is now.
    pub value_widest: Option<String>,
    /// The level, from 0 to 1, drawn as a bar under the words; none for a readout said in words
    /// only. A muted level keeps the bar's length and empties its fill.
    pub level: Option<f64>,
    /// The glyph it leads with: a speaker, headphones, a display, a keyboard, or what a mode is.
    pub glyph: Option<Icon>,
    /// How the glyph is inked: `lit` for something that is on, `dim` for something off, `warn`
    /// where it asks for the person's attention (a muted microphone).
    pub glyph_ink: GlyphInk,
    /// What it reads stands for nothing (a muted output): its value is drawn dimmed.
    pub value_dim: bool,
    /// The chord that asked for it, drawn after the words in the caption's size.
    pub chord: Option<String>,
    /// Whether it stands now: it comes in when this turns true and goes when it turns false, on
    /// one spring that a reversal continues from where it is drawn.
    pub visible: bool,
    /// What a person who cannot see it is told, where the words and the value are not it.
    pub spoken: Option<String>,
    /// The pace it comes and goes at: the theme's unless it says otherwise.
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
            if super::Shape::of(&self.props) != super::Shape::of(&props) {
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
