//! [`DragSource`](super::DragSource) as a described component.

use tilo_ui_base::widget::Element;
use tilo_ui_base::{
    component::Component, component::Described, component::Event, component::PartViews,
};

use super::DragSource;

tilo_ui_base::part_type!(DragMarkProps);

/// The live status of an icon in an edge preview.
#[derive(Component, Default, Clone)]
#[component(name = "DragMark", role = "Group")]
pub struct DragMarkProps {
    /// The number on the icon.
    pub count: Option<i64>,
    /// Show an unread dot in place of an empty count.
    pub dot: bool,
    /// The icon needs attention.
    pub alert: bool,
    /// Show the running indicator.
    pub running: bool,
    /// This is the shortcut being edited.
    pub selected: bool,
}

/// A view a person can pick up and drag: to a drop target in the same window (a search hit, a
/// row of a list, a message's attachment), carrying `resource`, or, given `files`, out of the
/// window as a real file drag another app can take. The ghost under the pointer says `title`.
///
/// A press that does not travel is the content's own, so a dragged row still opens when clicked
/// and a dragged chip still presses.
#[derive(Component, Default)]
#[component(name = "DragSource", role = "Group", label = "title")]
pub struct DragSourceProps {
    /// The resource the drag carries, as its published address
    /// (`chat.workspace/messages/m1`): what a drop target receives. Empty for a drag of files
    /// alone, which leaves the window.
    #[component(positional, data)]
    pub resource: String,
    /// What the drag's ghost says under the pointer, and what assistive technology reads
    /// instead of the resource's address.
    pub title: Option<String>,
    /// The device files the drag offers another app, by path: a press that travels starts the
    /// desktop's own drag of them, so a person can drop them into another window. Without them
    /// the drag carries its `resource` on this window's drag bus.
    pub files: Vec<String>,
    /// A dedicated grip. A finger drag moves the resource immediately instead of scrolling the surrounding view.
    pub handle: bool,
    /// Whether activation opens the carried resource. A page can offer it as a link while the row keeps its own appearance.
    pub opens_resource: bool,
    /// App icon names in display order for the preview in an edge guide.
    #[component(data)]
    pub preview_tiles: Vec<String>,
    /// Show the glyphs without a tile background.
    pub preview_plain: bool,
    /// Preferred size of each icon button in the edge guide, in logical pixels.
    pub preview_size: Option<f64>,
    /// Smallest button size before the edge guide summarizes the remaining icons.
    pub preview_min_size: Option<f64>,
    /// What it draws.
    #[component(part(default))]
    pub content: Option<Element>,
    /// Badges and running indicators in the same order as the preview icons.
    #[component(part)]
    pub marks: Vec<DragMarkProps>,
    /// It was picked up and let go without travelling: the content's own press did not take
    /// it. Reported so a source that wraps something inert still says what happened.
    #[component(event(press))]
    pub activate: Event,
}

fn tiles(
    names: &[String],
    marks: Vec<DragMarkProps>,
    plain: bool,
    size: Option<f64>,
    minimum: Option<f64>,
) -> Option<super::super::drag_bus::PreviewTiles> {
    use tilo_ui_base::icons::{Icon, app_glyph};

    if names.is_empty() {
        return None;
    }
    // Bound the artwork even for a very long run. Keep every slot in
    // order, including apps without artwork, and count the entire run.
    Some(super::super::drag_bus::PreviewTiles {
        icons: names
            .iter()
            .take(128)
            .map(|name| Icon::from_name(name).unwrap_or_else(|| app_glyph(name, None)))
            .collect(),
        total: names.len(),
        marks: marks.into(),
        plain,
        minimum: minimum.filter(|v| v.is_finite()).unwrap_or(24.0),
        size: size
            .filter(|v| v.is_finite())
            .unwrap_or(48.0)
            .clamp(24.0, 96.0),
    })
}

impl Described for DragSource {
    type Props = DragSourceProps;

    fn from_props(key: &str, props: DragSourceProps) -> Self {
        let DragSourceProps {
            resource,
            title,
            files,
            handle,
            opens_resource,
            preview_tiles,
            marks,
            preview_plain,
            preview_size,
            preview_min_size,
            content,
            activate,
        } = props;
        let empty = || {
            Box::new(tilo_ui_base::widget::Spacer::token(
                tilo_ui_base::tokens::SpacingStep::S0,
            )) as Element
        };
        let mut source = Self::new(
            key,
            content.unwrap_or_else(empty),
            resource,
            title.unwrap_or_default(),
        )
        .with_files(files.into_iter().map(std::path::PathBuf::from).collect());
        source.handle = handle;
        source.opens_resource = opens_resource;
        source.preview_tiles = tiles(
            &preview_tiles,
            marks,
            preview_plain,
            preview_size,
            preview_min_size,
        );
        source.activate = activate;
        source
    }

    fn set_props(&mut self, props: DragSourceProps) -> bool {
        let DragSourceProps {
            resource,
            title,
            files,
            handle,
            opens_resource,
            preview_tiles,
            marks,
            preview_plain,
            preview_size,
            preview_min_size,
            content,
            activate,
        } = props;
        self.handle = handle;
        self.dirty |= self.opens_resource != opens_resource;
        self.opens_resource = opens_resource;
        self.preview_tiles = tiles(
            &preview_tiles,
            marks,
            preview_plain,
            preview_size,
            preview_min_size,
        );
        self.activate = activate;
        self.set_content(
            content,
            resource,
            title.unwrap_or_default(),
            files.into_iter().map(std::path::PathBuf::from).collect(),
        );
        true
    }

    fn part_views(&mut self, part: &str) -> Option<&mut dyn PartViews> {
        (part == "content").then_some(self as &mut dyn PartViews)
    }
}
