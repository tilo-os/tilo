//! The bar's own API to another application, and a tab's chips, in the shell's language: a
//! German window names them in German, as it names every other window control.

use super::tests::lay_out_at_width_with;
use super::*;

/// A German shell names the bar's API, its tab's close chip and what a tab is doing in German,
/// and speaks them so: the bar's own words come from the catalogue like every other window
/// control's.
#[test]
fn a_german_bar_names_its_new_tab_and_its_tabs_controls_in_german() {
    use tilo_ui_base::a11y::Role;
    use tilo_ui_base::i18n::I18nManager;
    const EN: &str = include_str!("../../../../platform/tilo-i18n/locales/en-US.ftl");
    const DE: &str = include_str!("../../../../platform/tilo-i18n/locales/de-DE.ftl");
    I18nManager::install("en-US", "de-DE", &[("en-US", EN), ("de-DE", DE)]).unwrap();
    let _settled = tilo_ui_base::motion::testing::settled();
    let theme = tilo_ui_base::theme::Theme::dark().with_reduce_motion(true);
    let mut b = TabBar::new("g1", vec![TabDescriptor::new(1, "Chat")], 1);
    b.set_window_controls(true);
    b.set_mark(1, Some(TabMark::Muted));
    lay_out_at_width_with(&mut b, 900.0, &theme);

    let new_tab = b
        .bar_layout()
        .controls
        .into_iter()
        .find(|control| control.part == "new-tab")
        .expect("a bar with area shows its new tab");
    assert_eq!(new_tab.name, "Neuer Tab");
    let at = Point::new(new_tab.rect[0] + 16.0, new_tab.rect[1] + 16.0);
    assert_eq!(
        b.tip_at(at).map(|(_, tip)| tip).as_deref(),
        Some("Neuer Tab"),
        "the tip under the pointer speaks German too"
    );

    let node = Widget::accessibility(&b).expect("TabBar always reports a node");
    let new_tab_node = node
        .children
        .iter()
        .find(|child| child.action_target.as_deref() == Some(NEW_TAB_TARGET))
        .expect("the new tab is a node of the bar");
    assert_eq!(
        new_tab_node.name.as_deref(),
        Some("Neuer Tab"),
        "a German reader hears the new tab in German"
    );
    let tab = node
        .children
        .iter()
        .find(|child| child.role == Role::Tab)
        .expect("the bar shows its tab");
    assert_eq!(
        tab.description.as_deref(),
        Some("Stummgeschaltet"),
        "what the tab is doing is German too"
    );
    let chip = |target: &str| {
        tab.children
            .iter()
            .find(|child| child.action_target.as_deref() == Some(target))
            .unwrap_or_else(|| panic!("the tab has no {target} chip"))
            .name
            .clone()
    };
    assert_eq!(chip("tab-close:1").as_deref(), Some("Chat schließen"));
    assert_eq!(chip("tab-mute:1").as_deref(), Some("Chat stummschalten"));

    I18nManager::init("en-US");
}
