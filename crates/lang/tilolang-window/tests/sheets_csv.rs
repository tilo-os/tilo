//! Opening a CSV from Files shows its cells in the workbook. Choosing another tab still
//! works, including when the workbook already held sheets with edits.

#![allow(clippy::expect_used, clippy::panic, reason = "test assertions")]

mod support;

use support::{accessible, packages_of, settle};
use tilo_ui_base::{Theme, a11y::Role};
use tilolang_window::{OpenedFile, Opening, Window};

const CSV: OpenedFile<'static> = OpenedFile {
    name: "walk.csv",
    media: "text/csv",
    bytes: b"Fruit,Qty\nApricots,7\n",
};

fn check_grid(window: &Window, sheet: &str, cells: &[(&str, &str)]) {
    let grid = accessible(window)
        .into_iter()
        .find(|node| node.role == Role::Table && node.name.as_deref() == Some(sheet))
        .unwrap_or_else(|| panic!("no grid for {sheet}: {:?}", support::said(window)));
    assert!(
        accessible(window)
            .iter()
            .any(|node| node.role == Role::ToggleButton
                && node.name.as_deref() == Some(sheet)
                && node.state.checked == Some(true)),
        "{sheet} tab selected"
    );
    for &(reference, text) in cells {
        let cell = grid
            .nodes()
            .into_iter()
            .find(|node| node.role == Role::Cell && node.name.as_deref() == Some(reference))
            .expect("the cell is visible");
        assert_eq!(cell.value.as_deref(), Some(text), "{sheet} {reference}");
    }
}

fn select_tab(window: &mut Window, name: &str) {
    let bounds = accessible(window)
        .into_iter()
        .find(|node| node.role == Role::ToggleButton && node.name.as_deref() == Some(name))
        .and_then(|node| node.bounds)
        .unwrap_or_else(|| panic!("no button for {name}"));
    window
        .harness
        .click_at(bounds.x0.midpoint(bounds.x1), bounds.y0.midpoint(bounds.y1));
    settle(window);
}

#[test]
fn opening_a_csv_selects_its_sheet_and_keeps_the_other_sheets() {
    tilo_app_window::i18n::ensure();
    let packages = packages_of("sheets");
    let table = [
        ("A1", "Fruit"),
        ("B1", "Qty"),
        ("A2", "Apricots"),
        ("B2", "7"),
    ];
    for (scenario, theme, prior) in [
        (None, Theme::light(), "Sheet1"),
        (Some("a budget sheet"), Theme::dark(), "Q4 Forecast"),
    ] {
        let mut opening = Opening::new((1280, 800), theme);
        opening.scenario = scenario;
        opening.open = Some(CSV);
        let mut window = Window::open("so.tilo.sheets", &packages, opening).expect("open CSV");
        settle(&mut window);
        check_grid(&window, "walk", &table);
        select_tab(&mut window, prior);
        check_grid(&window, prior, &[]);
        if scenario.is_some() {
            check_grid(&window, prior, &[("A2", "Infrastructure"), ("B2", "4200")]);
            select_tab(&mut window, "Notes");
            check_grid(&window, "Notes", &[]);
        }
        select_tab(&mut window, "walk");
        check_grid(&window, "walk", &table);
    }
}

#[test]
fn opening_a_csv_without_a_table_is_refused() {
    tilo_app_window::i18n::ensure();
    let packages = packages_of("sheets");
    for (bytes, reason) in [
        (b"\xff".as_slice(), "the table is not text"),
        (b"", "This file holds no table to import"),
    ] {
        let mut opening = Opening::new((1280, 800), Theme::light());
        opening.open = Some(OpenedFile { bytes, ..CSV });
        let Err(why) = Window::open("so.tilo.sheets", &packages, opening) else {
            panic!("opened CSV without a table");
        };
        assert!(why.contains(reason), "{why}");
    }
}
