//! The strip band's trailing count: where the person is among their strips, and the press that
//! makes another. Both stand on one ground at the band's trailing edge, clear of it, and the
//! press is a control a finger reaches; the count keeps its card at the longest count the band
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

/// The card `within` stands on: the one drawn surface holding both what the person reads and
/// what they press. Its rect is `[x, y, width, height]`.
#[track_caller]
fn card_holding(shell: &StagedWindow, within: &[AccessBounds]) -> [f64; 4] {
    let snapshot = shell.harness.inspection();
    snapshot
        .root
        .nodes()
        .into_iter()
        .filter(|node| node.widget == "Card")
        .map(|node| node.rect)
        .find(|rect| {
            within.iter().all(|held| {
                held.x0 >= rect[0] - 0.5
                    && held.y0 >= rect[1] - 0.5
                    && held.x1 <= rect[0] + rect[2] + 0.5
                    && held.y1 <= rect[1] + rect[3] + 0.5
            })
        })
        .unwrap_or_else(|| panic!("a card holds {within:?}"))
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

/// The count and the new-strip press stand on one card at the band's trailing edge, in the dark
/// and the light, the press a target a finger reaches, and the count's words read against the
/// card's own ground.
#[test]
fn the_count_stands_on_its_card_at_the_trailing_edge_in_both_themes() {
    let themes: [fn() -> Theme; 2] = [Theme::dark, Theme::light];
    for theme in themes {
        let sample = theme();
        let group = f64::from(sample.tokens.spacing.rhythm.group);
        let target = f64::from(sample.tokens.metrics.min_pointer_target);
        let shell = staged(sample, (1280, 800));
        let said = shell.said();
        assert!(
            said.iter().any(|words| words == "1 of 3"),
            "the trailing card counts the strips: {said:?}"
        );
        assert!(
            said.iter().any(|words| words == "New strip"),
            "and offers the next one: {said:?}"
        );
        let count = bounds(&shell, "1 of 3");
        let press = bounds(&shell, "New strip");
        let card = card_holding(&shell, &[count, press]);
        // The card stands at the band's trailing edge, clear of the edge by the band's own
        // gutter: no window's words run under it.
        let edge = 1280.0 - group;
        assert!(
            card[0] + card[2] <= edge + 0.5 && card[0] + card[2] >= edge - 0.5,
            "the card's trailing edge stands one gutter from the window's: {card:?}"
        );
        // One ground under both: the count's words and the press are on the drawn card, not
        // over the windows behind it.
        assert!(
            card[0] < count.x0 && count.x1 < press.x0 && press.x1 < card[0] + card[2],
            "the count reads first, the press after it, both on the card: {card:?}, {count:?}, \
             {press:?}"
        );
        // A finger's target: the press is no smaller than the toolkit's least target either way.
        assert!(
            press.x1 - press.x0 >= target - 0.5 && press.y1 - press.y0 >= target - 0.5,
            "the new-strip press reaches {target} either way: {press:?}"
        );
        // The count reads on its card in either theme: its ink clears body-text contrast against
        // the card's own fill, sampled clear of both the words and the press.
        let ratio = best_contrast(
            &shell,
            count,
            (card[0] + 4.0, f64::midpoint(card[1], card[1] + card[3])),
        );
        assert!(
            ratio >= 4.5,
            "the count's words read on the card: {ratio:.2}:1, {card:?}, {count:?}"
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

/// The count holds at ten thousand strips, in German, on a phone: the card hugs its words, so its
/// width at the longest count is its width now plus the words' own difference, and that stays
/// inside what the band's trailing edge keeps clear on the narrowest window.
#[test]
fn the_count_holds_at_ten_thousand_strips_in_german() {
    let sample = Theme::dark();
    let group = f64::from(sample.tokens.spacing.rhythm.group);
    let caption = sample.text(TextRole::Caption);
    let shell = staged(sample, (320, 568));
    let count = bounds(&shell, "1 of 3");
    let press = bounds(&shell, "New strip");
    let card = card_holding(&shell, &[count, press]);
    // The card stands whole on a phone, and the press with it.
    assert!(
        card[0] >= 0.0 && card[0] + card[2] <= 320.0 - group + 0.5,
        "the card stands inside the phone's band: {card:?}"
    );
    let mut renderer = TextRenderer::new();
    let mut measure = |text: &str| {
        let (width, _) = renderer.measure_style(text, None, &caption);
        f64::from(width)
    };
    let growth = measure("9999 von 10000") - measure("1 of 3");
    let grown = card[2] + growth;
    assert!(
        grown <= 320.0 - 2.0 * group + 0.5,
        "ten thousand strips, in German, still stand on the card inside the phone's band: \
         {grown:.1} in {}",
        320.0 - 2.0 * group
    );
    // The card hangs from its trailing edge, so the words it gains reach toward the band and
    // never past its leading edge.
    assert!(
        card[0] - growth >= 0.0,
        "the grown card stays on the band: {card:?}, {growth:.1} more"
    );
}
