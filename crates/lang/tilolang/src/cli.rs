//! The compiler's commands, which the language's tool runs: `check`, `fmt` and `ids`.
//!
//! A person types them as `tilolang check`, `tilolang fmt` and `tilolang ids`
//! (`crates/lang/tilolang-cli`). `tilolang build` compiles a package into a signed Tilo app, its
//! payload holding the compiled module.

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Duration;

use crate::diag::{Diagnostic, diagnostics_json};
use crate::ids::{OsEntropy, SeededEntropy};
use crate::meta::PackageMeta;
use crate::package::parse_package_files;
use crate::print::print_file;
use crate::source::{
    BuildError, BuiltPackage, PackageSource, Stamp, apps_of, compile_package,
    dependency_order_with, ids_current, read_ids, search_of, write_ids,
};

/// Finds the published packages that are no tilolang package directory among the directories imports
/// are looked for in: native apps, by the catalogue entries they publish. The language's tool passes
/// one ([`main_with`]); the compiler alone knows tilolang packages only.
pub type Published = fn(&[PathBuf]) -> Result<Vec<PackageMeta>, String>;

pub const USAGE: &str = "usage:
  tilolang check [dir] [--json] [--watch] [--write-ids] [--path <dir>]...
  tilolang catalogue [dir] [--path <dir>]...
  tilolang fmt [dir] [--check]
  tilolang ids [dir] [--rename <old> <new>]

[dir] is a package directory (default: the current directory). Every .tl file in it is part of
the package. `use` imports are found among the package's sibling directories and in each
--path, which names a package directory or a directory of packages. `check` fails while the
package's ids lock (app.ids) is out of date and says what changed; --write-ids writes it.
`catalogue` prints the source catalogue the build writes from the package's sources.
`tilolang build` compiles the package into a signed Tilo app.";

#[derive(Debug, Default)]
#[allow(
    clippy::struct_excessive_bools,
    reason = "each is one command-line flag, independent of the others"
)]
struct Options {
    dir: Option<PathBuf>,
    json: bool,
    watch: bool,
    check: bool,
    write_ids: bool,
    search: Vec<PathBuf>,
    rename: Option<(String, String)>,
    published: Option<Published>,
}

fn parse_options(args: &[String]) -> Result<Options, String> {
    let mut o = Options::default();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--json" => o.json = true,
            "--watch" => o.watch = true,
            "--check" => o.check = true,
            "--write-ids" => o.write_ids = true,
            "--path" => o
                .search
                .push(PathBuf::from(it.next().ok_or("--path needs a directory")?)),
            "--rename" => {
                let old = it.next().ok_or("--rename needs the old and the new name")?;
                let new = it.next().ok_or("--rename needs the old and the new name")?;
                o.rename = Some((old.clone(), new.clone()));
            }
            other if other.starts_with("--") => return Err(format!("unknown option `{other}`")),
            other => {
                if o.dir.is_some() {
                    return Err(format!("one package directory, not also `{other}`"));
                }
                o.dir = Some(PathBuf::from(other));
            }
        }
    }
    Ok(o)
}

fn report(diags: &[Diagnostic], json: bool) {
    if json {
        println!("{}", diagnostics_json(diags));
    } else {
        for d in diags {
            eprintln!("{}", d.render("app.tl"));
        }
    }
}

/// The metadata `dir`'s imports may name besides package directories: what the tool's `published`
/// finds (native apps and the platform's packages).
fn published(dir: &Path, o: &Options) -> Result<Vec<PackageMeta>, String> {
    match o.published {
        Some(published) => published(&search_of(dir, &o.search)),
        None => Ok(Vec::new()),
    }
}

fn build_all(
    dir: &Path,
    o: &Options,
    entropy: &mut dyn crate::ids::Entropy,
) -> Result<Vec<BuiltPackage>, BuildError> {
    let extra = published(dir, o).map_err(BuildError::Read)?;
    compile_package(dir, &o.search, &extra, entropy)
}

fn failed(error: BuildError, json: bool) -> Result<bool, String> {
    match error {
        BuildError::Read(message) => Err(message),
        BuildError::Diagnostics { diags, .. } => {
            report(&diags, json);
            Ok(false)
        }
    }
}

fn check_once(dir: &Path, o: &Options) -> Result<bool, String> {
    // Ids written to a lock are drawn at random, so two packages never share one; a check that writes
    // nothing draws them reproducibly.
    let built = if o.write_ids {
        build_all(dir, o, &mut OsEntropy::default())
    } else {
        build_all(dir, o, &mut SeededEntropy(0))
    };
    match built {
        Ok(built) => {
            if o.json {
                println!("[]");
            }
            let mut current = true;
            // Reports read a build whose ids come from the committed lock and, for a message the
            // lock lacks, from a fixed seed: what a check reports depends on the committed files
            // alone, so two runs — and two devices — say the same. What is written to the lock
            // below is minted at random, so two packages never share one.
            let seeded;
            let reported: &[BuiltPackage] = if o.write_ids {
                seeded = build_all(dir, o, &mut SeededEntropy(0)).ok();
                seeded.as_deref().unwrap_or(&built)
            } else {
                &built
            };
            for b in reported {
                // What the compiler writes into the catalogue is what a screen reader says: a name written as
                // an identifier is read out one letter at a time.
                for (name, words) in crate::messages::views_named_as_code(&b.compiled.meta) {
                    eprintln!(
                        "{}: `{name}` is called \"{words}\", which reads as code rather than as words; name it in words",
                        b.dir.display()
                    );
                    current = false;
                }
                let source = crate::source::catalogue(b);
                for (locale, text) in crate::source::read_locales(&b.dir)? {
                    if locale == crate::messages::SOURCE_LOCALE {
                        continue;
                    }
                    let stale =
                        crate::messages::stale_keys_for(&b.compiled.meta.app, &source, &text);
                    if !stale.is_empty() {
                        eprintln!(
                            "{}: locales/{locale}.ftl translates words the source does not have: {}; translate the words under the message's key and remove these",
                            b.dir.display(),
                            stale.join(", ")
                        );
                        current = false;
                    }
                    let mismatches = crate::messages::mismatched_variables(&source, &text);
                    if !mismatches.is_empty() {
                        eprintln!(
                            "warning: {}: locales/{locale}.ftl has placeholder variable mismatches: {}; keep the same {{ $var }} names as the source",
                            b.dir.display(),
                            mismatches.join(", ")
                        );
                    }
                }
            }
            if o.write_ids {
                for b in &built {
                    let changes = lock_changes(b);
                    if write_ids(b)? {
                        if changes.is_empty() {
                            eprintln!(
                                "{}: the ids lock updated: its entries in the order the tool writes them",
                                b.dir.display()
                            );
                        } else {
                            explain(b, &changes, "updated");
                        }
                    }
                }
            } else {
                for b in &built {
                    let changes = lock_changes(b);
                    if changes.is_empty() && ids_current(b) {
                        continue;
                    }
                    if changes.is_empty() {
                        // The same entries, written another way (out of the tool's order): a build would rewrite the
                        // file, so the lock is not what the sources say it is.
                        eprintln!(
                            "{}: the ids lock is not what the tool writes (its entries in another order); write it with `tilolang check --write-ids`, and commit it with the sources",
                            b.dir.display()
                        );
                    } else {
                        explain(b, &changes, "is out of date");
                        eprintln!(
                            "  write it with `tilolang check --write-ids`, and commit it with the sources"
                        );
                    }
                    current = false;
                }
            }
            for b in &built {
                for (id, name, other) in ids_held_elsewhere(b) {
                    eprintln!(
                        "{}: id `{id}` of `{name}` is also {other}'s; packages load together, so remove its line from app.ids, write a fresh one with `tilolang check --write-ids`, and move its translations to the new key",
                        b.dir.display()
                    );
                    current = false;
                }
            }
            Ok(current)
        }
        Err(error) => failed(error, o.json),
    }
}

/// The ids of `b`'s lock that another package already holds: the standard library's, or a
/// package's beside it. Packages load into one registry, which refuses an id declared twice, so a
/// lock drawn from a fixed seed (every package drawing the same ids) fails here rather than when
/// a device loads the two together.
fn ids_held_elsewhere(b: &BuiltPackage) -> Vec<(String, String, String)> {
    let library = crate::stdlib::compiled();
    let mut held: std::collections::HashMap<String, String> =
        if library.meta.app == b.compiled.meta.app {
            std::collections::HashMap::new()
        } else {
            library
                .ids
                .entries()
                .map(|(_, id)| (id.to_owned(), "the standard library".to_owned()))
                .collect()
        };
    let siblings = b
        .dir
        .parent()
        .and_then(|parent| std::fs::read_dir(parent).ok())
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter(|dir| dir.is_dir() && *dir != b.dir);
    for dir in siblings {
        let Ok(lock) = crate::source::read_ids(&dir) else {
            continue;
        };
        for (_, id) in lock.entries() {
            held.entry(id.to_owned())
                .or_insert_with(|| dir.display().to_string());
        }
    }
    // The lock as committed: an id a check draws for a declaration the lock lacks yet is drawn
    // from a fixed seed and never written, so only what the lock holds can collide.
    let Ok(lock) = crate::source::read_ids(&b.dir) else {
        return Vec::new();
    };
    lock.entries()
        .filter_map(|(name, id)| {
            held.get(id)
                .map(|other| (id.to_owned(), name.to_owned(), other.clone()))
        })
        .collect()
}

fn lock_changes(b: &BuiltPackage) -> Vec<(char, String)> {
    let old = crate::source::read_ids(&b.dir).unwrap_or_default();
    let new = &b.compiled.ids;
    let mut out = Vec::new();
    for (name, _) in new.entries() {
        if old.get(name).is_none() {
            out.push(('+', name.to_owned()));
        }
    }
    for (name, _) in old.entries() {
        if new.get(name).is_none() {
            out.push(('-', name.to_owned()));
        }
    }
    out
}

fn explain(b: &BuiltPackage, changes: &[(char, String)], what: &str) {
    eprintln!("{}: the ids lock {what}:", b.dir.display());
    for (sign, name) in changes {
        let why = if *sign == '-' {
            "no longer declared; kept as retired, so its id is never reused"
        } else if name.ends_with(crate::ids::PRESENT_SUFFIX) {
            "the view that presents an action on its target (its `require`, `on:`, or a label or icon that follows the target)"
        } else if name.starts_with("scenario ") {
            "a scenario's hidden action"
        } else if name.contains('#') {
            "an anchor (`as name`)"
        } else if name.contains('.') && !name.contains('@') {
            "a field, case or view state"
        } else {
            "a declaration"
        };
        eprintln!("  {sign} {name}: {why}");
    }
}

fn check(dir: &Path, o: &Options) -> Result<bool, String> {
    if !o.watch {
        return check_once(dir, o);
    }
    let watched = published(dir, o)
        .and_then(|extra| dependency_order_with(dir, &o.search, &apps_of(&extra)))
        .unwrap_or_else(|_| vec![dir.to_path_buf()]);
    let mut last = Stamp::default();
    loop {
        let now = Stamp::of(&watched);
        if now != last {
            last = now;
            match check_once(dir, o) {
                Ok(true) if !o.json => eprintln!("{}: no errors", dir.display()),
                Ok(_) => {}
                Err(message) => eprintln!("{message}"),
            }
        }
        std::thread::sleep(Duration::from_millis(300));
    }
}

/// The canonical text of every file of the package in `dir`, beside the text it was read from.
pub struct Formatted {
    pub files: Vec<(String, String, String)>,
}

pub fn format_package(source: &PackageSource) -> Result<Formatted, Vec<Diagnostic>> {
    let parsed = parse_package_files(source)?;
    let mut out = Formatted { files: Vec::new() };
    for file in parsed {
        let old = source
            .files
            .iter()
            .find(|f| f.path == file.path)
            .map(|f| f.text.clone())
            .unwrap_or_default();
        let new = print_file(file.header.as_ref(), &file.items, &file.comments);
        out.files.push((file.path, old, new));
    }
    Ok(out)
}

fn fmt(dir: &Path, o: &Options) -> Result<bool, String> {
    let source = PackageSource::read_dir(dir)?;
    let formatted = match format_package(&source) {
        Ok(f) => f,
        Err(diags) => {
            report(&diags, false);
            return Ok(false);
        }
    };
    let mut ok = true;
    for (path, old, new) in &formatted.files {
        if old == new {
            continue;
        }
        if o.check {
            eprintln!(
                "{path}: not in canonical form: run `tilolang fmt {}`",
                dir.display()
            );
            ok = false;
        } else {
            std::fs::write(path, new).map_err(|e| format!("{path}: {e}"))?;
            eprintln!("{path}: formatted");
        }
    }
    Ok(ok)
}

/// Prints the source catalogue `dir`'s sources write: every word the package shows in its source
/// language, with the doc line that says what each is for. A translator, an agent or a check reads
/// it here; the build writes the same text into the package's module.
fn catalogue(dir: &Path, o: &Options) -> Result<bool, String> {
    let built = match build_all(dir, o, &mut SeededEntropy(0)) {
        Ok(built) => built,
        Err(error) => return failed(error, o.json),
    };
    for b in &built {
        if crate::source::same_dir(&b.dir, dir) {
            print!("{}", crate::source::catalogue(b));
            return Ok(true);
        }
    }
    Err(format!(
        "{}: no package stands here; `catalogue` prints one package's source catalogue",
        dir.display()
    ))
}

fn ids(dir: &Path, o: &Options) -> Result<bool, String> {
    let mut ids = read_ids(dir)?;
    if let Some((old, new)) = &o.rename {
        ids.rename(old, new).map_err(|e| e.to_string())?;
        std::fs::write(dir.join(crate::source::IDS_FILE), ids.to_text())
            .map_err(|e| e.to_string())?;
    } else {
        print!("{}", ids.to_text());
    }
    Ok(true)
}

pub fn main(args: &[String]) -> ExitCode {
    run(args, None)
}

/// [`main`], with imports also found among the packages `published` finds.
pub fn main_with(args: &[String], published: Published) -> ExitCode {
    run(args, Some(published))
}

fn run(args: &[String], published: Option<Published>) -> ExitCode {
    let result = (|| {
        let (cmd, rest) = args.split_first().ok_or(USAGE)?;
        if matches!(cmd.as_str(), "-h" | "--help" | "help")
            || rest
                .first()
                .is_some_and(|a| matches!(a.as_str(), "-h" | "--help"))
        {
            eprintln!("{USAGE}");
            return Ok(true);
        }
        let mut o = parse_options(rest)?;
        o.published = published;
        let dir = o.dir.clone().unwrap_or_else(|| PathBuf::from("."));
        match cmd.as_str() {
            "check" => check(&dir, &o),
            "fmt" => fmt(&dir, &o),
            "ids" => ids(&dir, &o),
            "catalogue" => catalogue(&dir, &o),
            _ => Err(USAGE.to_string()),
        }
    })();
    match result {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::from(1),
        Err(message) => {
            eprintln!("{message}");
            ExitCode::from(2)
        }
    }
}
