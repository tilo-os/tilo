//! [`Breadcrumb`] and its segments as described components.

use tilo_ui_base::icons::Icon;
use tilo_ui_base::{
    component::Component, component::Described, component::Event, component::ResourceId,
};

use super::Breadcrumb;

/// Where a page is, as the path to it: each place it is in, a chevron between them, the page itself
/// last.
#[derive(Component, Default)]
#[component(name = "Breadcrumb", role = "Group")]
pub struct BreadcrumbProps {
    /// The places, outermost first; the last is the page itself, which is not pressed.
    #[component(part(default))]
    pub segments: Vec<BreadcrumbSegmentProps>,
    /// A heading already names the current page. Show its parents as links,
    /// keeping the full path for accessibility. A root still shows its name.
    pub parents_only: bool,
    /// A glyph before the first place: a drive, Home.
    pub root_icon: Option<Icon>,
    /// The empty space after the last place was pressed: offer the path as a field to type in.
    #[component(event)]
    pub edit: Event,
}

/// One place of a path: what it is called, and going there.
#[derive(Component, Default)]
#[component(
    name = "BreadcrumbSegment",
    role = "Link",
    label = "label",
    presents = "item"
)]
pub struct BreadcrumbSegmentProps {
    /// The place's stable key.
    #[component(key)]
    pub key: String,
    /// What the place is called: "Documents".
    #[component(required, positional)]
    pub label: String,
    /// The resource the place is: going there opens it.
    pub item: Option<ResourceId>,
    /// The place was pressed: go there.
    #[component(event)]
    pub activate: Event,
}

tilo_ui_base::part_type!(BreadcrumbSegmentProps);

impl BreadcrumbProps {
    pub(crate) fn leading_icon(&self) -> Option<Icon> {
        self.root_icon.or_else(|| {
            (self.parents_only && self.segments.len() == 2).then_some(Icon::ChevronLeft)
        })
    }
}

impl Described for Breadcrumb {
    type Props = BreadcrumbProps;

    fn from_props(key: &str, props: BreadcrumbProps) -> Self {
        let root_icon = props.leading_icon();
        let BreadcrumbProps {
            segments,
            parents_only,
            edit,
            ..
        } = props;
        let mut labels = Vec::with_capacity(segments.len());
        let mut handlers = Vec::with_capacity(segments.len());
        for segment in segments {
            labels.push(segment.label);
            handlers.push(segment.activate.handler());
        }
        let goes = handlers.iter().any(Option::is_some);
        let mut trail = Self::new(labels);
        trail.key = String::from(key);
        trail.parents_only = parents_only;
        if let Some(icon) = root_icon {
            trail = trail.root_icon(icon);
        }
        if goes {
            trail = trail.on_choose(key, move |index| {
                if let Some(Some(go)) = handlers.get_mut(index) {
                    go();
                }
            });
        }
        if let Some(mut edit) = edit.handler() {
            trail = trail.on_edit_requested(move || edit());
        }
        trail
    }

    fn set_props(&mut self, props: BreadcrumbProps) -> bool {
        let root_icon = props.leading_icon();
        let BreadcrumbProps {
            segments,
            parents_only,
            edit,
            ..
        } = props;
        let mut labels = Vec::with_capacity(segments.len());
        let mut handlers = Vec::with_capacity(segments.len());
        for segment in segments {
            labels.push(segment.label);
            handlers.push(segment.activate.handler());
        }
        self.set_segments(labels, parents_only);
        self.root_icon = root_icon;
        if handlers.iter().any(Option::is_some) {
            self.on_navigate = Some(Box::new(move |index| {
                if let Some(Some(go)) = handlers.get_mut(index) {
                    go();
                }
            }));
        } else {
            self.on_navigate = None;
        }
        self.on_edit_requested = edit.handler();
        self.dirty = true;
        true
    }
}
