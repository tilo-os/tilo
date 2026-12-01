//! A package written in Rust, run as a program of its own (`window::rust_app`): the Rust Tally
//! example's sources compiled as `tilolang build` compiles them, its crate linked into this
//! process instead of carried as wasm, and the window the runtime draws every package in.

use tilolang_process::window::app::TlApp;
use tilolang_process::window::rust_app;

use crate::change_marks::{TestApp, said, settle};

#[path = "../../../../../examples/rust-tally/rust/src/lib.rs"]
#[allow(
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing,
    reason = "the example is written as a package's author writes Rust, not to this workspace's lints"
)]
mod example;

const EXAMPLE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../examples/rust-tally");

/// The example's package, copied where its program may write: the declarations its crate makes
/// and the ids its compile draws are written beside its sources.
fn package() -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("a directory");
    for file in ["app.tl", "app.ids"] {
        std::fs::copy(
            std::path::Path::new(EXAMPLE).join(file),
            dir.path().join(file),
        )
        .expect("the example's file copies");
    }
    dir
}

/// The program runs the package with its Rust linked in: what the crate declares is written beside
/// the sources, the board the crate draws is the window, a press and an agent's call run the
/// crate's actions, and undo takes the last back.
#[test]
fn a_package_in_rust_runs_as_a_program_with_its_crate_linked_in() {
    let package = package();
    let app = rust_app::install(
        package.path(),
        example::tally::SURFACE,
        example::tally::Answers,
    )
    .expect("the package installs");
    assert_eq!(app, "so.tilo.example.rust-tally");
    assert_eq!(
        std::fs::read_to_string(package.path().join("rust.tl")).expect("rust.tl is written"),
        std::fs::read_to_string(std::path::Path::new(EXAMPLE).join("rust.tl"))
            .expect("the example's rust.tl"),
        "the program declares what `tilolang build` declares"
    );

    let data = tempfile::tempdir().expect("a data directory");
    let mut window = TestApp::<TlApp>::open_data_dir(data.path()).expect("the window opens");
    settle(&mut window);
    let shown = said(&mut window);
    for control in ["Add one", "Spell it", "Reset"] {
        assert!(
            shown.iter().any(|text| text == control),
            "{control} in {shown:?}"
        );
    }
    let spec = ui::headless::parse_spec(
        r#"{"actions": [
            {"press": "Add one"}, {"press": "Add one"}, {"press": "Add one"},
            {"press": "Spell it"}
        ]}"#,
    )
    .expect("the drive reads");
    let outcome = window.harness().drive(&ui::headless::steps_of(&spec));
    assert!(outcome.is_pass(), "{outcome:?}");
    settle(&mut window);
    let shown = said(&mut window);
    assert!(shown.iter().any(|text| text == "three"), "{shown:?}");

    // An agent's call runs the action the package publishes on the tally; undo takes the person's
    // last step back.
    let resources: Vec<serde_json::Value> = window
        .harness()
        .resources()
        .iter()
        .map(ui::headless::resource_json)
        .collect();
    let tally = published_with(&resources, "add").unwrap_or_else(|| {
        panic!(
            "the tally publishes `add`: {}",
            serde_json::Value::Array(resources.clone())
        )
    });
    let spec = ui::headless::parse_spec(
        &serde_json::json!({"actions": [
            {"invoke": {"resource": tally, "action": "add", "args": {"amount": 39}}},
            {"press": "Spell it"},
        ]})
        .to_string(),
    )
    .expect("the drive reads");
    let outcome = window.harness().drive(&ui::headless::steps_of(&spec));
    assert!(outcome.is_pass(), "{outcome:?}");
    settle(&mut window);
    let shown = said(&mut window);
    assert!(shown.iter().any(|text| text == "forty-two"), "{shown:?}");
    let spec = ui::headless::parse_spec(
        r#"{"actions": [{"modifiers": ["command"]}, {"key": "z"}, {"modifiers": []}]}"#,
    )
    .expect("the drive reads");
    let outcome = window.harness().drive(&ui::headless::steps_of(&spec));
    assert!(outcome.is_pass(), "{outcome:?}");
    settle(&mut window);
    let shown = said(&mut window);
    assert!(
        shown.iter().any(|text| text == "three") && !shown.iter().any(|text| text == "forty-two"),
        "undo took the spelling back: {shown:?}"
    );
}

/// The resource among `resources` (and the ones under them) that publishes `action`.
fn published_with(resources: &[serde_json::Value], action: &str) -> Option<String> {
    resources.iter().find_map(|resource| {
        let publishes = resource["actions"]
            .as_array()
            .is_some_and(|actions| actions.iter().any(|a| a["action"] == action));
        if publishes {
            return resource["resource"].as_str().map(str::to_owned);
        }
        published_with(resource["children"].as_array()?, action)
    })
}
