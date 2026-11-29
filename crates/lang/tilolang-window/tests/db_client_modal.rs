//! The Database Client's new-connection sheet: a modal the app declares with a body part, drawn
//! as a person's window draws it — the body's fields inside a sheet tall enough to hold them.

#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::panic,
    reason = "test assertions"
)]

mod support;

use support::{open_app, packages_of, said, settle};
use tilo_ui_base::Theme;
use tilo_ui_base::a11y::Role;

/// A window people use: a laptop's own size at scale one.
const LAPTOP: (u32, u32) = (1280, 800);

fn inside(outer: [f64; 4], inner: [f64; 4]) -> bool {
    inner[0] >= outer[0] - 0.5
        && inner[1] >= outer[1] - 0.5
        && inner[0] + inner[2] <= outer[0] + outer[2] + 0.5
        && inner[1] + inner[3] <= outer[1] + outer[3] + 0.5
}

/// The sheet's card as the window drew it, and the fields its body holds inside it.
fn sheet_and_fields(window: &tilolang_window::Window) -> Option<([f64; 4], Vec<[f64; 4]>)> {
    let inspection = window.harness.inspection();
    let sheet = inspection
        .root
        .nodes()
        .into_iter()
        .filter(|node| node.widget == "ModalDialog" && node.rect[3] > 0.0)
        .map(|node| node.rect)
        .next_back()?;
    let fields = inspection
        .root
        .nodes()
        .into_iter()
        .filter(|node| {
            node.semantics.as_ref().is_some_and(|access| {
                matches!(
                    access.role,
                    Role::TextInput | Role::MultilineTextInput | Role::ComboBox
                ) && node.rect[2] > 0.0
                    && node.rect[3] > 0.0
            })
        })
        .map(|node| node.rect)
        .collect();
    Some((sheet, fields))
}

/// The empty state's "New connection" opens the sheet the app declares.
fn open_sheet(window: &mut tilolang_window::Window) {
    window
        .harness
        .perform_named("New connection", &tilo_ui_base::a11y::Action::Activate)
        .expect("the empty state's action opens the sheet");
    settle(window);
}

/// The sheet draws the fields its body part holds, and it is tall enough to hold them: each
/// field stands inside the sheet, in both themes.
#[test]
fn the_new_connection_sheet_shows_the_body_it_declares() {
    let packages = packages_of("db-client");
    for (name, theme) in [("light", Theme::light()), ("dark", Theme::dark())] {
        let mut window = open_app("so.tilo.db-client", &packages, LAPTOP, theme);
        open_sheet(&mut window);
        assert!(
            said(&window)
                .iter()
                .any(|text| text.contains("New connection")),
            "the {name} sheet is up: {:?}",
            said(&window)
        );
        let (sheet, fields) =
            sheet_and_fields(&window).unwrap_or_else(|| panic!("the {name} sheet is drawn"));
        assert!(
            !fields.is_empty(),
            "the {name} sheet draws the fields its body holds: {:?}",
            said(&window)
        );
        for field in &fields {
            assert!(
                inside(sheet, *field),
                "the {name} field {field:?} stands inside the sheet {sheet:?}"
            );
        }
    }
}

/// What is typed in the sheet's fields stays in them, and the answer puts the sheet away.
#[test]
fn the_new_connection_sheet_takes_what_is_typed_in_it() {
    let packages = packages_of("db-client");
    let mut window = open_app("so.tilo.db-client", &packages, LAPTOP, Theme::light());
    open_sheet(&mut window);
    let (_, fields) = sheet_and_fields(&window).expect("the sheet is drawn");
    let name = *fields.first().expect("the sheet draws its name field");
    window
        .harness
        .click_at(name[0] + name[2] / 2.0, name[1] + name[3] / 2.0);
    settle(&mut window);
    window.harness.type_text("Local");
    settle(&mut window);
    let typed = window
        .harness
        .inspection()
        .root
        .nodes()
        .into_iter()
        .any(|node| {
            node.semantics
                .as_ref()
                .is_some_and(|access| access.value.as_deref() == Some("Local"))
        });
    assert!(
        typed,
        "the name field holds what was typed: {:?}",
        said(&window)
    );
    window
        .harness
        .perform_named("Add connection", &tilo_ui_base::a11y::Action::Activate)
        .expect("the sheet's answer is drawn");
    settle(&mut window);
    assert!(
        sheet_and_fields(&window).is_none(),
        "the answer puts the sheet away: {:?}",
        said(&window)
    );
}
