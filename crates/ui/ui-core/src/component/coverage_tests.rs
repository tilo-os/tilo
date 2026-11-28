//! Every public widget of the toolkit and of the controls under it is a described component, which tilolang reaches as `ui.<Name>`
//! the day it is written, or says where it is declared why it is not (`#[not_a_component(kind,
//! "why")]`).

use std::path::Path;

use tilo_component_scan as component_scan;

use tilo_ui_base::component::Set;

use crate::component_catalogue::TOOLKIT;

/// Each crate's sources as scanned, with the set of described components generated from them:
/// the toolkit's, and the controls' it is built on.
fn scans() -> [(component_scan::Scan, &'static Set); 2] {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    let read = |src: &Path| component_scan::scan(src).expect("the toolkit's sources read");
    [
        (read(&manifest.join("src")), &TOOLKIT),
        (
            read(&manifest.join("../ui-controls/src")),
            &tilo_ui_controls::COMPONENTS,
        ),
    ]
}

/// Widgets written before the registry was generated that are not described yet. The list only
/// shrinks: a widget described since must leave it, and no widget may join it.
const NOT_YET_DESCRIBED: &str = include_str!("not_yet_described.txt");

fn owed() -> Vec<(String, String)> {
    NOT_YET_DESCRIBED
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .map(|line| {
            let (name, why) = line
                .split_once('—')
                .unwrap_or_else(|| panic!("`{line}` names no reason after `—`"));
            (name.trim().to_owned(), why.trim().to_owned())
        })
        .collect()
}

#[test]
fn every_public_widget_is_a_component_or_says_why_not() {
    let scans = scans();
    let owed = owed();
    assert!(
        owed.iter().all(|(_, why)| !why.is_empty()),
        "every entry of component/not_yet_described.txt says why it is not described yet"
    );
    let paid: Vec<&String> = owed
        .iter()
        .map(|(name, _)| name)
        .filter(|name| {
            !scans.iter().any(|(scan, _)| {
                scan.widgets
                    .iter()
                    .any(|w| w.name == **name && w.exempt.is_none() && !scan.is_described(name))
            })
        })
        .collect();
    assert!(
        paid.is_empty(),
        "described now (or gone, or marked not a component), so remove from \
         component/not_yet_described.txt:\n{}",
        paid.iter()
            .map(|name| name.as_str())
            .collect::<Vec<_>>()
            .join("\n")
    );
    let missing: Vec<String> = scans
        .iter()
        .flat_map(|(scan, _)| {
            scan.widgets
                .iter()
                .filter(|w| w.exempt.is_none() && !scan.is_described(&w.name))
        })
        .filter(|w| !owed.iter().any(|(name, _)| name == &w.name))
        .map(|w| format!("  {} ({})", w.name, w.file.display()))
        .collect();
    assert!(
        missing.is_empty(),
        "{} public widgets are neither described nor say why not. Describe each \
         (`#[derive(Component)]` props and `impl Described`, see `tilo_ui_base::component`), and \
         tilolang reaches it as `ui.<Name>`; or mark it `#[not_a_component(kind, \"why\")]`:\n{}",
        missing.len(),
        missing.join("\n")
    );
}

tilo_test_env::scenario! {
    fn the_scan_and_the_gallery_agree_with_the_described_widgets;

    phase a_described_widget_does_not_also_say_it_is_not_one;
    {
        for (scan, _) in &scans() {
        for w in &scan.widgets {
            if let Some((kind, reason)) = &w.exempt {
                assert!(
                    !scan.is_described(&w.name),
                    "{} is described and also marked not a component ({kind}: {reason})",
                    w.name
                );
                assert!(
                    !reason.trim().is_empty(),
                    "{} says why it is not a component",
                    w.name
                );
            }
        }
        }
    }

    phase the_scan_finds_the_toolkits_declarations;
    {
        let scans = scans();
        for name in ["Button", "Card", "WindowFrame", "Toggle", "Slider"] {
            assert!(
                scans.iter().any(|(scan, _)| scan.widgets.iter().any(|w| w.name == name)),
                "{name} is found as a public widget"
            );
        }
        assert!(scans.iter().any(|(scan, _)| scan.is_described("Button")));
        for (scan, set) in &scans {
        let catalogue = tilo_ui_base::component::Registry::of(&[*set]).catalogue();
        let mut generated: Vec<&str> = catalogue.names();
        generated.sort_unstable();
        let mut declared: Vec<String> = scan
            .described
            .iter()
            .map(|d| d.props.clone())
            .chain(scan.custom.iter().flat_map(|c| c.props.clone()))
            .chain(scan.parts().into_iter().map(|p| p.name.clone()))
            .collect();
        declared.sort_unstable();
        assert_eq!(
            declared.len(),
            generated.len(),
            "the catalogue holds one component per declared props: {declared:?} against {generated:?}"
        );
        }
    }
}
