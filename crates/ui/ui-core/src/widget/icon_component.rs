//! [`IconWidget`] as a described component.

use crate::widget::IconSize;
use tilo_ui_base::icons::Icon;
use tilo_ui_base::widget::Tone;
use tilo_ui_base::{component::Builders, component::Component, component::Described};

use super::IconWidget;

tilo_ui_base::choice!(IconSize, "IconSize", {
    Small => "small",
    Regular => "regular",
    Large => "large",
    Preview => "preview",
    Thumbnail => "thumbnail",
});

/// One glyph from the icon set, in the theme's ink.
#[derive(Component, Builders)]
#[component(name = "Icon", role = "Image")]
#[builders(widget = IconWidget, touch = "self.dirty = true; self.layout_dirty = true")]
pub struct IconProps {
    /// The glyph.
    #[component(required, positional)]
    #[builders(no_builder)]
    pub icon: Icon,
    /// Present an app using the same artwork and surface as its dock tile.
    #[builders(no_builder, no_set)]
    pub tile: bool,
    /// Unread count on the top trailing corner, capped at 99+ like a dock button.
    #[builders(no_builder, no_set)]
    pub count: Option<i64>,
    /// Mark activity with a dot when there is no positive count.
    #[builders(no_builder, no_set)]
    pub dot: bool,
    /// Give an activity badge the warning tone.
    #[builders(no_builder, no_set)]
    pub alert: bool,
    /// Local day on a Calendar tile. Zero shows the undated grid.
    #[builders(no_builder, no_set)]
    pub calendar_day: i64,
    /// Local minutes since midnight on a Clocks tile. Omit for a static face.
    #[builders(no_builder, no_set)]
    pub clock_minute: Option<i64>,
    /// For a file, show its kind from the name. The supplied glyph is the fallback.
    #[builders(no_builder, no_set)]
    pub file_name: Option<String>,
    /// How large it is: `regular` unless said, `small` beside a caption, `large` beside a title,
    /// or `preview` and `thumbnail` for regular and enlarged file artwork.
    #[builders(setter = "sized", into, clear)]
    pub size: Option<IconSize>,
    /// Recede beside its label, in secondary ink.
    #[builders(no_builder, no_set)]
    pub secondary: bool,
    /// Take the accent's ink, for the one glyph that marks what is chosen.
    #[builders(no_builder, no_set)]
    pub accent: bool,
    /// A status the glyph means, in that status's colour: a passed check, a warning sign.
    #[builders(no_builder, no_set)]
    pub tone: Option<Tone>,
    /// What the glyph means, where it stands without words beside it.
    #[builders(keep)]
    pub description: Option<String>,
}

impl Default for IconProps {
    fn default() -> Self {
        Self {
            icon: Icon::Info,
            tile: false,
            count: None,
            dot: false,
            alert: false,
            calendar_day: 0,
            clock_minute: None,
            file_name: None,
            size: None,
            secondary: false,
            accent: false,
            tone: None,
            description: None,
        }
    }
}

impl IconProps {
    pub(crate) fn glyph(&self) -> Icon {
        self.file_name.as_deref().map_or(
            self.icon,
            |name| match tilo_ui_base::icons::icon_for_path(
                std::path::Path::new(name),
                self.icon == Icon::Folder,
            ) {
                Icon::File => self.icon,
                other => other,
            },
        )
    }
}

impl Described for IconWidget {
    type Props = IconProps;

    fn from_props(_key: &str, props: IconProps) -> Self {
        let icon = props.glyph();
        let IconProps {
            icon: _,
            tile,
            count,
            dot,
            alert,
            calendar_day,
            clock_minute,
            file_name,
            size,
            secondary,
            accent,
            tone,
            description,
        } = props;
        let mut widget = Self::new(icon).sized(size.unwrap_or_default());
        widget.props.tile = tile;
        widget.props.count = count;
        widget.props.dot = dot;
        widget.props.alert = alert;
        widget.props.calendar_day = calendar_day;
        widget.props.clock_minute = clock_minute;
        widget.props.file_name = file_name;
        let widget = match (tone, accent, secondary) {
            (Some(tone), _, _) => widget.tone(tone),
            (None, true, _) => widget.accent(),
            (None, false, true) => widget.dim(),
            (None, false, false) => widget,
        };
        match description.filter(|it| !it.trim().is_empty()) {
            Some(it) => widget.describing(it),
            None => widget,
        }
    }

    fn set_props(&mut self, props: IconProps) -> bool {
        let tint = match (props.tone, props.accent, props.secondary) {
            (Some(tone), _, _) => super::Tint::Tone(tone),
            (None, true, _) => super::Tint::Accent,
            (None, false, true) => super::Tint::Dim,
            (None, false, false) => super::Tint::Primary,
        };
        if self.props.count != props.count
            || self.props.dot != props.dot
            || self.props.alert != props.alert
        {
            self.props.count = props.count;
            self.props.dot = props.dot;
            self.props.alert = props.alert;
            self.dirty = true;
        }
        if self.props.tile != props.tile
            || self.props.calendar_day != props.calendar_day
            || self.props.clock_minute != props.clock_minute
        {
            self.props.calendar_day = props.calendar_day;
            self.props.clock_minute = props.clock_minute;
            self.props.tile = props.tile;
            self.dirty = true;
        }
        self.set_glyph(props.glyph(), props.size.unwrap_or_default(), tint);
        if self.props.file_name.is_some() != props.file_name.is_some() {
            self.dirty = true;
        }
        self.props.file_name = props.file_name;
        self.set_description(props.description.filter(|it| !it.trim().is_empty()));
        true
    }
}
