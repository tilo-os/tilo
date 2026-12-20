//! [`Avatar`] as a described component.

use vello::peniko::Color;

use tilo_ui_base::icons::Icon;
use tilo_ui_base::{component::Component, component::Described, component::Person};

use super::{Avatar, PresenceStatus};
use tilo_ui_base::widget::AvatarSize;

/// Who someone is, at a glance: their picture, or their initials on their own colour.
#[derive(Clone, Component, Debug, Default, PartialEq)]
#[component(name = "Avatar", role = "Image", label = "name")]
pub struct AvatarProps {
    /// The person or agent it shows.
    #[component(positional)]
    pub who: Option<Person>,
    /// What it is called when it shows no one: a group, a thing.
    pub name: Option<String>,
    /// The identity the colour of a face shown by `name` comes from, where the view knows the
    /// person only by their name and key: someone in a public workspace a site lists.
    pub identity: Option<String>,
    /// A glyph instead of initials, on a neutral square: a group, an app.
    pub glyph: Option<Icon>,
    /// A square rather than a circle: an account or a site, not a person.
    pub square: bool,
    /// An empty avatar placeholder: a message that continues its author's run lines up under the
    /// first one's avatar without repeating it.
    pub placeholder: bool,
    /// Where the person's picture is: a content address (`tilo-blob://<hash>`) or a `data:`
    /// address a record carries, read as `ui.Image` reads one. The initials show until it is here.
    pub picture: Option<String>,
    /// The presence colour it wears, `rrggbb`, where the workspace assigned one: the colour the
    /// member row carries, which is not always the one its identity derives.
    pub colour: Option<String>,
    /// How they are: `online`, `away`, `busy` or `offline`, drawn as the dot on their face.
    pub status: Option<String>,
    /// They are in a call now: an arc sweeps round the ring their face wears, or, where motion is
    /// reduced, the ring is lit and still.
    pub call: bool,
    /// Wear the presence ring round the face, in its colour: the ring every face in a stack
    /// wears, for a face a surface draws on its own.
    pub ring: bool,
    /// How large it stands: `.small`, `.regular`, `.large`, `.hero` or `.portrait`. Unsaid,
    /// `.regular`.
    pub size: AvatarSize,
}

/// The colour a `rrggbb` text names, `None` when it does not name one.
#[allow(
    clippy::cast_possible_truncation,
    reason = "each channel is a byte of the colour word"
)]
pub fn colour_of(hex: &str) -> Option<Color> {
    let digits: String = hex.trim().trim_start_matches('#').chars().take(6).collect();
    let value = u32::from_str_radix(&digits, 16).ok()?;
    Some(Color::from_rgb8(
        (value >> 16) as u8,
        (value >> 8) as u8,
        value as u8,
    ))
}

/// The presence dot a `status` text names.
pub(crate) fn status_of(status: &str) -> Option<PresenceStatus> {
    Some(match status.trim() {
        "online" | "available" => PresenceStatus::Online,
        "away" => PresenceStatus::Away,
        "busy" | "focusing" => PresenceStatus::Busy,
        "offline" | "idle" => PresenceStatus::Offline,
        _ => return None,
    })
}

impl AvatarProps {
    /// An explicit portrait overrides the member's own picture.
    pub(crate) fn portrait(&self) -> Option<&str> {
        self.picture
            .as_deref()
            .filter(|s| !s.is_empty())
            .or_else(|| {
                self.who
                    .as_ref()?
                    .picture
                    .as_deref()
                    .filter(|s| !s.is_empty())
            })
    }

    /// What it is called, and the identity its colour comes from.
    #[must_use]
    pub fn name_and_identity(&self) -> (String, String) {
        self.who.as_ref().map_or_else(
            || {
                let name = self.name.clone().unwrap_or_default();
                let identity = self.identity.clone().unwrap_or_else(|| name.clone());
                (name, identity)
            },
            |who| (who.name.clone(), who.identity.id().to_owned()),
        )
    }
}

impl Described for Avatar {
    type Props = AvatarProps;

    fn from_props(_key: &str, props: AvatarProps) -> Self {
        let (name, identity) = props.name_and_identity();
        let mut avatar = match props.who {
            Some(who) => Self::of(who),
            None => Self::person(name, identity),
        };
        if let Some(glyph) = props.glyph {
            avatar = avatar.with_glyph(glyph);
        }
        if props.square {
            avatar = avatar.square();
        }
        if props.placeholder {
            avatar = avatar.placeholder();
        }
        if let Some(picture) = props.picture.filter(|url| !url.is_empty()) {
            avatar = avatar.with_picture_url(picture);
        }
        if let Some(colour) = props.colour.as_deref().and_then(colour_of) {
            avatar = avatar.with_presence(colour);
        }
        if let Some(status) = props.status.as_deref().and_then(status_of) {
            avatar = avatar.status(status);
        }
        avatar.call = props.call;
        avatar.ring = props.ring;
        avatar.size = props.size;
        avatar
    }

    fn set_props(&mut self, props: AvatarProps) -> bool {
        let (name, identity) = props.name_and_identity();
        let picture = props
            .picture
            .clone()
            .or_else(|| props.who.as_ref().and_then(|who| who.picture.clone()))
            .filter(|url| !url.is_empty());
        self.name = name;
        self.identity = identity;
        self.who = props.who;
        self.glyph = props.glyph;
        self.neutral = props.glyph.is_some();
        self.square = props.square || props.glyph.is_some();
        self.placeholder = props.placeholder;
        let shown = match &self.picture {
            super::Picture::Lazy { url, .. } => Some(url.clone()),
            super::Picture::None => None,
        };
        if picture != shown {
            self.image = None;
            match picture {
                Some(url) => {
                    self.picture = super::Picture::Lazy {
                        store: crate::pictures::Pictures::window().store().clone(),
                        url,
                    };
                }
                None => self.picture = super::Picture::None,
            }
        }
        self.presence = props.colour.as_deref().and_then(colour_of);
        self.status = props.status.as_deref().and_then(status_of);
        self.call = props.call;
        self.ring = props.ring;
        self.size = props.size;
        if !props.call {
            self.call_since = None;
        }
        self.dirty = true;
        true
    }
}
