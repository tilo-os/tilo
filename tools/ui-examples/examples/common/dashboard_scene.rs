//! The dashboard's widget tree: eight panels of labelled rows under a header of animated
//! controls, tall enough to scroll. Shared by the live `dashboard` example, the profiling
//! HUD's screenshot and the headless perf scenario; each example `#[path]`-includes it.

use std::fmt::Write as _;

use tilo_ui::widget::toggle_group::Segment;
use tilo_ui::{widget::Avatar, widget::Scrollable, widget::ToggleGroup};
use tilo_ui_base::i18n::I18nManager;
use tilo_ui_base::{widget::AvatarSize, widget::ScrollAxis, widget::Widget};
use tilo_ui_controls::{
    widget::Badge, widget::Button, widget::Column, widget::ProgressBar, widget::Row,
    widget::Spinner, widget::Text,
};

fn leak_label(s: &str) -> &'static str {
    Box::leak(s.to_string().into_boxed_str())
}

/// Rows-per-panel. Bumped up so the dashboard's total height
/// comfortably overflows the window — that's what makes the
/// outer `Scrollable` actually have content to scroll over.
const ROWS_PER_PANEL: usize = 40;

fn panel(title_key: &'static str, idx: usize) -> Box<dyn Widget> {
    // Each panel is its own intrinsic-height column so its
    // children stack at their natural sum-of-heights instead of
    // collapsing to the parent's percent-allocated zero inside a
    // Block layout. Without this the panel columns flatten to
    // ~0 px and the dashboard fits the window in one frame —
    // which would defeat the whole point of having a Scrollable.
    let mut col = Column::new().with_intrinsic_height().push(Box::new(
        Text::new(title_key).with_role(tilo_ui_base::TextRole::Heading),
    ));
    for i in 0..ROWS_PER_PANEL {
        let row_idx = idx.saturating_mul(ROWS_PER_PANEL).saturating_add(i);
        let label_key = leak_label(&format!("dash_lbl_{row_idx}"));
        match i % 3 {
            0 => {
                col = col.push(Box::new(
                    Row::new()
                        .push(Box::new(Text::new(label_key)))
                        .push(Box::new(Button::new(
                            leak_label(&format!("dash_btn_{row_idx}")),
                            leak_label(&format!("dash_btnlbl_{row_idx}")),
                        ))),
                ));
            }
            1 => {
                col = col.push(Box::new(
                    Row::new()
                        .push(Box::new(Text::new(label_key)))
                        .push(Box::new(Badge::count(
                            u32::try_from(i).unwrap_or(u32::MAX).saturating_mul(3),
                        ))),
                ));
            }
            _ => {
                col = col.push(Box::new(
                    Row::new()
                        .push(Box::new(Text::new(label_key)))
                        .push(Box::new(
                            Avatar::person(format!("Teammate {i}"), format!("teammate-{i}"))
                                .size(AvatarSize::Small),
                        )),
                ));
            }
        }
    }
    Box::new(col)
}

/// The dashboard's whole tree in a vertical scroll, with the labels it shows added to the
/// `en-US` locale (which the caller has initialised).
pub fn build() -> Box<dyn Widget> {
    let mut ftl = String::new();
    ftl.push_str("dash_title = Tilo Desktop Dashboard\n");
    for i in 0..8 {
        let _ = writeln!(ftl, "dash_p{i} = Panel {i}");
    }
    for row_idx in 0..(8 * ROWS_PER_PANEL) {
        let _ = writeln!(ftl, "dash_lbl_{row_idx} = Metric {row_idx}");
        let _ = writeln!(ftl, "dash_btn_{row_idx} = btn_{row_idx}");
        let _ = writeln!(ftl, "dash_btnlbl_{row_idx} = Open");
    }
    I18nManager::add_resource("en-US", ftl);

    let header = Row::new()
        .push(Box::new(
            Text::new("dash_title").with_role(tilo_ui_base::TextRole::LargeTitle),
        ))
        .push(Box::new(ToggleGroup::new(
            vec![
                Segment::new("Day"),
                Segment::new("Week"),
                Segment::new("Month"),
            ],
            1,
        )))
        .push(Box::new(ProgressBar::new(0.4)))
        .push(Box::new(ProgressBar::indeterminate()))
        .push(Box::new(ProgressBar::indeterminate()))
        .push(Box::new(Spinner::with_size(24.0)))
        .push(Box::new(Spinner::with_size(24.0)))
        .push(Box::new(Spinner::with_size(24.0)))
        .push(Box::new(Spinner::with_size(24.0)))
        .push(Box::new(Spinner::with_size(24.0)))
        .push(Box::new(Spinner::with_size(24.0)))
        .push(Box::new(Spinner::with_size(24.0)))
        .push(Box::new(Spinner::with_size(24.0)));

    let titles = [
        "dash_p0", "dash_p1", "dash_p2", "dash_p3", "dash_p4", "dash_p5", "dash_p6", "dash_p7",
    ];
    let mut panels = Row::new();
    for (i, t) in titles.iter().enumerate() {
        panels = panels.push(panel(t, i));
    }

    let footer = Row::new()
        .push(Box::new(Text::new("dash_title")))
        .push(Box::new(
            Avatar::person("Dana Brooks", "dana.brooks").size(AvatarSize::Regular),
        ))
        .push(Box::new(
            Avatar::person("Quinn Daley", "quinn.daley").size(AvatarSize::Regular),
        ))
        .push(Box::new(
            Avatar::person("Ada Lovelace", "ada.lovelace").size(AvatarSize::Regular),
        ))
        .push(Box::new(
            Avatar::person("Priya Bose", "priya.bose").size(AvatarSize::Regular),
        ))
        .push(Box::new(Badge::count(42)))
        .push(Box::new(Badge::count(7)))
        .push(Box::new(Badge::count(120)));

    // Vertical-only scrolling. The outer Column uses
    // `with_intrinsic_height` so taffy gives it the sum of its
    // children's heights instead of clamping to viewport; the
    // panels themselves stack to ~40 rows × 8 panels ≈ 1300 px
    // each, comfortably over a 1080 p screen.
    Box::new(
        Scrollable::new(ScrollAxis::Vertical).with_child(Box::new(
            Column::new()
                .with_intrinsic_height()
                .push(Box::new(header))
                .push(Box::new(panels))
                .push(Box::new(footer)),
        )),
    )
}
