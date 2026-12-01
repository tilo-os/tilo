//! A layout the solver answers from its cache stands every child where that layout puts them:
//! a window that goes back to a width it was laid out at before lays its content out at it.

use taffy::prelude::*;

/// A row of three cells sharing its width, laid out at 900, then 300, then 900 again: the
/// cells stand at the thirds of 900 again, not where the 300 wide solve left them.
#[test]
fn a_width_laid_out_again_stands_the_children_where_it_puts_them() {
    let mut tree: TaffyTree<()> = TaffyTree::new();
    let cell = Style {
        flex_grow: 1.0,
        flex_basis: length(0.0_f32),
        size: Size {
            width: auto(),
            height: length(20.0_f32),
        },
        ..Style::default()
    };
    let cells: Vec<NodeId> = (0..3)
        .map(|_| tree.new_leaf(cell.clone()).unwrap())
        .collect();
    let row = tree
        .new_with_children(
            Style {
                flex_direction: FlexDirection::Row,
                size: Size {
                    width: percent(1.0_f32),
                    height: auto(),
                },
                ..Style::default()
            },
            &cells,
        )
        .unwrap();
    for width in [900.0_f32, 300.0, 900.0] {
        tree.compute_layout(
            row,
            Size {
                width: AvailableSpace::Definite(width),
                height: AvailableSpace::MaxContent,
            },
        )
        .unwrap();
        let lefts: Vec<f32> = cells
            .iter()
            .map(|&cell| tree.layout(cell).unwrap().location.x)
            .collect();
        let widths: Vec<f32> = cells
            .iter()
            .map(|&cell| tree.layout(cell).unwrap().size.width)
            .collect();
        let third = width / 3.0;
        assert_eq!(
            tree.layout(row).unwrap().size.width,
            width,
            "the row takes {width}"
        );
        assert!(
            lefts
                .iter()
                .zip([0.0, third, 2.0 * third])
                .all(|(left, at)| (left - at).abs() < 0.5)
                && widths.iter().all(|cell| (cell - third).abs() < 0.5),
            "at {width} each cell is a third of it: lefts {lefts:?}, widths {widths:?}"
        );
    }
}
