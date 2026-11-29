//! The Calendar's places: choosing one turns the window to it, and a shut menu stands nowhere.

use super::*;

#[test]
fn choosing_week_turns_the_window_to_it() {
    let mut session = Session::new("so.tilo.calendar", "ada");
    let (x, y) = shown_at(&mut session, "Week");
    session.window.click_at(x, y);
    session.settle();
    let drawn: Vec<String> = accessible(&mut session)
        .into_iter()
        .filter(|node| {
            node.bounds
                .is_some_and(|bounds| bounds.x1 > bounds.x0 && bounds.y1 > bounds.y0)
        })
        .filter_map(|node| node.name)
        .collect();
    assert!(
        drawn.iter().any(|line| line == "Previous week"),
        "{drawn:?}"
    );
    assert!(
        !drawn.iter().any(|line| line == "Previous month"),
        "{drawn:?}"
    );
}

#[test]
fn the_camera_scanner_lays_out_when_the_window_turns_to_it() {
    let mut session = Session::open("so.tilo.camera", "ada", Window::live);
    session.settle();
    let (x, y) = shown_at(&mut session, "Camera settings");
    session.window.click_at(x, y);
    session.settle();
    let (x, y) = shown_at(&mut session, "Back to the camera");
    session.window.click_at(x, y);
    session.settle();
    let (x, y) = shown_at(&mut session, "Scan");
    session.window.click_at(x, y);
    session.settle();
    // The scanner's own control is laid out: a frame that did not settle draws the viewfinder
    // it left, where no such control stands.
    let (x, y) = shown_at(&mut session, "Scan an image");
    assert!(x > 0.0 && y > 0.0);
}

#[test]
fn pressing_documents_turns_to_the_documents_page() {
    let mut session = Session::open("so.tilo.camera", "ada", Window::live);
    session.settle();
    let mut found = Vec::new();
    named(session.window.root(), "Documents", &mut found);
    let at = *found.last().expect("the Documents chip");
    session.window.click_at(at.center().x, at.center().y);
    session.settle();
    let words = ui::a11y::texts(session.window.root());
    assert!(
        words.iter().any(|text| text.contains("No scanner found")),
        "the documents page says it has no scanner: {words:?}"
    );
}
