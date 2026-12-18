use super::*;
use crate::testing::dispatch;
use tilo_ui_base::{
    synthetic_input::mouse_press, synthetic_input::mouse_release, synthetic_input::named_key,
};

fn cursor_at(p: Point) -> WindowEvent {
    tilo_ui_base::synthetic_input::cursor_moved(p.x, p.y)
}

fn wheel_lines(y: f32) -> WindowEvent {
    tilo_ui_base::synthetic_input::mouse_wheel(0.0, y)
}

tilo_test_env::scenario! {
    /// A bounded menu measures, scrolls and clamps in every viewport, keeping
    /// every row a person can reach reachable.
    fn bounded_menu_measures_and_clamps_in_every_viewport;


    phase tiny_viewport_keeps_focused_rows_reachable;
    {
        // Motion reads at its end: this test checks the resting frame.
        let _settled = tilo_ui_base::motion::testing::settled();
        let mut menu = ContextMenu::new();
        menu.push(MenuItem::action("First", || {}));
        menu.push(MenuItem::separator());
        menu.push(MenuItem::action("Last", || {}));
        let viewport = Rect::new(0.0, 0.0, 4.0, 4.0);
        menu.open_anchored(viewport, viewport);
        menu.layout_within(&mut TextRenderer::new(), &Theme::dark());
        menu.focus_item(2);
        assert_eq!(menu.get_rect(), viewport);
        let last = menu.item_rect(2).unwrap();
        assert_eq!(menu.item_at([last.center().x, last.center().y]), Some(2));
    }

    // A bounded menu scrolls by wheel, hit-tests and answers the keyboard on
    // one scroll offset: what the pointer reaches and what the keyboard
    // reaches are the same row.
    phase bounded_wheel_hit_testing_and_keyboard_activation_share_scroll_offset;
    {
        // Motion reads at its end: this test checks the resting frame.
        let _settled = tilo_ui_base::motion::testing::settled();
        let mut menu = ContextMenu::new();
        for index in 0..20 {
            menu.push(MenuItem::action(format!("Command {index}"), || {}));
        }
        menu.open_anchored(
            Rect::new(10.0, 10.0, 30.0, 30.0),
            Rect::new(0.0, 0.0, 180.0, 100.0),
        );
        menu.layout_within(&mut TextRenderer::new(), &Theme::dark());
        let point = menu.get_rect().center();
        dispatch(&mut menu, &cursor_at(point));
        let wheel = |y| tilo_ui_base::synthetic_input::mouse_wheel(0.0, y);
        assert!(dispatch(&mut menu, &wheel(-100.0)));
        assert_eq!(menu.scroll_offset(), menu.list.max_scroll_offset());
        let last = menu.item_rect(19).unwrap().center();
        assert_eq!(menu.item_at([last.x, last.y]), Some(19));
        dispatch(&mut menu, &cursor_at(last));
        dispatch(&mut menu, &mouse_press());
        dispatch(&mut menu, &mouse_release());
        assert_eq!(menu.take_selection(), Some(19));
        assert_eq!(menu.take_selection(), None);
        menu.open_anchored(Rect::ZERO, Rect::new(0.0, 0.0, 180.0, 100.0));
        menu.focus_first_action();
        for _ in 0..19 {
            dispatch(&mut menu, &named_key(NamedKey::ArrowDown));
        }
        assert_eq!(menu.hovered(), Some(19));
        assert!(menu.item_rect(19).is_some());
        dispatch(&mut menu, &named_key(NamedKey::Enter));
        assert_eq!(menu.take_selection(), Some(19));
        menu.open_anchored(Rect::ZERO, Rect::new(0.0, 0.0, 180.0, 100.0));
        dispatch(&mut menu, &wheel(100.0));
        assert_eq!(menu.scroll_offset(), 0.0);
    }

    phase a_submenu_fits_the_window_and_takes_the_press_on_its_own_row;
    {
        let _settled = tilo_ui_base::motion::testing::settled();
        let theme = Theme::light();
        let mut text = TextRenderer::new();
        for (width, top, right, beside) in [
            (270.0, 48.0, true, false),
            (320.0, 680.0, true, false),
            (900.0, 48.0, true, true),
            (900.0, 48.0, false, true),
        ] {
            let window = Rect::new(0.0, 0.0, width, 800.0);
            let mut menu = ContextMenu::with_items(vec![
                MenuItem::submenu("View options", vec![
                    MenuItem::selection("Grid"),
                    MenuItem::selection("Paste"),
                ]),
                MenuItem::selection("Search"),
            ]);
            let x = if right { width - 48.0 } else { 16.0 };
            menu.open_anchored(Rect::new(x, top, x + 32.0, top + 32.0), window);
            menu.layout_within(&mut text, &theme);
            let row = menu.item_rect(0).unwrap();
            dispatch(&mut menu, &cursor_at(row.center()));
            let opened_on_hover = menu.is_submenu_open();
            dispatch(&mut menu, &mouse_press());
            dispatch(&mut menu, &mouse_release());
            let (_, child) = menu.submenu.as_mut().unwrap();
            child.layout_within(&mut text, &theme);
            let panel = child.get_rect();
            assert!(window.contains_rect(panel), "the whole submenu is visible: {panel:?}");
            if !beside {
                assert!(panel.y0 >= row.y1 || panel.y1 <= row.y0, "the opener stays clear");
                assert!(!opened_on_hover, "passing over the row must not cover Search");
            } else if right {
                assert!(opened_on_hover && panel.x1 <= row.x0, "opens on the left");
            } else {
                assert!(opened_on_hover && panel.x0 >= row.x1, "opens on the right");
            }
            let paste = child.item_rect(1).unwrap().center();
            dispatch(&mut menu, &cursor_at(Point::new(row.center().x, row.y1 - 1.0)));
            assert!(menu.is_submenu_open(), "crossing the opener keeps the menu open");
            dispatch(&mut menu, &cursor_at(paste));
            dispatch(&mut menu, &mouse_press());
            dispatch(&mut menu, &mouse_release());
            assert_eq!(menu.take_submenu_selection(), Some((0, 1)));
            assert_eq!(menu.take_selection(), None);
            assert!(!menu.is_open());
        }
    }

    phase a_wide_submenu_does_not_intercept_a_press_on_the_next_command;
    {
        let _settled = tilo_ui_base::motion::testing::settled();
        let mut menu = ContextMenu::with_items(vec![
            MenuItem::submenu("View", vec![
                MenuItem::selection("Grid"),
                MenuItem::selection("Paste into this workspace as plain text with formatting"),
            ]),
            MenuItem::selection("Search"),
        ]);
        menu.open_anchored(
            Rect::new(8.0, 16.0, 40.0, 48.0),
            Rect::new(0.0, 0.0, 420.0, 490.0),
        );
        menu.layout_within(&mut TextRenderer::new(), &Theme::dark());
        let view = menu.item_rect(0).unwrap().center();
        let search = menu.item_rect(1).unwrap().center();
        dispatch(&mut menu, &cursor_at(view));
        assert!(!menu.is_submenu_open());
        dispatch(&mut menu, &cursor_at(search));
        dispatch(&mut menu, &mouse_press());
        dispatch(&mut menu, &mouse_release());
        assert_eq!(menu.take_selection(), Some(1));
        assert_eq!(menu.take_submenu_selection(), None);
    }

    phase a_scrolling_submenu_above_the_opener_leaves_no_gap_to_cross;
    {
        let _settled = tilo_ui_base::motion::testing::settled();
        let theme = Theme::dark();
        let mut text = TextRenderer::new();
        let choices = (0..10).map(|i| MenuItem::selection(format!("Option {i}"))).collect();
        let mut menu = ContextMenu::with_items(vec![
            MenuItem::selection("Search"),
            MenuItem::submenu("View", choices),
        ]);
        menu.open_anchored(
            Rect::new(8.0, 280.0, 40.0, 312.0),
            Rect::new(0.0, 0.0, 270.0, 330.0),
        );
        menu.layout_within(&mut text, &theme);
        let row = menu.item_rect(1).unwrap();
        dispatch(&mut menu, &cursor_at(row.center()));
        dispatch(&mut menu, &mouse_press());
        dispatch(&mut menu, &mouse_release());
        let (_, child) = menu.submenu.as_mut().unwrap();
        child.layout_within(&mut text, &theme);
        assert!(child.item_rect(9).is_none());
        assert_eq!(child.get_rect().y1, row.y0);
        let target = child.item_rect(1).unwrap().center();
        dispatch(&mut menu, &cursor_at(Point::new(row.center().x, row.y0 - 1.0)));
        dispatch(&mut menu, &cursor_at(target));
        dispatch(&mut menu, &mouse_press());
        dispatch(&mut menu, &mouse_release());
        assert_eq!(menu.take_submenu_selection(), Some((1, 1)));
        assert_eq!(menu.take_selection(), None);
    }

    phase wheel_scrolls_rows_inside_a_bounded_menu;
    {
        // Motion reads at its end: this test checks the resting frame.
        let _settled = tilo_ui_base::motion::testing::settled();
        let mut menu = ContextMenu::new();
        for label in ["First", "Second", "Third", "Fourth"] {
            menu.push(MenuItem::action(label, || {}));
        }
        let viewport = Rect::new(0.0, 0.0, menu.menu_width(), 68.0);
        menu.set_viewport(Some(viewport));
        menu.open_at([0.0, 0.0]);
        let pointer = Point::new(
            16.0,
            menu.rect.y0 + menu.padding() + menu.row_height() / 2.0,
        );
        dispatch(&mut menu, &cursor_at(pointer));
        assert!(dispatch(&mut menu, &wheel_lines(-2.0)));
        assert_eq!(menu.item_at([pointer.x, pointer.y]), Some(2));
    }

}
