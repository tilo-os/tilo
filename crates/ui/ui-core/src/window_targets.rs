//! What a window's own content shows, as the app that draws it describes it to the shell: what a
//! session finds by name and presses there
//! ([`crate::floating_surface::FloatingSurfaceClientMessage::WindowTargets`]), and what
//! the shell presses on the app
//! ([`crate::floating_surface::FloatingSurfaceHostMessage::PressTarget`]), which answers
//! through the same path an assistive technology's activation takes. A window drawn by
//! another process publishes no surface of the shell's own: the things inside it are
//! the app's, and nothing outside the app could name them without this.

use serde::{Deserialize, Serialize};

/// Most things one window describes.
pub const MAX_TARGETS: usize = 256;

/// What the shell may do to a control of a window's content.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum TargetAction {
    Activate,
    ShowContextMenu,
}

impl TargetAction {
    /// The accessibility action an assistive technology sends to act this way on a
    /// control, which is the one path every action here takes.
    #[must_use]
    pub fn accesskit(self) -> crate::accesskit::Action {
        match self {
            Self::Activate => crate::accesskit::Action::Click,
            Self::ShowContextMenu => crate::accesskit::Action::ShowContextMenu,
        }
    }
}

/// One thing a window's content shows: a control a caller names and presses, or a thing it names
/// and reads (a map, the sentence under it), which answers no press.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WindowTarget {
    pub role: String,
    /// Its name, already in the person's language: what a caller finds it by.
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub identity: Option<String>,
    /// Where it is drawn in the window's content, in logical pixels, as its widget laid it out:
    /// the place a press is aimed at once the control shows.
    pub rect: [f64; 4],
    /// The part of it a person sees now: `None` when a scroll holds it wholly past its edge.
    /// It stays listed either way, so a caller finds it by its words.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shown: Option<[f64; 4]>,
    pub actions: Vec<TargetAction>,
    /// How deep it stands in the tree it is a row of, as a reader hears it: 1 at the top level.
    /// Absent for a control that is no row of one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub level: Option<usize>,
    /// Whether it shows itself the chosen one now: a segment that holds the look, a swatch the
    /// accent, a switch that is on. What a caller tells a control already holding what it would
    /// press by.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub selected: bool,
}

impl WindowTarget {
    /// Whether it can be pressed at all: a thing a window shows that answers no press — a map, a
    /// sentence a person reads — is not one a caller can act on, only name.
    #[must_use]
    pub fn pressable(&self) -> bool {
        !self.actions.is_empty()
    }
}

/// One thing a window's content shows, as the window itself lists it: its name in the
/// person's language, what it does, and where it stands in the window's own coordinates.
#[derive(Clone, Debug, PartialEq)]
pub struct WindowControl {
    pub name: String,
    pub identity: Option<String>,
    /// Where it stands in the window's own coordinates, as its widget laid it out.
    pub rect: (f64, f64, f64, f64),
    /// The part a person sees now ([`WindowTarget::shown`]), in the same coordinates: `None`
    /// when a scroll holds it wholly out of view.
    pub shown: Option<(f64, f64, f64, f64)>,
    /// How deep it stands in the tree it is a row of ([`WindowTarget::level`]).
    pub level: Option<usize>,
    /// Whether it shows itself the chosen one now ([`WindowTarget::selected`]).
    pub selected: bool,
    /// Whether a press on it does something ([`WindowTarget::pressable`]): a heading says
    /// words a caller reads, which a press would land beside.
    pub pressable: bool,
}

impl WindowControl {
    /// The control moved onto the desktop by `x` and `y`: where it stands and the part of it
    /// that shows move together, so a press aimed by either lands where the person sees it.
    #[must_use]
    pub fn moved(mut self, x: f64, y: f64) -> Self {
        self.rect.0 += x;
        self.rect.1 += y;
        self.shown = self.shown.map(|(sx, sy, w, h)| (sx + x, sy + y, w, h));
        self
    }
}

#[cfg(test)]
mod tests {
    use super::WindowControl;

    fn button(shown: Option<(f64, f64, f64, f64)>) -> WindowControl {
        WindowControl {
            name: "Appearance".to_owned(),
            identity: None,
            rect: (8.0, 396.0, 260.0, 32.0),
            shown,
            level: None,
            selected: false,
            pressable: true,
        }
    }

    /// The window's place moves where a control stands and the part of it that shows alike: a
    /// press aimed by either lands where the person sees the control, not where the window's own
    /// corner would have it.
    #[test]
    fn a_control_moved_onto_the_desktop_shows_where_it_went() {
        let moved = button(Some((8.0, 396.0, 260.0, 32.0))).moved(120.0, 240.0);
        assert_eq!(moved.shown, Some((128.0, 636.0, 260.0, 32.0)));
        assert_eq!(button(None).moved(120.0, 240.0).shown, None);
    }
}
