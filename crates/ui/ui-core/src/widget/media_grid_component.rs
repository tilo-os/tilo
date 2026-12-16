//! [`MediaGrid`], [`MediaCard`] and [`MediaTransport`] as described components: what plays
//! and what a library shows, each steered by the view's own events.

use std::cell::Cell;
use std::ops::Range;
use std::rc::Rc;

use crate::pictures::Pictures;
use crate::widget::media_card::{CardSlot, MediaSize};
use crate::widget::virtual_list::ListModel;
use crate::widget::{ContextMenuArea, MenuPart};
use crate::{widget::MediaCard, widget::MediaGrid, widget::MediaSource, widget::VirtualList};
use tilo_ui_base::arriving::Arrival;
use tilo_ui_base::collection_transition::ListModelChange;
use tilo_ui_base::icons::Icon;
use tilo_ui_base::{
    component::Accepts, component::Component, component::Described, component::Event,
    component::PartType, component::ResourceId, component::SharedRows, component::Source,
};
use tilo_ui_base::{widget::Element, widget::MediaAspect};

// The `MediaAspect` choice is declared beside the enum, in `media_card.rs`.

/// The height a host-rendered grid reckons a line of cards at before it is measured.
const LINE_ESTIMATE: f32 = 160.0;

/// Cards in a grid: a library, an album's covers, a shelf of books, a set of channels.
#[derive(Component, Default)]
#[component(name = "MediaGrid", role = "Grid")]
pub struct MediaGridProps {
    /// How large each card is: how wide a column holds.
    pub size: Option<MediaSize>,
    /// The cards are photos at their own shape: justified rows that span the width, rather
    /// than equal columns.
    pub justified: bool,
    /// The cards, in order: given whole, or built by the host as the grid shows them, so a
    /// library of ten thousand photographs costs the cards on screen.
    #[component(part(default))]
    pub items: DescribedCards,
    /// A range of its cards was taken: carries the cards it stood on, each by the item it shows,
    /// in the order they stand. A press with shift takes the cards from the one pressed last to
    /// the one pressed now; a press held and dragged over the cards takes the ones it sweeps.
    #[component(event(value = Vec<ResourceId>))]
    pub select: Event,
}

/// The cards of a grid: given whole, or a host rendering them as it shows them.
#[derive(Default)]
pub struct DescribedCards {
    held: CardsHeld,
}

#[derive(Default)]
enum CardsHeld {
    #[default]
    Nothing,
    /// Cards a host renders as they are shown.
    Rendered(SharedRows),
    /// Cards given whole, in order.
    Given(Vec<MediaCardProps>),
}

impl PartType for DescribedCards {
    const MANY: bool = true;

    fn accepts() -> Accepts {
        Accepts::Component(MediaCardProps::NAME.into())
    }

    fn fill(&mut self, source: &mut dyn Source, part: &str) -> Result<(), String> {
        if let Some(rows) = source.rows(part) {
            self.held = CardsHeld::Rendered(rows);
            return Ok(());
        }
        let mut cards = Vec::new();
        source.components(part, &mut |child| {
            cards.push(MediaCardProps::from_source(child).map_err(|error| error.to_string())?);
            Ok(())
        })?;
        self.held = CardsHeld::Given(cards);
        Ok(())
    }
}

impl DescribedCards {
    /// The cards given whole, in order: what a grid of a handful shows without a host.
    #[cfg(any(test, feature = "test-support"))]
    pub fn given(cards: Vec<MediaCardProps>) -> Self {
        Self {
            held: CardsHeld::Given(cards),
        }
    }

    /// The cards given whole, read by a test: empty for one a host renders.
    #[cfg(any(test, feature = "test-support"))]
    pub fn held(&self) -> &[MediaCardProps] {
        match &self.held {
            CardsHeld::Given(cards) => cards,
            CardsHeld::Nothing | CardsHeld::Rendered(_) => &[],
        }
    }
}

/// The cards of a host-rendered grid as the shared list reads them: each card a row, which the list
/// stands in as many columns as the grid's width holds, rendered as it is shown.
struct Cards {
    rows: SharedRows,
}

impl Cards {
    fn menu(&self, key: &str) -> Vec<MenuPart> {
        let mut menu = Vec::new();
        let result = self
            .rows
            .borrow_mut()
            .read(key, &mut |source| menu.fill(source, "menu"));
        if let Err(error) = result {
            tracing::warn!(%error, "could not read media card menu");
        }
        menu
    }
}

impl ListModel for Cards {
    type Key = String;

    fn len(&self) -> usize {
        self.rows.borrow().len()
    }

    fn key_at(&self, index: usize) -> Option<String> {
        self.rows.borrow().key_at(index)
    }

    fn index_of(&self, key: &String) -> Option<usize> {
        self.rows.borrow().index_of(key)
    }

    /// The cards the list shows are what the host is asked to render.
    fn request_range(&mut self, range: Range<usize>, _open: Option<&String>) {
        if !range.is_empty() {
            self.rows.borrow_mut().request_range(range, None);
        }
    }

    /// A card is shown once it is rendered; until then the list keeps its place.
    fn row_state(&self, index: usize) -> Arrival<(), &str> {
        let rows = self.rows.borrow();
        match rows.key_at(index) {
            Some(key) if !rows.rendered(&key) => Arrival::local(),
            _ => Arrival::Ready(()),
        }
    }

    /// Cards others add, take away or change reach the list as those changes: the cards on
    /// screen stay where they stand.
    fn poll_changes(&mut self) -> Vec<ListModelChange<String>> {
        self.rows.borrow_mut().take_changes()
    }

    fn needs_poll(&self) -> bool {
        self.rows.borrow().has_changes()
    }
}

/// What a grid whose cards a host builds keeps to take a range of them: their items by the
/// place each stands in, and the place the pointer is over as the card under it says.
#[derive(Default)]
struct GridRange {
    selectable: bool,
    order: Rc<std::cell::RefCell<Vec<Option<ResourceId>>>>,
    hovered: Rc<Cell<Option<usize>>>,
}

/// The card at `at`, as the host rendered it.
fn build_card(cards: &Cards, at: usize, range: &GridRange) -> Element {
    let rows = Rc::clone(&cards.rows);
    let mut held = rows.borrow_mut();
    let key = held.key_at(at).unwrap_or_default();
    let mut read = None;
    let rendered = held.read(&key, &mut |source| {
        read = Some(MediaCardProps::from_source(source).map_err(|error| error.to_string())?);
        Ok(())
    });
    let props = match rendered {
        Ok(true) => read,
        _ => None,
    };
    let props = props.unwrap_or_else(|| MediaCardProps {
        key: key.clone(),
        ..MediaCardProps::default()
    });
    // The grid takes a range of its cards by their places: each card says the place it stands
    // in, and the item it shows is what the range reports.
    {
        let mut order = range.order.borrow_mut();
        let len = order.len();
        order.resize((at + 1).max(len), None);
        if let Some(held) = order.get_mut(at) {
            held.clone_from(&props.item);
        }
    }
    Box::new(card(props, range.selectable).slot(CardSlot {
        hovered: Rc::clone(&range.hovered),
        index: at,
    }))
}

/// One card: the art (a cover, a thumbnail, a photo) with its title and up to two meta lines
/// under it. A view gives it as a grid's item, on its own, or compact in a band (a pill with the
/// art and the title in one row, `compact`).
#[derive(Component, Default)]
#[component(
    name = "MediaCard",
    role = "ListItem",
    label = "title",
    presents = "item"
)]
pub struct MediaCardProps {
    /// The card's stable key.
    #[component(key)]
    pub key: String,
    /// The resource the card stands for: what a press opens. A card a press runs its own event
    /// for stands for nothing.
    #[component(positional)]
    pub item: Option<ResourceId>,
    /// What the card is called, under its art. Without one it is art only (a photo).
    pub title: Option<String>,
    /// Its art: a picture by its address, loaded as it arrives.
    pub picture: Option<crate::widget::PictureSource>,
    /// The icon of a kind of thing, on the neutral tile: a podcast, a folder.
    pub icon: Option<Icon>,
    /// One line under the title (an artist, a channel, an author). Give two for two lines.
    pub meta: Vec<String>,
    /// Status icon beside the first line under the title.
    pub mark: Option<Icon>,
    /// Spoken meaning of the mark when present, such as “Favorite”.
    pub mark_label: Option<String>,
    /// Fraction read or played, from zero to one. Omit for an unstarted item.
    pub progress: Option<f64>,
    /// The shape of its art, `square` unless said.
    pub aspect: Option<MediaAspect>,
    /// It stands in a band as a pill rather than as a card: a bar control high, its art at the
    /// leading edge and its title beside it. A media session's live view gives this so the
    /// shell's bar shows what plays in the bar's own band.
    pub compact: bool,
    /// Whether it is the selected card.
    pub selected: bool,
    /// Commands for this card in the grid, opened by secondary click, the Menu key or assistive technology.
    #[component(part)]
    pub menu: Vec<MenuPart>,
    /// It was pressed: open what it stands for.
    #[component(event(press))]
    pub activate: Event,
    /// The window's pictures, through which a picture loads.
    #[component(skip)]
    pub pictures: Option<Pictures>,
}

/// The retained card of `props`, its art loaded through `pictures`.
fn card(props: MediaCardProps, selectable: bool) -> MediaCard {
    let MediaCardProps {
        key,
        item: _,
        title,
        picture,
        icon,
        meta,
        mark,
        mark_label,
        progress,
        aspect,
        compact,
        selected,
        activate,
        menu,
        pictures,
    } = props;
    let pictures = pictures.unwrap_or_else(Pictures::window);
    let mut card = MediaCard::new(key, art_of(picture, icon, &pictures));
    card.has_menu = !menu.is_empty();
    card.menu = menu;
    if let Some(title) = title {
        card = card.title(title);
    }
    if let Some(icon) = mark {
        card = card.meta_mark(icon);
        card.mark_label = mark_label.filter(|label| !label.is_empty());
    }
    for line in meta {
        card = card.meta(line);
    }
    if let Some(share) = progress.filter(|share| share.is_finite()) {
        card = card.badge(crate::widget::media_card::OwnedBadge::Progress(
            share.clamp(0.0, 1.0),
        ));
    }
    if let Some(aspect) = aspect {
        card = card.aspect(aspect);
    }
    card.compact(compact)
        .selected(selected)
        .item_event(activate, selectable)
}

impl Described for MediaCard {
    type Props = MediaCardProps;

    /// A card given on its own, not as a grid's item: the same card a grid draws, at a grid
    /// column's width rather than the whole of the room the view puts it in.
    fn from_props(_key: &str, props: MediaCardProps) -> Self {
        card(props, false).standing_alone()
    }

    /// The card the props make, taken by the card that stands there: its art, title and
    /// interaction are the props', and its own identity, place and selection state stay.
    fn set_props(&mut self, props: MediaCardProps) -> bool {
        self.adopt(card(props, false));
        true
    }
}

/// Where a card takes its art from, as the view gives it.
fn art_of(
    picture: Option<crate::widget::PictureSource>,
    icon: Option<Icon>,
    pictures: &Pictures,
) -> MediaSource {
    match (picture, icon) {
        (Some(picture), _) if !picture.is_empty() => MediaSource::Url {
            store: pictures.store().clone(),
            url: picture.src,
        },
        (_, Some(icon)) => MediaSource::Kind(icon),
        _ => MediaSource::Placeholder,
    }
}

impl Described for MediaGrid {
    type Props = MediaGridProps;

    fn from_props(key: &str, props: MediaGridProps) -> Self {
        let MediaGridProps {
            size,
            justified,
            items,
            select,
        } = props;
        let size = size.unwrap_or_default();
        match items.held {
            // A host renders the cards: the grid is the shared list, a band of cards to a row,
            // and costs the bands on screen rather than the library.
            CardsHeld::Rendered(rows) => {
                let columns = Rc::new(crate::widget::virtual_list::GridColumns::new());
                let model = Cards {
                    rows: Rc::clone(&rows),
                };
                let range = Rc::new(GridRange {
                    selectable: !select.is_none(),
                    ..GridRange::default()
                });
                let swept = Rc::clone(&range);
                let list = VirtualList::new(
                    model,
                    LINE_ESTIMATE,
                    move |cards: &Cards, index: usize, _key: &String| {
                        build_card(cards, index, &swept)
                    },
                )
                .filling()
                .in_grid(Rc::clone(&columns))
                .overlay_scrollbar()
                .with_semantic_key(Clone::clone)
                .with_id(key)
                .with_menu_around(|cards, key| !cards.menu(key).is_empty());
                let area = ContextMenuArea::over_content(Box::new(list), |content, at| {
                    let Some(list) = content
                        .as_any()
                        .and_then(|any| any.downcast_ref::<VirtualList<Cards>>())
                    else {
                        return Vec::new();
                    };
                    let key = list.menu_key(at);
                    key.map_or_else(Vec::new, |key| {
                        crate::widget::attached::menu_entries(list.model().menu(&key))
                    })
                })
                .with_trigger(|content, point| {
                    let mut hit = false;
                    content.for_each_child(&mut |card| hit |= MediaCard::hits_menu(card, point));
                    hit
                });
                let mut grid = MediaGrid::hosting(Box::new(area));
                grid.set_size(size);
                grid.set_columns(columns);
                grid.set_range(Rc::clone(&range.order), Rc::clone(&range.hovered));
                grid.set_select(select);
                grid
            }
            CardsHeld::Given(cards) => {
                let order: Rc<std::cell::RefCell<Vec<Option<ResourceId>>>> = Rc::default();
                let hovered: Rc<Cell<Option<usize>>> = Rc::default();
                *order.borrow_mut() = cards.iter().map(|props| props.item.clone()).collect();
                let selectable = !select.is_none();
                let cards: Vec<MediaCard> = cards
                    .into_iter()
                    .enumerate()
                    .map(|(index, props)| {
                        card(props, selectable).slot(CardSlot {
                            hovered: Rc::clone(&hovered),
                            index,
                        })
                    })
                    .collect();
                let grid = if justified {
                    MediaGrid::justified(cards)
                } else {
                    MediaGrid::new(cards)
                };
                let mut grid = grid.with_size(size);
                grid.set_range(order, hovered);
                grid.set_select(select);
                grid
            }
            CardsHeld::Nothing => {
                let mut grid = MediaGrid::new(Vec::new()).with_size(size);
                grid.set_select(select);
                grid
            }
        }
    }

    /// The cards, their size and how they stand change where the grid stands.
    fn set_props(&mut self, props: MediaGridProps) -> bool {
        let MediaGridProps {
            size,
            justified,
            items,
            select,
        } = props;
        let cards = match items.held {
            // A host-rendered grid is built again over the rows it is given.
            CardsHeld::Rendered(_) => return false,
            CardsHeld::Given(cards) => cards,
            CardsHeld::Nothing => Vec::new(),
        };
        self.set_justified(justified);
        self.set_size(size.unwrap_or_default());
        let selectable = !select.is_none();
        self.set_select(select);
        let (order, hovered) = self.range_cells();
        *order.borrow_mut() = cards.iter().map(|props| props.item.clone()).collect();
        self.set_cards(
            cards
                .into_iter()
                .enumerate()
                .map(|(index, props)| {
                    card(props, selectable).slot(CardSlot {
                        hovered: Rc::clone(&hovered),
                        index,
                    })
                })
                .collect(),
        );
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::collections::BTreeSet;
    use tilo_ui_base::component::RowSource;

    #[test]
    fn favorite_is_spoken_in_both_layouts_and_removed_on_update() {
        use crate::widget::{ListRow, ListRowProps};
        use tilo_ui_base::widget::Widget;

        let cover = |mark| MediaCardProps {
            title: Some("Snow".into()),
            meta: vec!["Sofia Ahn".into()],
            aspect: Some(MediaAspect::Portrait),
            progress: Some(0.5),
            mark,
            mark_label: Some("Favorite".into()),
            ..MediaCardProps::default()
        };
        let row = |mark| ListRowProps {
            title: "Snow".into(),
            secondary: Some("Sofia Ahn".into()),
            value: Some("50%".into()),
            mark,
            mark_label: Some("Favorite".into()),
            ..ListRowProps::default()
        };
        let mut card = MediaCard::from_props("snow", cover(None));
        let mut list = ListRow::from_props("snow", row(None));
        for mark in [Some(Icon::Star), None] {
            assert!(card.set_props(cover(mark)));
            assert!(list.set_props(row(mark)));
            for node in [card.accessibility().unwrap(), list.accessibility().unwrap()] {
                assert_eq!(node.name.as_deref(), Some("Snow"));
                let value = node.value.unwrap();
                assert!(value.contains("50%"));
                assert_eq!(value.contains("Favorite"), mark.is_some());
                assert_eq!(node.state.checked, None);
            }
        }
    }

    /// A host rendering ten thousand cards, recording which cards it is asked for: the grid's
    /// rows are what it renders, so the cards it is asked for are the cards laid out.
    struct FakeRows {
        len: usize,
        rendered: RefCell<BTreeSet<usize>>,
        asked: Rc<RefCell<Vec<Range<usize>>>>,
    }

    /// The rows, and the ranges they were asked for, which the test reads beside the trait
    /// object.
    fn fake_rows(len: usize) -> (SharedRows, Rc<RefCell<Vec<Range<usize>>>>) {
        let asked = Rc::new(RefCell::new(Vec::new()));
        let rows: SharedRows = Rc::new(RefCell::new(FakeRows {
            len,
            rendered: RefCell::new(BTreeSet::new()),
            asked: Rc::clone(&asked),
        }));
        (rows, asked)
    }

    impl RowSource for FakeRows {
        fn len(&self) -> usize {
            self.len
        }

        fn key_at(&self, index: usize) -> Option<String> {
            (index < self.len).then(|| index.to_string())
        }

        fn index_of(&self, key: &str) -> Option<usize> {
            key.parse().ok().filter(|index| *index < self.len)
        }

        fn request_range(&mut self, range: Range<usize>, _open: Option<String>) {
            self.asked.borrow_mut().push(range.clone());
            let mut rendered = self.rendered.borrow_mut();
            for index in range {
                rendered.insert(index);
            }
        }

        fn rendered(&self, key: &str) -> bool {
            key.parse()
                .ok()
                .is_some_and(|index| self.rendered.borrow().contains(&index))
        }

        fn read(
            &mut self,
            _key: &str,
            _read: &mut dyn FnMut(&mut dyn Source) -> Result<(), String>,
        ) -> Result<bool, String> {
            Ok(false)
        }

        fn key_presenting(&self, _id: &str) -> Option<String> {
            None
        }

        fn take_changes(&mut self) -> Vec<ListModelChange<String>> {
            Vec::new()
        }

        fn has_changes(&self) -> bool {
            false
        }
    }

    /// Ten thousand photographs: the host is asked for the cards the list shows, each by its own
    /// place, and a card it has not rendered yet is on its way.
    #[test]
    fn a_ten_thousand_card_grid_asks_for_only_the_cards_it_shows() {
        let (rows, asked) = fake_rows(10_000);
        let mut cards = Cards { rows };
        assert_eq!(cards.len(), 10_000, "a row for each card");
        cards.request_range(0..60, None);
        cards.request_range(500..515, None);
        assert_eq!(asked.borrow().clone(), vec![0..60, 500..515]);
        assert!(matches!(cards.row_state(0), Arrival::Ready(())));
        assert!(
            !matches!(cards.row_state(5_000), Arrival::Ready(())),
            "a card the host has not rendered is on its way, not shown"
        );
    }

    /// A host-rendered grid is the shared list over the cards, so opening it builds no card: a
    /// card is built when its band is shown.
    #[test]
    fn a_host_rendered_grid_holds_the_list_and_no_card() {
        use tilo_ui_base::widget::Widget;
        let grid = MediaGrid::from_props(
            "library",
            MediaGridProps {
                size: None,
                justified: false,
                items: DescribedCards {
                    held: CardsHeld::Rendered(fake_rows(10_000).0),
                },
                select: Default::default(),
            },
        );
        assert!(grid.hosted());
        assert_eq!(
            grid.children().len(),
            0,
            "no band is built until it is shown"
        );
    }
}
