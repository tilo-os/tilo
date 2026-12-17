//! The packages built into this build, compiled as the build is: a device reads each one's module
//! and ids lock, as an installed package's payload is read, and compiles none.

use std::collections::HashSet;
use std::error::Error;
use std::fmt::Write as _;
use std::path::Path;

include!("src/records/compile.rs");

/// The packages built into this build, by their directory under `apps/tl` and their files, each
/// app after those it uses. A device's daemon arms the alarms set for it from Clocks' record and
/// serves these apps' records directly (`provided::register`).
///
/// Installed catalogue apps (Writer, Sheets, Settings, Files, Assistant, etc.) must NOT be added
/// here: registering a `BuiltInRecords` provider under their app id shadows the installed package
/// (such as `word-processor#open`). Their fallback surfaces belong in [`CATALOGUE_SURFACES`].
const BUILT_IN: &[&[(&str, &[&str])]] = &[
    &[("chat", &["app.tl"])],
    &[("discord", &["app.tl"])],
    &[("clocks", &["app.tl"])],
    &[
        ("discussion", &["app.tl"]),
        ("notes", &["app.tl"]),
        ("contacts", &["app.tl", "identities.tl"]),
        ("tasks", &["app.tl"]),
    ],
];

/// Catalogue apps whose compiled surfaces are embedded as fallback surfaces for the workspace
/// store (allowing web clients to write records when no `.tapp` package is installed, while any
/// installed package replaces the fallback via `register_built_in_bytes`). None of these are
/// registered as `BuiltInRecords` providers.
const CATALOGUE_SURFACES: &[&[(&str, &[&str])]] = &[
    &[("board", &["app.tl"])],
    &[("canvas", &["app.tl"])],
    &[("sheets", &["app.tl", "views.tl"])],
    &[("slides", &["app.tl"])],
    &[("scratchpad", &["app.tl"])],
    &[("calculator", &["app.tl"])],
    &[("counter", &["app.tl"])],
    &[("snippets", &["app.tl"])],
    &[
        ("discussion", &["app.tl"]),
        ("word-processor", &["app.tl", "views.tl"]),
    ],
    &[
        ("discussion", &["app.tl"]),
        ("notes", &["app.tl"]),
        ("contacts", &["app.tl", "identities.tl"]),
        ("tasks", &["app.tl"]),
        ("chat", &["app.tl"]),
        ("assistant", &["app.tl"]),
    ],
    &[
        ("contacts", &["app.tl", "identities.tl"]),
        ("mail", &["app.tl"]),
        ("files", &["app.tl", "access.tl"]),
        ("chat", &["app.tl"]),
        (
            "settings",
            &[
                "app.tl",
                "accessibility.tl",
                "access.tl",
                "accounts.tl",
                "agents.tl",
                "billing.tl",
                "bluetooth.tl",
                "compatibility.tl",
                "content.tl",
                "diagnostics.tl",
                "disk_unlock.tl",
                "drives.tl",
                "firmware.tl",
                "input.tl",
                "mobile.tl",
                "network.tl",
                "permissions.tl",
                "preferences.tl",
                "region.tl",
                "server.tl",
                "shell.tl",
                "shortcuts.tl",
                "speakers.tl",
                "storage.tl",
                "system.tl",
                "themes.tl",
                "usage.tl",
                "users.tl",
                "vpn.tl",
                "workspace.tl",
            ],
        ),
        ("calendar", &["app.tl"]),
    ],
];

/// Compile the shipping bundle and its record-only form from the same metadata.
/// A host supplies platform imports itself and never runs the package's scenarios.
/// The actual provider must match this projection before it can serve the package.
fn package_pair(
    apps: &Path,
    app: &str,
    platform: &[tilolang_tilo::tilolang::PackageMeta],
    out: &Path,
    pairs: &mut String,
) -> Result<(), Box<dyn Error>> {
    println!("cargo::rerun-if-changed=../../../apps/tl/{app}");
    let mut bundle = tilolang_tilo::bundle::compiled(&apps.join(app), &[apps.to_owned()])?
        .pop()
        .ok_or("built-in app has no bundle")?;
    let package = bundle.surface()?;
    bundle.meta.scenarios.clear();
    let provider = record_surface(
        &bundle.meta,
        &bundle
            .imports
            .iter()
            .map(|import| &import.meta)
            .chain(platform),
    )?;
    std::fs::write(out.join(format!("{app}.package")), package)?;
    std::fs::write(out.join(format!("{app}.provider")), provider)?;
    let prefix = "concat!(env!(\"OUT_DIR\"), \"/";
    write!(
        pairs,
        "BuiltInPackage {{ app: {:?}, package: include_bytes!({prefix}{app}.package\")), provider: include_bytes!({prefix}{app}.provider\")) }},",
        bundle.meta.app
    )?;
    Ok(())
}

fn main() -> Result<(), Box<dyn Error>> {
    let apps = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../apps/tl");
    let out = Path::new(&std::env::var("OUT_DIR")?).to_owned();
    let platform = tilolang_tilo::platform::platform_packages()?;
    let read = |app: &str, file: &str| {
        println!("cargo::rerun-if-changed=../../../apps/tl/{app}/{file}");
        std::fs::read_to_string(apps.join(app).join(file))
    };
    let mut seen_apps = HashSet::new();
    let mut pairs = String::from("&[");
    let mut built = String::from("&[");
    for group in BUILT_IN {
        let mut sources = Vec::new();
        for (app, files) in *group {
            let source = files.iter().map(|file| read(app, file));
            sources.push((
                source.collect::<Result<Vec<_>, _>>()?.join("\n"),
                read(app, "app.ids")?,
            ));
        }
        let sources: Vec<_> = sources
            .iter()
            .map(|(tl, ids)| (tl.as_str(), ids.as_str()))
            .collect();
        built.push_str("&[");
        for ((app, _), package) in group.iter().zip(compile_each(&sources, &platform)?) {
            package_pair(&apps, app, &platform, &out, &mut pairs)?;
            seen_apps.insert(package.meta.app.clone());
            let (wasm, ids) = (
                out.join(format!("{app}.wasm")),
                out.join(format!("{app}.ids")),
            );
            std::fs::write(&wasm, &package.wasm)?;
            std::fs::write(&ids, package.ids.to_text())?;
            let out = "concat!(env!(\"OUT_DIR\"), \"/";
            write!(
                built,
                "(include_bytes!({out}{app}.wasm\")), include_str!({out}{app}.ids\"))),"
            )?;
        }
        built.push_str("],");
    }
    pairs.push(']');
    std::fs::write(out.join("packages.rs"), pairs)?;
    built.push(']');
    std::fs::write(out.join("built_in.rs"), built)?;

    let mut catalogue = String::from("&[");
    for group in CATALOGUE_SURFACES {
        let mut sources = Vec::new();
        for (app, files) in *group {
            let source = files.iter().map(|file| read(app, file));
            sources.push((
                source.collect::<Result<Vec<_>, _>>()?.join("\n"),
                read(app, "app.ids")?,
            ));
        }
        let sources: Vec<_> = sources
            .iter()
            .map(|(tl, ids)| (tl.as_str(), ids.as_str()))
            .collect();
        let compiled = compile_each(&sources, &platform)?;
        for ((dir, _), package) in group.iter().zip(&compiled) {
            if !seen_apps.insert(package.meta.app.clone()) {
                continue;
            }
            let bytes = record_surface(
                &package.meta,
                &compiled.iter().map(|done| &done.meta).chain(&platform),
            )?;
            let surface_file = out.join(format!("{dir}.surface.json"));
            std::fs::write(&surface_file, &bytes)?;
            let out_prefix = "concat!(env!(\"OUT_DIR\"), \"/";
            write!(
                catalogue,
                "({:?}, include_bytes!({out_prefix}{dir}.surface.json\")).as_slice()),",
                package.meta.app
            )?;
        }
    }
    catalogue.push(']');
    Ok(std::fs::write(
        out.join("catalogue_surfaces.rs"),
        catalogue,
    )?)
}
