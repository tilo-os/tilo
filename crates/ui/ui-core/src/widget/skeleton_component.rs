//! [`Skeleton`] as a described component.

use tilo_ui_base::{component::Builders, component::Component, component::Described};
use tilo_ui_base::{widget::MediaAspect, widget::RowLeadingShape, widget::RowShape};

use super::{Skeleton, SkeletonShape};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SkeletonForm {
    /// Lines of body text.
    #[default]
    Text,
    /// A list row.
    Row,
    /// A media card's art and title.
    Media,
    /// A status chip.
    Chip,
    /// A whole page, filling the space it is given.
    Page,
    /// A block `height` tall that another program draws over.
    Block,
}

tilo_ui_base::choice!(SkeletonForm, "SkeletonForm", {
    Text => "text",
    Row => "row",
    Media => "media",
    Chip => "chip",
    Page => "page",
    Block => "block",
});

/// The shape of content still on its way, drawn where it will be and at its size so nothing
/// moves when it arrives; it never shimmers and says "Loading" to assistive technology.
#[derive(Component, Builders)]
#[component(name = "Skeleton", role = "Generic")]
#[builders(widget = Skeleton, touch = "self.dirty = true; self.layout_dirty = true")]
pub struct SkeletonProps {
    /// What it previews: `text` unless said.
    #[component(positional)]
    #[builders(keep)]
    pub shape: Option<SkeletonForm>,
    /// How many lines: of text (3 unless said), or under a row's title (none unless said).
    #[builders(keep)]
    pub lines: Option<i64>,
    /// What leads a row: a mark, an avatar or a tile.
    #[builders(keep)]
    pub leading: Option<RowLeadingShape>,
    /// The shape of a media card's art: `square` unless said.
    #[builders(keep)]
    pub aspect: Option<MediaAspect>,
    /// A block's height in logical pixels.
    #[builders(keep)]
    pub height: Option<f64>,
    /// The shape its form resolves to, which its draw measures and paints.
    #[component(skip)]
    #[builders(keep)]
    pub resolved: SkeletonShape,
}

impl Default for SkeletonProps {
    fn default() -> Self {
        Self {
            shape: None,
            lines: None,
            leading: None,
            aspect: None,
            height: None,
            resolved: SkeletonShape::Text { lines: 3 },
        }
    }
}

impl SkeletonProps {
    fn shape(&self) -> SkeletonShape {
        let lines = |default: u8| {
            self.lines
                .map_or(default, |n| u8::try_from(n.clamp(0, 12)).unwrap_or(default))
        };
        match self.shape.unwrap_or_default() {
            SkeletonForm::Text => SkeletonShape::Text {
                lines: lines(3).max(1),
            },
            SkeletonForm::Row => SkeletonShape::Row(
                RowShape::TITLE
                    .with_secondary(lines(0))
                    .led_by(self.leading.unwrap_or_default()),
            ),
            SkeletonForm::Media => SkeletonShape::Media(self.aspect.unwrap_or_default()),
            SkeletonForm::Chip => SkeletonShape::Chip,
            SkeletonForm::Page => SkeletonShape::Page,
            SkeletonForm::Block => SkeletonShape::Block {
                height: self.height.unwrap_or_default(),
            },
        }
    }
}

impl Described for Skeleton {
    type Props = SkeletonProps;

    fn from_props(_key: &str, props: SkeletonProps) -> Self {
        let resolved = props.shape();
        Self {
            props: SkeletonProps { resolved, ..props },
            ..Self::new(resolved)
        }
    }

    fn set_props(&mut self, props: SkeletonProps) -> bool {
        let resolved = props.shape();
        self.set_shape(resolved);
        self.props = SkeletonProps { resolved, ..props };
        true
    }
}
