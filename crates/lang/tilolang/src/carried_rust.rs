//! The Rust crate a package carries (`app hello "Hello" (rust: "rust")`), built as part of the
//! package: compiled to `wasm32-unknown-unknown` by Cargo and carried in the package's module
//! ([`crate::meta::RUST_SECTION`]), so it travels wherever the module does — a `.tapp`, the host
//! that runs the app's instances, a web page — and is signed and hashed with it.
//!
//! The crate is built against the `tilolang-rust` SDK, whose `export!` gives the module the one
//! interface the runtime reads. What it may do is decided where it runs, not here: the runtime
//! loads it in the package's own wasm sandbox and links it nothing, so it computes and answers and
//! reaches nothing at all.

use std::path::Path;

/// The target a package's Rust is compiled for: one module for every platform the runtime runs on.
pub const TARGET: &str = "wasm32-unknown-unknown";

/// Build the crate in `crate_dir` for [`TARGET`] and answer the module it compiled to.
///
/// # Errors
///
/// Cargo could not be run, the crate did not build (Cargo's own diagnostics go to stderr), or it
/// built no `cdylib` module.
#[cfg(not(target_arch = "wasm32"))]
pub fn build(crate_dir: &Path) -> Result<Vec<u8>, String> {
    use std::io::Read as _;
    use std::process::{Command, Stdio};

    let manifest = crate_dir.join("Cargo.toml");
    if !manifest.is_file() {
        return Err(format!(
            "the package carries the Rust crate at {}, which has no Cargo.toml",
            crate_dir.display()
        ));
    }
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let mut child = Command::new(&cargo)
        .current_dir(crate_dir)
        // Run in the crate's directory, which its toolchain file and Cargo's config are read
        // from: the manifest is named from there, so a package named by a relative path builds.
        // The library alone is the module: a crate that also runs the package on this machine
        // (`tilolang new --rust-app`) has a program beside it, which is not built for wasm.
        .args([
            "build",
            "--lib",
            "--release",
            "--target",
            TARGET,
            "--manifest-path",
        ])
        .arg("Cargo.toml")
        .arg("--message-format=json-render-diagnostics")
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .map_err(|error| {
            format!(
                "the package's Rust crate is built with Cargo, which did not start ({}): {error}",
                Path::new(&cargo).display()
            )
        })?;
    let mut said = String::new();
    child
        .stdout
        .take()
        .ok_or("Cargo's output could not be read")?
        .read_to_string(&mut said)
        .map_err(|error| format!("Cargo's output could not be read: {error}"))?;
    let status = child
        .wait()
        .map_err(|error| format!("Cargo did not finish: {error}"))?;
    if !status.success() {
        return Err(format!(
            "the package's Rust crate at {} did not build for {TARGET} (Cargo's errors are above; \
             `rustup target add {TARGET}` installs the target)",
            crate_dir.display()
        ));
    }
    let module = said
        .lines()
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .filter(|message| message["reason"] == "compiler-artifact")
        .filter(|message| {
            message["target"]["kind"]
                .as_array()
                .is_some_and(|kinds| kinds.iter().any(|kind| kind == "cdylib"))
        })
        .filter_map(|message| {
            message["filenames"].as_array().and_then(|files| {
                files
                    .iter()
                    .filter_map(serde_json::Value::as_str)
                    .find(|file| {
                        Path::new(file)
                            .extension()
                            .is_some_and(|extension| extension.eq_ignore_ascii_case("wasm"))
                    })
                    .map(str::to_owned)
            })
        })
        .next_back()
        .ok_or_else(|| {
            format!(
                "the package's Rust crate at {} built no wasm module: its `[lib]` is \
                 `crate-type = [\"cdylib\"]`",
                crate_dir.display()
            )
        })?;
    let bytes = std::fs::read(&module).map_err(|error| format!("{module}: {error}"))?;
    if !bytes.starts_with(b"\0asm") {
        return Err(format!("{module} is no wasm module"));
    }
    Ok(bytes)
}

/// A page builds no Rust: its packages arrive built.
///
/// # Errors
///
/// Always.
#[cfg(target_arch = "wasm32")]
pub fn build(crate_dir: &Path) -> Result<Vec<u8>, String> {
    Err(format!(
        "the Rust crate at {} is built where Cargo runs, not on a page",
        crate_dir.display()
    ))
}

/// The section of the crate's module its `#[tilolang_rust::package]` writes the package's surface
/// in: the resource types, actions, ops and views it declares in Rust.
pub const SURFACE_SECTION: &str = "tilolang.rust.surface";

/// The version of the surface's shape this compiler reads.
pub const SURFACE_VERSION: u64 = 1;

/// The first line of the file the surface is declared in, which says where it comes from.
pub const SURFACE_HEADER: &str = "// Written by `tilolang build` from the package's Rust";

/// The file, beside the package's sources, that declares what its crate in `crate_dir` declares
/// in Rust: `rust.tl` for the crate in `rust/`. `tilolang build` writes it, and the package's
/// sources are compiled with it, so a check that builds no Rust reads the same declarations.
#[must_use]
pub fn surface_file(crate_dir: &str) -> String {
    let name = Path::new(crate_dir)
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("rust");
    format!("{name}.{}", crate::source::EXTENSION)
}

#[derive(serde::Deserialize)]
struct Surface {
    version: u64,
    #[serde(default)]
    types: Vec<Type>,
    #[serde(default)]
    actions: Vec<Action>,
    #[serde(default)]
    ops: Vec<Asked>,
    #[serde(default)]
    views: Vec<View>,
}

#[derive(serde::Deserialize)]
struct View {
    name: String,
    #[serde(default)]
    doc: Vec<String>,
    params: Vec<Param>,
    #[serde(default)]
    words: Vec<String>,
}

#[derive(serde::Deserialize)]
struct Type {
    name: String,
    #[serde(default)]
    doc: Vec<String>,
    #[serde(default)]
    root: bool,
    #[serde(default)]
    prefs: bool,
    fields: Vec<Field>,
}

#[derive(serde::Deserialize)]
struct Field {
    name: String,
    ty: String,
    #[serde(default)]
    doc: Vec<String>,
    #[serde(default)]
    merge: Option<String>,
    #[serde(default)]
    default: Option<String>,
}

#[derive(serde::Deserialize)]
struct Action {
    name: String,
    #[serde(default)]
    doc: Vec<String>,
    #[serde(default)]
    role: Option<String>,
    #[serde(default)]
    opts: Vec<(String, String)>,
    params: Vec<Param>,
}

#[derive(serde::Deserialize)]
struct Param {
    name: String,
    ty: String,
    #[serde(default)]
    resource: bool,
    #[serde(default)]
    writes: bool,
}

#[derive(serde::Deserialize)]
struct Asked {
    name: String,
    #[serde(default)]
    doc: Vec<String>,
}

/// The tilolang declarations of the surface the crate's `module` carries, as the file
/// [`surface_file`] holds them; `None` for a crate that declares nothing in Rust.
///
/// Each type is a `type` of the package and each op an `op`. Each action is an action of the
/// package with the parameters, role and options the Rust gave it, so it has a tilolang action's
/// contract exactly: what it changes, undo, grants, presses and agents. Its body hands the
/// crate the fields of its resources and its arguments as JSON, and writes back each field the
/// crate answered as changed, as tilolang writes it (a text spliced, a counter added to), so
/// every change is the store's own recorded change. An action the crate refused is refused with
/// its words, and writes nothing.
///
/// # Errors
///
/// The section is not a surface this compiler reads, or an action names a resource type the crate
/// does not declare.
pub fn declarations(module: &[u8], crate_dir: &str) -> Result<Option<String>, String> {
    crate::meta::custom_section(module, SURFACE_SECTION)
        .map(|section| declared(section, crate_dir))
        .transpose()
}

/// [`declarations`] of the surface itself, as `#[tilolang_rust::package]` writes it (its
/// `SURFACE`): what a crate built for this machine, which carries no wasm section, declares.
///
/// # Errors
///
/// As [`declarations`].
pub fn declared(section: &[u8], crate_dir: &str) -> Result<String, String> {
    let surface: Surface = serde_json::from_slice(section)
        .map_err(|why| format!("the Rust crate's surface does not read: {why}"))?;
    if surface.version != SURFACE_VERSION {
        return Err(format!(
            "the Rust crate's surface is version {}, and this tilolang reads version \
             {SURFACE_VERSION}: build it against the tilolang-rust of this tilolang",
            surface.version
        ));
    }
    let mut out = format!("{SURFACE_HEADER}, in `{crate_dir}/`: change the Rust, not this file.\n");
    for ty in &surface.types {
        out.push('\n');
        doc(&mut out, "", &ty.doc);
        let keyword = if ty.prefs { "prefs" } else { "type" };
        out.push_str(&format!("{keyword} {} {{\n", ty.name));
        for field in &ty.fields {
            doc(&mut out, "    ", &field.doc);
            out.push_str(&format!("    {}: {}", field.name, field.ty));
            if let Some(default) = &field.default {
                out.push_str(&format!(" = {default}"));
            }
            if let Some(merge) = &field.merge {
                out.push_str(&format!(" merge {merge}"));
            }
            out.push('\n');
        }
        out.push_str("}\n");
        if ty.root {
            out.push_str(&format!("\nroot {}\n", ty.name));
        }
    }
    for op in &surface.ops {
        out.push('\n');
        doc(&mut out, "", &op.doc);
        out.push_str(&format!("op \"{}\"\n", op.name));
    }
    for action in &surface.actions {
        out.push('\n');
        declare_action(&mut out, &surface.types, action)?;
    }
    for view in &surface.views {
        out.push('\n');
        declare_view(&mut out, &surface.types, view)?;
    }
    Ok(out)
}

fn doc(out: &mut String, indent: &str, lines: &[String]) {
    for line in lines {
        if line.is_empty() {
            out.push_str(&format!("{indent}///\n"));
        } else {
            out.push_str(&format!("{indent}/// {line}\n"));
        }
    }
}

/// The action, its op and its body: the crate asked with what it reads, and what it changed
/// written back.
fn declare_action(out: &mut String, types: &[Type], action: &Action) -> Result<(), String> {
    out.push_str(&format!("op \"{}\"\n\n", action.name));
    doc(out, "", &action.doc);
    if let Some(role) = &action.role {
        out.push_str(role);
        out.push(' ');
    }
    let params: Vec<String> = action
        .params
        .iter()
        .map(|param| format!("{}: {}", param.name, param.ty))
        .collect();
    out.push_str(&format!("action {}({})", action.name, params.join(", ")));
    if !action.opts.is_empty() {
        let opts: Vec<String> = action
            .opts
            .iter()
            .map(|(name, value)| format!("{name}: {value}"))
            .collect();
        out.push_str(&format!(" ({})", opts.join(", ")));
    }
    out.push_str(" {\n");
    let input = input(types, &action.params, &action.name)?;
    let writes: Vec<&Param> = action.params.iter().filter(|p| p.writes).collect();
    let answer = if writes.is_empty() { "_" } else { "answer" };
    out.push_str(&format!(
        "    match engine.call(\"{}\", \"{input}\") {{\n        .ok({answer}) => {{\n",
        action.name,
    ));
    if !writes.is_empty() {
        out.push_str(
            "            match json.decode<Map<Text>>(answer) {\n                .ok(changed) => {\n",
        );
        for param in writes {
            for field in fields_of(types, param, &action.name)? {
                write_back(out, param, field);
            }
        }
        out.push_str(
            "                }\n                .err(why) => {\n                    std.refuse(why)\n                }\n            }\n",
        );
    }
    out.push_str(
        "        }\n        .err(why) => {\n            std.refuse(why)\n        }\n    }\n}\n",
    );
    Ok(())
}

/// What the crate is handed for `params`, as tilolang text: a JSON array of each resource as the
/// array of its fields, and each argument itself.
fn input(types: &[Type], params: &[Param], of: &str) -> Result<String, String> {
    let mut input = Vec::new();
    for param in params {
        if param.resource {
            let fields: Vec<String> = fields_of(types, param, of)?
                .iter()
                .map(|field| format!("{{json.encode({}.{})}}", param.name, field.name))
                .collect();
            input.push(format!("[{}]", fields.join(",")));
        } else {
            input.push(format!("{{json.encode({})}}", param.name));
        }
    }
    Ok(format!("[{}]", input.join(",")))
}

/// The fields of the resource type `param` takes.
fn fields_of<'a>(types: &'a [Type], param: &Param, of: &str) -> Result<&'a [Field], String> {
    types
        .iter()
        .find(|ty| ty.name == param.ty)
        .map(|ty| ty.fields.as_slice())
        .ok_or_else(|| {
            format!(
                "the Rust `{of}` takes `{}: {}`, which is no resource type the crate declares",
                param.name, param.ty
            )
        })
}

/// The view, drawn by the crate from the fields of the resources it shows, which its controls
/// run actions on and are bound to.
fn declare_view(out: &mut String, types: &[Type], view: &View) -> Result<(), String> {
    if let Some(param) = view.params.iter().find(|param| !param.resource) {
        return Err(format!(
            "the Rust view `{}` takes `{}: {}`; a view shows the package's resources",
            view.name, param.name, param.ty
        ));
    }
    let input = input(types, &view.params, &view.name)?;
    let params: Vec<String> = view
        .params
        .iter()
        .map(|param| format!("{}: {}", param.name, param.ty))
        .collect();
    let places: Vec<&str> = view
        .params
        .iter()
        .map(|param| param.name.as_str())
        .collect();
    doc(out, "", &view.doc);
    out.push_str(&format!(
        "view {}({}) {{\n    engine.view(\"{}\", \"{input}\", places: [{}]",
        view.name,
        params.join(", "),
        view.name,
        places.join(", ")
    ));
    if !view.words.is_empty() {
        let words: Vec<String> = view.words.iter().map(|text| literal(text)).collect();
        out.push_str(&format!(", words: [{}]", words.join(", ")));
    }
    out.push_str(")\n}\n");
    Ok(())
}

/// `text` as a tilolang literal that interpolates nothing: a `{name}` in words the crate says is
/// the message's variable, which the crate fills.
fn literal(text: &str) -> String {
    let mut out = String::from("\"");
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '{' => out.push_str("\\{"),
            '\n' => out.push_str("\\n"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// Write `param.field` back where the crate answered it changed: a counter by what it added, so
/// two people's additions at once both count, and every other field as tilolang sets it.
fn write_back(out: &mut String, param: &Param, field: &Field) {
    let place = format!("{}.{}", param.name, field.name);
    let set = if field.merge.as_deref() == Some("counter") {
        format!("{place} += value - {place}")
    } else {
        format!("{place} = value")
    };
    let pad = "                    ";
    out.push_str(&format!(
        "{pad}match changed.get(\"{place}\") {{\n\
         {pad}    .some(text) => match json.decode<{ty}>(text) {{\n\
         {pad}        .ok(value) => {{\n\
         {pad}            {set}\n\
         {pad}        }}\n\
         {pad}        .err(why) => {{\n\
         {pad}            std.refuse(why)\n\
         {pad}        }}\n\
         {pad}    }}\n\
         {pad}    .none => {{}}\n\
         {pad}}}\n",
        ty = field.ty
    ));
}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "in a test these are the assertion")]
mod tests {
    use super::*;

    fn module(surface: &str) -> Vec<u8> {
        let mut wasm = b"\0asm\x01\0\0\0".to_vec();
        let mut payload = Vec::new();
        payload.push(u8::try_from(SURFACE_SECTION.len()).unwrap());
        payload.extend_from_slice(SURFACE_SECTION.as_bytes());
        payload.extend_from_slice(surface.as_bytes());
        wasm.push(0);
        let mut len = payload.len();
        loop {
            let byte = u8::try_from(len & 0x7f).unwrap();
            len >>= 7;
            if len == 0 {
                wasm.push(byte);
                break;
            }
            wasm.push(byte | 0x80);
        }
        wasm.extend_from_slice(&payload);
        wasm
    }

    /// A Rust action is declared as the package's own action, asking the crate with the fields of
    /// what it reads and writing back what it answered changed.
    #[test]
    fn a_rust_action_is_a_tilolang_action_that_asks_the_crate() {
        let surface = r#"{"version":1,
            "types":[{"name":"Tally","doc":["A count."],"root":true,"fields":[
                {"name":"count","ty":"Int","merge":"counter"},{"name":"words","ty":"Text"}]},
                {"name":"Preferences","doc":["Kept."],"prefs":true,"fields":[
                {"name":"in_tens","ty":"Bool","default":"false"}]}],
            "actions":[{"name":"name_it","doc":["Name it."],"role":"primary",
                "opts":[["icon",".plus"],["did","\"named it\""]],
                "params":[{"name":"t","ty":"Tally","resource":true,"writes":true},
                          {"name":"words","ty":"Text"}]}],
            "ops":[{"name":"spell"}],
            "views":[{"name":"board","doc":["The board."],
                "params":[{"name":"t","ty":"Tally","resource":true}],
                "words":["Add one","{n} \"left\""]}]}"#;
        let declared = declarations(&module(surface), "rust").unwrap().unwrap();
        assert!(declared.starts_with(SURFACE_HEADER), "{declared}");
        for line in [
            "/// A count.\ntype Tally {\n    count: Int merge counter\n    words: Text\n}",
            "root Tally",
            "/// Kept.\nprefs Preferences {\n    in_tens: Bool = false\n}",
            "op \"spell\"",
            "op \"name_it\"",
            "/// Name it.\nprimary action name_it(t: Tally, words: Text) (icon: .plus, did: \"named it\") {",
            "engine.call(\"name_it\", \"[[{json.encode(t.count)},{json.encode(t.words)}],{json.encode(words)}]\")",
            "t.count += value - t.count",
            "t.words = value",
            "std.refuse(why)",
            "/// The board.\nview board(t: Tally) {\n    engine.view(\"board\", \"[[{json.encode(t.count)},{json.encode(t.words)}]]\", places: [t], words: [\"Add one\", \"\\{n} \\\"left\\\"\"])\n}",
        ] {
            assert!(declared.contains(line), "{line}\n in\n{declared}");
        }
        assert_eq!(declarations(b"\0asm\x01\0\0\0", "rust"), Ok(None));
        assert!(
            declarations(&module(r#"{"version":9}"#), "rust")
                .unwrap_err()
                .contains("version 9")
        );
    }
}
