//! The vault as a package code compiles against: a device whose workspace host keeps the vault
//! publishes `tilo.vault` (the surface its declaration names, its types included), and an app
//! reaches the vault typed through `use tilo.vault as vault`, as Passwords and Authenticator do.

use tilolang_tilo::catalogue::provided;

/// An app names the vault and calls its verbs typed, against the package list a device hands
/// its apps.
#[test]
fn an_app_compiles_use_tilo_vault_against_the_packages_a_device_publishes() {
    let (meta, addresses) = provided(&tilo_workspace_records::vault::package());
    assert_eq!(meta.app, "tilo.vault");
    let source = "\
app t.x \"X\"

use tilo.vault as vault

action kept() -> Text {
    let items = vault.list()
    return items.items.len().to_text()
}
";
    tilolang::compile_package_with(
        source,
        &tilolang::IdsLock::new(),
        &[meta],
        &mut tilolang::SeededEntropy(11),
    )
    .unwrap_or_else(|diagnostics| panic!("{diagnostics:#?}"));
    assert!(
        addresses.keys().any(|action| action.ends_with("/list")),
        "the package addresses the vault's verbs: {addresses:?}"
    );
    // A build resolves `use` against the packages the platform publishes, so the vault is one of
    // them: what a person's app compiles against is what a device's host answers.
    let platform =
        tilolang_tilo::platform::platform_packages().unwrap_or_else(|why| panic!("{why}"));
    assert!(
        platform.iter().any(|meta| meta.app == "tilo.vault"),
        "a build reads the vault package"
    );
}
