//! Every public widget of the window chrome is a described component, which tilolang reaches as
//! `ui.<Name>` the day it is written, or says where it is declared why it is not
//! (`#[not_a_component(kind, "why")]`).

use std::path::Path;

use tilo_component_scan as component_scan;

#[test]
fn every_public_widget_of_the_chrome_is_a_component_or_says_why_not() {
    let scan = component_scan::scan(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src"))
        .expect("the chrome's sources read");
    assert!(
        scan.widgets.iter().any(|w| w.name == "WindowFrame"),
        "the scan finds the chrome's declarations"
    );
    let missing: Vec<String> = scan
        .widgets
        .iter()
        .filter(|w| w.exempt.is_none() && !scan.is_described(&w.name))
        .map(|w| format!("  {} ({})", w.name, w.file.display()))
        .collect();
    assert!(
        missing.is_empty(),
        "{} public widgets are neither described nor say why not. Describe each \
         (`#[derive(Component)]` props and `impl Described`, see `tilo_ui_base::component`), or \
         mark it `#[not_a_component(kind, \"why\")]`:\n{}",
        missing.len(),
        missing.join("\n")
    );
    for w in &scan.widgets {
        if let Some((kind, reason)) = &w.exempt {
            assert!(
                !scan.is_described(&w.name),
                "{} is described and also marked not a component ({kind}: {reason})",
                w.name
            );
        }
    }
    let catalogue = tilo_ui_base::component::Registry::of(&[&crate::COMPONENTS]).catalogue();
    let declared = scan.described.len()
        + scan.custom.iter().map(|c| c.props.len()).sum::<usize>()
        + scan.parts().len();
    assert_eq!(
        declared,
        catalogue.names().len(),
        "the catalogue holds one component per declared props"
    );
}
