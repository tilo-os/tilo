//! The ground a floating drawer stands on: the floating shadow and material at the panel radius,
//! square on the window edge it stands against.

use vello::Scene;
use vello::kurbo::{Affine, Rect};

use tilo_ui_base::theme::Theme;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SidebarSide {
    /// Anchored to the leading edge: a navigation sidebar.
    Left,
    /// Anchored to the trailing edge: an inspector.
    Right,
}

fn drawer_radii(radius: f64, on_edge: Option<SidebarSide>) -> [f64; 4] {
    match on_edge {
        Some(SidebarSide::Left) => [0.0, radius, radius, 0.0],
        Some(SidebarSide::Right) => [radius, 0.0, 0.0, radius],
        None => [radius; 4],
    }
}

/// The floating drawer surface for a drawer standing on the window's edge: its corners on that
/// side are square and it keeps the panel radius on its free edge, so no notch of the content
/// it covers shows beside it. Returns the theme for what stands on it.
pub fn paint_floating_drawer_on(
    scene: &mut Scene,
    transform: Affine,
    rect: Rect,
    theme: &Theme,
    on_edge: Option<SidebarSide>,
) -> Theme {
    if rect.width() <= 0.0 || rect.height() <= 0.0 {
        return theme.on_ground(tilo_ui_base::chrome::panel_ground(theme));
    }
    let radius = f64::from(theme.tokens.radii.panel);
    tilo_ui_base::surface::shadow(
        scene,
        transform,
        rect,
        radius,
        &theme.tokens.elevation.floating,
    );
    tilo_ui_base::surface::panel_with_radii(
        scene,
        transform,
        rect,
        drawer_radii(radius, on_edge),
        theme,
    );
    theme.on_ground(tilo_ui_base::chrome::panel_ground(theme))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_drawer_on_a_window_edge_keeps_square_corners_there() {
        assert_eq!(
            drawer_radii(12.0, Some(SidebarSide::Left)),
            [0.0, 12.0, 12.0, 0.0],
            "a leading drawer stands square where it meets the window's edge"
        );
        assert_eq!(
            drawer_radii(12.0, Some(SidebarSide::Right)),
            [12.0, 0.0, 0.0, 12.0],
            "a trailing drawer squares its own edge, top and foot"
        );
        assert_eq!(
            drawer_radii(12.0, None),
            [12.0; 4],
            "a drawer in the window's middle keeps the panel radius all round"
        );
    }
}
