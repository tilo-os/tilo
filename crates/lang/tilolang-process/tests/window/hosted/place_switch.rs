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
