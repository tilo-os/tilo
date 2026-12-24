//! Strip navigation in the bar and on a narrower display: where the person is among their strips, and the press that
//! makes another. Narrow bars leave both on a shelf below the windows. The
//! press is a control a finger reaches; the count fits the shelf at the longest count the band
//! can show, also in German.
//!
//! The scenario stages the three strips as the session publishes them, so what the count reads is
//! the layout's own count and the press is the session's own action.

#![cfg(target_os = "linux")]
#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::panic,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::arithmetic_side_effects,
    clippy::while_float,
    reason = "test assertions, and a test frame's pixels are small counts walked one at a time"
)]

use tilo_ui_base::Theme;
use tilo_ui_base::a11y::{AccessBounds, contrast_ratio};
use tilo_ui_base::text_render::TextRenderer;
use tilo_ui_base::tokens::TextRole;
use tilo_ui_base::vello::peniko::Color;

use crate::shell_staged::StagedWindow;

/// The shell's scenario whose three strips the count numbers.
const SCENARIO: &str = "three strips of places";

/// The shell staged as its scenario, at rest, with no view failed to draw.
fn staged(theme: Theme, viewport: (u32, u32)) -> StagedWindow {
    let mut theme = theme;
    theme.reduce_motion = true;
    let shell = StagedWindow::staged(SCENARIO, viewport, theme);
    let failed = shell
        .instance
        .host()
        .expect("the window runs a host")
        .runtime()
        .take_view_failures();
    assert!(failed.is_empty(), "a view failed: {failed:?}");
    shell
}

/// Where the control named `name` stands. A text a person reads carries its words and no bounds of
/// its own, so the drawn node that carries them says where it stands.
#[track_caller]
fn bounds(shell: &StagedWindow, name: &str) -> AccessBounds {
    if let Some(target) = shell
        .accessible()
        .into_iter()
        .find(|node| node.name.as_deref() == Some(name))
        .and_then(|node| node.bounds)
    {
        return target;
    }
    let snapshot = shell.harness.inspection();
    let rect = snapshot
        .root
        .nodes()
        .into_iter()
        .find(|node| {
            node.semantics
                .as_ref()
                .and_then(|held| held.name.as_deref())
                == Some(name)
        })
        .map_or_else(
            || {
                let names: Vec<String> = shell
                    .accessible()
                    .into_iter()
                    .filter_map(|node| node.name)
                    .collect();
                panic!("the window offers `{name}`: {names:?}")
            },
            |node| node.rect,
        );
    AccessBounds {
        x0: rect[0],
        y0: rect[1],
        x1: rect[0] + rect[2],
        y1: rect[1] + rect[3],
    }
}

/// The shelf `within` stands on: the one drawn surface holding both what the person reads and
/// what they press. Its rect is `[x, y, width, height]`.
#[track_caller]
fn shelf_holding(shell: &StagedWindow, within: &[AccessBounds]) -> [f64; 4] {
    let snapshot = shell.harness.inspection();
    snapshot
        .root
        .nodes()
        .into_iter()
        .filter(|node| node.widget == "Chrome")
        .map(|node| node.rect)
        .find(|rect| {
            within.iter().all(|held| {
                held.x0 >= rect[0] - 0.5
                    && held.y0 >= rect[1] - 0.5
                    && held.x1 <= rect[0] + rect[2] + 0.5
                    && held.y1 <= rect[1] + rect[3] + 0.5
            })
        })
        .unwrap_or_else(|| panic!("a shelf holds {within:?}"))
}

/// The highest contrast any ink inside `held` keeps against `ground`, read from the drawn frame.
fn best_contrast(shell: &StagedWindow, held: AccessBounds, ground: (f64, f64)) -> f64 {
    let (logical_width, _) = shell.harness.viewport();
    let (width, height) = shell.harness.device_size();
    let pixels = shell.harness.render_rgba();
    let scale = f64::from(width) / f64::from(logical_width.max(1));
    let at = |x: f64, y: f64| {
        let x = (x * scale).max(0.0) as usize;
        let y = (y * scale).max(0.0) as usize;
        let index = ((y.min(height as usize - 1) * width as usize) + x.min(width as usize - 1)) * 4;
        let held = pixels.get(index..index + 3).unwrap_or(&[0, 0, 0]);
        Color::from_rgba8(held[0], held[1], held[2], 255)
    };
    let ground = at(ground.0, ground.1);
    let mut best = 1.0_f64;
    let mut y = held.y0;
    while y < held.y1 {
        let mut x = held.x0;
        while x < held.x1 {
            best = best.max(contrast_ratio(at(x, y), ground));
            x += 1.0;
        }
        y += 1.0;
    }
    best
}

/// A tall screen can stack all three rows. Shorter screens give the
/// current row all the space above the same controls.
#[test]
fn narrow_navigation_stays_below_the_apps_in_both_themes() {
    for theme in [Theme::light, Theme::dark] {
        for (width, height, expected) in
            [(320, 568, 1), (390, 844, 1), (768, 1024, 1), (768, 1600, 3)]
        {
            let sample = theme();
            let target = f64::from(sample.tokens.metrics.min_pointer_target);
            let mut shell = staged(sample, (width, height));
            let count = bounds(&shell, "1 of 3");
            let next = bounds(&shell, "Next strip: List");
            let press = bounds(&shell, "New strip");
            let surface = shelf_holding(&shell, &[count, next, press]);
            if width == 390 {
                let title = bounds(&shell, "Morning");
                assert!(surface[1] <= title.y0 && title.y1 <= count.y0 + 0.5);
                assert!(title.x0 <= count.x0 && count.x1 <= title.x1);
                assert!(title.x1 <= next.x0);
            }
            assert!(surface[0] >= 0. && surface[0] + surface[2] <= f64::from(width));
            assert!(
                surface[1] > f64::from(height) * 0.7
                    && surface[1] + surface[3] <= f64::from(height)
            );
            assert!(
                count.x1 <= next.x0 && next.x1 <= press.x0,
                "{count:?} {next:?} {press:?}"
            );
            for item in [next, press] {
                assert!(
                    item.x1 - item.x0 >= target - 0.5 && item.y1 - item.y0 >= target - 0.5,
                    "{item:?} needs {target}"
                );
            }
            let ratio = best_contrast(&shell, count, (count.x0, surface[1] + 5.0));
            assert!(ratio >= 4.5, "strip count contrast {ratio}");
            let windows = shell
                .said()
                .into_iter()
                .filter(|label| label == "Maximize")
                .count();
            assert_eq!(windows, expected, "{width}×{height}");
            shell.called.take();
            shell.press("Next strip: List");
            assert!(
                shell
                    .called
                    .calls()
                    .iter()
                    .any(|(name, _)| name == "show-strip" || name.ends_with(".show-strip"))
            );
        }
    }
}

/// Strip navigation shares the menu's bar, leaving app content unobstructed.
#[test]
fn a_wide_bar_keeps_navigation_beside_the_strip_and_steps_to_the_next_row() {
    for theme in [Theme::light(), Theme::dark()] {
        let target = f64::from(theme.tokens.metrics.min_pointer_target);
        let mut shell = staged(theme, (1280, 800));
        let menu = bounds(&shell, "Morning");
        let count = bounds(&shell, "1 of 3");
        let next = bounds(&shell, "Next strip: List");
        let new = bounds(&shell, "New strip");
        assert!(
            count.x1 <= next.x0 && next.x1 <= new.x0 && new.x1 <= menu.x0,
            "separate controls: {count:?} {next:?} {new:?} {menu:?}"
        );
        let mid = f64::midpoint(menu.y0, menu.y1);
        for item in [count, next, new] {
            assert!(
                item.y0 <= mid && mid <= item.y1,
                "{item:?} off the menu row {menu:?}"
            );
        }
        for item in [next, new] {
            assert!(
                item.x1 - item.x0 >= target - 0.5 && item.y1 - item.y0 >= target - 0.5,
                "{item:?} needs {target}"
            );
        }
        assert_eq!(shell.said().iter().filter(|s| *s == "1 of 3").count(), 1);
        shell.called.take();
        shell.press("Next strip: List");
        let calls = shell.called.calls();
        assert!(
            calls.iter().any(|(name, args)| (name == "show-strip"
                || name.ends_with(".show-strip"))
                && args.iter().any(|(key, value)| key == "strip"
                    && matches!(value, tilolang_runtime::Value::Text(key) if key == "r-second"))),
            "{calls:?}"
        );
    }
}

/// The press makes a strip: it runs the session's own new-strip action, so what the band does is
/// the session's action and not a change of the view's.
#[test]
fn the_new_strip_press_makes_a_strip() {
    let mut shell = staged(Theme::dark(), (1280, 800));
    shell.called.take();
    shell.press("New strip");
    let calls = shell.called.calls();
    assert!(
        calls
            .iter()
            .any(|(name, _)| name == "new-strip" || name.ends_with(".new-strip")),
        "the press asks the session for a strip: {calls:?}"
    );
    assert!(
        shell.said().iter().any(|words| words == "1 of 3"),
        "the count stays where it was while the session makes the strip: {:?}",
        shell.said()
    );
}

/// At large counts the navigation can take a shelf of its own. Check
/// the width that the longer German count and all three controls need.
#[test]
fn the_count_holds_at_ten_thousand_strips_in_german() {
    let sample = Theme::dark();
    let caption = sample.text(TextRole::Caption);
    let shell = staged(sample, (320, 568));
    let count = bounds(&shell, "1 of 3");
    let start = bounds(&shell, "Previous strip");
    let end = bounds(&shell, "New strip");
    let mut renderer = TextRenderer::new();
    let german = f64::from(renderer.measure_style("9999 von 10000", None, &caption).0);
    let width = end.x1 - start.x0 + german - (count.x1 - count.x0);
    assert!(
        width <= 320.0 - 16.0,
        "controls and German count need {width}"
    );
}

/// A split pair has one control row. The second window is in front, so
/// using the shared history control must address the second place.
#[test]
fn hosted_windows_share_the_focused_windows_controls() {
    let mut shell = StagedWindow::staged(
        "two hosted windows",
        (1280, 800),
        Theme::light().with_reduce_motion(true),
    );
    let tree = shell.instance.root_tree().expect("split workspace");
    assert_eq!(tree.of_kind("ui.WindowWell").len(), 2);
    let back = "Back in this window";
    let buttons = shell
        .accessible()
        .into_iter()
        .filter(|node| node.name.as_deref() == Some(back) && node.bounds.is_some())
        .count();
    assert_eq!(buttons, 1);
    let clock = bounds(&shell, "4:28 PM");
    let button = bounds(&shell, back);
    assert!(button.y0 < clock.y1 && button.y1 > clock.y0);
    shell.called.take();
    shell.press(back);
    let calls = shell.called.calls();
    assert!(
        calls.iter().any(|(name, args)| name.ends_with("history")
            && args.iter().any(|(key, value)| key == "tab"
                && matches!(value, tilolang_runtime::Value::Text(tab) if tab == "f-1"))),
        "{calls:?}"
    );
}
