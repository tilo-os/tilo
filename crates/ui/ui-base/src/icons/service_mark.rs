//! The marks of the services a workspace may be bridged to, drawn where a person a bridge speaks for
//! appears: a small glyph in place of words, so "this came from Discord" reads at a glance without a
//! label beside every name. A mark is a filled icon of the set ([`Icon::is_brand`]).

use super::Icon;

/// The mark of `service` (its lowercase id, `discord`), if the set has one; a service without one is
/// named in words instead. Draw it with [`Icon::draw_filled`].
#[must_use]
pub fn service_mark(service: &str) -> Option<Icon> {
    match service {
        "discord" => Some(Icon::Discord),
        _ => None,
    }
}

impl Icon {
    /// Artwork ink when a provider is the subject of a row. Compact controls
    /// and monochrome marks keep the surrounding text ink.
    #[must_use]
    pub const fn provider_ink(self) -> Option<[u8; 3]> {
        match self {
            Self::Claude => Some([209, 102, 70]),
            Self::Gemini => Some([66, 133, 244]),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn discord_has_a_mark_and_others_have_none() {
        let mark = service_mark("discord").expect("a mark");
        assert!(mark.is_brand());
        assert_eq!(service_mark("slack"), None);
    }
}
