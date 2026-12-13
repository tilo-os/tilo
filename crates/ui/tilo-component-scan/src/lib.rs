//! What a crate of widgets declares about components, read from its sources themselves: its build
//! script generates the crate's set of described widgets from it (`component::Set`), and the
//! toolkit's coverage check (`component/coverage_tests.rs`) holds every public widget to being
//! described or saying why not. One reading, so the two cannot disagree.
//!
//! The declarations it reads, each where the component is written:
//!
//! - `impl Described for W` (with its `type Props = P;`): a described widget;
//! - `#[derive(Component)] struct P`: a component's props; one that no described widget takes is
//!   a part, only in a slot of another component;
//! - `pub fn entry() -> component::Entry` in a public module: a described widget whose entry is
//!   written by hand, naming its props by `P::NAME`;
//! - `impl Widget for X` of a `pub struct X` its top module re-exports: a public widget;
//! - `#[not_a_component(kind, "why")]` on a public widget: why it is not a component.
//!
//! Test code (`#[cfg(test)]` modules, `tests.rs`, `*_tests.rs`) is not read. A file whose module is
//! declared under `#[cfg(..)]` (`#[cfg(feature = "model")] mod history;`), or sits in one that is,
//! registers its components under the same conditions.

#![allow(
    clippy::string_slice,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    reason = "source text is cut at offsets found in that same text, at ASCII delimiters"
)]

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

/// A `pub struct` found: its module path, name, file and `not_a_component`.
type FoundStruct = (Vec<String>, String, PathBuf, Option<(String, String)>);

/// A described widget: the registry builds it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DescribedWidget {
    /// Its top module under the crate root (`widget`, `search`), which re-exports it.
    pub top: String,
    /// The widget type as its impl names it.
    pub widget: String,
    /// The props type it is built from.
    pub props: String,
    pub file: PathBuf,
}

/// A component's props.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Props {
    pub top: String,
    pub name: String,
    /// The name the component is described by (`ui.<component>`), which its `#[component(name
    /// = "..")]` may set apart from the props type.
    pub component: Option<String>,
    pub file: PathBuf,
}

/// A hand-written entry: `crate::<module>::entry()`, for the props it names.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CustomEntry {
    /// The module path under the crate root, `::`-separated.
    pub module: String,
    pub props: Vec<String>,
    pub file: PathBuf,
}

/// A public widget, and what its declaration says it is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PublicWidget {
    pub name: String,
    pub file: PathBuf,
    /// The kind and the reason of its `#[not_a_component]`, when it has one.
    pub exempt: Option<(String, String)>,
}

/// Everything the sources declare.
#[derive(Clone, Debug, Default)]
pub struct Scan {
    pub described: Vec<DescribedWidget>,
    /// Widget type names with `impl WebRender for W`.
    pub web: Vec<String>,
    /// Widget type names with `impl AndroidRender for W`.
    pub android: Vec<String>,
    pub props: Vec<Props>,
    pub custom: Vec<CustomEntry>,
    pub widgets: Vec<PublicWidget>,
    /// Every source file read, for the build script to watch.
    pub files: Vec<PathBuf>,
    /// The `cfg` conditions each file is compiled under, from the `#[cfg(..)]` on the `mod`
    /// declarations of its module and those it sits in; a file compiled always has none.
    pub gates: std::collections::BTreeMap<PathBuf, Vec<String>>,
}

impl Scan {
    /// Whether the described widget `name` has an `impl WebRender for W`.
    #[must_use]
    pub fn has_web(&self, name: &str) -> bool {
        let bare = name.split('<').next().unwrap_or_default().trim();
        self.web
            .iter()
            .any(|w| w.split('<').next().unwrap_or_default().trim() == bare)
    }

    /// Whether the described widget `name` has an `impl AndroidRender for W`.
    #[must_use]
    pub fn has_android(&self, name: &str) -> bool {
        let bare = name.split('<').next().unwrap_or_default().trim();
        self.android
            .iter()
            .any(|w| w.split('<').next().unwrap_or_default().trim() == bare)
    }

    /// The props no described widget or hand-written entry is built from: parts.
    pub fn parts(&self) -> Vec<&Props> {
        self.props
            .iter()
            .filter(|p| {
                !self.described.iter().any(|d| d.props == p.name)
                    && !self.custom.iter().any(|c| c.props.contains(&p.name))
            })
            .collect()
    }

    /// Whether the widget `name` is described.
    pub fn is_described(&self, name: &str) -> bool {
        self.described
            .iter()
            .any(|d| d.widget.split('<').next().unwrap_or_default().trim() == name)
    }

    /// The name each component is described by: the `name` its props' `#[component(..)]` sets,
    /// else the widget's type with a `Described` prefix taken off (`DescribedTable` is
    /// `Table`, `DeclaredRail` is `PageSidebar`, its props' name).
    #[must_use]
    pub fn component_names(&self) -> Vec<String> {
        self.described
            .iter()
            .map(|d| {
                let props = d.props.rsplit("::").next().unwrap_or_default();
                self.props
                    .iter()
                    .find(|p| p.name == props)
                    .and_then(|p| p.component.clone())
                    .unwrap_or_else(|| widget_component_name(&d.widget).to_owned())
            })
            .chain(
                // An entry written by hand describes its props, and is named by their
                // `#[component(..)]`.
                self.custom.iter().flat_map(|c| {
                    c.props.iter().filter_map(|props| {
                        self.props
                            .iter()
                            .find(|p| p.name == *props)
                            .and_then(|p| p.component.clone())
                    })
                }),
            )
            .chain(
                // A part stands in another component's slot, and is described with it.
                self.parts().into_iter().filter_map(|p| p.component.clone()),
            )
            .collect()
    }

    /// The component name the public widget `name` is reached by (`ui.<name>`), when the
    /// toolkit describes it: a widget whose type its component's `#[component(name = "..")]`
    /// sets apart (`IconWidget` is `Icon`, `ReactionStripWidget` is `Reactions`) is reached by
    /// the component's name, not its type's.
    #[must_use]
    pub fn component_of_widget(&self, name: &str) -> Option<String> {
        let found = self.described.iter().find(|d| {
            let widget = d.widget.trim();
            widget == name || widget_component_name(widget) == name
        })?;
        let props = found.props.rsplit("::").next().unwrap_or_default();
        Some(
            self.props
                .iter()
                .find(|p| p.name == props)
                .and_then(|p| p.component.clone())
                .unwrap_or_else(|| widget_component_name(&found.widget).to_owned()),
        )
    }
}

/// The name a described widget is written to the catalogue by when its props set none: the
/// widget's type, with a `Described` prefix taken off (`DescribedTable` is `Table`).
fn widget_component_name(widget: &str) -> &str {
    let widget = widget.trim();
    widget.strip_prefix("Described").unwrap_or(widget)
}

/// Read the sources under `src`.
///
/// # Errors
/// A file or directory could not be read.
pub fn scan(src: &Path) -> std::io::Result<Scan> {
    let mut files = Vec::new();
    walk(src, &mut files)?;
    files.sort();
    let mut out = Scan::default();
    let mut reexports: std::collections::BTreeMap<String, String> =
        std::collections::BTreeMap::default();
    // The modules each top module declares `pub mod`: what they declare is public there.
    let mut pub_mods: Vec<(String, String)> = Vec::new();
    let mut structs: Vec<FoundStruct> = Vec::new();
    let mut widget_impls: Vec<String> = Vec::new();
    // Every declaration of each file module, with its `cfg` conditions: a module declared under
    // two (`mod m;` without a feature, `pub mod m;` with it) is compiled under either.
    let mut mod_gates: std::collections::BTreeMap<Vec<String>, Vec<Vec<String>>> =
        std::collections::BTreeMap::new();
    let mut file_modules: Vec<(PathBuf, Vec<String>)> = Vec::new();
    for file in &files {
        let raw = std::fs::read_to_string(file)?;
        let text = without_tests(&without_comments(&raw));
        let rel = file.strip_prefix(src).unwrap_or(file);
        let modules = module_path(rel);
        for (name, conditions) in declared_mods(&text) {
            let mut path = modules.clone();
            path.push(name);
            mod_gates.entry(path).or_default().push(conditions);
        }
        file_modules.push((file.clone(), modules.clone()));
        let top = modules.first().cloned().unwrap_or_default();
        if is_top_module_file(rel) || rel == Path::new("lib.rs") {
            let entry = reexports.entry(top.clone()).or_default();
            entry.push_str(&pub_uses(&text));
            for (at, _) in text.match_indices("pub mod ") {
                let line_start = text[..at].rfind('\n').map_or(0, |i| i + 1);
                if text[line_start..at].trim().is_empty() {
                    pub_mods.push((top.clone(), ident_at(&text[at + 8..])));
                }
            }
        }
        read_described(&text, &top, file, &mut out.described);
        read_platform_impls(&text, "WebRender", &mut out.web);
        read_platform_impls(&text, "AndroidRender", &mut out.android);
        read_props(&text, &top, file, &mut out.props);
        if let Some(custom) = read_custom(&text, &modules, file) {
            out.custom.push(custom);
        }
        for (name, exempt) in pub_structs(&text) {
            structs.push((modules.clone(), name, file.clone(), exempt));
        }
        widget_impls.extend(widget_impls_of(&text));
    }
    for (modules, name, file, exempt) in structs {
        let top = modules.first().cloned().unwrap_or_default();
        let reexported = reexports
            .get(&top)
            .is_some_and(|uses| has_word(uses, &name));
        let in_pub_mod = modules
            .get(1)
            .is_some_and(|m| pub_mods.iter().any(|(t, p)| *t == top && p == m));
        if (reexported || in_pub_mod) && widget_impls.contains(&name) {
            out.widgets.push(PublicWidget { name, file, exempt });
        }
    }
    out.widgets
        .sort_by(|a, b| a.name.cmp(&b.name).then(a.file.cmp(&b.file)));
    out.widgets
        .dedup_by(|a, b| a.name == b.name && a.file == b.file);
    for (file, modules) in file_modules {
        let conditions: Vec<String> = (1..=modules.len())
            .filter_map(|depth| either(mod_gates.get(&modules[..depth])?))
            .flatten()
            .collect();
        if !conditions.is_empty() {
            out.gates.insert(file, conditions);
        }
    }
    out.files = files;
    Ok(out)
}

/// The conditions a module declared by each of `declarations` is compiled under: none when one
/// declaration has none, else what any of them has.
fn either(declarations: &[Vec<String>]) -> Option<Vec<String>> {
    match declarations {
        [] => None,
        _ if declarations.iter().any(Vec::is_empty) => None,
        [one] => Some(one.clone()),
        several => {
            let each: Vec<String> = several
                .iter()
                .map(|conditions| format!("all({})", conditions.join(", ")))
                .collect();
            Some(vec![format!("any({})", each.join(", "))])
        }
    }
}

/// Each file module the text declares (`mod name;`), with the conditions of the `cfg` attributes
/// just above it, none when it has none.
fn declared_mods(text: &str) -> Vec<(String, Vec<String>)> {
    let lines: Vec<&str> = text.lines().collect();
    let mut out = Vec::new();
    for (at, line) in lines.iter().enumerate() {
        let line = line.trim();
        let declared = line
            .strip_prefix("pub ")
            .or_else(|| line.strip_prefix("pub(crate) "))
            .or_else(|| line.strip_prefix("pub(super) "))
            .unwrap_or(line);
        let Some(name) = declared
            .strip_prefix("mod ")
            .and_then(|rest| rest.strip_suffix(';'))
        else {
            continue;
        };
        let conditions: Vec<String> = lines[..at]
            .iter()
            .rev()
            .map(|above| above.trim())
            .take_while(|above| above.starts_with("#["))
            .filter_map(|above| above.strip_prefix("#[cfg(")?.strip_suffix(")]"))
            .map(str::to_owned)
            .collect();
        out.push((name.trim().to_owned(), conditions));
    }
    out
}

/// The attribute that compiles a generated line only where the file it names is compiled.
fn gate_of(scan: &Scan, file: &Path) -> String {
    scan.gates
        .get(file)
        .map(|conditions| format!("#[cfg(all({}))]\n", conditions.join(", ")))
        .unwrap_or_default()
}

fn walk(dir: &Path, out: &mut Vec<PathBuf>) -> std::io::Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let path = entry?.path();
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default()
            .to_owned();
        if path.is_dir() {
            if name != "tests" && name != "testing" {
                walk(&path, out)?;
            }
        } else if path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("rs"))
            && name != "tests.rs"
            && !name.ends_with("_tests.rs")
        {
            out.push(path);
        }
    }
    Ok(())
}

/// `widget/card/component.rs` is `["widget", "card", "component"]`; `widget/mod.rs` and
/// `widget.rs` are `["widget"]`.
fn module_path(rel: &Path) -> Vec<String> {
    let mut parts: Vec<String> = rel
        .components()
        .filter_map(|c| c.as_os_str().to_str().map(str::to_owned))
        .collect();
    if let Some(last) = parts.pop() {
        let stem = last.trim_end_matches(".rs").to_owned();
        if stem != "mod" && stem != "lib" {
            parts.push(stem);
        }
    }
    parts
}

fn is_top_module_file(rel: &Path) -> bool {
    match rel.components().count() {
        1 => true,
        2 => rel.file_name().is_some_and(|n| n == "mod.rs"),
        _ => false,
    }
}

/// The text with its `//` comments blanked (doc comments hold examples, not declarations).
/// String literals are kept as they are; a `//` inside one is rare enough in this crate that
/// the line's rest is taken as a comment.
fn without_comments(text: &str) -> String {
    text.lines()
        .map(|line| match line.find("//") {
            Some(at) if !line[..at].contains('"') => &line[..at],
            _ => line,
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// The text without its `#[cfg(test)]` items: a module's braces, or one item up to its `;`/`}`.
fn without_tests(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find("#[cfg(test)]") {
        out.push_str(&rest[..at]);
        let after = &rest[at..];
        let Some(open) = after.find(['{', ';']) else {
            rest = "";
            break;
        };
        if after.as_bytes()[open] == b';' {
            rest = &after[open + 1..];
            continue;
        }
        let mut depth = 0usize;
        let mut end = after.len();
        for (i, c) in after[open..].char_indices() {
            match c {
                '{' => depth += 1,
                '}' => {
                    depth -= 1;
                    if depth == 0 {
                        end = open + i + 1;
                        break;
                    }
                }
                _ => {}
            }
        }
        rest = &after[end..];
    }
    out.push_str(rest);
    out
}

fn pub_uses(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(at) = rest.find("pub use ") {
        let after = &rest[at..];
        let end = after.find(';').unwrap_or(after.len());
        out.push_str(&after[..end]);
        out.push('\n');
        rest = &after[end..];
    }
    out
}

fn is_ident_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

fn has_word(text: &str, word: &str) -> bool {
    text.match_indices(word).any(|(at, _)| {
        let before = text[..at].chars().next_back();
        let after = text[at + word.len()..].chars().next();
        !before.is_some_and(is_ident_char) && !after.is_some_and(is_ident_char)
    })
}

fn ident_at(text: &str) -> String {
    text.trim_start()
        .chars()
        .take_while(|c| is_ident_char(*c))
        .collect()
}

/// The type an impl header names after `for`, up to its `{`: `Card`, `Foo<Bar>`.
fn type_after_for(header: &str) -> Option<String> {
    let at = header.rfind(" for ")?;
    Some(header[at + 5..].trim().to_owned())
}

/// Each `impl ... <trait> for T {` of the text: (header, body).
fn impls_of<'a>(text: &'a str, tr: &str) -> Vec<(&'a str, &'a str)> {
    let mut out = Vec::new();
    for (at, _) in text.match_indices("impl") {
        let before = text[..at].chars().next_back();
        if before.is_some_and(is_ident_char) {
            continue;
        }
        let after = &text[at..];
        let Some(open) = after.find(['{', ';']) else {
            continue;
        };
        let header = &after[..open];
        if !header.contains(" for ") {
            continue;
        }
        let Some(for_at) = header.rfind(" for ") else {
            continue;
        };
        let trait_part = header[..for_at].trim_end();
        let named = trait_part
            .rsplit([' ', ':', '>'])
            .next()
            .unwrap_or_default();
        if named != tr {
            continue;
        }
        let body_end = after[open..]
            .find("\n}")
            .map_or(after.len(), |e| open + e + 2);
        out.push((header, &after[open..body_end]));
    }
    out
}

fn read_platform_impls(text: &str, trait_name: &str, out: &mut Vec<String>) {
    for (header, _) in impls_of(text, trait_name) {
        if let Some(widget) = type_after_for(header) {
            let short = widget
                .rsplit("::")
                .next()
                .unwrap_or(&widget)
                .trim()
                .to_owned();
            if !short.is_empty() && !out.contains(&short) {
                out.push(short);
            }
        }
    }
}

fn read_described(text: &str, top: &str, file: &Path, out: &mut Vec<DescribedWidget>) {
    for (header, body) in impls_of(text, "Described") {
        let Some(widget) = type_after_for(header) else {
            continue;
        };
        let Some(at) = body.find("type Props") else {
            continue;
        };
        let props = body[at..]
            .split_once('=')
            .map(|(_, rhs)| rhs.split(';').next().unwrap_or_default().trim().to_owned())
            .unwrap_or_default();
        let props = props.rsplit("::").next().unwrap_or_default().to_owned();
        out.push(DescribedWidget {
            top: top.to_owned(),
            widget,
            props,
            file: file.to_owned(),
        });
    }
}

fn read_props(text: &str, top: &str, file: &Path, out: &mut Vec<Props>) {
    for (at, _) in text.match_indices("#[derive(") {
        let after = &text[at..];
        let Some(close) = after.find(")]") else {
            continue;
        };
        let derives = &after[..close];
        if !derives
            .split([',', '(', ' '])
            .any(|d| d.trim() == "Component")
        {
            continue;
        }
        let Some(item) = after.find("struct ") else {
            continue;
        };
        let name = ident_at(&after[item + 7..]);
        out.push(Props {
            top: top.to_owned(),
            name,
            component: component_name_of(&after[..item]),
            file: file.to_owned(),
        });
    }
}

/// The `name = ".."` of the `#[component(..)]` among the attributes just above an item, given
/// the text before it (back to the end of the item before), when it sets one.
fn component_name_of(before: &str) -> Option<String> {
    let item_start = blank_strings(before)
        .trim_end()
        .rfind(['}', ';', '{'])
        .map_or(0, |i| i + 1);
    let attrs = &before[item_start..];
    let open = attrs.find("#[component(")? + "#[component(".len();
    let args = &attrs[open..];
    let at = args.find("name")?;
    let rest = args[at + "name".len()..].trim_start();
    let rest = rest.strip_prefix('=')?.trim_start();
    let rest = rest.strip_prefix('"')?;
    Some(rest[..rest.find('"')?].to_owned())
}

fn read_custom(text: &str, modules: &[String], file: &Path) -> Option<CustomEntry> {
    let at = text.find("pub fn entry() -> component::Entry")?;
    let body = &text[at..];
    let props = body
        .match_indices("::NAME")
        .map(|(i, _)| {
            body[..i]
                .chars()
                .rev()
                .take_while(|c| is_ident_char(*c))
                .collect::<String>()
                .chars()
                .rev()
                .collect()
        })
        .collect();
    Some(CustomEntry {
        module: modules.join("::"),
        props,
        file: file.to_owned(),
    })
}

/// The text with what its string literals hold blanked, each byte kept in its place.
fn blank_strings(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut inside = false;
    let mut escaped = false;
    for c in text.chars() {
        if inside {
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == '"' {
                inside = false;
                out.push(c);
                continue;
            }
            for _ in 0..c.len_utf8() {
                out.push(' ');
            }
        } else {
            if c == '"' {
                inside = true;
            }
            out.push(c);
        }
    }
    out
}

/// Each `pub struct X` of the text, and the `#[not_a_component(kind, "why")]` among the
/// attributes above it (back to the end of the item before).
fn pub_structs(text: &str) -> Vec<(String, Option<(String, String)>)> {
    let mut out = Vec::new();
    for (at, _) in text.match_indices("pub struct ") {
        let line_start = text[..at].rfind('\n').map_or(0, |i| i + 1);
        if !text[line_start..at].trim().is_empty() {
            continue;
        }
        let name = ident_at(&text[at + 11..]);
        let above = &text[..line_start];
        // The item before ends at a `}`, `;` or `{` outside a string (a reason may hold one).
        let item_start = blank_strings(above)
            .trim_end()
            .rfind(['}', ';', '{'])
            .map_or(0, |i| i + 1);
        let attrs = &above[item_start..];
        // `#[not_a_component(..)]`, or by its path: `#[crate::component::not_a_component(..)]`.
        let exempt = attrs.find("not_a_component(").map(|open| {
            let args = &attrs[open + "not_a_component(".len()..];
            let kind = ident_at(args);
            let reason = args
                .find('"')
                .and_then(|q| {
                    let rest = &args[q + 1..];
                    rest.find('"').map(|close| rest[..close].to_owned())
                })
                .unwrap_or_default();
            (kind, reason)
        });
        out.push((name, exempt));
    }
    out
}

/// The types the text makes widgets: `impl Widget for X`, and `impl Decorator for X` (every
/// decorator is a widget).
fn widget_impls_of(text: &str) -> Vec<String> {
    impls_of(text, "Widget")
        .into_iter()
        .chain(impls_of(text, "Decorator"))
        .filter_map(|(header, _)| type_after_for(header))
        .map(|ty| ident_at(ty.rsplit("::").next().unwrap_or_default()))
        .collect()
}

/// Where a crate's described widgets are named from: its top modules re-export them (the toolkit's
/// `widget`), or its root does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Exports {
    TopModules,
    Root,
}

/// A widget crate's build script: scan its sources, tell cargo what to rebuild on, and write the
/// crate's set of described widgets to `OUT_DIR/component_registry.rs`, which its `lib.rs`
/// includes. One line in the crate:
///
/// ```ignore
/// fn main() -> Result<(), Box<dyn std::error::Error>> {
///     tilo_component_scan::build(std::path::Path::new("src"), tilo_component_scan::Exports::Root)
/// }
/// ```
///
/// `exports` says whether each widget is re-exported at the crate root (a crate of widgets above
/// the toolkit) or through its top module (the toolkit itself).
pub fn build(src: &Path, exports: Exports) -> Result<(), Box<dyn std::error::Error>> {
    let scan = scan(src)?;
    // Each source the scan read, not the directory: an edit to a test does not rebuild the crate.
    for file in &scan.files {
        println!("cargo::rerun-if-changed={}", file.display());
    }
    let output =
        std::path::PathBuf::from(std::env::var_os("OUT_DIR").ok_or("missing build output")?);
    std::fs::write(
        output.join("component_registry.rs"),
        registry_source(&scan, "::tilo_ui_base", exports),
    )?;
    Ok(())
}

/// The source of a crate's set of described widgets (`component::Set`): `generated_entries()` and
/// `GENERATED_PARTS`, naming the toolkit's component module through `toolkit` (`crate` in the
/// toolkit itself, `::tilo_ui` in a crate of widgets above it).
pub fn registry_source(scan: &Scan, toolkit: &str, exports: Exports) -> String {
    let path = |top: &str, name: &str| {
        if top.is_empty() || exports == Exports::Root {
            format!("crate::{name}")
        } else {
            format!("crate::{top}::{name}")
        }
    };
    let mut entries: Vec<(PathBuf, String)> = scan
        .described
        .iter()
        .map(|d| {
            let ty_path = path(&d.top, &d.widget);
            let mut expr = format!("{toolkit}::component::entry::<{ty_path}>()");
            if scan.has_web(&d.widget) {
                let _ = write!(expr, ".with_web::<{ty_path}>()");
            }
            if scan.has_android(&d.widget) {
                let _ = write!(expr, ".with_android::<{ty_path}>()");
            }
            (d.file.clone(), expr)
        })
        .chain(
            scan.custom
                .iter()
                .map(|c| (c.file.clone(), format!("{}::entry()", path("", &c.module)))),
        )
        .collect();
    let gate = |file: &Path, line: &str| {
        format!("{}{line}", gate_of(scan, file).replace('\n', "\n        "))
    };
    entries.sort();
    let parts = scan.parts();
    let mut out = String::from(
        "// Generated by the build script from the crate's sources (tilo-component-scan).\n",
    );
    out.push_str("/// Every described widget's entry, in source order.\n");
    let _ = writeln!(
        out,
        "fn generated_entries() -> Vec<{toolkit}::component::Entry> {{\n    vec!["
    );
    for (file, entry) in &entries {
        out.push_str("        ");
        out.push_str(&gate(file, entry));
        out.push_str(",\n");
    }
    out.push_str("    ]\n}\n\n");
    out.push_str("/// The components that stand only in a slot of another, in source order.\n");
    let _ = writeln!(
        out,
        "const GENERATED_PARTS: &[fn() -> {toolkit}::component::Description] = &["
    );
    for p in parts {
        let _ = writeln!(
            out,
            "    {}{},",
            gate_of(scan, &p.file).replace('\n', "\n    "),
            format_args!(
                "<{} as {toolkit}::component::Component>::describe",
                path(&p.top, &p.name)
            )
        );
    }
    out.push_str("];\n");
    out
}

#[cfg(test)]
mod tests {
    /// A module declared twice, privately without a feature and publicly with it, is compiled
    /// either way: its components are registered in every build, not only the feature's.
    #[test]
    fn a_module_declared_under_two_cfgs_is_registered_under_either() {
        let src = std::env::temp_dir().join(format!("component-scan-{}", std::process::id()));
        let widget = src.join("widget");
        std::fs::create_dir_all(&widget).unwrap();
        std::fs::write(src.join("lib.rs"), "pub mod widget;\n").unwrap();
        std::fs::write(
            widget.join("mod.rs"),
            "#[cfg(not(feature = \"t\"))]\nmod panel;\n#[cfg(feature = \"t\")]\npub mod panel;\n\
             #[cfg(feature = \"m\")]\nmod history;\nmod plain;\n",
        )
        .unwrap();
        for file in ["panel.rs", "history.rs", "plain.rs"] {
            std::fs::write(widget.join(file), "").unwrap();
        }
        let scan = super::scan(&src).unwrap();
        std::fs::remove_dir_all(&src).unwrap();
        let gate = |file: &str| scan.gates.get(&widget.join(file)).cloned();
        assert_eq!(
            gate("panel.rs"),
            Some(vec![
                "any(all(not(feature = \"t\")), all(feature = \"t\"))".to_owned()
            ])
        );
        assert_eq!(gate("history.rs"), Some(vec!["feature = \"m\"".to_owned()]));
        assert_eq!(gate("plain.rs"), None);
    }
}
