//! A press on a control that stands in a scroll body reaches the control: a panel's body scroll
//! carries the rows a disclosure opens, and the row's own header still answers the pointer.

#![cfg(test)]

use std::cell::Cell;
use std::rc::Rc;

use tilo_ui_app::State;
use tilo_ui_app::headless::Driver;
use tilo_ui_app::widget::arrange::{Part, Stack};
use tilo_ui_app::widget::{Column, Container, DisclosureRow, FloatingPanel, Scrollable, Text};

/// A disclosure row inside the scroll a filling panel gives its body, in a definite room.
fn panel_with_a_row(toggled: Rc<Cell<Option<bool>>>) -> Driver {
    let row = DisclosureRow::new("Fieldwork", Box::new(Text::new("Three threads filed")))
        .on_open_toggle(move |open| toggled.set(Some(open)));
    let mut content = Stack::stack().fill_width();
    content = content.push_part(Part::new(Box::new(row)));
    content = content.push_part(Part::new(Box::new(
        Container::new().with_no_padding().with_size(320.0, 900.0),
    )));
    let scroll = Scrollable::new_vertical()
        .fill_parent_height()
        .with_child(Box::new(content));
    let panel = FloatingPanel::new(Box::new(scroll)).fill_height();
    let place = Container::new()
        .with_no_padding()
        .with_height(360.0)
        .with_child(Box::new(panel));
    let root = Column::new().with_no_padding().push(Box::new(place));
    let mut driver = Driver::new(State::new(), Box::new(root), (400, 620));
    driver.relayout();
    driver
}

/// The row's header point: its top band, where its title line is.
fn header_point(driver: &Driver) -> (f64, f64) {
    let drawn = driver.inspection();
    let row = drawn
        .root
        .nodes()
        .into_iter()
        .find(|node| node.path.ends_with("DisclosureRow[0]"))
        .expect("the disclosure row");
    (row.rect[0] + 40.0, row.rect[1] + 24.0)
}

#[test]
fn a_press_on_a_disclosure_row_in_a_panel_body_scroll_toggles_it() {
    let toggled: Rc<Cell<Option<bool>>> = Rc::new(Cell::new(None));
    let mut driver = panel_with_a_row(Rc::clone(&toggled));
    let (x, y) = header_point(&driver);
    driver.send(&tilo_ui_base::synthetic_input::cursor_moved(x, y));
    driver.relayout();
    driver.click_at(x, y);
    driver.relayout();
    assert_eq!(
        toggled.get(),
        Some(true),
        "the press reaches the row's header and opens it"
    );
}

#[test]
fn a_press_on_a_button_in_a_panel_body_scroll_presses_it() {
    use tilo_ui_app::widget::Button;
    let pressed = Rc::new(Cell::new(false));
    let told = Rc::clone(&pressed);
    let button = Button::new("b", "Open the run").on_click(move || told.set(true));
    let mut content = Stack::stack().fill_width();
    content = content.push_part(Part::new(Box::new(button)));
    content = content.push_part(Part::new(Box::new(
        Container::new().with_no_padding().with_size(320.0, 900.0),
    )));
    let scroll = Scrollable::new_vertical()
        .fill_parent_height()
        .with_child(Box::new(content));
    let panel = FloatingPanel::new(Box::new(scroll)).fill_height();
    let place = Container::new()
        .with_no_padding()
        .with_height(360.0)
        .with_child(Box::new(panel));
    let root = Column::new().with_no_padding().push(Box::new(place));
    let mut driver = Driver::new(State::new(), Box::new(root), (400, 620));
    driver.relayout();
    let drawn = driver.inspection();
    let button = drawn
        .root
        .nodes()
        .into_iter()
        .find(|node| node.path.ends_with("Button[0]"))
        .expect("the button");
    let (x, y) = (
        f64::midpoint(button.rect[0], button.rect[0] + button.rect[2]),
        f64::midpoint(button.rect[1], button.rect[1] + button.rect[3]),
    );
    driver.send(&tilo_ui_base::synthetic_input::cursor_moved(x, y));
    driver.relayout();
    driver.click_at(x, y);
    driver.relayout();
    assert!(pressed.get(), "the press reaches the button");
}

/// A panel standing in a band's own scroll, as the shell's surfaces do: the row inside the
/// panel's body scroll still answers a press.
#[test]
fn a_press_on_a_row_in_a_panel_inside_a_band_scroll_toggles_it() {
    let toggled: Rc<Cell<Option<bool>>> = Rc::new(Cell::new(None));
    let told = Rc::clone(&toggled);
    let row = DisclosureRow::new("Fieldwork", Box::new(Text::new("Three threads filed")))
        .on_open_toggle(move |open| told.set(Some(open)));
    let mut content = Stack::stack().fill_width();
    content = content.push_part(Part::new(Box::new(row)));
    content = content.push_part(Part::new(Box::new(
        Container::new().with_no_padding().with_size(320.0, 900.0),
    )));
    let scroll = Scrollable::new_vertical()
        .fill_parent_height()
        .with_child(Box::new(content));
    let panel = FloatingPanel::new(Box::new(scroll)).fill_height();
    // The band: a scroll the shell lays a surface in, holding the panel and a tall page behind.
    let mut band_content = Stack::stack().fill_width();
    band_content = band_content.push_part(Part::new(Box::new(
        Container::new()
            .with_no_padding()
            .with_height(360.0)
            .with_child(Box::new(panel)),
    )));
    band_content = band_content.push_part(Part::new(Box::new(
        Container::new().with_no_padding().with_size(400.0, 1200.0),
    )));
    let band = Scrollable::new_vertical()
        .fill_parent_height()
        .with_child(Box::new(band_content));
    let root = Column::new().with_no_padding().push(Box::new(
        Container::new()
            .with_no_padding()
            .with_height(620.0)
            .with_child(Box::new(band)),
    ));
    let mut driver = Driver::new(State::new(), Box::new(root), (400, 620));
    driver.relayout();

    let drawn = driver.inspection();
    let row = drawn
        .root
        .nodes()
        .into_iter()
        .find(|node| node.path.ends_with("DisclosureRow[0]"))
        .expect("the disclosure row");
    let (x, y) = (row.rect[0] + 40.0, row.rect[1] + 24.0);
    driver.send(&tilo_ui_base::synthetic_input::cursor_moved(x, y));
    driver.relayout();
    driver.click_at(x, y);
    driver.relayout();
    assert_eq!(
        toggled.get(),
        Some(true),
        "the press reaches the row through both scrolls"
    );
}

/// The panel as a view declares it: a component whose dismissal and whose row's toggle are view
/// events, taking the height its surface measured for it.
fn declared_panel() -> (
    Driver,
    tilo_ui_base::Intents<tilo_ui_base::component::Fired>,
) {
    use tilo_ui_app::widget::{DeclaredPanel, DisclosureRowProps, FloatingPanelProps};
    use tilo_ui_base::component::{Described, Event, Fired, Intent};

    let queue: tilo_ui_base::Intents<Fired> = tilo_ui_base::Intents::default();
    let row = DisclosureRow::from_props(
        "Fieldwork",
        DisclosureRowProps {
            title: "Fieldwork".to_owned(),
            body: vec![Box::new(Text::new("Three threads filed"))],
            toggle: Event::View(Intent::new(&queue, "centre", "toggle")),
            ..DisclosureRowProps::default()
        },
    );
    let panel = DeclaredPanel::new(FloatingPanelProps {
        body: vec![Box::new(row)],
        width: Some(360.0),
        fill_height: true,
        dismiss: Event::View(Intent::new(&queue, "centre", "dismiss")),
        ..FloatingPanelProps::default()
    });
    let place = Container::new()
        .with_no_padding()
        .with_height(360.0)
        .with_child(Box::new(panel));
    let root = Column::new().with_no_padding().push(Box::new(place));
    let mut driver = Driver::new(State::new(), Box::new(root), (400, 620));
    driver.relayout();
    (driver, queue)
}

#[test]
fn a_press_on_a_row_a_view_declares_in_a_panel_reports_its_toggle() {
    let (mut driver, queue) = declared_panel();
    let drawn = driver.inspection();
    let row = drawn
        .root
        .nodes()
        .into_iter()
        .find(|node| node.path.ends_with("DisclosureRow[0]"))
        .expect("the disclosure row");
    let (x, y) = (row.rect[0] + 40.0, row.rect[1] + 24.0);
    driver.click_at(x, y);
    driver.relayout();
    let fired = queue.take();
    assert!(
        fired
            .iter()
            .any(|fired| fired.key == "centre" && fired.event == "toggle"),
        "the press reaches the row a view declared and reports its toggle: {fired:?}"
    );
}
