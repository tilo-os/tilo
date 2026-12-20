use super::*;
use tilo_ui_controls::widget::ButtonRole;
use tilo_ui_controls::widget::Container;

fn text_card(text: &str) -> Element {
    Box::new(Card::new(Box::new(Text::new(text))))
}

fn lay_out_grid(mut g: CardGrid, w: f64, h: f64) -> CardGrid {
    crate::test_support::host_solve(
        &mut g,
        tilo_ui_base::num::f32_of_f64(w),
        tilo_ui_base::num::f32_of_f64(h),
    );
    g
}

tilo_test_env::scenario! {
    /// Card columns, grids and heights.
    /// Each phase was a test of its own and builds its own fixture.
    fn cards_reflow_and_keep_their_content_height;


    phase card_grid_resolves_columns_from_semantic_width_and_content_rows;
    {
        let theme = Theme::dark();
        let min = CardWidth::Regular.min_width(&theme);
        let gap = f64::from(theme.tokens.spacing.rhythm.sibling);
        let width = 3.0 * min + 2.0 * gap + 20.0;
        let g = lay_out_grid(
            CardGrid::new((0..6).map(|i| text_card(&format!("card {i}"))).collect()),
            width,
            2000.0,
        );
        let first_row: Vec<_> = g
            .cards
            .iter()
            .filter(|card| card.get_rect().y0 == g.rect.y0)
            .collect();
        assert_eq!(first_row.len(), 3);
        let gap_between = g.cards[1].get_rect().x0 - g.cards[0].get_rect().x1;
        assert!((gap_between - gap).abs() <= 1.0);
        for card in &g.cards {
            assert!(
                (card.get_rect().width() - g.cards[0].get_rect().width()).abs() <= 1.0,
                "{:?}",
                g.cards.iter().map(|c| c.get_rect()).collect::<Vec<_>>()
            );
        }
        let line = f64::from(theme.text(TextRole::Body).line_height_px());
        assert!(g.cards[0].get_rect().height() < line * 4.0);

        let narrow = lay_out_grid(
            CardGrid::new((0..4).map(|i| text_card(&format!("card {i}"))).collect()),
            min - 10.0,
            2000.0,
        );
        assert_eq!(narrow.columns_for_width(min - 10.0), 1);
        assert!((narrow.cards[0].get_rect().width() - (min - 10.0)).abs() < 0.5);

        let wide = CardGrid::new((0..6).map(|i| text_card(&format!("{i}"))).collect())
            .with_card_width(CardWidth::Wide);
        assert!(CardWidth::Wide.min_width(&theme) > min);
        assert!(CardWidth::Compact.min_width(&theme) < min);
        assert!(CardWidth::Regular.min_width(&Theme::dark().with_text_scale(2.0)) > min * 1.5);
        let wide = lay_out_grid(wide, width, 2000.0);
        assert!(wide.columns_for_width(width) < 3);
    }

    phase a_card_led_by_its_art_shows_the_art_first_and_its_caption_under_it;
    {
        let theme = Theme::dark();
        let art = || Box::new(Container::new().with_no_padding().with_height(120.0)) as Element;
        let actions = || {
            Box::new(
                Actions::new(Button::new("use", "Use").role(ButtonRole::Primary))
                    .secondary(Button::new("customize", "Customize")),
            ) as Element
        };
        let card = Card::with_media(art())
            .with_title("Placeholder")
            .with_title_action("Dark graphite", actions());
        let g = lay_out_grid(CardGrid::new(vec![Box::new(card)]), 400.0, 1000.0);
        let card = g.cards[0].get_rect();
        let parts = g.cards[0].children();
        assert_eq!(
            parts.len(),
            2,
            "one header, replaced in place, under the art"
        );
        let media = parts[0].get_rect();
        let header = parts[1].get_rect();
        let pad = f64::from(theme.tokens.spacing.rhythm.section);
        assert!((media.height() - 120.0).abs() < 0.5, "{media:?}");
        assert!(
            (media.y0 - (card.y0 + pad)).abs() < 0.5,
            "the art leads the card"
        );
        assert!(
            (media.width() - (card.width() - 2.0 * pad)).abs() < 0.5,
            "the art spans the inner width: {media:?} in {card:?}"
        );
        assert!(header.y0 >= media.y1, "the caption sits under the art");
        let caption = parts[1].children();
        assert!(
            caption[1].get_rect().x1 <= header.x1 + 0.5
                && caption[1].get_rect().x0 > caption[0].get_rect().x0,
            "the actions trail the name on the same row"
        );
    }

}

/// A card that opens names its action to assistive technology: a reader's Activate reaches the
/// card's own press instead of a point press a page has no pointer for.
#[test]
fn an_opening_card_names_its_action_to_assistive_technology() {
    let card = Card::new(Box::new(Text::new("body"))).on_activate("invite-card", || {});
    let node = card.accessibility().expect("an opening card is a control");
    assert_eq!(node.role, tilo_ui_base::a11y::Role::Button);
    assert_eq!(node.action_target.as_deref(), Some("invite-card"));
    assert_eq!(
        node.action_target, node.semantic_key,
        "the node names the control it stands on"
    );
    let bindings = tilo_ui_base::widget::semantic_action_bindings(Some(node));
    assert!(
        bindings
            .iter()
            .any(|binding| binding.control_id == "invite-card"),
        "a reader can press the card by name: {bindings:?}"
    );
}

/// A middle press on a card runs the card's own second command before anything it holds takes
/// the press, and reads where the pointer is even when nothing of the card's asks to hear it: a
/// press carries no point of its own.
#[test]
fn a_middle_press_runs_the_cards_own_command_over_its_content() {
    use tilo_ui_base::component::{Described as _, Event, Intent};
    use tilo_ui_controls::testing::Dispatch;
    use tilo_ui_controls::widget::Text;

    /// The card laid out in a tree that stays alive while events are sent against it: a tree the
    /// layout drops leaves its nodes behind, and the next event finds none of them.
    fn laid(mut card: Card, width: f32, height: f32) -> (Card, TaffyTree<()>, NodeId) {
        let mut taffy = TaffyTree::<()>::new();
        let mut nodes = HashMap::new();
        let node = card.build_layout(&mut taffy, &Theme::dark(), &mut nodes);
        tilo_ui_base::widget::solve_test_layout(
            &mut taffy,
            node,
            Some((
                taffy::AvailableSpace::Definite(width),
                taffy::AvailableSpace::Definite(height),
            )),
        )
        .expect("the card solves its layout");
        card.apply_layout(&taffy, node, Point::ZERO);
        (card, taffy, node)
    }

    let queue = tilo_ui_base::Intents::default();
    let card = Card::from_props(
        "window",
        CardProps {
            body: vec![Box::new(Text::new("body"))],
            activate: Event::View(Intent::new(&queue, "window", "open")),
            middle: Event::View(Intent::new(&queue, "window", "close")),
            ..CardProps::default()
        },
    );
    let (mut card, taffy, node) = laid(card, 300.0, 200.0);
    let at = card.get_rect().center();
    let dispatch = |card: &mut Card, event: &WindowEvent| {
        Dispatch::new().layout(&taffy, node).send(card, event);
    };
    dispatch(
        &mut card,
        &WindowEvent::CursorMoved {
            device_id: winit::event::DeviceId::dummy(),
            position: (at.x, at.y).into(),
        },
    );
    dispatch(
        &mut card,
        &tilo_ui_base::synthetic_input::mouse_input(
            winit::event::ElementState::Pressed,
            winit::event::MouseButton::Middle,
        ),
    );
    let fired: Vec<String> = queue.take().into_iter().map(|fired| fired.event).collect();
    assert_eq!(
        fired,
        ["close"],
        "the middle button is the card's own command, not its open"
    );

    dispatch(
        &mut card,
        &tilo_ui_base::synthetic_input::mouse_input(
            winit::event::ElementState::Pressed,
            winit::event::MouseButton::Left,
        ),
    );
    dispatch(&mut card, &tilo_ui_base::synthetic_input::mouse_release());
    let fired: Vec<String> = queue.take().into_iter().map(|fired| fired.event).collect();
    assert_eq!(fired, ["open"], "a left press still activates the card");
}

#[test]
fn a_corner_action_preserves_the_height_of_a_wrapped_caption() {
    use crate::widget::arrange::{Grid, Stack};
    use tilo_ui_base::component::Described as _;

    let card = |tools: Vec<Element>| -> Element {
        let body = Stack::stack()
            .push(Box::new(
                Container::new().with_no_padding().with_height(70.0),
            ))
            .push(Box::new(
                Text::new("Budget for the November field workshop.csv")
                    .with_lines(Some(2))
                    .with_truncate(true),
            ))
            .push(Box::new(Text::new("46 kB")));
        Box::new(Card::from_props(
            "file",
            CardProps {
                body: vec![Box::new(body)],
                tools,
                ..CardProps::default()
            },
        ))
    };
    let mut grid = Grid::columns(2)
        .hugging()
        .push(card(Vec::new()))
        .push(card(vec![Box::new(Button::new("pick", "Select"))]));
    let mut heights = Vec::new();
    for width in [360.0, 1080.0, 360.0] {
        crate::test_support::host_solve(&mut grid, width, 600.0);
        let cards = grid.children();
        let plain = cards[0].get_rect();
        let selectable = cards[1].get_rect();
        assert!(
            (plain.height() - selectable.height()).abs() <= 1.0,
            "corner action changed caption space at {width}: {plain:?}, {selectable:?}"
        );
        heights.push(selectable.height());
    }
    assert!(
        heights[0] > heights[1] && heights[0] == heights[2],
        "{heights:?}"
    );
}

#[test]
fn an_icon_card_keeps_the_row_inside_the_trailing_edge() {
    use tilo_ui_base::component::Described as _;

    let row = crate::widget::ListRow::new("task", "Pick up the prints").disclosure();
    let mut card = Card::from_props(
        "tasks",
        CardProps {
            title: Some("Tasks".into()),
            icon: Some(Icon::Plus),
            body: vec![Box::new(row)],
            ..CardProps::default()
        },
    );
    for width in [260.0, 560.0] {
        crate::test_support::host_solve(&mut card, width, 220.0);
        let header = card.parts.children[0].get_rect();
        let body = card.parts.children[1].get_rect();
        assert!(body.x0 > header.x0 && body.width() > 0.0);
        assert!((body.x1 - header.x1).abs() <= 1.0, "{body:?}, {header:?}");
    }
}

#[test]
fn a_draggable_tile_keeps_its_details_on_the_row_baseline() {
    use crate::widget::arrange::{Fit, Grid, Stack};
    use crate::widget::{DragSource, DropTarget};
    use tilo_ui_base::component::{Described as _, Event};

    fn details(widget: &dyn Widget, rows: &mut Vec<Rect>) {
        if widget.test_id() == Some("details") {
            rows.push(widget.get_rect());
        }
        widget.for_each_child(&mut |child| details(child, rows));
    }

    let tile = |name: &str, folder: bool| -> Element {
        let mut body: Element = Box::new(
            Stack::stack()
                .push_fit(
                    Box::new(Text::new(name).with_lines(Some(2)).with_truncate(true)),
                    Fit::fill(1.0),
                )
                .push(Box::new(
                    Text::new(if folder { "Folder" } else { "46 kB" }).with_id("details"),
                )),
        );
        if folder {
            body = Box::new(DropTarget::new("target", body, Event::None));
        }
        Box::new(Card::from_props(
            name,
            CardProps {
                // Files explicitly fills the tile with its drag source.
                body: vec![Box::new(crate::widget::Fitted::new(
                    Box::new(DragSource::new("source", body, name, name)),
                    Fit::fill(1.0),
                ))],
                tools: vec![Box::new(Button::new("pick", "Select"))],
                ..CardProps::default()
            },
        ))
    };
    let mut grid = Grid::columns(3)
        .push(tile("Originals", true))
        .push(tile("Draft.pdf", false))
        .push(tile("Budget for the November field workshop.csv", false));
    let mut heights = Vec::new();
    for width in [540.0, 1620.0, 540.0] {
        crate::test_support::host_solve(&mut grid, width, 600.0);
        let mut rows = Vec::new();
        details(&grid, &mut rows);
        assert_eq!(rows.len(), 3);
        assert!(
            rows.iter()
                .all(|r| r.height() > 0.0 && (r.y0 - rows[0].y0).abs() <= 1.0),
            "{rows:?}"
        );
        heights.push(rows[0].y0);
    }
    assert!(
        heights[0] > heights[1] && heights[0] == heights[2],
        "{heights:?}"
    );
}

#[test]
fn a_narrow_choice_can_fit_its_preview_without_replacing_the_content() {
    use tilo_ui_base::component::Described as _;

    let mut card = Card::from_props(
        "style",
        CardProps {
            body: vec![Box::new(Text::new("Compact"))],
            ..CardProps::default()
        },
    );
    let mut widths = Vec::new();
    for compact in [false, true, false] {
        card.set_props(CardProps {
            compact,
            ..CardProps::default()
        });
        crate::test_support::host_solve(&mut card, 74.0, 72.0);
        let body = card.parts.children[0].get_rect();
        assert!(body.x0 >= card.get_rect().x0 && body.x1 <= card.get_rect().x1);
        widths.push(body.width());
    }
    // Two 24-point tiles and their gap must fit on one line.
    assert!(widths[1] >= 52.0 && widths[1] > widths[0], "{widths:?}");
    assert_eq!(widths[0], widths[2]);
}
