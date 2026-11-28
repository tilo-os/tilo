//! The window bar's own API to another application: the "+" every tabbed app wears, what it is
//! called and how it paints.

use vello::Scene;
use vello::kurbo::{Affine, Rect};

use super::NEW_TAB_TARGET;
use tilo_ui_base::icons;
use tilo_ui_base::text_render::TextRenderer;
use tilo_ui_base::theme::Theme;

/// The catalogue key naming the strip's new-tab API: a "+" needs no words in the row, so the name
/// is what assistive technology reads and the tip of its glyph, in the shell's language.
const NEW_TAB_KEY: &str = "window-toolbar-new-tab";

pub fn new_tab_name() -> String {
    tilo_ui_base::i18n::I18nManager::lookup_plain(NEW_TAB_KEY)
}

/// The window's own API to another application, as a bar reads it at `rect`: the "+" every
/// tabbed app wears, in no words a bar would keep width for, named as [`new_tab_name`] says.
pub(crate) fn new_tab_control(rect: Rect) -> tilo_ui::window_toolbar::BarControl {
    tilo_ui::window_toolbar::BarControl::new("new-tab", NEW_TAB_TARGET, rect)
        .named(new_tab_name())
        .icon(Some(icons::Icon::Plus.name().to_owned()))
        .furniture()
}

/// Paint the new-tab API at `rect`: the shared small button, bare at rest so it never competes
/// with a tab, a lift of the ground under the pointer.
pub(crate) fn paint_new_tab(
    scene: &mut Scene,
    transform: Affine,
    tr: &mut TextRenderer,
    theme: &Theme,
    rect: Rect,
    hovered: bool,
) {
    let name = new_tab_name();
    let face = tilo_ui_controls::widget::ButtonFace::icon_only(rect, icons::Icon::Plus, &name)
        .control_size(tilo_ui_controls::widget::ControlSize::Small)
        .hovered(hovered);
    tilo_ui_controls::widget::Button::paint(scene, transform, tr, theme, &face);
}
