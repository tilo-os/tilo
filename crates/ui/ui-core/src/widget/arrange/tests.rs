//! The primitives laid out by the real solver, at several widths, text sizes and directions.

use std::collections::HashMap;

use taffy::TaffyTree;
use vello::kurbo::Point;

use super::*;
use tilo_ui_base::theme::Theme;
use tilo_ui_base::tokens::Rhythm;
use tilo_ui_base::widget::Length;
use tilo_ui_base::{widget::Spacer, widget::Widget};

fn solve(root: &mut dyn Widget, theme: &Theme, width: f32) {
    solve_in(root, theme, width, taffy::AvailableSpace::MaxContent);
}

fn solve_in(root: &mut dyn Widget, theme: &Theme, width: f32, height: taffy::AvailableSpace) {
    let mut tree = TaffyTree::new();
    let mut nodes: HashMap<taffy::NodeId, *mut dyn Widget> = HashMap::new();
    let node = root.build_layout(&mut tree, theme, &mut nodes);
    let mut bindings = tilo_ui_base::widget::bound_nodes::BoundNodeMap::new();
    let mut text = tilo_ui_base::font_catalog::fixture_renderer();
    // SAFETY: exact live, exclusively owned widget tree and matching maps.
    unsafe {
        bindings.rebuild(root, &tree, node, &nodes);
        tilo_ui_base::widget::compute_widget_layout(
            &mut tree,
            node,
            taffy::Size {
                width: taffy::AvailableSpace::Definite(width),
                height,
            },
            &nodes,
            &bindings,
            &mut text,
        )
        .expect("settles");
    }
    root.apply_layout(&tree, node, Point::ZERO);
}

fn boxed(size: f32) -> tilo_ui_base::widget::Element {
    Box::new(Spacer::fixed(size))
}

fn rects(widget: &dyn Widget) -> Vec<vello::kurbo::Rect> {
    widget
        .children()
        .iter()
        .map(|child| child.get_rect())
        .collect()
}

fn gap(theme: &Theme, step: Rhythm) -> f64 {
    f64::from(theme.tokens.spacing.rhythm.get(step))
}

fn held_in(root: &Stack) -> vello::kurbo::Rect {
    root.children()[1]
        .children()
        .first()
        .map(|child| child.get_rect())
        .expect("the body holds one child")
}

fn grid_of(items: usize, min_rem: f32) -> Grid {
    let mut grid = Grid::auto(Length::Rem(min_rem));
    for _ in 0..items {
        grid = grid.push(boxed(20.0));
    }
    grid
}

tilo_test_env::scenario! {
    /// Grids: column count, hugging items and spans.
    /// Each phase was a test of its own and builds its own fixture.
    fn a_grid_fits_its_columns_and_holds_its_items;

    phase a_grid_has_as_many_columns_as_fit_and_reflows_with_the_width;
    {
        let theme = Theme::dark();
        let rem = rem_of(&theme);
        let g = f64::from(gap(&theme, Rhythm::Sibling) as f32);
        for (width, expected) in [(320.0, 1_u16), (1000.0, 5), (2000.0, 10)] {
            let mut grid = grid_of(12, 11.0);
            solve(&mut grid, &theme, width);
            let fit = columns_for(width, 11.0 * rem, g as f32);
            assert_eq!(usize::from(grid.layout().columns()), fit);
            if (15.9..=16.1).contains(&rem) {
                assert_eq!(grid.layout().columns(), expected, "width {width}");
            }
            let r = rects(&grid);
            let columns = usize::from(grid.layout().columns());
            if columns < 12 {
                assert!(
                    r[columns].y0 > r[0].y1 - 0.5,
                    "item {columns} starts the second row"
                );
            }
            assert!(r[0].y0.abs() < 0.5 && (columns < 2 || r[1].y0.abs() < 0.5));
        }
    }


    phase a_hugging_grid_keeps_each_item_as_tall_as_its_content;
    {
        let theme = Theme::dark();
        let item = |height: f32| {
            Box::new(Stack::stack().fill_height().push(boxed(height))) as tilo_ui_base::widget::Element
        };
        let mut stretched = Grid::columns(2).push(item(20.0)).push(item(100.0));
        solve(&mut stretched, &theme, 600.0);
        let mut hugging = Grid::columns(2)
            .hugging()
            .push(item(20.0))
            .push(item(100.0));
        solve(&mut hugging, &theme, 600.0);
        assert!(
            rects(&stretched)[0].height() > 90.0,
            "a plain grid stretches its items to the row"
        );
        let r = rects(&hugging);
        assert!(r[0].height() < 30.0, "the short item hugs: {:?}", r[0]);
        assert!(r[0].y0.abs() < 0.5, "at the top of its row");
    }



    phase a_grid_item_spans_columns;
    {
        let theme = Theme::dark();
        let mut grid = Grid::columns(3)
            .push(boxed(20.0))
            .push_span(boxed(20.0), 2)
            .push(boxed(20.0));
        solve(&mut grid, &theme, 600.0);
        let r = rects(&grid);
        assert!(
            r[1].x0 > r[0].x0,
            "the spanning item starts in the second column"
        );
        assert!(r[2].y0 > r[0].y0, "the next item wraps below");
    }
}

fn split() -> Split {
    Split::new(Length::Rem(18.0), Length::Rem(22.0))
        .push(boxed(20.0))
        .push(boxed(20.0))
}

tilo_test_env::scenario! {
    /// Splits: when they collapse, which side is primary and how a collapsed one navigates.
    /// Each phase was a test of its own and builds its own fixture.
    fn a_split_stands_side_by_side_or_collapses;

    phase a_split_stands_side_by_side_until_the_minimums_no_longer_fit;
    {
        let theme = Theme::dark();
        let rem = rem_of(&theme);
        let needed = (18.0 + 22.0) * rem + gap(&theme, Rhythm::Section) as f32;
        let mut wide = split();
        solve(&mut wide, &theme, needed + 4.0);
        assert_eq!(wide.layout().panes(), PaneSplit::SideBySide);
        let r = rects(&wide);
        assert!(r[1].x0 > r[0].x0 && (r[0].y0 - r[1].y0).abs() < 0.5);

        let mut narrow = split();
        solve(&mut narrow, &theme, needed - 4.0);
        assert!(narrow.layout().collapsed());
        let r = rects(&narrow);
        assert!(
            r[1].y0 >= r[0].y1,
            "the secondary pane stands under the primary"
        );
    }


    phase a_split_puts_the_primary_pane_on_its_side;
    {
        let theme = Theme::dark();
        let mut trailing = split().side(Side::Trailing);
        solve(&mut trailing, &theme, 1400.0);
        let r = rects(&trailing);
        assert!(
            r[0].x0 > r[1].x0,
            "the primary pane is at the trailing edge"
        );
        let mut rtl = split().direction(Direction::Rtl);
        solve(&mut rtl, &theme, 1400.0);
        let r = rects(&rtl);
        assert!(
            r[0].x0 > r[1].x0,
            "leading is the right edge in right-to-left"
        );
    }

    phase a_navigating_split_shows_one_pane_and_a_drawer_opens_the_other;
    {
        let theme = Theme::dark();
        let mut navigate = split().collapse(Collapse::Navigate);
        solve(&mut navigate, &theme, 300.0);
        assert!(navigate.layout().hidden(1) && !navigate.layout().hidden(0));
        navigate.layout_mut().show(Pane::Secondary);
        solve(&mut navigate, &theme, 300.0);
        assert!(navigate.layout().hidden(0) && !navigate.layout().hidden(1));

        let mut drawer = split().collapse(Collapse::Drawer);
        solve(&mut drawer, &theme, 300.0);
        assert!(drawer.layout().hidden(1));
        drawer.set_drawer_open(true);
        solve(&mut drawer, &theme, 300.0);
        assert!(!drawer.layout().hidden(1));
        assert!(drawer.drawer_open());
        drawer.set_drawer_open(false);
        solve(&mut drawer, &theme, 300.0);
        assert!(drawer.layout().hidden(1), "the view closed it again");
    }
}

tilo_test_env::scenario! {
    /// Stacks and containers: gaps, leads, padding, described changes, settling, repaint and device pixels.
    /// Each phase was a test of its own and builds its own fixture.
    fn a_stack_places_gaps_leads_and_describes_its_children;

    phase a_stack_runs_top_to_bottom_with_the_sibling_gap;
    {
        let theme = Theme::dark();
        let mut stack = Stack::stack()
            .align(Align::Start)
            .push(boxed(20.0))
            .push(boxed(30.0));
        solve(&mut stack, &theme, 400.0);
        let r = rects(&stack);
        assert!(r[0].y0.abs() < 0.5);
        assert!((r[1].y0 - (20.0 + gap(&theme, Rhythm::Sibling))).abs() < 0.5);
    }


    phase a_container_that_leads_stands_what_it_holds_under_the_text_a_control_leads_to;
    // A container that leads stands what it holds one row lead in — the gutter a row's leading
    // control stands in, its cell and the gap after it — so a document's body lands under the text
    // its heading's control leads to, whatever size the person's controls take.
    {
        use tilo_ui_base::interaction::InteractionEnvironment;
        let theme = Theme::dark();
        for environment in [
            InteractionEnvironment::POINTER,
            InteractionEnvironment::TOUCH,
        ] {
            let target = f64::from(environment.minimum_target());
            let heading = Row::row()
                .fill_width()
                .push(boxed(target as f32))
                .push(boxed(100.0));
            let mut body = Stack::stack().fill_width().push(boxed(100.0));
            body.set_lead(1);
            let mut root = Stack::stack()
                .fill_width()
                .push(Box::new(heading))
                .push(Box::new(body));
            root.set_interaction_environment(environment);
            solve(&mut root, &theme, 600.0);
            let r = rects(&root);
            let text = r[0].x0 + target + gap(&theme, Rhythm::Related);
            let held = held_in(&root);
            assert!(
                (held.x0 - text).abs() < 0.5,
                "{environment:?}: the body stands at {}, the text at {text}",
                held.x0
            );
            assert!(
                (held.x0 - (r[1].x0 + target + gap(&theme, Rhythm::Related))).abs() < 0.5,
                "{environment:?}: one lead in: {held:?}"
            );
            let mut plain = Stack::stack().fill_width().push(boxed(100.0));
            solve(&mut plain, &theme, 600.0);
            assert!(rects(&plain)[0].x0.abs() < 0.5);
        }
    }

    phase a_container_that_keeps_a_padding_insets_what_it_holds;
    // A container that keeps a padding holds what it holds that far in on every side, so a surface
    // against a window's edge keeps the window's gutter whatever it covers; one that keeps
    // none holds it at its own edge, and a lead stands on top of the padding it keeps.
    {
        let theme = Theme::dark();
        let pad = gap(&theme, Rhythm::Section);
        let mut padded = Stack::stack()
            .fill_width()
            .padding(Rhythm::Section)
            .push(boxed(100.0));
        solve(&mut padded, &theme, 400.0);
        let held = rects(&padded)[0];
        assert!(
            (held.x0 - pad).abs() < 0.5 && (held.y0 - pad).abs() < 0.5,
            "the padding stands what it holds {pad} in from its edge: {held:?}"
        );

        let mut bare = Stack::stack().fill_width().push(boxed(100.0));
        solve(&mut bare, &theme, 400.0);
        assert!(rects(&bare)[0].x0.abs() < 0.5, "no padding, no inset");

        let mut led = Stack::stack()
            .fill_width()
            .padding(Rhythm::Section)
            .push(boxed(100.0));
        led.set_lead(1);
        solve(&mut led, &theme, 600.0);
        let held = rects(&led)[0];
        assert!(
            held.x0 > pad + 0.5,
            "a lead stands what it holds further in than the padding alone: {held:?}"
        );
    }

    phase a_spacer_takes_the_leftover_area_and_no_gap_of_its_own;
    // A spacer that takes a row's leftover width is not a sibling: the row's gap stands once
    // between what comes before it and what follows, so a row with no width to spare still holds
    // both, and with width to spare the spacer sends what follows it to the far end, either way.
    {
        let theme = Theme::dark();
        let between = gap(&theme, Rhythm::Related);
        for direction in [Direction::Ltr, Direction::Rtl] {
            let row = || {
                let mut spacer = Part::new(Box::new(Spacer::new()));
                spacer.fit = Fit::fill(1.0);
                Stack::row()
                    .fill_width()
                    .direction(direction)
                    .push(boxed(100.0))
                    .push_part(spacer)
                    .push(boxed(100.0))
            };
            #[allow(clippy::cast_possible_truncation, reason = "a small test width")]
            let tight = (200.0 + between) as f32;
            let mut short = row();
            solve(&mut short, &theme, tight);
            let r = rects(&short);
            let (left, right) = if direction == Direction::Ltr {
                (r[0], r[2])
            } else {
                (r[2], r[0])
            };
            assert!(
                left.x0.abs() < 0.5 && (right.x1 - f64::from(tight)).abs() < 0.5,
                "{direction:?}: {r:?}"
            );
            assert!(
                (right.x0 - left.x1 - between).abs() < 0.5,
                "one gap between them: {r:?}"
            );
            let mut reserved = row();
            solve(&mut reserved, &theme, 600.0);
            let r = rects(&reserved);
            let (left, right) = if direction == Direction::Ltr {
                (r[0], r[2])
            } else {
                (r[2], r[0])
            };
            assert!(
                left.x0.abs() < 0.5 && (right.x1 - 600.0).abs() < 0.5,
                "{direction:?}: {r:?}"
            );
        }
    }
}

tilo_test_env::scenario! {
    /// Rows: direction, filling children and wrapping.
    /// Each phase was a test of its own and builds its own fixture.
    fn a_row_runs_fills_and_wraps_its_children;

    phase a_row_runs_leading_to_trailing_and_mirrors_in_right_to_left;
    {
        let theme = Theme::dark();
        let mut row = Row::row().fill_width().push(boxed(20.0)).push(boxed(20.0));
        solve(&mut row, &theme, 400.0);
        let r = rects(&row);
        assert!(r[0].x0 < r[1].x0);
        let mut rtl = Row::row()
            .fill_width()
            .direction(Direction::Rtl)
            .push(boxed(20.0))
            .push(boxed(20.0));
        solve(&mut rtl, &theme, 400.0);
        let r = rects(&rtl);
        assert!(
            r[0].x0 > r[1].x0,
            "the first child is at the leading, right edge"
        );
        assert!((r[0].x1 - 400.0).abs() < 0.5);
    }

    phase a_filled_child_takes_the_rest_and_weights_share_it;
    {
        let theme = Theme::dark();
        let mut row = Row::row()
            .fill_width()
            .gap(Rhythm::Tight)
            .push(boxed(40.0))
            .push_fit(boxed(1.0), Fit::fill(1.0))
            .push_fit(boxed(1.0), Fit::fill(2.0));
        solve(&mut row, &theme, 400.0);
        let r = rects(&row);
        let free = 400.0 - 40.0 - 2.0 * gap(&theme, Rhythm::Tight);
        // The wrappers share the free space 1:2; the children hug inside.
        assert!((r[2].x0 - r[1].x0) > 0.0);
        assert!(r[2].x0 + 1.0 >= 40.0 + gap(&theme, Rhythm::Tight) + free / 3.0 - 1.0);
    }

    phase a_filled_child_stands_across_as_the_row_says;
    // A name that takes the rest of a bar's row beside a taller button: where the row says
    // `align: .center`, the name is centred with the button, not stretched to its height with
    // its words at the top. A row that says nothing stretches what fills, as a pane beside a
    // sidebar does.
    {
        let theme = Theme::dark();
        let filled = || Box::new(Stack::stack().push(boxed(10.0))) as tilo_ui_base::widget::Element;
        let mut said = Row::row()
            .fill_width()
            .align(Align::Center)
            .push_fit(filled(), Fit::fill(1.0))
            .push(boxed(40.0));
        solve(&mut said, &theme, 400.0);
        let r = rects(&said);
        assert!((r[0].height() - 10.0).abs() < 0.5, "it keeps its own height: {:?}", r[0]);
        assert!(
            (r[0].center().y - r[1].center().y).abs() < 0.5,
            "it is centred with the button: {:?} beside {:?}",
            r[0],
            r[1]
        );
        assert!(r[0].width() > 300.0, "it still takes the rest of the width: {:?}", r[0]);

        let mut unsaid = Row::row()
            .fill_width()
            .push_fit(filled(), Fit::fill(1.0))
            .push(boxed(40.0));
        solve(&mut unsaid, &theme, 400.0);
        let r = rects(&unsaid);
        assert!((r[0].height() - 40.0).abs() < 0.5, "it stretches to the row: {:?}", r[0]);
    }

    phase a_wrapping_row_flows_onto_the_next_line;
    {
        let theme = Theme::dark();
        let mut row = Row::row().wrap().align(Align::Start);
        for _ in 0..6 {
            row = row.push(boxed(100.0));
        }
        solve(&mut row, &theme, 260.0);
        let r = rects(&row);
        assert!(r[1].y0 < 1.0, "two fit on the first line");
        assert!(r[5].y0 > 100.0, "the rest flow below");
    }

    phase a_fact_keeps_its_words_whole_and_a_short_line_moves_it_down;
    // The facts a page says of itself under its title — when it was made, when it was written,
    // how many words it holds — each a label and its value in a row, the facts in a row that
    // wraps. No fact is squeezed below the words it holds: a label breaks between words, never
    // inside one, and a fact that does not fit the line moves down to the next whole.
    {
        use tilo_ui_base::tokens::TextRole;
        use tilo_ui_controls::widget::Text;
        use taffy::{AvailableSpace, Size};

        let theme = Theme::dark();
        let mut renderer = tilo_ui_base::font_catalog::fixture_renderer();
        let mut word = |words: &str| {
            let mut probe = Text::new(words).with_role(TextRole::Caption);
            probe.measure(
                Size {
                    width: None,
                    height: None,
                },
                Size {
                    width: AvailableSpace::MinContent,
                    height: AvailableSpace::MaxContent,
                },
                &mut renderer,
            )
            .width
        };
        let caption = |words: &str| {
            Box::new(Text::new(words).with_role(TextRole::Caption)) as tilo_ui_base::widget::Element
        };
        let facts: [(&str, &str); 3] = [("Created", "just now"), ("Edited", "just now"), ("4", "words")];
        let fact = |(label, value): (&str, &str)| {
            Box::new(
                Row::row()
                    .gap(Rhythm::Tight)
                    .push(caption(label))
                    .push(caption(value)),
            ) as tilo_ui_base::widget::Element
        };
        let mut row = Row::row()
            .gap(Rhythm::Related)
            .wrap()
            .align(Align::Center);
        for pair in facts {
            row = row.push(fact(pair));
        }
        solve(&mut row, &theme, 200.0);
        // A fact that does not fit the line stands whole on the next.
        let lines = rects(&row);
        assert!(
            lines[0].y0.abs() < 0.5 && lines[2].y0 >= lines[0].y1 - 0.5,
            "the third fact flows whole onto the next line: {lines:?}"
        );
        // Each label and its value keep the width of their words.
        for (index, pair) in facts.into_iter().enumerate() {
            let held = row.children()[index]
                .children()
                .iter()
                .map(|part| part.get_rect().width())
                .collect::<Vec<_>>();
            for (width, words) in held.iter().zip([pair.0, pair.1]) {
                assert!(
                    *width + 1.5 >= f64::from(word(words)),
                    "fact {index}: {words:?} stands {width} wide, less than its word {}",
                    word(words)
                );
            }
        }

        // The same facts in a row that does not wrap: the facts share the line it has, and a
        // fact squeezed narrower than its words still breaks between them, never inside one.
        let mut shared = Row::row().gap(Rhythm::Related).fill_width();
        for pair in facts {
            shared = shared.push_fit(fact(pair), Fit::fill(1.0));
        }
        solve(&mut shared, &theme, 200.0);
        for (index, pair) in facts.into_iter().enumerate() {
            let held = shared.children()[index]
                .children()
                .iter()
                .map(|part| part.get_rect().width())
                .collect::<Vec<_>>();
            for (width, words) in held.iter().zip([pair.0, pair.1]) {
                assert!(
                    *width + 1.5 >= f64::from(word(words)),
                    "shared line, fact {index}: {words:?} stands {width} wide, less than its \
                     word {}",
                    word(words)
                );
            }
        }
    }

    phase every_text_field_in_a_wrapping_row_stands_at_least_its_own_width;
    // A text field has no width of its own content; where a row that wraps lays it out at its own
    // width it stands at the theme's least width for a field, never 0 — hugging or filling, with
    // the show/hide control or without, beside a button — at a phone's widths and a computer's.
    {
        use tilo_ui_controls::{widget::Button, widget::TextInput};
        let theme = Theme::dark();
        let least = f64::from(TextInput::own_width_in(&theme));
        assert!(least > 0.0, "a field's own width is never 0");
        let field = || TextInput::new(vec![tilo_ui_base::PathSegment::Field("name".into())]);
        for width in [320.0, 390.0, 1280.0] {
            let mut row = Row::row()
                .fill_width()
                .wrap()
                .push(Box::new(field().with_placeholder("Name a new workspace")))
                .push(Box::new(field().with_secret(true)))
                .push_fit(Box::new(field()), Fit::hug().width(Sizing::fill(1.0)))
                .push(Box::new(Button::new("create", "Create")));
            solve(&mut row, &theme, width);
            let r = rects(&row);
            for (index, field) in r.iter().take(3).enumerate() {
                assert!(
                    field.width() + 0.5 >= least,
                    "field {index} at {width} px is {}, less than its {least}",
                    field.width()
                );
                assert!(
                    field.width() <= f64::from(width) + 0.5,
                    "field {index} at {width} px stays inside the row: {}",
                    field.width()
                );
            }
        }
    }
}

const SUBJECT: &str = "aspect-subject";

fn filling_view() -> tilo_ui_base::widget::Element {
    Box::new(
        Stack::stack()
            .fill_width()
            .fill_height()
            .with_id(SUBJECT)
            .push(boxed(1.0)),
    )
}

fn subject_rect(root: &dyn Widget) -> vello::kurbo::Rect {
    tilo_ui_base::widget::find_test_id(root, SUBJECT)
        .expect("the view in the part is laid out")
        .get_rect()
}

tilo_test_env::scenario! {
    /// Layers and children that fill at an aspect ratio.
    /// Each phase was a test of its own and builds its own fixture.
    fn layers_and_aspect_boxes_keep_their_place_and_ratio;

    phase layers_put_children_over_each_other_at_logical_positions;
    {
        let theme = Theme::dark();
        let base = Box::new(Stack::stack().push(boxed(200.0))) as tilo_ui_base::widget::Element;
        let mut layers = Layers::layers()
            .push(base)
            .push_at(boxed(20.0), At::BottomTrailing)
            .push_at(boxed(20.0), At::TopLeading);
        solve(&mut layers, &theme, 400.0);
        let r = rects(&layers);
        let host = layers.get_rect();
        assert!((r[1].x1 - host.x1).abs() < 0.5 && (r[1].y1 - host.y1).abs() < 0.5);
        assert!((r[2].x0 - host.x0).abs() < 0.5 && (r[2].y0 - host.y0).abs() < 0.5);

        let mut rtl = Layers::layers()
            .direction(Direction::Rtl)
            .push(Box::new(Stack::stack().push(boxed(200.0))) as tilo_ui_base::widget::Element)
            .push_at(boxed(20.0), At::TopLeading);
        solve(&mut rtl, &theme, 400.0);
        let host = rtl.get_rect();
        assert!(
            (rects(&rtl)[1].x1 - host.x1).abs() < 0.5,
            "leading is the right edge"
        );
    }

    phase a_child_that_fills_at_an_aspect_keeps_its_ratio_in_a_column;
    // A child that says `aspect: 16/9` and `fill` is 16:9 wide in the part it fills. The part's
    // width is the container's, decided during layout, so the ratio decides the height the part
    // takes once that width is solved.
    {
        let theme = Theme::dark();
        let mut stack = Stack::stack()
            .fill_width()
            .push_fit(filling_view(), Fit::fill(1.0).aspect(16.0 / 9.0))
            .push(boxed(30.0));
        solve(&mut stack, &theme, 800.0);
        let r = subject_rect(&stack);
        assert!(
            (r.width() - r.height() * 16.0 / 9.0).abs() < 1.0,
            "a filled child at 16:9 in a column is {r:?}"
        );
        assert!(
            (r.width() - 800.0).abs() < 1.0,
            "it takes the column's width: {r:?}"
        );
    }




}

tilo_test_env::scenario! {
    /// Pages: measure, gutters and the height of what they hold.
    /// Each phase was a test of its own and builds its own fixture.
    fn a_page_keeps_its_measure_gutters_and_height;

    phase a_page_is_bounded_to_its_measure_and_centred;
    {
        let theme = Theme::dark();
        let rem = f64::from(rem_of(&theme));
        let content = || Box::new(Stack::stack().push(boxed(10.0))) as tilo_ui_base::widget::Element;
        let mut page = Page::new().push(content());
        solve(&mut page, &theme, 1920.0);
        let r = rects(&page);
        assert!((r[0].width() - 40.0 * rem).abs() < 1.0, "{}", r[0].width());
        assert!(((r[0].x0 + r[0].x1) / 2.0 - 960.0).abs() < 1.0, "centred");

        let mut full = Page::full().push(content());
        solve(&mut full, &theme, 1920.0);
        assert!(
            rects(&full)[0].width() > 1800.0,
            "page(full) drops the bound"
        );

        let mut phone = Page::new().push(content());
        solve(&mut phone, &theme, 390.0);
        let gutter = gap(&theme, Rhythm::Group);
        assert!(
            (rects(&phone)[0].width() - (390.0 - 2.0 * gutter)).abs() < 1.0,
            "a phone's page keeps the content gutter"
        );
    }

    phase a_filling_page_takes_the_panes_height_and_keeps_the_page_gutter;
    {
        let theme = Theme::dark();
        let content = || Box::new(Stack::stack().push(boxed(10.0))) as tilo_ui_base::widget::Element;
        let mut plain = Page::full().push(content());
        let mut filling = Page::full().filling().push(content());
        solve(&mut plain, &theme, 864.0);
        solve(&mut filling, &theme, 864.0);
        let inset = rects(&plain)[0];
        let surface = rects(&filling)[0];
        // A page that fills its pane is a surface: it takes the pane's height, and keeps the
        // page gutter at its sides so what it holds starts on the same content edge as every
        // other page's.
        assert!(
            (surface.x0 - inset.x0).abs() < 1.0 && (surface.x1 - inset.x1).abs() < 1.0,
            "a page that fills keeps the same sides as one that grows: {surface:?} in {inset:?}"
        );
        let edge = f64::from(
            theme
                .tokens
                .spacing
                .rhythm
                .get(tilo_ui_base::tokens::Rhythm::Group),
        );
        assert!(
            (surface.x0 - edge).abs() < 1.0,
            "a canvas starts one content gap in from the pane: {surface:?}"
        );
        assert!(
            (surface.y0 - edge).abs() < 1.0,
            "a canvas starts one content gap under the bar: {surface:?}"
        );
        assert!(
            (surface.y0 - inset.y0).abs() < 1.0,
            "both start the same distance under the bar: {surface:?} over {inset:?}"
        );
    }


    phase a_page_is_as_tall_as_its_text_wraps_at_its_measure;
    {
        use tilo_ui_controls::widget::Text;
        // Paragraphs that wrap at the page's readable measure and would not at the window's width.
        let body = "The fifth works for the beta. I would move the release to the fourteenth so the \
                docs can catch up, and the help pages with them.";
        for text_scale in [1.0, 1.5] {
            let theme = Theme::light().with_text_scale(text_scale);
            let mut page = Page::new().push(Box::new(
                Stack::stack()
                    .push(Box::new(Text::new(body)))
                    .push(Box::new(Text::new(body))),
            ));
            solve(&mut page, &theme, 2510.0);
            let column = rects(&page)[0];
            let text = column.height();
            let bounds = page.get_rect();
            assert!(
                column.width() < 1000.0,
                "the column is at the measure: {column:?}"
            );
            assert!(
                column.y1 <= bounds.y1 - (column.y0 - bounds.y0) + 0.5,
                "at text {text_scale}, the page {bounds:?} holds its column {column:?} ({text} high) \
             and the gutter below it"
            );
        }
    }


    phase a_page_rows_width_does_not_decide_its_height_in_a_row;
    // The page row a virtual list wraps each row in is a page whose part takes the row's whole
    // width. In a row beside another child, that `width: 100%` is measured against a width the
    // row is still deciding, and the page comes out as tall as its content at the narrowest width
    // it was measured at: the row's own height must not come from that measurement.
    {
        let theme = Theme::dark();
        for container_height in [200.0_f32, 504.0] {
            let content = Stack::stack()
                .with_id("page-row-content")
                .push(boxed(16.0))
                .push(boxed(35.0))
                .push(boxed(28.0));
            let page = Page::full()
                .row_after(Rhythm::Section)
                .push(Box::new(content));
            let mut line = Stack::row()
                .fill_width()
                .align(Align::Center)
                .push(Box::new(page))
                .push(Box::new(Spacer::fixed(36.0)));
            solve_in(
                &mut line,
                &theme,
                436.0,
                taffy::AvailableSpace::Definite(container_height),
            );
            let content = tilo_ui_base::widget::find_test_id(&line, "page-row-content")
                .expect("the row's content is laid out")
                .get_rect();
            assert!(
                content.height() < 120.0,
                "at a {container_height}-tall container the row's content is {} tall",
                content.height()
            );
        }
    }

    phase a_message_column_in_a_page_row_keeps_the_rows_height;
    // The same rule for the wrapper a virtual list puts a row in: the row's page
    // ([`Page::full().row_after`]) holds the row at the row's own height, and a column inside a
    // row beside a chip takes the row's height, never the list's. This is the chat transcript's
    // shape: a message's column, a reaction chip trailing it, in a page row inside the list.
    {
        let theme = Theme::dark();
        for rows in [1_usize, 12] {
            let items: Vec<u32> = (0..rows as u32).collect();
            let model = crate::widget::VecListModel::new(items, |n| *n).expect("a list model");
            let list = crate::widget::VirtualList::new(model, 40.0, |_, index, _| {
                let column = Stack::stack()
                    .with_id(format!("msg{index}"))
                    .push(boxed(16.0))
                    .push(boxed(35.0))
                    .push(boxed(28.0));
                let line = Stack::row()
                    .fill_width()
                    .align(Align::Center)
                    .push(Box::new(column))
                    .push(Box::new(Spacer::fixed(36.0)));
                Box::new(Page::full().row_after(Rhythm::Section).push(Box::new(line)))
                    as tilo_ui_base::widget::Element
            });
            let mut docked = Stack::stack()
                .fill_width()
                .fill_height()
                .push_fit(Box::new(list), Fit::fill(1.0))
                .push_fit(Box::new(Spacer::fixed(60.0)), Fit::hug());
            solve_in(
                &mut docked,
                &theme,
                540.0,
                taffy::AvailableSpace::Definite(504.0),
            );
            let column = tilo_ui_base::widget::find_test_id(&docked, "msg0")
                .expect("the first message is laid out")
                .get_rect();
            assert!(
                column.height() < 120.0,
                "with {rows} rows the message column is {} tall: it took the list's area, not its \
             own content's",
                column.height()
            );
        }
    }

    phase a_rows_part_keeps_its_own_height_beside_a_foot;
    // A row of a list that fills its column keeps its own height, not the column's: a chat
    // message's row in a transcript is as tall as what it says, however tall the list around it
    // is. A part asking for no aspect gets no derived height, so nothing about a ratio may reach
    // it — the same rule for a row inside a virtual list as for any other part.
    {
        use tilo_ui_controls::widget::Button;
        use crate::{widget::VecListModel, widget::VirtualList};
        let theme = Theme::dark();
        for rows in [1_usize, 12] {
            let items: Vec<u32> = (0..rows as u32).collect();
            let model = VecListModel::new(items, |n| *n).expect("a list model");
            let list = VirtualList::new(model, 40.0, |_, index, _| {
                Box::new(
                    Stack::stack()
                        .fill_width()
                        .with_id(format!("row{index}"))
                        .push(boxed(40.0)),
                ) as tilo_ui_base::widget::Element
            });
            let docked = Stack::stack()
                .fill_width()
                .fill_height()
                .push_fit(Box::new(list), Fit::fill(1.0))
                .push_fit(Box::new(Button::new("send", "Send")), Fit::hug());
            let mut column = Stack::stack()
                .fill_width()
                .fill_height()
                .push(Box::new(docked));
            solve_in(
                &mut column,
                &theme,
                540.0,
                taffy::AvailableSpace::Definite(560.0),
            );
            let row = tilo_ui_base::widget::find_test_id(&column, "row0")
                .expect("the first row is laid out")
                .get_rect();
            assert!(
                row.height() < 120.0,
                "with {rows} rows the first is {} tall: it took the list's area, not its own",
                row.height()
            );
        }
    }
}

tilo_test_env::scenario! {
    /// A filled part's `min` is a floor: a row gives every filled part at least what it names,
    /// and the part that does not fit stands past the row's edge rather than being squeezed
    /// under it, so a scroll around the row has more to pan than its viewport holds. This is
    /// the shell's row of windows, each at least the `44rem` a bar, its tabs and an app need.
    fn a_filled_row_keeps_each_parts_least_width;

    phase a_row_of_parts_that_do_not_fit_keeps_their_least_width_and_overflows;
    {
        let theme = Theme::dark();
        let rem = rem_of(&theme);
        let least = f64::from(44.0 * rem);
        let mut row = Row::row().fill_width().gap(Rhythm::None);
        for index in 0..3 {
            row = row.push_fit(
                Box::new(Spacer::fixed(10.0).with_id(format!("window{index}"))),
                Fit::fill(1.0).width(Sizing::fill(1.0).min(Length::Rem(44.0))),
            );
        }
        let width = 1280.0_f32;
        solve(&mut row, &theme, width);
        let drawn = rects(&row);
        for pair in drawn.windows(2) {
            let (before, after) = (pair[0], pair[1]);
            assert!(
                after.x0 >= before.x0 + least - 0.5,
                "each window takes its least width in the row: {drawn:?}, least {least}"
            );
        }
        let last = drawn.last().copied().unwrap_or_default();
        assert!(
            last.x0 + least > f64::from(width),
            "the row overflows the width it was given, so a scroll around it pans: {drawn:?}"
        );
    }

    phase three_parts_that_fit_share_the_row_as_their_weights_say;
    {
        let theme = Theme::dark();
        let rem = rem_of(&theme);
        let mut row = Row::row().fill_width().gap(Rhythm::None);
        for index in 0..3 {
            row = row.push_fit(
                Box::new(Spacer::fixed(10.0).with_id(format!("window{index}"))),
                Fit::fill(1.0).width(Sizing::fill(1.0).min(Length::Rem(44.0))),
            );
        }
        // Room for three windows at their least and a little to spare.
        let wide = 3.3 * 44.0 * rem;
        solve(&mut row, &theme, wide);
        let drawn = rects(&row);
        let apart = drawn[1].x0 - drawn[0].x0;
        let share = f64::from(wide) / 3.0;
        assert!(
            (apart - share).abs() < 2.0,
            "equal weights share the row equally: {drawn:?}, {share} each"
        );
        assert!(
            drawn
                .last()
                .is_some_and(|last| last.x0 + share <= f64::from(wide) + 0.5),
            "parts that fit stay inside the row: {drawn:?}"
        );
    }
}
