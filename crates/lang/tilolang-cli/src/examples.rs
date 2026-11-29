//! The example apps under `examples/apps/`: what `tilolang examples` lists and
//! `tilolang new NAME --from-example EXAMPLE` copies.
//!
//! Each example is a tilolang package teaching one idea. Its files are embedded here, so the
//! tool lists, prints and copies them without a checkout.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

#[derive(Debug)]
pub struct Example {
    /// The name `--from-example` takes, and the directory under `examples/apps/`.
    pub name: &'static str,
    pub concept: &'static str,
    pub summary: &'static str,
    /// Every file of the example, by path relative to its directory.
    pub files: &'static [(&'static str, &'static str)],
}

macro_rules! example_files {
    ($name:literal $(, $file:literal)* $(,)?) => {
        &[
            ("app.tl", include_str!(concat!("../../../../examples/apps/", $name, "/app.tl"))),
            ("app.ids", include_str!(concat!("../../../../examples/apps/", $name, "/app.ids"))),
            ("README.md", include_str!(concat!("../../../../examples/apps/", $name, "/README.md"))),
            $(($file, include_str!(concat!("../../../../examples/apps/", $name, "/", $file))),)*
        ]
    };
}

pub const ALL: &[Example] = &[
    Example {
        name: "counter",
        concept: "resources and actions",
        summary: "A number changed only by actions that refuse what would pass its limit, with undo, a reset Undo takes back and a viewer role.",
        files: example_files!("counter"),
    },
    Example {
        name: "bound-controls",
        concept: "bound controls",
        summary: "Text, toggle, number, slider and dropdown controls, each bound to a resource field.",
        files: example_files!("bound-controls"),
    },
    Example {
        name: "virtual-list",
        concept: "lists and virtualization",
        summary: "A hundred-million-row list that builds only the rows in view, with variable heights and row buttons.",
        files: example_files!("virtual-list"),
    },
    Example {
        name: "data-table",
        concept: "tables",
        summary: "Text and widget columns over a sparse table, row selection and actions from cells.",
        files: example_files!("data-table"),
    },
    Example {
        name: "tree-browser",
        concept: "navigation and master-detail",
        summary: "A tree picks a section, a detail pane edits it, and compact windows switch panes.",
        files: example_files!("tree-browser"),
    },
    Example {
        name: "background-task",
        concept: "background jobs",
        summary: "A cancellable count run in batches as a job of the app's own action, started by a button or any caller.",
        files: example_files!("background-task"),
    },
    Example {
        name: "shared-checklist",
        concept: "collaboration and undo",
        summary: "A checklist whose tests edit two replicas concurrently and show what merges, and what undo takes back.",
        files: example_files!("shared-checklist"),
    },
    Example {
        name: "localized",
        concept: "localization",
        summary: "English and German words with arguments and plurals, switched live and checked with the pseudo-locale.",
        files: example_files!("localized", "locales/de-DE.ftl"),
    },
    Example {
        name: "graph-screens",
        concept: "places and components",
        summary: "Places a window, a link and an agent open alike, a component view composed into them, and controls bound to the resource.",
        files: example_files!("graph-screens"),
    },
    Example {
        name: "qr-code",
        concept: "generated visuals",
        summary: "A QR code drawn from resource text, described for screen readers, empty until there is a payload.",
        files: example_files!("qr-code"),
    },
];

impl Example {
    /// The example called `name`.
    #[must_use]
    pub fn named(name: &str) -> Option<&'static Self> {
        ALL.iter().find(|example| example.name == name)
    }

    #[must_use]
    pub fn path(&self) -> String {
        format!("examples/apps/{}", self.name)
    }

    /// The app id its `app` header declares.
    #[must_use]
    pub fn app_id(&self) -> String {
        format!("so.tilo.example.{}", self.name)
    }

    fn file(&self, path: &str) -> Option<&'static str> {
        self.files
            .iter()
            .find(|(embedded, _)| *embedded == path)
            .map(|(_, source)| *source)
    }

    fn to_json(&self) -> serde_json::Value {
        serde_json::json!({
            "name": self.name,
            "concept": self.concept,
            "summary": self.summary,
            "path": self.path(),
        })
    }
}

/// The example called `name`, or an error listing them.
///
/// # Errors
/// No example is called `name`.
pub fn find(name: &str) -> Result<&'static Example, String> {
    Example::named(name).ok_or_else(|| {
        let names = ALL
            .iter()
            .map(|example| example.name)
            .collect::<Vec<_>>()
            .join(", ");
        format!("there is no example called {name:?}; the examples are {names}")
    })
}

/// Every example, as `tilolang examples --json` reports them.
#[must_use]
pub fn examples_json() -> serde_json::Value {
    serde_json::Value::Array(ALL.iter().map(Example::to_json).collect())
}

/// One example, optionally with one of its embedded files. No checkout is needed.
///
/// # Errors
/// No example is called `name`, or it has no file `file`.
pub fn details(name: &str, file: Option<&str>) -> Result<serde_json::Value, String> {
    let example = find(name)?;
    let mut result = serde_json::Map::from_iter([
        ("example".into(), example.to_json()),
        (
            "create_command".into(),
            serde_json::json!(format!("tilolang new NAME --from-example {name}")),
        ),
    ]);
    let paths = || {
        example
            .files
            .iter()
            .map(|(path, _)| *path)
            .collect::<Vec<_>>()
    };
    if let Some(path) = file {
        let content = example.file(path).ok_or_else(|| {
            format!(
                "the {name} example has no embedded file {path:?}; choose one of: {}",
                paths().join(", ")
            )
        })?;
        result.insert("file".into(), serde_json::json!(path));
        result.insert("content".into(), serde_json::json!(content));
    } else {
        result.insert("files".into(), serde_json::json!(paths()));
    }
    Ok(serde_json::Value::Object(result))
}

/// A new package at `dir` made from `example`, as `app_id` called `title`: the example's sources
/// with its `app` header renamed, a README headed with the title, ids of its own (an app shares
/// no declaration id with another), and its translations keyed by those ids. Answers the files
/// it wrote.
///
/// # Errors
/// `dir` already holds files, a file cannot be written, or the package does not compile.
pub fn create(
    example: &Example,
    dir: &Path,
    app_id: &str,
    title: &str,
) -> Result<Vec<PathBuf>, String> {
    if std::fs::read_dir(dir).is_ok_and(|mut entries| entries.next().is_some()) {
        return Err(format!(
            "{} already holds files; choose an empty or new directory",
            dir.display()
        ));
    }
    let mut written = Vec::new();
    let mut write = |path: &str, text: &str| write_file(dir, path, text, &mut written);
    for (path, source) in example.files {
        match *path {
            // Drawn fresh below.
            "app.ids" => {}
            "app.tl" => write(
                path,
                &renamed_header(source, &example.app_id(), app_id, title)?,
            )?,
            "README.md" => write(path, &retitled_readme(source, title))?,
            // Translations are written once the ids they are keyed by are.
            path if is_catalogue(path) => {}
            _ => write(path, source)?,
        }
    }
    let (built, _) = crate::compile(dir, &[], &mut tilolang::OsEntropy::default())
        .map_err(|error| error.to_string())?;
    let package = built
        .iter()
        .find(|package| package.dir == dir)
        .ok_or_else(|| format!("{}: the package did not compile", dir.display()))?;
    tilolang::source::write_ids(package)?;
    written.push(PathBuf::from("app.ids"));
    let ids = std::fs::read_to_string(dir.join("app.ids"))
        .map_err(|e| format!("{}: {e}", dir.join("app.ids").display()))?;
    let renames = id_renames(
        example.file("app.ids").unwrap_or_default(),
        &ids,
        (&example.app_id(), app_id),
    );
    for (path, source) in example.files {
        if is_catalogue(path) {
            write_file(
                dir,
                path,
                &rekeyed_catalogue(source, &renames),
                &mut written,
            )?;
        }
    }
    Ok(written)
}

/// Writes `text` to `path` inside `dir`, making its folders, and records it in `written`.
fn write_file(
    dir: &Path,
    path: &str,
    text: &str,
    written: &mut Vec<PathBuf>,
) -> Result<(), String> {
    let at = dir.join(path);
    if let Some(parent) = at.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    std::fs::write(&at, text).map_err(|e| format!("{}: {e}", at.display()))?;
    written.push(PathBuf::from(path));
    Ok(())
}

/// `source` with its `app OLD "Title"` header naming `app_id` and `title` instead.
fn renamed_header(source: &str, old: &str, app_id: &str, title: &str) -> Result<String, String> {
    let prefix = format!("app {old} ");
    let mut renamed = false;
    let text = source
        .split_inclusive('\n')
        .map(|line| match line.strip_prefix(&prefix) {
            Some(rest) if !renamed => {
                renamed = true;
                // What follows the title (`(icon: ...)`) stays the example's.
                let after = rest
                    .strip_prefix('"')
                    .and_then(|rest| rest.split_once('"'))
                    .map_or("\n", |(_, after)| after);
                format!("app {app_id} {title:?}{after}")
            }
            _ => line.to_owned(),
        })
        .collect::<String>();
    if renamed {
        Ok(text)
    } else {
        Err(format!("the example declares no `{prefix}...` header"))
    }
}

fn retitled_readme(source: &str, title: &str) -> String {
    match source.split_once('\n') {
        Some((heading, rest)) if heading.starts_with("# ") => format!("# {title}\n{rest}"),
        _ => source.to_owned(),
    }
}

/// Each catalogue key part of the example's (its ids, its app id's key) and what it is in the
/// new package, from the two ids locks (`name = id` lines).
fn id_renames(old: &str, new: &str, (old_app, new_app): (&str, &str)) -> BTreeMap<String, String> {
    let entries = |lock: &str| -> BTreeMap<String, String> {
        lock.lines()
            .filter(|line| !line.starts_with('#'))
            .filter_map(|line| line.rsplit_once(" = "))
            .map(|(name, id)| (name.to_owned(), id.trim().to_owned()))
            .collect()
    };
    let new = entries(new);
    let mut renames = entries(old)
        .into_iter()
        .filter_map(|(name, old)| Some((old, new.get(&name)?.clone())))
        .collect::<BTreeMap<_, _>>();
    renames.insert(old_app.replace('.', "-"), new_app.replace('.', "-"));
    renames
}

/// A catalogue whose keys name the new package's ids. Only keys change: a line's words stay.
fn rekeyed_catalogue(source: &str, renames: &BTreeMap<String, String>) -> String {
    let mut out = String::with_capacity(source.len());
    for line in source.split_inclusive('\n') {
        let Some(rest) = line.strip_prefix("d-") else {
            out.push_str(line);
            continue;
        };
        let end = rest
            .find(|c: char| !(c.is_ascii_alphanumeric() || c == '-'))
            .unwrap_or(rest.len());
        let (key, after) = rest.split_at(end);
        // The longest renamed part the key starts with: the app's own key or an id,
        // followed by nothing or a `-` suffix (`-filter-value`).
        let longest = renames
            .iter()
            .filter_map(|(was, now)| {
                let tail = key.strip_prefix(was.as_str())?;
                (tail.is_empty() || tail.starts_with('-')).then_some((was.len(), now, tail))
            })
            .max_by_key(|(length, _, _)| *length);
        out.push_str("d-");
        match longest {
            Some((_, now, tail)) => {
                out.push_str(now);
                out.push_str(tail);
            }
            None => out.push_str(key),
        }
        out.push_str(after);
    }
    out
}

/// Whether the package file at `path` is a translation catalogue (`locales/de-DE.ftl`).
fn is_catalogue(path: &str) -> bool {
    std::path::Path::new(path)
        .extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("ftl"))
}

#[cfg(test)]
#[allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "in a test these are the assertion"
)]
mod tests {
    use super::*;

    fn checkout() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..")
    }

    /// The catalogue lists exactly the directories under `examples/apps`, and each embeds every
    /// file its directory holds.
    #[test]
    fn the_catalogue_is_what_examples_apps_holds() {
        let root = checkout().join("examples/apps");
        let mut dirs = std::fs::read_dir(&root)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect::<Vec<_>>();
        dirs.sort();
        let mut listed = ALL.iter().map(|e| e.name.to_owned()).collect::<Vec<_>>();
        listed.sort();
        assert_eq!(dirs, listed);
        for example in ALL {
            let dir = root.join(example.name);
            let mut on_disk = Vec::new();
            let mut pending = vec![dir.clone()];
            while let Some(at) = pending.pop() {
                for entry in std::fs::read_dir(&at).unwrap() {
                    let path = entry.unwrap().path();
                    if path.is_dir() {
                        pending.push(path);
                    } else {
                        on_disk.push(path.strip_prefix(&dir).unwrap().display().to_string());
                    }
                }
            }
            on_disk.sort();
            let mut embedded = example
                .files
                .iter()
                .map(|(path, _)| (*path).to_owned())
                .collect::<Vec<_>>();
            embedded.sort();
            assert_eq!(on_disk, embedded, "{}", example.name);
            assert!(
                example
                    .file("app.tl")
                    .unwrap()
                    .contains(&format!("app {} ", example.app_id())),
                "{}",
                example.name
            );
        }
    }

    #[test]
    fn every_example_is_indexed() {
        let index = std::fs::read_to_string(checkout().join("examples/README.md")).unwrap();
        for example in ALL {
            let link = format!("[`{}`](apps/{}/)", example.name, example.name);
            assert!(index.contains(&link), "examples/README.md lists {link}");
        }
        assert_eq!(examples_json().as_array().map(Vec::len), Some(ALL.len()));
        assert!(find("list").is_err());
        let details = details("counter", Some("app.tl")).unwrap();
        assert!(
            details["content"]
                .as_str()
                .unwrap()
                .contains("app so.tilo.example.counter")
        );
        assert!(super::details("counter", Some("src/lib.rs")).is_err());
    }

    /// An app made from an example is that example under its own id, title and ids, and
    /// compiles; its translations follow its ids.
    #[test]
    fn an_app_from_an_example_is_renamed_and_compiles() {
        for example in ALL {
            let temp = tempfile::tempdir().unwrap();
            let dir = temp.path().join("my-app");
            let written = create(example, &dir, "local.dev.my-app", "My App")
                .unwrap_or_else(|error| panic!("{}: {error}", example.name));
            assert!(written.contains(&PathBuf::from("app.ids")), "{written:?}");
            let source = std::fs::read_to_string(dir.join("app.tl")).unwrap();
            assert!(
                source.starts_with("app local.dev.my-app \"My App\""),
                "{source}"
            );
            let readme = std::fs::read_to_string(dir.join("README.md")).unwrap();
            assert!(readme.starts_with("# My App\n"), "{readme}");
            let ids = std::fs::read_to_string(dir.join("app.ids")).unwrap();
            let old = example.file("app.ids").unwrap();
            let shared = ids
                .lines()
                .filter(|line| !line.starts_with('#') && old.lines().any(|o| o == *line))
                .collect::<Vec<_>>();
            assert!(shared.is_empty(), "{}: ids shared {shared:?}", example.name);
            for (path, catalogue) in example.files {
                if !is_catalogue(path) {
                    continue;
                }
                let copied = std::fs::read_to_string(dir.join(path)).unwrap();
                let renames = id_renames(old, &ids, (&example.app_id(), "local.dev.my-app"));
                for (from, to) in &renames {
                    let key = format!("\nd-{from}");
                    if catalogue.contains(&key) {
                        assert!(!copied.contains(&key), "{path}: {from} kept");
                        assert!(
                            copied.contains(&format!("\nd-{to}")),
                            "{path}: {to} missing"
                        );
                    }
                }
            }
            // A directory that already holds an app is never written over.
            assert!(create(example, &dir, "local.dev.again", "Again").is_err());
        }
    }

    #[test]
    fn a_catalogue_key_follows_the_longest_renamed_part() {
        let renames = BTreeMap::from([
            (
                "so-tilo-example-counter".to_owned(),
                "local-dev-x".to_owned(),
            ),
            ("k3o4eblu".to_owned(), "aaaaaaaa".to_owned()),
        ]);
        let text = "# note\nd-so-tilo-example-counter = Zähler\nd-k3o4eblu = Zähler\n    .doc = d-k3o4eblu\nd-k3o4eblu-filter-value = Wert\nd-k3o4ebluz = other\n";
        assert_eq!(
            rekeyed_catalogue(text, &renames),
            "# note\nd-local-dev-x = Zähler\nd-aaaaaaaa = Zähler\n    .doc = d-k3o4eblu\nd-aaaaaaaa-filter-value = Wert\nd-k3o4ebluz = other\n"
        );
    }
}
