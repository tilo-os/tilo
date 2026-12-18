/// A signed package the Store's review hands on: a tiny app, packed for this machine.
pub fn reviewed_package(scratch: &std::path::Path) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    let identity = tilo_app_package::pack::SigningIdentity::generate();
    let payload = scratch.join("payload");
    std::fs::create_dir_all(payload.join("bin"))?;
    std::fs::write(payload.join("bin/app"), b"#!/bin/true\ntilo app\n")?;
    let publisher = hex::encode(identity.public_key_bytes());
    let manifest = format!(
        r#"
[package]
id = "so.tilo.editor"
version = "1.0.0"
kind = "app"

[publisher]
identity = "ed25519:{publisher}"
signature = ""

[sandbox]
namespaces = ["user"]
seccomp = "tilo-default"
landlock = "strict"

[sandbox.net]
mode = "off"

[entrypoint]
bin = "bin/app"
type = "gui"
"#
    );
    let manifest = tilo_app_package::Manifest::from_toml_str(&manifest)?;
    let packed = tilo_app_package::pack::pack(&payload, &manifest, &identity)?;
    Ok(tilo_app_package::tapp::to_bytes(
        &packed.meta,
        Some(&packed),
    )?)
}
