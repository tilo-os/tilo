//! What `tilolang new --rust-framework` writes for the offers its starter's code publishes: the manifest
//! `tilolang surface` would write, so a freshly scaffolded app checks clean before it is built.

use super::*;

#[test]
fn a_scaffolded_manifest_carries_the_offers_its_code_publishes() {
    // The manifest `tilolang surface` writes for a freshly scaffolded app: the offers the
    // starter's view publishes, in the words the app answers with while it is closed. Written
    // here so a new app checks clean before it is built.
    let spec = AppSpec {
        package_name: "notes".into(),
        crate_name: "notes".into(),
        title: "Notes".into(),
        app_id: "so.tilo.notes".into(),
        sdk: Some(AppSdk::Workspace {
            ui_path: PathBuf::from("../../crates/ui/ui-core"),
        }),
        template: Template::Starter,
        rust: true,
        carries_rust: false,
    };
    let manifest = app_manifest(&spec).unwrap();
    let mut offer = serde_json::Map::new();
    let (resource, action, label) = ("so.tilo.notes.greeting", "clear", "Forget the name");
    offer.insert("resource".into(), resource.into());
    offer.insert("action".into(), action.into());
    offer.insert("label".into(), label.into());
    offer.insert("kind".into(), "undoable".into());
    offer.insert("operation".into(), "document".into());
    let offers = vec![serde_json::Value::Object(offer)];
    assert_eq!(
        crate::surface::with_offers(&manifest, &offers),
        manifest,
        "the starter writes the offers its code publishes"
    );
    assert!(
        manifest.contains(&format!("[resources]\nkinds = [\"{resource}\"]\n")),
        "the starter names the record its code declares: {manifest}"
    );
}
