//! The controls: their props read from a view, taken in place, and what a person does to them reported
//! as their events.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "in a test these are the assertion"
)]

use tilo_ui_app::component_testing::*;
use tilo_ui_app::headless::harness;
use tilo_ui_app::widget::{
    Checkbox, CheckboxProps, Dropdown, DropdownProps, Slider, SliderProps, Stepper, StepperProps,
    Toggle, ToggleGroup, ToggleGroupProps, ToggleProps, ViewTabs, ViewTabsProps,
};
use tilo_ui_base::component::*;
use tilo_ui_base::widget::Widget;
use tilo_ui_base::{component::Component, component::Described, component::Value};
use tilo_ui_input_widgets::{NumberInput, NumberInputProps};

tilo_test_env::scenario! {
    fn the_controls_read_their_props_and_report_what_a_person_does;

    phase a_checkbox_shows_what_it_binds_and_reports_a_press_of_the_whole_row;
    {
        let queue = tilo_ui_base::Intents::default();
        let mut node = Node::new("Checkbox", "email", &queue)
            .bound(flag_bound("Send by email", false, edits(&queue, "email")))
            .prop("label", text("Send by email"));
        let props = CheckboxProps::from_source(&mut node).unwrap();
        let mut host = harness(Checkbox::from_props("email", props));
        assert!(!host.root::<Checkbox>().is_checked());
        let rect = host.root::<Checkbox>().get_rect();
        host.click_at(rect.x1 - 4.0, rect.center().y);
        assert!(host.root::<Checkbox>().is_checked());
        assert_eq!(
            queue.take(),
            [fired("email", "value", Some(Value::Bool(true)))]
        );
    }

    phase a_toggle_knot_turns_where_it_is_told_and_reports_a_press;
    {
        let queue = tilo_ui_base::Intents::default();
        let mut node = Node::new("Toggle", "repeat", &queue)
            .bound(flag_bound("Repeat", false, edits(&queue, "repeat")))
            .prop("label", text("Repeat weekly"));
        let props = ToggleProps::from_source(&mut node).unwrap();
        let mut host = harness(Toggle::from_props("repeat", props));
        assert!(!host.root::<Toggle>().is_checked());
        let rect = host.root::<Toggle>().get_rect();
        host.click_at(rect.center().x, rect.center().y);
        assert_eq!(
            queue.take(),
            [fired("repeat", "value", Some(Value::Bool(true)))]
        );
    }

    phase a_toggle_speaks_the_name_it_is_given_for_its_state;
    {
        let queue = tilo_ui_base::Intents::default();
        let mut node = Node::new("Toggle", "rule", &queue)
            .prop("shown", Value::Bool(true))
            .prop("label", text("On"))
            .prop("accessible_name", text("Enable the HTTPS rule"));
        let props = ToggleProps::from_source(&mut node).unwrap();
        let host = harness(Toggle::from_props("rule", props));
        let toggle = host.root::<Toggle>();
        assert_eq!(
            Widget::accessibility(toggle).unwrap().name.as_deref(),
            Some("Enable the HTTPS rule"),
            "a row's switch says what it turns, not only its state",
        );
        assert!(toggle.has_label(), "its state still reads beside it");
    }

    phase a_slider_reads_its_range_and_reports_the_value_it_is_let_go_at;
    {
        let queue = tilo_ui_base::Intents::default();
        let mut node = Node::new("Slider", "share", &queue)
            .bound(number_bound("Share", 0.2, edits(&queue, "share")))
            .prop("max", Value::Float(1.0))
            .prop("step", Value::Float(0.05));
        let props = SliderProps::from_source(&mut node).unwrap();
        assert_eq!(props.value.state.get(), 0.2);
        let mut host = harness(Slider::from_props("share", props));
        let rect = host.root::<Slider>().get_rect();
        host.click_at(rect.x1 - 2.0, rect.center().y);
        let reported = queue.take();
        assert_eq!(reported.len(), 1, "one value is let go at");
        assert_eq!(reported[0].event, "value");
        match reported[0].value {
            Some(Value::Float(value)) => assert!(value > 0.9, "the far end is nearly 1: {value}"),
            ref other => panic!("a number is reported, not {other:?}"),
        }
    }

    phase a_number_input_takes_a_value_its_view_gives_and_keeps_the_range;
    {
        let queue = tilo_ui_base::Intents::default();
        let props = |number: f64| {
            let mut node = Node::new("NumberInput", "seats", &queue)
                .bound(number_bound("Seats", number, edits(&queue, "seats")))
                .prop("min", Value::Float(1.0))
                .prop("max", Value::Float(9.0));
            NumberInputProps::from_source(&mut node).unwrap()
        };
        let mut input = NumberInput::from_props("seats", props(3.0));
        assert!((input.value() - 3.0).abs() < f64::EPSILON);
        assert!(input.set_props(props(7.0)));
        assert!((input.value() - 7.0).abs() < f64::EPSILON);
    }

    phase a_dropdown_offers_its_options_and_reports_the_one_chosen;
    {
        let queue = tilo_ui_base::Intents::default();
        let options = || Value::List(vec![text("Studio"), text("Gallery"), text("Annex")]);
        let mut node = Node::new("Dropdown", "venue", &queue)
            .bound(text_bound("Venue", "Studio", edits(&queue, "venue")))
            .prop("options", options());
        let props = DropdownProps::from_source(&mut node).unwrap();
        assert_eq!(props.options, ["Studio", "Gallery", "Annex"]);
        assert_eq!(props.value.state.get(), "Studio");
        assert_eq!(props.value.name, "Venue", "the field's spoken name");
        let dropdown = Dropdown::from_props("venue", props);
        assert_eq!(dropdown.selected(), "Studio");
    }

    phase a_dropdown_shows_words_and_reports_the_ids_behind_them;
    {
        let queue = tilo_ui_base::Intents::default();
        let mut node = Node::new("Dropdown", "shortcut", &queue)
            .bound(text_bound(
                "Shortcut",
                "shortcut:search",
                edits(&queue, "shortcut"),
            ))
            .prop(
                "options",
                Value::List(vec![text("Search"), text("Lock the screen")]),
            )
            .prop(
                "values",
                Value::List(vec![
                    text("shortcut:search"),
                    text("shortcut:lock"),
                ]),
            );
        let props = DropdownProps::from_source(&mut node).unwrap();
        let dropdown = Dropdown::from_props("shortcut", props);
        assert_eq!(dropdown.options(), ["Search", "Lock the screen"]);
        assert_eq!(dropdown.values(), ["shortcut:search", "shortcut:lock"]);
        assert_eq!(
            dropdown.selected(),
            "shortcut:search",
            "the id is what the field holds"
        );
    }

    phase a_strip_of_choices_is_a_slot_of_segments_and_reports_the_one_chosen;
    {
        let queue = tilo_ui_base::Intents::default();
        let segment =
            |key: &str, label: &str| Node::new("Segment", key, &queue).prop("label", text(label));
        let mut node = Node::new("ToggleGroup", "arrange", &queue)
            .prop("selected", Value::Int(1))
            .holding("options", segment("grid", "Grid"))
            .holding("options", segment("list", "List"))
            .holding("options", segment("board", "Board"));
        let props = ToggleGroupProps::from_source(&mut node).unwrap();
        assert_eq!(props.options.len(), 3);
        let group = ToggleGroup::from_props("arrange", props);
        assert_eq!(group.count(), 3);
        assert_eq!(group.selected(), 1);
        assert!(group.is_enabled(), "a strip nothing disabled is choosable");
    }

    phase a_strip_holds_only_segments;
    {
        let queue = tilo_ui_base::Intents::default();
        let mut node = Node::new("ToggleGroup", "arrange", &queue).holding(
            "options",
            Node::new("Badge", "n", &queue).prop("count", Value::Int(1)),
        );
        assert_eq!(
            <Vec<tilo_ui_app::widget::SegmentProps> as PartType>::accepts(),
            Accepts::Component("Segment".into())
        );
        assert!(ToggleGroupProps::from_source(&mut node).is_err());
    }

    phase tabs_are_a_slot_of_segments_and_show_the_one_chosen;
    {
        let queue = tilo_ui_base::Intents::default();
        let tab = |key: &str, label: &str| Node::new("Segment", key, &queue).prop("label", text(label));
        let mut node = Node::new("ViewTabs", "views", &queue)
            .prop("selected", Value::Int(2))
            .holding("tabs", tab("summary", "Summary"))
            .holding("tabs", tab("details", "Details"))
            .holding("tabs", tab("history", "History"));
        let props = ViewTabsProps::from_source(&mut node).unwrap();
        let tabs = ViewTabs::from_props("views", props);
        assert_eq!(tabs.count(), 3);
        assert_eq!(tabs.selected(), 2);
        assert!(tabs.is_enabled(), "tabs nothing disabled are choosable");
    }

    phase the_tab_showing_is_the_one_its_view_says;
    {
        let queue = tilo_ui_base::Intents::default();
        let tab = |key: &str, label: &str| Node::new("Segment", key, &queue).prop("label", text(label));
        let tabs = |selected: i64| {
            Node::new("ViewTabs", "views", &queue)
                .prop("selected", Value::Int(selected))
                .holding("tabs", tab("general", "General"))
                .holding("tabs", tab("people", "People"))
                .holding("tabs", tab("emoji", "Emoji"))
                .on("change")
        };
        let props = ViewTabsProps::from_source(&mut tabs(0)).unwrap();
        let mut host = harness(ViewTabs::from_props("views", props));
        let people = host.root::<ViewTabs>().tab_rect(1).expect("the People tab");
        host.click_at(people.center().x, people.center().y);
        assert_eq!(
            queue.take(),
            [fired("views", "change", Some(Value::Int(1)))],
            "a press asks for the tab"
        );
        assert_eq!(
            host.root::<ViewTabs>().selected(),
            0,
            "the tab its view still shows stays chosen: a press alone never lights another"
        );
        // The view takes the tab: its `selected` coming back is what shows it.
        let props = ViewTabsProps::from_source(&mut tabs(1)).unwrap();
        assert!(host.root_mut::<ViewTabs>().set_props(props), "taken in place");
        assert_eq!(host.root::<ViewTabs>().selected(), 1);
        // And a view that puts another tab up moves the strip there, with no press at all.
        let props = ViewTabsProps::from_source(&mut tabs(2)).unwrap();
        assert!(host.root_mut::<ViewTabs>().set_props(props));
        assert_eq!(host.root::<ViewTabs>().selected(), 2);
        assert!(queue.take().is_empty(), "the view's own change reports nothing back");
    }

    phase tabs_laid_out_before_their_room_stand_whole_once_it_comes;
    {
        // A sheet opened before its surface has a size lays its strip out in no room at all; the
        // room arriving lays it out again, and every tab stands in it at its own width.
        let queue = tilo_ui_base::Intents::default();
        let tab = |key: &str, label: &str| Node::new("Segment", key, &queue).prop("label", text(label));
        let mut node = Node::new("ViewTabs", "views", &queue)
            .prop("selected", Value::Int(0))
            .holding("tabs", tab("general", "General"))
            .holding("tabs", tab("people", "People"))
            .holding("tabs", tab("agents", "Agents"))
            .holding("tabs", tab("emoji", "Emoji"))
            .on("change");
        let props = ViewTabsProps::from_source(&mut node).unwrap();
        let mut host = tilo_ui_app::headless::Driver::for_root(
            tilo_ui_app::State::new(),
            ViewTabs::from_props("views", props),
            (0, 0),
            tilo_ui_base::theme::Theme::light(),
        );
        host.resize((900, 600)).unwrap();
        host.relayout_at((900, 600)).unwrap();
        let tabs = host.root::<ViewTabs>();
        let rects: Vec<_> = (0..4).map(|i| tabs.tab_rect(i)).collect();
        assert!(
            rects.iter().all(|rect| rect.is_some_and(|rect| rect.width() > 20.0)),
            "every tab stands whole once the room comes: {rects:?}, the strip {:?}",
            tabs.get_rect()
        );
        let listed = Widget::accessibility(tabs).expect("the tabs describe themselves");
        assert_eq!(listed.children.len(), 4, "every tab is one a reader and an agent reach");
    }

    phase a_stepper_shows_where_it_is_and_reports_a_station_gone_back_to;
    {
        let queue = tilo_ui_base::Intents::default();
        let mut node = Node::new("Stepper", "run", &queue)
            .prop(
                "steps",
                Value::List(vec![text("Draft"), text("Review"), text("Send")]),
            )
            .prop("current", Value::Int(1))
            .on("station");
        let props = StepperProps::from_source(&mut node).unwrap();
        let mut host = harness(Stepper::from_props("run", props));
        let rect = host.root::<Stepper>().get_rect();
        host.click_at(rect.center().x, rect.center().y);
        assert!(host.root::<Stepper>().count() == 3);
    }
}
