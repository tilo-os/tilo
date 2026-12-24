//! The feedback and display components: their parts read from their slots, and what a person does to
//! them is reported as their events.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "in a test these are the assertion"
)]

use tilo_ui_app::component_testing::*;
use tilo_ui_app::headless::harness;
use tilo_ui_app::{
    widget::Badge, widget::BadgeProps, widget::Breadcrumb, widget::BreadcrumbProps,
    widget::DisclosureRow, widget::DisclosureRowProps, widget::Toolbar, widget::ToolbarProps,
};
use tilo_ui_base::component::*;
use tilo_ui_base::widget::Widget;
use tilo_ui_charts::{StatGroup, StatGroupProps};

tilo_test_env::scenario! {
    fn the_feedback_components_read_their_parts_and_report_presses;

    phase a_stat_group_reads_its_tiles_and_a_pressed_tile_reports_itself;
    {
        let queue = tilo_ui_base::Intents::default();
        let tile = |key: &str, label: &str, value: &str| {
            Node::new("StatTile", key, &queue)
                .prop("label", text(label))
                .prop("value", text(value))
                .on("activate")
        };
        let mut group = Node::new("StatGroup", "week", &queue)
            .holding("tiles", tile("editors", "Editors", "18"))
            .holding("tiles", tile("comments", "Comments", "42"));
        let props = StatGroupProps::from_source(&mut group).unwrap();
        assert_eq!(props.tiles.len(), 2);
        assert_eq!(props.tiles[1].key, "comments");
        let mut host = harness(StatGroup::from_props("week", props));
        let rect = host.root::<StatGroup>().children()[1].get_rect();
        host.click_at(rect.center().x, rect.center().y);
        assert_eq!(queue.take(), [fired("comments", "activate", None)]);
    }

    phase a_stat_group_holds_only_stat_tiles;
    {
        let queue = tilo_ui_base::Intents::default();
        let mut group = Node::new("StatGroup", "week", &queue).holding(
            "tiles",
            Node::new("Badge", "new", &queue).prop("count", Value::Int(3)),
        );
        assert_eq!(
            <Vec<tilo_ui_charts::StatTileProps> as PartType>::accepts(),
            Accepts::Component("StatTile".into())
        );
        assert!(StatGroupProps::from_source(&mut group).is_err());
    }

    phase a_pressed_toolbar_command_reports_itself_and_its_parts_keep_their_order;
    {
        let queue = tilo_ui_base::Intents::default();
        let mut bar = Node::new("Toolbar", "format", &queue)
            .holding(
                "items",
                Node::new("ToolbarButton", "bold", &queue)
                    .prop("label", text("Bold"))
                    .prop("toggled", Value::Bool(false))
                    .on("press"),
            )
            .holding("items", Node::new("ToolbarSeparator", "rule", &queue))
            .holding(
                "items",
                Node::new("ToolbarButton", "share", &queue)
                    .prop("label", text("Share"))
                    .on("press"),
            );
        let props = ToolbarProps::from_source(&mut bar).unwrap();
        let mut host = harness(Toolbar::from_props("format", props));
        assert_eq!(host.root::<Toolbar>().separator_count(), 1);
        let share = host.root::<Toolbar>().item_rect(2).expect("share is shown");
        host.click_at(share.center().x, share.center().y);
        let bold = host.root::<Toolbar>().item_rect(0).expect("bold is shown");
        host.click_at(bold.center().x, bold.center().y);
        assert_eq!(
            queue.take(),
            [fired("share", "press", None), fired("bold", "press", None)]
        );
    }

    phase a_toolbar_refuses_a_component_it_does_not_hold;
    {
        let queue = tilo_ui_base::Intents::default();
        let mut bar = Node::new("Toolbar", "format", &queue).holding(
            "items",
            Node::new("MenuItem", "x", &queue).prop("label", text("Rename")),
        );
        let error = ToolbarProps::from_source(&mut bar).err().expect("refused");
        assert!(error.to_string().contains("ui.ToolbarButton"), "{error}");
    }

    phase a_pressed_place_of_a_path_reports_itself;
    {
        let queue = tilo_ui_base::Intents::default();
        let segment = |key: &str, label: &str| {
            Node::new("BreadcrumbSegment", key, &queue)
                .prop("label", text(label))
                .on("activate")
        };
        let mut trail = Node::new("Breadcrumb", "path", &queue)
            .holding("segments", segment("workspace", "Workspace"))
            .holding("segments", segment("projects", "Projects"))
            .holding("segments", segment("notes", "Release notes"));
        let props = BreadcrumbProps::from_source(&mut trail).unwrap();
        let mut host = harness(Breadcrumb::from_props("path", props));
        let (_, projects) = host.root::<Breadcrumb>().segment_rects()[1];
        host.click_at(projects.center().x, projects.center().y);
        assert_eq!(queue.take(), [fired("projects", "activate", None)]);
    }

    phase a_disclosure_row_reports_its_toggle_and_opens_where_its_view_says_without_reporting;
    {
        let queue = tilo_ui_base::Intents::default();
        let row = |expanded: Option<bool>| {
            let node = Node::new("DisclosureRow", "summary", &queue)
                .prop("title", text("Rewrote the summary"))
                .on("toggle");
            let mut node = match expanded {
                Some(open) => node.prop("expanded", Value::Bool(open)),
                None => node,
            };
            DisclosureRowProps::from_source(&mut node).unwrap()
        };
        let mut host = harness(DisclosureRow::from_props("summary", row(None)));
        let rect = host.root::<DisclosureRow>().get_rect();
        for (cancel, reduced) in [
            (winit::event::WindowEvent::CursorLeft { device_id: winit::event::DeviceId::dummy() }, false),
            (winit::event::WindowEvent::Focused(false), true),
        ] {
            use tilo_process_services::time::{Duration, Instant, testing::with_monotonic_time};

            host.set_theme(tilo_ui_base::Theme::light().with_reduce_motion(reduced));
            host.relayout();
            let now = Instant::now();
            with_monotonic_time(now, || {
                host.press_and_hold_at(rect.center().x, rect.y0 + 8.0);
                host.send(&cancel);
                assert_eq!(host.root::<DisclosureRow>().needs_animation_frame(), !reduced);
            });
            with_monotonic_time(now + Duration::from_secs(1), || {
                host.poll_frame().unwrap();
                assert!(!host.root::<DisclosureRow>().needs_animation_frame());
            });
            host.send(&winit::event::WindowEvent::Focused(true));
            host.hover_at(rect.center().x, rect.y0 + 8.0);
            host.release_here();
            assert!(!host.root::<DisclosureRow>().is_open());
            assert!(queue.take().is_empty());
        }
        host.click_at(rect.center().x, rect.y0 + 8.0);
        assert!(host.root::<DisclosureRow>().is_open());
        assert_eq!(
            queue.take(),
            [fired("summary", "toggle", Some(Value::Bool(true)))]
        );

        let mut widget = DisclosureRow::from_props("summary", row(Some(false)));
        assert!(!widget.is_open());
        assert!(widget.set_props(row(Some(true))));
        assert!(widget.is_open());
        assert!(
            queue.take().is_empty(),
            "the view's own change is not reported back"
        );
    }

    phase a_badge_takes_a_new_count_in_place;
    {
        let props = |count: i64| BadgeProps {
            count: Some(count),
            ..BadgeProps::default()
        };
        let mut badge = Badge::from_props("unread", props(3));
        assert_eq!(badge.display_text().as_deref(), Some("3"));
        assert!(badge.set_props(props(120)));
        assert_eq!(badge.display_text().as_deref(), Some("99+"));
    }
}
