//! What the toolkit's taffy fork adds (vendor/taffy/TILO-PATCH.md), held through the layout engine
//! as the toolkit drives it: a column whose rows stand on the device pixels they are drawn at, and
//! a node probed at several widths in turn answered from its cache.

use std::cell::Cell;

use taffy::style_helpers::{fr, length, minmax};
use taffy::{AvailableSpace, Display, NodeId, Size, Style, TaffyTree};

/// A column of three rows each 10.4 px tall, its rows standing on the pixel grid or not, laid out
/// at a scale of `scale` device pixels per logical pixel.
fn column(pitched: bool, scale: f32, margins: [f32; 3]) -> (TaffyTree<()>, NodeId, Vec<NodeId>) {
    let mut taffy = TaffyTree::new();
    taffy.set_rounding_scale(scale);
    let rows: Vec<NodeId> = margins
        .iter()
        .map(|top| {
            taffy
                .new_leaf(Style {
                    size: Size {
                        width: taffy::Dimension::auto(),
                        height: length(10.4_f32),
                    },
                    margin: taffy::Rect {
                        top: taffy::LengthPercentageAuto::length(*top),
                        ..taffy::Rect::zero()
                    },
                    ..Style::default()
                })
                .expect("a row")
        })
        .collect();
    let list = taffy
        .new_with_children(
            Style {
                display: Display::Block,
                pitch_on_grid: pitched,
                ..Style::default()
            },
            &rows,
        )
        .expect("the column");
    (taffy, list, rows)
}

fn solve(taffy: &mut TaffyTree<()>, root: NodeId) {
    taffy
        .compute_layout(
            root,
            Size {
                width: AvailableSpace::Definite(200.0),
                height: AvailableSpace::MaxContent,
            },
        )
        .expect("the column lays out");
}

#[test]
fn a_pitched_column_is_as_tall_as_its_rows_are_drawn() {
    for scale in [1.0_f32, 2.0] {
        let (mut taffy, list, rows) = column(true, scale, [0.0; 3]);
        solve(&mut taffy, list);
        // Each row is drawn 10.4 px rounded to the grid: 10 at 1x, 10.5 at 2x.
        let pitch = (10.4 * scale).round() / scale;
        let height = taffy.unrounded_layout(list).size.height;
        assert!(
            (height - 3.0 * pitch).abs() < 1e-4,
            "at {scale}x the column is three drawn rows tall: {height}"
        );
        for (at, row) in rows.iter().enumerate() {
            let top = taffy.unrounded_layout(*row).location.y;
            assert!(
                (top - at as f32 * pitch).abs() < 1e-4,
                "at {scale}x row {at} stands one pitch below the last: {top}"
            );
        }
    }
    // A plain block stands its rows at their unrounded heights, as CSS does.
    let (mut taffy, list, _) = column(false, 1.0, [0.0; 3]);
    solve(&mut taffy, list);
    let height = taffy.unrounded_layout(list).size.height;
    assert!((height - 31.2).abs() < 1e-4, "a plain block: {height}");
}

#[test]
fn a_pitched_columns_gaps_are_exactly_its_rows_margins() {
    // A gap, an overlap and a gap: a margin collapsing with its neighbour's would lose one.
    let (mut taffy, list, rows) = column(true, 1.0, [4.0, -2.0, 6.0]);
    solve(&mut taffy, list);
    let tops: Vec<f32> = rows
        .iter()
        .map(|row| taffy.unrounded_layout(*row).location.y)
        .collect();
    assert_eq!(
        tops,
        vec![4.0, 12.0, 28.0],
        "each row stands its own margin below the last"
    );
    assert!((taffy.unrounded_layout(list).size.height - 38.0).abs() < 1e-4);
}

/// A row that layers its parts in one grid cell, a flexible row that may shrink to nothing (a
/// message under its hover toolbar): a pitched column lays it at the height its content comes to.
#[test]
fn a_pitched_columns_layered_row_is_as_tall_as_its_content() {
    let mut taffy: TaffyTree<()> = TaffyTree::new();
    let said = taffy
        .new_leaf(Style {
            size: Size {
                width: taffy::Dimension::auto(),
                height: length(30.0_f32),
            },
            ..Style::default()
        })
        .expect("what the row says");
    let layered = taffy
        .new_with_children(
            Style {
                display: Display::Grid,
                grid_template_columns: vec![minmax(length(0.0_f32), fr(1.0_f32))],
                grid_template_rows: vec![minmax(length(0.0_f32), fr(1.0_f32))],
                ..Style::default()
            },
            &[said],
        )
        .expect("the layered row");
    let list = taffy
        .new_with_children(
            Style {
                display: Display::Block,
                pitch_on_grid: true,
                ..Style::default()
            },
            &[layered],
        )
        .expect("the column");
    solve(&mut taffy, list);
    let row = taffy.unrounded_layout(layered).size.height;
    assert!(
        (row - 30.0).abs() < 1e-4,
        "the column lays its layered row at its content's height: {row}"
    );
    let height = taffy.unrounded_layout(list).size.height;
    assert!(
        (height - 30.0).abs() < 1e-4,
        "and ends where it does: {height}"
    );
}

#[test]
fn a_node_probed_at_widths_in_turn_is_measured_once_for_each() {
    let mut taffy: TaffyTree<()> = TaffyTree::new();
    let leaf = taffy.new_leaf(Style::default()).expect("a leaf");
    let root = taffy
        .new_with_children(Style::default(), &[leaf])
        .expect("a root");
    let measured = Cell::new(0);
    for width in [100.0, 200.0, 300.0, 100.0, 200.0, 300.0, 100.0] {
        taffy
            .compute_layout_with_measure(
                root,
                Size {
                    width: AvailableSpace::Definite(width),
                    height: AvailableSpace::MaxContent,
                },
                |known, available, _, _, _| {
                    measured.set(measured.get() + 1);
                    let width = known.width.unwrap_or(match available.width {
                        AvailableSpace::Definite(width) => width,
                        _ => 0.0,
                    });
                    Size {
                        width,
                        height: 1000.0 / width.max(1.0),
                    }
                },
            )
            .expect("the root lays out");
    }
    let first_round = measured.get();
    measured.set(0);
    for width in [200.0, 100.0, 300.0] {
        taffy
            .compute_layout_with_measure(
                root,
                Size {
                    width: AvailableSpace::Definite(width),
                    height: AvailableSpace::MaxContent,
                },
                |_, _, _, _, _| {
                    measured.set(measured.get() + 1);
                    Size::ZERO
                },
            )
            .expect("the root lays out");
    }
    assert!(first_round > 0, "the leaf is measured at all");
    assert_eq!(
        measured.get(),
        0,
        "three widths taken in turn are answered from the cache"
    );
}
