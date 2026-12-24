//! [`ListRow`] as a described component.

use crate::widget::AvatarProps;
use tilo_ui_base::icons::Icon;
use tilo_ui_base::widget::Element;
use tilo_ui_base::{
    component::Bound, component::Component, component::Described, component::Event,
    component::ResourceId, component::Value,
};

use super::{Leading, ListRow};
use tilo_ui_base::widget::{MediaAspect, Tone};

/// A row of a list: what an item is, in one line, with the start of its content under it
/// and a quiet fact on its trailing edge.
#[derive(Component, Default)]
#[component(
    name = "ListRow",
    role = "ListItem",
    label = "title",
    presents = "item"
)]
pub struct ListRowProps {
    /// The row's stable key: selection, focus and motion follow it.
    #[component(key)]
    pub key: String,
    /// What the item is: its title. A row that names none shows its item's.
    #[component(positional)]
    pub title: String,
    /// Use a second line when the title does not fit its column.
    pub wrap_title: bool,
    /// Draw the title in strong weight, as for an unread conversation.
    pub emphasized: bool,
    /// A quiet word before the title, on the same line and in the weaker ink: where an item
    /// came from, what it answers.
    pub prefix: Option<String>,
    /// The resource the row shows, which activating the row opens.
    pub item: Option<ResourceId>,
    /// The field its title shows, by the address a field bound to it is named by: the item's id
    /// and the field's, as an action on it is addressed. An agent's rename there is drawn on the
    /// title, as on the field that edits it.
    pub edits: Option<String>,
    /// An optional body line between the title and preview, such as a subject under its sender.
    pub subtitle: Option<String>,
    /// The line under the title: the start of the item's content, the last message.
    pub secondary: Option<String>,
    /// Maximum preview lines. Zero uses one line. Short previews take only the space they need.
    pub secondary_lines: i64,
    /// Where the row stands, when it is part of something it is not drawn under: a subtask's
    /// task, said after its title in its name and drawn as the secondary line.
    pub within: Option<String>,
    /// A line of the row's own under its text: what waits on the item and is not its
    /// content, as a proposal about it reads ("Suggested: move this to the end").
    pub note: Option<String>,
    /// What assistive technology says after the row's name, beyond the lines the row draws: what
    /// the row shows of what it names, for a reader who cannot see it. A row that names one says
    /// its secondary line here instead, so nothing is said twice.
    pub description: Option<String>,
    /// When it happened or is due: the first fact of the row's facts column.
    pub meta: Option<String>,
    /// The tone the trailing fact reads in, where the item it states has one: a day gone by
    /// is overdue.
    pub meta_tone: Tone,
    /// The number of items grouped in this row. Omit the badge at zero.
    pub count: i64,
    /// The item's figure among its facts, as a setting shows it.
    pub value: Option<String>,
    /// Minimum width of the trailing value in tabular digits. Rows without
    /// a value reserve the same column. Zero fits the value to its text.
    pub value_digits: i64,
    /// A short code in the leading column: a method, a kind.
    pub badge: Option<String>,
    /// A mark on the row's edge, after every other fact: pinned, starred, an item's priority.
    pub mark: Option<Icon>,
    /// Spoken meaning of the mark when present, such as “Favorite”.
    pub mark_label: Option<String>,
    /// The tone the mark and the row's checkbox ring read in: the item's priority, a theme
    /// role rather than a colour.
    pub tone: Tone,
    /// A glyph in the leading column: what kind of item it is.
    pub icon: Option<Icon>,
    /// Use the file kind of the title when no explicit icon is given.
    pub file_icon: bool,
    /// Use the full artwork column for a file preview with `file_icon`, or a dock tile for an app.
    pub tile: bool,
    /// A hex colour in the leading column, spoken by name. Takes the place of
    /// the icon when the colour is valid.
    #[component(data)]
    pub swatch: Option<String>,
    /// Zero-based series of a companion chart. The row is its legend entry.
    pub chart_index: Option<i64>,
    /// A preview of the item in the leading column, where its picture's bytes are: a photo's
    /// thumbnail, a document's cover. A row given one leads with the picture; without one it
    /// leads with its kind's glyph.
    pub picture: Option<crate::widget::PictureSource>,
    /// Reserve an artwork column even without a picture. Portrait art keeps the
    /// entire cover visible and shares the grid's generated jacket.
    pub aspect: Option<MediaAspect>,
    /// Whether the row is selected in its list.
    pub selected: bool,
    /// Who the item is: their face among its facts, between when it is due and how far it
    /// has got.
    #[component(part)]
    pub avatar: Option<AvatarProps>,
    /// Who the item is, as their face in the leading column: the face every surface draws them
    /// ([`tilo_ui_base::presence::Face`]), its ring and the ground around it included, so a list
    /// of people lines up in one leading column of faces.
    #[component(part)]
    pub leading: Option<AvatarProps>,
    /// A control on the trailing edge, which moves under the text when the row is narrow.
    #[component(part)]
    pub trailing: Option<Element>,
    /// What stands under the row's text, in the text's column: a picture of the item, or the
    /// line that says why there is none. It is part of the row, read and pressed with it.
    #[component(part)]
    pub below: Option<Element>,
    /// Whether this row is chosen in a set. The whole row is a single
    /// checkbox with a trailing mark. Change the choice on `activate`.
    pub choice: Option<bool>,
    /// Some of the items represented by this choice are selected. Shows a dash
    /// and announces a partially checked box until the next choice is made.
    pub mixed: bool,
    /// A checkbox in the leading column, bound to whether the item is done.
    #[component(bind)]
    pub checkbox: Option<Bound<bool>>,
    /// The checkbox was pressed: what a check is, in the app's words.
    #[component(event(press))]
    pub check: Event,
    /// The pace the row's own motion plays at: its mark coming and going, and the row
    /// arriving, leaving and changing places in its list.
    pub motion: Option<tilo_ui_base::motion::Feel>,
    /// The row stands dense: one quiet line at the caption's size with the small glyph, as
    /// tall as that line and its inset, for a reference under content rather than a list of
    /// items.
    pub dense: bool,
    /// The row was activated (a click, Enter, an assistive technology): open what it shows.
    #[component(event(press))]
    pub activate: Event,
    /// The row reads as subordinate to the rows around it: its title in the weaker ink, as
    /// an outline's quieter branch does.
    pub quiet: bool,
    /// A trailing chevron: activating the row goes on to a page of its own, as a choice that
    /// leads to the next step of a flow does.
    pub disclosure: bool,
}

impl ListRowProps {
    pub(crate) fn preview_lines(&self) -> u8 {
        u8::try_from(self.secondary_lines.clamp(1, 4)).unwrap_or(1)
    }

    pub(crate) fn column_digits(&self) -> u8 {
        u8::try_from(self.value_digits.max(0)).unwrap_or(u8::MAX)
    }

    pub(crate) fn glyph(&self) -> Option<Icon> {
        self.icon.or_else(|| {
            self.file_icon.then(|| {
                tilo_ui_base::icons::icon_for_path(std::path::Path::new(&self.title), false)
            })
        })
    }

    /// The props again, for a list that builds the row anew each time it scrolls into view:
    /// `None` for a row with a trailing control or a part under its text, which is built once.
    #[must_use]
    pub fn reusable(&self) -> Option<Self> {
        if self.trailing.is_some() || self.below.is_some() {
            return None;
        }
        Some(Self {
            key: self.key.clone(),
            title: self.title.clone(),
            wrap_title: self.wrap_title,
            emphasized: self.emphasized,
            prefix: self.prefix.clone(),
            item: self.item.clone(),
            edits: self.edits.clone(),
            subtitle: self.subtitle.clone(),
            secondary: self.secondary.clone(),
            secondary_lines: self.secondary_lines,
            within: self.within.clone(),
            note: self.note.clone(),
            description: self.description.clone(),
            meta: self.meta.clone(),
            meta_tone: self.meta_tone,
            count: self.count,
            value: self.value.clone(),
            value_digits: self.value_digits,
            badge: self.badge.clone(),
            mark: self.mark,
            mark_label: self.mark_label.clone(),
            tone: self.tone,
            icon: self.icon,
            file_icon: self.file_icon,
            tile: self.tile,
            swatch: self.swatch.clone(),
            chart_index: self.chart_index,
            picture: self.picture.clone(),
            aspect: self.aspect,
            selected: self.selected,
            avatar: self.avatar.clone(),
            leading: self.leading.clone(),
            trailing: None,
            below: None,
            choice: self.choice,
            mixed: self.mixed,
            checkbox: self.checkbox.clone(),
            check: self.check.clone(),
            motion: self.motion,
            dense: self.dense,
            activate: self.activate.clone(),
            quiet: self.quiet,
            disclosure: self.disclosure,
        })
    }
}

impl Described for ListRow {
    type Props = ListRowProps;

    fn from_props(key: &str, props: ListRowProps) -> Self {
        let mut row = Self::new(key, String::new());
        row.apply(props);
        row
    }

    /// The texts, marks and selection change in place; a row whose leading column or
    /// trailing control or part under its text changes shape is built again.
    fn set_props(&mut self, props: ListRowProps) -> bool {
        if props.trailing.is_some()
            || self.trailing.is_some()
            || self.tile != props.tile
            || props.below.is_some()
            || self.below.is_some()
            || leading_kind(self.leading.as_ref()) != props_kind(&props)
            || props.choice.is_some() != self.checked.is_some()
            || props.disclosure != self.disclosure
        {
            return false;
        }
        self.apply(props);
        self.dirty = true;
        true
    }
}

/// Which leading column a row has, to tell a change of shape from a change of content.
#[derive(PartialEq, Eq)]
enum Kind {
    None,
    Icon,
    Swatch,
    Badge,
    Checkbox,
    Face,
    /// A picture the window loads, as a media tile.
    Picture,
    Other,
}

fn leading_kind(leading: Option<&Leading>) -> Kind {
    match leading {
        None => Kind::None,
        Some(Leading::Icon(_)) => Kind::Icon,
        Some(Leading::Swatch(_) | Leading::Series(_)) => Kind::Swatch,
        Some(Leading::Badge(_)) => Kind::Badge,
        Some(Leading::Checkbox { .. }) => Kind::Checkbox,
        Some(Leading::Face { .. } | Leading::Avatar { .. }) => Kind::Face,
        Some(Leading::Media { .. }) => Kind::Picture,
        Some(_) => Kind::Other,
    }
}

fn props_kind(props: &ListRowProps) -> Kind {
    if props.leading.is_some() {
        Kind::Face
    } else if props.aspect.is_some()
        || props
            .picture
            .as_ref()
            .is_some_and(|picture| !picture.is_empty())
    {
        Kind::Picture
    } else if props.checkbox.is_some() {
        Kind::Checkbox
    } else if props
        .badge
        .as_deref()
        .is_some_and(|badge| !badge.is_empty())
    {
        Kind::Badge
    } else if props.chart_index.is_some_and(|i| i >= 0)
        || props
            .swatch
            .as_deref()
            .and_then(crate::color::parse_hex)
            .is_some()
    {
        Kind::Swatch
    } else if props.icon.is_some() || props.file_icon {
        Kind::Icon
    } else {
        Kind::None
    }
}

impl ListRow {
    /// Take every described part of `props`.
    #[allow(
        clippy::too_many_lines,
        reason = "the props of a row are taken into the row in one place, in their own order"
    )]
    fn apply(&mut self, props: ListRowProps) {
        let icon = props.glyph();
        self.value_digits = props.column_digits();
        // A selection or icon update can repaint without a new layout.
        // Keep the measured lines for the same caption. Painting it at
        // its limit instead would lift the title out of the row.
        let lines = props.preview_lines();
        if self.secondary_line_count != lines || self.secondary != props.secondary {
            self.secondary_shown = None;
        }
        self.secondary_line_count = lines;
        let ListRowProps {
            key: _,
            title,
            wrap_title,
            emphasized,
            prefix,
            item: _,
            edits,
            subtitle,
            secondary,
            secondary_lines: _,
            within,
            note,
            description,
            meta,
            meta_tone,
            count,
            value,
            value_digits: _,
            badge,
            mark,
            mark_label,
            tone,
            icon: _,
            file_icon,
            tile,
            swatch,
            chart_index,
            picture,
            aspect,
            selected,
            avatar,
            leading,
            trailing,
            below,
            choice,
            mixed,
            checkbox,
            check,
            motion,
            dense,
            activate,
            quiet,
            disclosure,
        } = props;
        // An empty line is no line: a row of a note without a body is one line high.
        let shown = |text: Option<String>| text.filter(|text| !text.is_empty());
        let badge = shown(badge);
        self.title = title;
        // The item and field a write on the title names, read as a field bound to them reads them.
        let written = edits
            .as_deref()
            .and_then(tilo_actions::ActionAddress::parse);
        self.item = written
            .as_ref()
            .map(|at| tilo_actions::logical_resource_id(&at.resource).into_owned());
        self.edits = written.map(|at| at.action);
        self.wrap_title = wrap_title;
        self.file_name = file_icon;
        self.tile = tile;
        self.emphasized = emphasized;
        self.count = usize::try_from(count).ok().filter(|n| *n > 0);
        self.prefix = shown(prefix);
        self.subtitle = shown(subtitle);
        self.secondary = shown(secondary);
        self.within = shown(within);
        self.note = shown(note);
        self.description = shown(description);
        self.meta = shown(meta);
        self.meta_spans = match shown(self.meta.clone()) {
            Some(text) if meta_tone != Tone::Neutral => vec![(text, meta_tone)],
            _ => Vec::new(),
        };
        self.value = shown(value).map(|value| (value, super::RowValue::Body));
        self.mark = mark;
        self.mark_label = mark.and(shown(mark_label));
        self.mark_tone = tone;
        let portrait = |face: &AvatarProps| {
            face.portrait().map(|src| crate::widget::PictureSource {
                src: src.to_owned(),
            })
        };
        let pending = super::PendingPortraits {
            leading: leading.as_ref().and_then(portrait),
            fact: avatar.as_ref().and_then(portrait),
        };
        self.portraits =
            (pending.leading.is_some() || pending.fact.is_some()).then(|| Box::new(pending));
        self.avatar = avatar.map(|avatar| {
            let (name, identity) = avatar.name_and_identity();
            super::FactAvatar {
                name,
                identity,
                who: avatar.who,
                image: None,
                square: avatar.square,
                glyph: avatar.glyph,
            }
        });
        self.checked = choice.map(|chosen| {
            if mixed {
                super::RowCheck::Mixed
            } else {
                super::RowCheck::Multiple(chosen)
            }
        });
        self.selected = selected;
        self.quiet = quiet;
        self.disclosure = disclosure;
        self.feel = motion.unwrap_or(tilo_ui_base::motion::Feel::Standard);
        self.dense = dense;
        self.check_binding = None;
        self.check_identity = None;
        self.check_press = check.press().map(str::to_owned);
        self.check_action = match check.clone() {
            // The app's own action for what a check is: the box holds it, so pressing the box
            // and an agent's invocation of the action are the one route.
            Event::Action(binding) => Some(tilo_ui_base::widget::ActionEmitter::new(
                tilo_ui_controls::Bind::bound(binding),
            )),
            Event::None | Event::View(_) => None,
        };
        let picture = picture.filter(|p| !p.is_empty());
        self.leading = if let Some(face) = leading {
            let (name, identity) = face.name_and_identity();
            let agent = face
                .who
                .as_ref()
                .and_then(|who| who.identity.member_id())
                .is_some_and(|member| !member.is_person());
            let colour = face
                .colour
                .as_deref()
                .and_then(crate::widget::avatar::colour_of);
            match colour {
                // A person leads the row as their face everywhere: the presence face, its ring
                // and the ground around it included, so a list of people lines up in one column.
                Some(colour) => Some(Leading::Face {
                    who: face.who,
                    name,
                    identity,
                    image: None,
                    square: face.square,
                    glyph: face.glyph,
                    agent,
                    colour,
                }),
                // A caller that names no colour still leads with the face's own.
                None => Some(Leading::Avatar {
                    name,
                    identity,
                    image: None,
                    square: face.square,
                    glyph: face.glyph,
                    tint: None,
                    agent,
                }),
            }
        } else if aspect.is_some() || picture.is_some() {
            let source = picture.map_or(crate::widget::MediaSource::Placeholder, |picture| {
                crate::widget::MediaSource::Url {
                    store: crate::pictures::Pictures::window().store().clone(),
                    url: picture.src,
                }
            });
            Some(Leading::Media {
                source,
                aspect: aspect.unwrap_or_default(),
                loaded: None,
            })
        } else if let Some(bound) = checkbox {
            // The box follows the value it is bound to: one set elsewhere (another device, an
            // agent, an undo) shows in the row rather than only in the state behind it.
            let (checked, binding) = tilo_ui_base::widget::binding::local(&bound.state);
            self.check_binding = Some(binding);
            // A box the app gives no action of its own says which field it edits, as every other
            // field-bound control does: an agent or a screen reader naming it reaches the field.
            self.check_identity.clone_from(&bound.identity);
            let on_toggle: Box<dyn FnMut(bool)> = if check.is_none() {
                Box::new(move |checked| {
                    bound.state.set(checked);
                    bound.edited(Value::Bool(checked));
                })
            } else {
                // The app says what a press means; the box shows what it did on the next frame.
                Box::new(move |_| check.fire(None))
            };
            Some(Leading::Checkbox {
                checked,
                on_toggle,
                icon,
            })
        } else if let Some(badge) = badge {
            Some(Leading::Badge(badge))
        } else if let Some(index) = chart_index.and_then(|i| usize::try_from(i).ok()) {
            Some(Leading::Series(index))
        } else {
            swatch
                .as_deref()
                .and_then(crate::color::parse_hex)
                .map(Leading::Swatch)
                .or_else(|| icon.map(Leading::Icon))
        };
        if let Some(control) = trailing {
            *self = std::mem::replace(self, Self::new("", "")).trailing(control);
        }
        if let Some(part) = below {
            *self = std::mem::replace(self, Self::new("", "")).below(part);
        }
        self.set_activate(activate);
    }
}

/// What swiping a row across does: one command on its item, uncovered under the row as it
/// moves.
#[derive(Component, Default)]
#[component(name = "SwipeAction", role = "Button", label = "label")]
pub struct SwipeActionProps {
    /// What it does, in a word or two.
    #[component(required, positional)]
    pub label: String,
    /// The glyph the swipe uncovers: a bin for a destructive command and a check for
    /// another, unless said.
    pub icon: Option<Icon>,
    /// It takes something away: drawn as destructive, and undone rather than confirmed.
    pub destructive: bool,
    /// The swipe completed.
    #[component(event)]
    pub swipe: Event,
}

impl SwipeActionProps {
    /// The same swipe again, its event shared: a row is built anew each time it scrolls in.
    #[must_use]
    pub fn again(&self) -> Self {
        Self {
            label: self.label.clone(),
            icon: self.icon,
            destructive: self.destructive,
            swipe: self.swipe.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{ListRow, ListRowProps};
    use tilo_ui_base::component::Described;

    #[test]
    fn app_artwork_keeps_its_column_when_a_pending_install_finishes() {
        use tilo_ui_base::{icons::Icon, theme::Theme};

        let app = |tile, status: Option<&str>| ListRowProps {
            title: "Notes".into(),
            icon: Some(Icon::Notebook),
            secondary: status.map(str::to_owned),
            tile,
            ..ListRowProps::default()
        };
        let theme = Theme::light();
        let mut text = tilo_ui_base::font_catalog::fixture_renderer();
        let mut extent = |row: &ListRow| {
            row.with_face(|face| face.leading_extent(&face.metrics(&theme), &mut text, &theme))
        };
        let row = ListRow::from_props("notes", app(true, Some("Installing")).reusable().unwrap());
        use tilo_ui_base::{a11y::Role, widget::Widget};
        assert_eq!(row.accessibility().unwrap().role, Role::Group);
        let mut row = row.on_activate(|| {});
        assert_eq!(row.accessibility().unwrap().role, Role::Button);
        let artwork = extent(&row);
        assert!(row.set_props(app(true, None).reusable().unwrap()));
        assert_eq!(extent(&row), artwork);
        let plain = ListRow::from_props("notes", app(false, None));
        assert!(artwork.0 > extent(&plain).0);
    }

    #[test]
    fn large_file_rows_keep_the_name_aligned_when_the_thumbnail_arrives() {
        use tilo_ui_base::{a11y::Role, theme::Theme, widget::Widget};

        let file = |tile, picture| ListRowProps {
            title: "North inlet.png".into(),
            secondary: Some("Image".into()),
            file_icon: true,
            tile,
            picture,
            ..ListRowProps::default()
        };
        let theme = Theme::light();
        let mut text = tilo_ui_base::font_catalog::fixture_renderer();
        let mut extent = |row: &ListRow| {
            row.with_face(|face| face.leading_extent(&face.metrics(&theme), &mut text, &theme))
        };
        let small = ListRow::from_props("inlet", file(false, None));
        let large =
            ListRow::from_props("inlet", file(true, None).reusable().unwrap()).on_activate(|| {});
        assert_eq!(large.accessibility().unwrap().role, Role::ListItem);
        assert!(extent(&large).0 > extent(&small).0);
        let picture = crate::widget::PictureSource {
            src: crate::pictures::FIXTURE_PICTURE.into(),
        };
        let loaded = ListRow::from_props("inlet", file(true, Some(picture)));
        assert_eq!(extent(&large), extent(&loaded));
    }

    #[test]
    fn a_reused_contact_row_does_not_keep_the_previous_portrait() {
        use super::{AvatarProps, Leading};
        let contact = |name: &str, picture: Option<&str>| ListRowProps {
            title: name.into(),
            leading: Some(AvatarProps {
                name: Some(name.into()),
                picture: picture.map(str::to_owned),
                ..Default::default()
            }),
            ..Default::default()
        };
        let mut row = ListRow::from_props(
            "person",
            contact("Ada", Some(crate::pictures::FIXTURE_PICTURE)),
        );
        row.follow_portraits();
        assert!(matches!(
            row.leading,
            Some(Leading::Avatar { image: Some(_), .. })
        ));
        assert!(row.set_props(contact("Grace", None)));
        row.follow_portraits();
        assert!(matches!(
            row.leading,
            Some(Leading::Avatar { image: None, .. })
        ));
    }

    fn row(disclosure: bool) -> ListRowProps {
        ListRowProps {
            key: "existing".to_owned(),
            title: "Use your existing identity".to_owned(),
            secondary: Some("Join from another device or restore a backup".to_owned()),
            disclosure,
            ..ListRowProps::default()
        }
    }

    #[test]
    fn a_partial_choice_becomes_checked_without_replacing_the_row() {
        use tilo_ui_base::widget::Widget;
        let props = |mixed: bool| ListRowProps {
            title: "Winter reading".into(),
            choice: Some(!mixed),
            mixed,
            ..ListRowProps::default()
        };
        let mut row = ListRow::from_props("winter", props(true));
        let before = row.accessibility().unwrap();
        assert!(before.state.mixed);
        assert!(row.set_props(props(false)));
        let after = row.accessibility().unwrap();
        assert_eq!(before.role, after.role);
        assert!(!after.state.mixed);
        assert_eq!(after.state.checked, Some(true));
    }

    #[test]
    fn changing_the_swatch_changes_the_spoken_colour_and_keeps_the_title() {
        use tilo_ui_base::widget::Widget;
        let props = |color: &str| ListRowProps {
            title: "At the pier".into(),
            swatch: Some(color.into()),
            ..ListRowProps::default()
        };
        let mut row = ListRow::from_props("passage", props("#f5d76e"));
        let before = row.accessibility().unwrap();
        assert!(row.set_props(props("#a8cdf5")));
        let after = row.accessibility().unwrap();
        assert_eq!(before.name, after.name);
        assert_ne!(before.value, after.value);
        let expected = crate::widget::ColorSwatch::new(crate::color::parse_hex("#a8cdf5").unwrap());
        assert_eq!(after.value, Some(expected.spoken_name()));
    }

    #[test]
    fn checking_a_choice_keeps_its_caption_at_the_measured_height() {
        let props = |selected| ListRowProps {
            title: "Everything".into(),
            secondary: Some("All records and their history".into()),
            secondary_lines: 4,
            choice: Some(selected),
            ..ListRowProps::default()
        };
        let mut row = ListRow::from_props("all", props(false));
        let theme = tilo_ui_base::theme::Theme::dark();
        tilo_ui_controls::testing::lay_out_in(&mut row, 320.0, 60.0, &theme).unwrap();
        let mut text = tilo_ui_base::font_catalog::fixture_renderer();
        let mut height = |row: &ListRow| row.with_face(|face| face.height(&mut text, &theme));
        let before = height(&row);
        assert!(row.set_props(props(true)));
        assert!((height(&row) - before).abs() < 0.5);
    }

    #[test]
    fn conversation_previews_wrap_and_shrink_on_reuse() {
        use taffy::prelude::TaffyMaxContent;
        use tilo_ui_base::{theme::Theme, widget::Widget};

        let conversation = |preview: &str, lines| ListRowProps {
            title: "Mia Chen".into(),
            subtitle: Some("Floor plans".into()),
            secondary: Some(preview.into()),
            secondary_lines: lines,
            meta: Some("Jun 30, 10:25 AM".into()),
            ..ListRowProps::default()
        };
        let preview = "Please check the new layout before we order the desks for the studio.";
        let mut row = ListRow::from_props("thread", conversation(preview, 2));
        let mut text = tilo_ui_base::font_catalog::fixture_renderer();
        let mut height = |row: &mut ListRow, width| {
            row.build_layout(
                &mut taffy::TaffyTree::new(),
                &Theme::dark(),
                &mut std::collections::HashMap::new(),
            );
            row.measure(
                taffy::Size {
                    width: Some(width),
                    height: None,
                },
                taffy::Size::MAX_CONTENT,
                &mut text,
            )
            .height
        };
        let compact = height(&mut row, 720.0);
        assert!(height(&mut row, 260.0) > compact);
        assert!(row.set_props(conversation("Thanks!", 2)));
        assert_eq!(height(&mut row, 260.0), compact);
        // The preview still fits under the date, even though it wouldn't fit beside it.
        assert!(row.set_props(conversation("Please check the new layout today.", 2)));
        assert_eq!(height(&mut row, 260.0), compact);
        let mut notice = conversation("Please check the new layout today.", 2);
        notice.subtitle = None;
        notice.wrap_title = true;
        assert!(row.set_props(notice));
        let short = height(&mut row, 720.0);
        assert_eq!(height(&mut row, 260.0), short);
        assert!(row.set_props(conversation(preview, 0)));
        assert_eq!(height(&mut row, 260.0), compact);
    }

    #[test]
    fn portrait_titles_expand_on_a_phone_and_return_to_one_line_on_a_wide_shelf() {
        use taffy::prelude::TaffyMaxContent;
        use tilo_ui_base::{theme::Theme, widget::MediaAspect, widget::Widget};

        let mut row = ListRow::from_props(
            "coast",
            ListRowProps {
                title: "The Tide Glass and Other Stories from the Northern Coast".into(),
                secondary: Some("Ada Ferrer".into()),
                aspect: Some(MediaAspect::Portrait),
                disclosure: true,
                ..ListRowProps::default()
            },
        );
        let mut text = tilo_ui_base::font_catalog::fixture_renderer();
        let mut tree = taffy::TaffyTree::new();
        row.build_layout(
            &mut tree,
            &Theme::dark(),
            &mut std::collections::HashMap::new(),
        );
        let mut measure = |width| {
            let size = row.measure(
                taffy::Size {
                    width: Some(width),
                    height: None,
                },
                taffy::Size::MAX_CONTENT,
                &mut text,
            );
            (size.height, row.measured_title_lines)
        };
        // A cover may already be taller than two title lines and a byline.
        let (wide, lines) = measure(680.0);
        assert_eq!(lines, 1);
        let (narrow, lines) = measure(248.0);
        assert_eq!(lines, 2);
        assert!(narrow >= wide);
        assert_eq!(measure(680.0), (wide, 1));

        let theme = Theme::dark();
        let band = vello::kurbo::Rect::new(0.0, 0.0, 680.0, f64::from(wide));
        let cover = row.with_face(|face| face.leading_rect(band, &mut text, &theme));
        assert!(cover.width() >= f64::from(theme.tokens.metrics.avatar_row));
        assert!(cover.height() > cover.width());
        assert!(band.contains_rect(cover));
    }

    #[test]
    fn changing_a_cover_in_place_keeps_the_portrait_slot_and_drops_the_old_image() {
        use tilo_ui_base::widget::{MediaAspect, Widget};

        let book = |src: Option<&str>| ListRowProps {
            title: "The Winter Sea".to_owned(),
            aspect: Some(MediaAspect::Portrait),
            picture: src.map(|src| crate::widget::PictureSource {
                src: src.to_owned(),
            }),
            ..ListRowProps::default()
        };
        let mut row = ListRow::from_props("sea", book(None));
        assert!(row.set_props(book(Some(crate::pictures::FIXTURE_PICTURE))));
        row.sync(&(), &());
        assert!(matches!(
            &row.leading,
            Some(super::Leading::Media {
                aspect: MediaAspect::Portrait,
                loaded: Some(image), ..
            }) if image.width == 64 && image.height == 64
        ));
        assert!(row.set_props(book(None)));
        row.sync(&(), &());
        assert!(matches!(
            &row.leading,
            Some(super::Leading::Media {
                aspect: MediaAspect::Portrait,
                source: crate::widget::MediaSource::Placeholder,
                loaded: None,
            })
        ));
    }

    #[test]
    fn a_row_given_a_picture_leads_with_it_and_one_without_keeps_its_glyph() {
        let picture = crate::widget::PictureSource {
            src: "tilo-blob://preview".to_owned(),
        };
        let with = |picture| ListRowProps {
            key: "beach".to_owned(),
            title: "beach.png".to_owned(),
            picture,
            icon: Some(tilo_ui_base::icons::Icon::FileImage),
            ..ListRowProps::default()
        };
        let row = ListRow::from_props("beach", with(Some(picture)));
        match row.leading.as_ref() {
            Some(super::Leading::Media {
                source: crate::widget::MediaSource::Url { url, .. },
                ..
            }) => assert_eq!(url, "tilo-blob://preview"),
            other => panic!(
                "the picture should lead the row, not {}",
                match other {
                    Some(super::Leading::Icon(_)) => "a glyph",
                    Some(_) => "another column",
                    None => "nothing",
                }
            ),
        }

        // No picture yet: the row leads with its kind's glyph, as it did before previews.
        let row = ListRow::from_props("beach", with(None));
        assert!(
            matches!(row.leading.as_ref(), Some(super::Leading::Icon(_))),
            "the glyph leads a row without a preview"
        );
    }

    #[test]
    fn a_row_that_goes_on_to_a_page_shows_its_chevron_and_keeps_it_in_place() {
        let mut leads_on = ListRow::from_props("existing", row(true));
        assert!(leads_on.disclosure, "the row draws a trailing chevron");
        assert!(
            leads_on.set_props(row(true)),
            "new words beside the chevron change in place"
        );
        assert!(
            !leads_on.set_props(row(false)),
            "a row losing its chevron lays out its columns again"
        );
        assert!(!ListRow::from_props("existing", row(false)).disclosure);
    }
}
