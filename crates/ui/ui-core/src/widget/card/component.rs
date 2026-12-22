//! [`Card`] as a described component.

use crate::widget::SectionHeader;
use tilo_ui_base::icons::Icon;
use tilo_ui_base::tokens::Rhythm;
use tilo_ui_base::widget::Element;
use tilo_ui_base::{
    component::Component, component::Described, component::Event, component::PartViews,
    component::ResourceId,
};

use super::{Activation, Card};

/// A summary of one thing on a surface of its own: a dashboard's tile, a resource's preview.
#[derive(Component, Default)]
#[component(name = "Card", role = "Group", label = "title", presents = "item")]
pub struct CardProps {
    /// What the card stands for, named in its head.
    pub title: Option<String>,
    /// What assistive technology calls the card, when its title alone does not say it: the title
    /// unless given.
    pub accessible_name: Option<String>,
    /// How many things the card lists, as a count beside its title.
    pub count: Option<i64>,
    /// The glyph naming what the card stands for, leading its title: an app's icon, a file's
    /// kind.
    pub icon: Option<Icon>,
    /// The resource the card summarizes.
    #[component(positional)]
    pub item: Option<ResourceId>,
    /// Whether it is the selected one among its peers.
    pub selected: bool,
    /// Use smaller insets for short choices in a grid. Corner tools keep their clearance.
    pub compact: bool,
    /// An illustrated choice. Frame the sample as an object and lift its decorative
    /// artwork on hover while the label and selection mark stay fixed.
    pub preview: bool,
    /// What the card shows, in order.
    #[component(part(default))]
    pub body: Vec<Element>,
    /// Actions inside the upper trailing corner. Visible on touch and selected
    /// cards, otherwise revealed on hover or keyboard focus.
    #[component(part)]
    pub tools: Vec<Element>,
    /// The card was pressed: open what it stands for.
    #[component(event(press))]
    pub activate: Event,
    /// The pointer came over the card: it is the one under it now.
    #[component(event)]
    pub hover: Event,
    /// The middle button was pressed on the card: run its own second command, as closing a window
    /// from its preview is.
    #[component(event)]
    pub middle: Event,
}

impl Card {
    pub(super) fn tool_layer(&mut self) -> Option<&mut crate::widget::HoverToolbar> {
        if !self.has_tools {
            return None;
        }
        let at = usize::from(self.has_header && !self.media_first);
        self.parts
            .children
            .get_mut(at)?
            .as_any_mut()?
            .downcast_mut()
    }
}

impl Described for Card {
    type Props = CardProps;

    fn part_views(&mut self, part: &str) -> Option<&mut dyn PartViews> {
        let at = usize::from(self.has_header && !self.media_first);
        let body = if self.has_tools {
            let tools = self.tool_layer()?;
            if part == "tools" {
                return tools.card_tools();
            }
            tools.row_mut()?
        } else {
            self.parts.children.get_mut(at)?.as_mut()
        };
        if part != "body" {
            return None;
        }
        let column = body
            .as_any_mut()?
            .downcast_mut::<crate::widget::arrange::Arranged<crate::widget::arrange::FlexLayout>>(
            )?;
        Some(column)
    }

    fn from_props(key: &str, props: CardProps) -> Self {
        let CardProps {
            title,
            accessible_name,
            count,
            icon,
            item: _,
            selected,
            compact,
            preview,
            body,
            tools,
            activate,
            hover,
            middle,
        } = props;
        let column = body.into_iter().fold(
            crate::widget::arrange::Stack::stack()
                .fill_width()
                .gap(Rhythm::Related)
                .with_id(key.to_owned()),
            |column, part| column.push_part(crate::widget::arrange::Part::new(part)),
        );
        let has_tools = !tools.is_empty();
        let body: Element = if has_tools {
            Box::new(crate::widget::HoverToolbar::in_card(
                Box::new(column.padding(Rhythm::Section)),
                tools,
            ))
        } else {
            Box::new(column)
        };
        let mut card = Self::new(body).selected(selected);
        card.has_tools = has_tools;
        card.compact = compact;
        card.preview = preview;
        if let Some(name) = accessible_name.filter(|name| !name.is_empty()) {
            card = card.with_accessible_name(name);
        }
        if !activate.is_none() {
            card.activation = Activation::new(key);
            card.activation.set_event(activate);
        }
        card.hover = hover;
        card.middle = middle;
        let mut card = match title {
            Some(title) if !title.is_empty() => {
                let header = SectionHeader::group(title);
                let header = match count {
                    Some(count) => header.count(usize::try_from(count).unwrap_or(0)),
                    None => header,
                };
                card.with_section_header(header)
            }
            _ => card,
        };
        card.set_icon(icon);
        card
    }

    fn set_props(&mut self, props: CardProps) -> bool {
        let CardProps {
            title,
            accessible_name,
            count,
            icon,
            item: _,
            selected,
            compact,
            preview,
            body: _,
            tools: _,
            activate,
            hover,
            middle,
        } = props;
        self.accessible_name = accessible_name.filter(|name| !name.is_empty());
        self.hover = hover;
        self.middle = middle;
        self.set_selected(selected);
        if self.compact != compact || self.preview != preview {
            self.preview = preview;
            self.compact = compact;
            self.dirty = true;
        }
        self.set_icon(icon);
        let title = title.filter(|title| !title.is_empty());
        let count = count.map(|count| usize::try_from(count.max(0)).unwrap_or(0));
        if title != self.title || count != self.header_count {
            if let Some(title) = &title {
                self.header_count = count;
                let header = SectionHeader::group(title.as_str());
                let header = match count {
                    Some(count) => header.count(count),
                    None => header,
                };
                self.set_header(header);
            } else {
                self.header_count = None;
                self.remove_header();
            }
        }
        self.activation.set_event(activate);
        true
    }
}
