//! The three apps whose header a stray "Open Permissions" link regressed, captured at a phone's
//! and a laptop's widths in both themes: with nothing refused, none of them shows a link.
//!
//! Asked for with `TILO_REFUSAL_SHOTS`: a relative directory is under the build's target
//! directory, where a remote builder hands it back.

use super::{BOOKS, CALCULATOR, Session};

const PASSWORDS: &str = "so.tilo.passwords";

#[test]
fn placed_links_shots() {
    let Some(dir) = std::env::var_os("TILO_REFUSAL_SHOTS") else {
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    let dir = match std::env::var_os("CARGO_TARGET_DIR") {
        Some(target) if dir.is_relative() => std::path::PathBuf::from(target).join(dir),
        _ => dir,
    };
    std::fs::create_dir_all(&dir).unwrap();
    let _settled = ui::motion::testing::settled();
    for (app, name) in [
        (BOOKS, "ebook"),
        (CALCULATOR, "calculator"),
        (PASSWORDS, "passwords"),
    ] {
        for (width, height) in [(320u32, 700u32), (390, 844), (1280, 800)] {
            for shade in ["light", "dark"] {
                let theme = if shade == "light" {
                    ui::Theme::light()
                } else {
                    ui::Theme::dark()
                };
                let mut session = Session::in_window(app, "ada", (width, height));
                session.window.harness().set_theme(theme);
                session.settle();
                session
                    .window
                    .harness()
                    .render_png(&dir.join(format!("{name}-{width}x{height}-{shade}.png")));
            }
        }
    }
}
