//! What a docked column reports when what stands in it changes.

use std::cell::*;
use std::collections::*;
use std::path::*;
use std::rc::*;
use std::sync::atomic::*;
use std::sync::*;
use std::time::*;
use tilo_ui_app::app::driver::Driver;
use tilo_ui_app::headless::*;
use tilo_ui_app::kurbo::*;
use tilo_ui_app::testing::*;
use tilo_ui_app::vello::*;
use tilo_ui_app::widget::*;
use tilo_ui_window_widgets::{Docked, DockedProps};

use tilo_ui_base::a11y::*;
use tilo_ui_base::component::Described;
use tilo_ui_base::component::*;
use tilo_ui_base::i18n::*;
use tilo_ui_base::icons::*;
use tilo_ui_base::interaction::*;
use tilo_ui_base::paint::*;
use tilo_ui_base::presence::*;
use tilo_ui_base::synthetic_input::*;
use tilo_ui_base::text_selection::*;
use tilo_ui_base::theme::Theme;
use tilo_ui_base::tokens::*;
use tilo_ui_base::widget::*;
use tilo_ui_base::{widget::StructureChange, widget::Widget};
use winit::event::*;
use winit::keyboard::*;

struct InPlace {
    pending: bool,
}

impl Widget for InPlace {
    tilo_ui_app::testing::inert_widget_methods!(leaf_layout, name = "InPlace");

    fn take_structure_dirty(&mut self) -> bool {
        self.pending
    }

    fn take_structure_change(&mut self) -> StructureChange {
        if std::mem::take(&mut self.pending) {
            StructureChange::Children
        } else {
            StructureChange::None
        }
    }
}

fn docked(pending: bool) -> Docked {
    Docked::from_props(
        "docked",
        DockedProps {
            content: Some(Box::new(InPlace { pending })),
            ..DockedProps::default()
        },
    )
}

tilo_test_env::scenario! {
    /// A column docked in content.
    /// Each phase was a test of its own and builds its own fixture.
    fn a_docked_column_follows_its_content;

    phase a_docked_column_reports_what_it_holds_changing_in_place;
    {
        let mut docked = docked(true);
        assert_eq!(
            Widget::take_structure_change(&mut docked),
            StructureChange::Children,
            "a column adds no structure of its own, so content that needs a remount keeps the window's tree"
        );
        assert_eq!(
            Widget::take_structure_change(&mut docked),
            StructureChange::None,
            "reading clears it"
        );
    }

    phase a_bar_under_a_page_column_stands_where_its_content_is_read;
    {
        fn widths(node: &tilo_ui_app::headless::InspectionNode, out: &mut Vec<f64>) {
            if node.widget == "Page"
                && let Some(row) = node.children.first()
            {
                out.push(row.rect[2]);
            }
            for child in &node.children {
                widths(child, out);
            }
        }
        let measure = f64::from(tilo_ui_app::widget::arrange::MEASURE_REM)
            * f64::from(tilo_ui_app::widget::arrange::rem_of(&tilo_ui_base::theme::Theme::dark()));
        let page = || {
            Box::new(
                tilo_ui_app::widget::arrange::Page::new().push(Box::new(tilo_ui_app::widget::Text::new(
                    "Words read at the measure",
                ))),
            ) as tilo_ui_base::widget::Element
        };
        let scroll = |content: tilo_ui_base::widget::Element| {
            Box::new(
                tilo_ui_app::widget::Scrollable::new_vertical()
                    .fit_content_height()
                    .with_child(Box::new(tilo_ui_app::widget::Stack::new().push(content))),
            ) as tilo_ui_base::widget::Element
        };
        let held = |content: tilo_ui_base::widget::Element| {
            let docked = Docked::from_props(
                "docked",
                DockedProps {
                    content: Some(content),
                    foot: Some(Box::new(tilo_ui_app::widget::Text::new("Add a note"))),
                    ..DockedProps::default()
                },
            );
            let mut harness = tilo_ui_app::app::driver::Driver::for_root(
                tilo_ui_app::State::new(),
                docked,
                (1600, 900),
                tilo_ui_base::theme::Theme::dark(),
            );
            harness.relayout();
            let mut found = Vec::new();
            widths(&harness.inspection().root, &mut found);
            found
        };
        for (shape, content) in [
            ("a page", page()),
            (
                "a page a host reached in a decorator",
                Box::new(tilo_ui_app::widget::Fitted::new(
                    page(),
                    tilo_ui_app::widget::arrange::Fit::fill(1.0),
                )) as tilo_ui_base::widget::Element,
            ),
            ("a scroll around a page", scroll(page())),
        ] {
            let found = held(content);
            assert_eq!(
                found.len(),
                2,
                "the content's page and the bar's, {shape}: {found:?}"
            );
            for width in found {
                assert!(
                    (width - measure).abs() <= 1.0,
                    "the bar keeps the page's measure, {shape}: {width} against {measure}"
                );
            }
        }
        let [across] = held(Box::new(InPlace { pending: false }))[..] else {
            panic!("a column that is no page still holds one page: the bar's");
        };
        assert!(across > measure * 2.0, "a column that is no page: {across}");
    }

    phase a_column_in_content_put_in_later_follows_that_content;
    {
        fn widths(node: &tilo_ui_app::headless::InspectionNode, out: &mut Vec<f64>) {
            if node.widget == "Page"
                && let Some(row) = node.children.first()
            {
                out.push(row.rect[2]);
            }
            for child in &node.children {
                widths(child, out);
            }
        }
        let measure = f64::from(tilo_ui_app::widget::arrange::MEASURE_REM)
            * f64::from(tilo_ui_app::widget::arrange::rem_of(&tilo_ui_base::theme::Theme::dark()));
        let mut docked = Docked::from_props(
            "docked",
            DockedProps {
                content: None,
                foot: Some(Box::new(tilo_ui_app::widget::Text::new("Add a note"))),
                ..DockedProps::default()
            },
        );
        let content = Box::new(
            tilo_ui_app::widget::Scrollable::new_vertical()
                .fit_content_height()
                .with_child(Box::new(tilo_ui_app::widget::Stack::new().push(Box::new(
                    tilo_ui_app::widget::arrange::Page::new().push(Box::new(tilo_ui_app::widget::Text::new(
                        "Words read at the measure",
                    ))),
                )))),
        ) as tilo_ui_base::widget::Element;
        let Some(views) = tilo_ui_base::component::Described::part_views(&mut docked, "content") else {
            panic!("a column changes its content in place");
        };
        views.insert(0, content);
        let mut harness = tilo_ui_app::app::driver::Driver::for_root(
            tilo_ui_app::State::new(),
            docked,
            (1600, 900),
            tilo_ui_base::theme::Theme::dark(),
        );
        harness.relayout();
        let mut found = Vec::new();
        widths(&harness.inspection().root, &mut found);
        assert_eq!(
            found.len(),
            2,
            "the content's page and the bar's: {found:?}"
        );
        for width in found {
            assert!(
                (width - measure).abs() <= 1.0,
                "the bar keeps the page's measure put in later: {width} against {measure}"
            );
        }
    }

    phase a_dock_with_nothing_at_its_foot_paints_no_bar;
    {
        fn pages(node: &tilo_ui_app::headless::InspectionNode, out: &mut usize) {
            if node.widget == "Page" {
                *out += 1;
            }
            for child in &node.children {
                pages(child, out);
            }
        }
        let mut harness = tilo_ui_app::app::driver::Driver::for_root(
            tilo_ui_app::State::new(),
            docked(false),
            (1600, 900),
            tilo_ui_base::theme::Theme::dark(),
        );
        harness.relayout();
        let mut found = 0;
        pages(&harness.inspection().root, &mut found);
        assert_eq!(
            found, 0,
            "a dock with nothing at its foot paints no bar over its content"
        );
    }

    phase a_bar_given_to_a_dock_later_stands_at_its_foot;
    {
        fn pages(node: &tilo_ui_app::headless::InspectionNode, out: &mut usize) {
            if node.widget == "Page" {
                *out += 1;
            }
            for child in &node.children {
                pages(child, out);
            }
        }
        let mut docked = docked(false);
        let Some(views) = tilo_ui_base::component::Described::part_views(&mut docked, "foot") else {
            panic!("a column takes a bar after it was built");
        };
        views.insert(0, Box::new(tilo_ui_app::widget::Text::new("Outline")));
        let mut harness = tilo_ui_app::app::driver::Driver::for_root(
            tilo_ui_app::State::new(),
            docked,
            (1600, 900),
            tilo_ui_base::theme::Theme::dark(),
        );
        harness.relayout();
        let mut found = 0;
        pages(&harness.inspection().root, &mut found);
        assert_eq!(found, 1, "the bar stands at the column's foot: {found} pages");
    }

    phase the_first_reply_moves_the_bar_without_replacing_the_draft;
    {
        let dock = Docked::from_props("chat", DockedProps {
            centre: true,
            content: Some(Box::new(tilo_ui_app::widget::Text::new("Welcome"))),
            foot: Some(Box::new(tilo_ui_app::widget::TextInput::new(Vec::new()).with_id("draft"))),
        });
        let mut harness = Driver::for_root(tilo_ui_app::State::new(), dock, (390, 800), Theme::dark());
        harness.relayout();
        harness.click_named("draft").unwrap();
        harness.type_text("Keep");
        {
            let mut dock = harness.root_mut::<Docked>();
            let input = Described::part_views(&mut *dock, "foot").unwrap().view_mut(0).unwrap();
            assert!((350.0..450.0).contains(&input.get_rect().center().y));
            dock.set_props(DockedProps::default());
        }
        harness.relayout();
        harness.type_text(" typing");
        let mut dock = harness.root_mut::<Docked>();
        let input = Described::part_views(&mut *dock, "foot").unwrap().view_mut(0).unwrap();
        assert!(input.get_rect().center().y > 700.0);
        assert!(input.is_focused());
        assert_eq!(input.as_any().unwrap().downcast_ref::<tilo_ui_app::widget::TextInput>().unwrap().value(), "Keep typing");
    }
}
