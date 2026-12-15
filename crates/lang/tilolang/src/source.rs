//! Package sources on disk: the `.tl` files of a package directory, the packages it imports found among
//! its siblings, and compiling them in dependency order.
//!
//! A package is a directory. Every `.tl` file directly in it belongs to the package's one module;
//! exactly one of them starts with the `app` header. The ids lock is one `app.ids` per package, next to
//! the sources.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use crate::ast::Item;
use crate::diag::Diagnostic;
use crate::diag::Span;
use crate::ids::{Entropy, IdsLock};
use crate::meta::PackageMeta;
use crate::package::{Compiled, compile_package_source_for};
use crate::parser::parse_file_at;

pub const IDS_FILE: &str = "app.ids";
pub const EXTENSION: &str = "tl";
/// The directory beside a package's sources that holds the files its views and its scenarios name
/// (`pkg:media/<name>`), such as a picture or a short sound.
pub const ASSETS_DIR: &str = "media";

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SourceFile {
    pub path: String,
    pub text: String,
}

/// A file a package ships beside its sources, under [`ASSETS_DIR`]: a picture, a sound or another
/// piece of data a view or a scenario names as `pkg:<name>`. `name` is its path from the package's
/// directory (`media/first-light.wav`), which is what the address names.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PackageAsset {
    pub name: String,
    pub bytes: Vec<u8>,
}

/// The source files of one package. Their order does not matter: the compiler reads them in path order.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PackageSource {
    pub files: Vec<SourceFile>,
    /// The package's catalogues, `(locale, Fluent text)`: every `locales/<locale>.ftl` beside its sources
    /// (i18n.md). They travel in the compiled module.
    pub locales: Vec<(String, String)>,
    /// The package's own files under [`ASSETS_DIR`], by the path an address names them by.
    pub assets: Vec<PackageAsset>,
}

impl PackageSource {
    #[must_use]
    pub fn new(files: impl IntoIterator<Item = (String, String)>) -> Self {
        Self {
            files: files
                .into_iter()
                .map(|(path, text)| SourceFile { path, text })
                .collect(),
            locales: Vec::new(),
            assets: Vec::new(),
        }
    }

    #[must_use]
    pub fn with_locales(mut self, locales: impl IntoIterator<Item = (String, String)>) -> Self {
        self.locales = locales.into_iter().collect();
        self
    }

    /// The source with the files under [`ASSETS_DIR`] a package ships beside it.
    #[must_use]
    pub fn with_assets(mut self, assets: impl IntoIterator<Item = PackageAsset>) -> Self {
        self.assets = assets.into_iter().collect();
        self
    }

    #[must_use]
    pub fn single(text: &str) -> Self {
        Self::new([("app.tl".to_string(), text.to_string())])
    }

    pub fn read_dir(dir: &Path) -> Result<Self, String> {
        Self::read_dir_where(dir, &|_| true)
    }

    /// [`Self::read_dir`], reading only the files `keep` names: a run that checks part of a
    /// package (one of its scenarios) reads nothing of the parts it is not checking, so what it
    /// read is what that part depends on. The catalogues and the assets are the package's own and
    /// are read either way.
    pub fn read_dir_where(dir: &Path, keep: &dyn Fn(&Path) -> bool) -> Result<Self, String> {
        let files = source_paths(dir)?;
        let files: Vec<PathBuf> = files.into_iter().filter(|path| keep(path)).collect();
        if files.is_empty() {
            return Err(format!(
                "{}: no .{EXTENSION} files; a package is a directory of .{EXTENSION} files",
                dir.display()
            ));
        }
        let mut out = Vec::new();
        for path in files {
            let text =
                std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
            out.push((path.display().to_string(), text));
        }
        Ok(Self::new(out)
            .with_locales(read_locales(dir)?)
            .with_assets(read_assets(dir)?))
    }

    /// The app id the package declares and the app ids it imports with `use`, read leniently: files that
    /// do not parse contribute what they could.
    #[must_use]
    pub fn header(&self) -> (Option<String>, Vec<String>) {
        let (app, _, uses) = self.header_with_previously();
        (app, uses)
    }

    /// [`Self::header`], with the ids the app was published under before (`previously:`).
    #[must_use]
    pub fn header_with_previously(&self) -> (Option<String>, Vec<String>, Vec<String>) {
        let mut app = None;
        let mut previously = Vec::new();
        let mut uses = Vec::new();
        for f in &self.files {
            let (parsed, _) = parse_file_at(&f.text, 0, 0);
            if app.is_none()
                && let Some(header) = parsed.header
            {
                app = Some(header.id);
                previously = header.previously;
            }
            for item in parsed.items {
                if let Item::Use(u) = item
                    && !uses.contains(&u.app)
                {
                    uses.push(u.app);
                }
            }
        }
        (app, previously, uses)
    }

    /// The directory of the Rust crate the package carries (`rust: "rust"` in its `app` header),
    /// relative to the package's own: `None` for a package that carries none.
    #[must_use]
    pub fn rust_crate(&self) -> Option<String> {
        self.files
            .iter()
            .find_map(|f| parse_file_at(&f.text, 0, 0).0.header)
            .and_then(|header| header.rust)
    }

    /// The directory of the crate of the package's native part (`native: "native"` in its `app`
    /// header), relative to the package's own: `None` for a package that carries none.
    #[must_use]
    pub fn native_crate(&self) -> Option<String> {
        self.files
            .iter()
            .find_map(|f| parse_file_at(&f.text, 0, 0).0.header)
            .and_then(|header| header.native)
    }
}

/// The catalogues in `dir`'s `locales/`, `(locale, Fluent text)` by file stem, sorted; none when it has
/// no such directory.
pub fn read_locales(dir: &Path) -> Result<Vec<(String, String)>, String> {
    let locales = dir.join(crate::messages::LOCALES_DIR);
    let Ok(entries) = std::fs::read_dir(&locales) else {
        return Ok(Vec::new());
    };
    let mut paths: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.is_file() && p.extension().is_some_and(|x| x == "ftl"))
        .collect();
    paths.sort();
    let mut out = Vec::new();
    for path in paths {
        let Some(locale) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        let text =
            std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        out.push((locale.to_owned(), text));
    }
    Ok(out)
}

/// The package's own files under `dir`'s [`ASSETS_DIR`], by the path an address names them by
/// (`media/<name>`), sorted; none when it has no such directory.
pub fn read_assets(dir: &Path) -> Result<Vec<PackageAsset>, String> {
    let root = dir.join(ASSETS_DIR);
    let Ok(entries) = std::fs::read_dir(&root) else {
        return Ok(Vec::new());
    };
    let mut out = Vec::new();
    let mut pending: Vec<PathBuf> = entries.filter_map(Result::ok).map(|e| e.path()).collect();
    pending.sort();
    while let Some(path) = pending.pop() {
        let meta =
            std::fs::symlink_metadata(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        if meta.file_type().is_symlink() {
            return Err(format!(
                "{}: a package ships the file itself, not a link to it",
                path.display()
            ));
        }
        if meta.is_dir() {
            let mut below: Vec<PathBuf> = std::fs::read_dir(&path)
                .map_err(|e| format!("{}: {e}", path.display()))?
                .filter_map(Result::ok)
                .map(|e| e.path())
                .collect();
            below.sort();
            // Depth first, in name order: the stack pops the last, so the reverse goes on it.
            pending.extend(below.into_iter().rev());
            continue;
        }
        let name = path
            .strip_prefix(dir)
            .map_err(|e| format!("{}: {e}", path.display()))?
            .to_string_lossy()
            .replace('\\', "/");
        let bytes = std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        out.push(PackageAsset { name, bytes });
    }
    // The stack walked the tree depth first; the package reads its files by name.
    out.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(out)
}

/// The names of `source`'s assets that only its scenarios name: what a person's install never
/// needs, since an install starts empty and no scenario stages it.
///
/// An asset no file names at all is left out too: nothing shows it.
#[must_use]
pub fn scenario_only_assets(source: &PackageSource) -> BTreeSet<String> {
    let mut named_outside: BTreeSet<String> = BTreeSet::new();
    for file in &source.files {
        let (parsed, _) = parse_file_at(&file.text, 0, 0);
        let scenarios: Vec<Span> = parsed
            .items
            .iter()
            .filter_map(|item| match item {
                Item::Scenario(scenario) => Some(scenario.span),
                _ => None,
            })
            .collect();
        for asset in &source.assets {
            let needle = format!("pkg:{}", asset.name);
            let mut from = 0;
            while let Some(at) = file.text.get(from..).and_then(|rest| rest.find(&needle)) {
                let start = from + at;
                let end = start + needle.len();
                from = end;
                if !scenarios
                    .iter()
                    .any(|span| span.start <= start && end <= span.end)
                {
                    named_outside.insert(asset.name.clone());
                    break;
                }
            }
        }
    }
    source
        .assets
        .iter()
        .map(|asset| asset.name.clone())
        .filter(|name| !named_outside.contains(name))
        .collect()
}

pub fn source_paths(dir: &Path) -> Result<Vec<PathBuf>, String> {
    let entries = std::fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let mut out: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.is_file() && p.extension().is_some_and(|x| x == EXTENSION))
        .collect();
    out.sort();
    Ok(out)
}

/// The ids lock of the package in `dir`; an empty lock when there is none yet.
pub fn read_ids(dir: &Path) -> Result<IdsLock, String> {
    let path = dir.join(IDS_FILE);
    match std::fs::read_to_string(&path) {
        Ok(text) => IdsLock::parse(&text).map_err(|e| format!("{}: {e}", path.display())),
        Err(_) => Ok(IdsLock::new()),
    }
}

/// What the sources of some packages look like on disk: every `.tl` file with its modification time and
/// length. Two equal stamps mean nothing a compile reads changed (the ids lock is left out: compiling
/// writes it).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Stamp(Vec<(PathBuf, Option<SystemTime>, u64)>);

impl Stamp {
    #[must_use]
    pub fn of(dirs: &[PathBuf]) -> Self {
        let mut out = Vec::new();
        for dir in dirs {
            for path in source_paths(dir).unwrap_or_default() {
                let meta = std::fs::metadata(&path).ok();
                let modified = meta.as_ref().and_then(|m| m.modified().ok());
                let len = meta.map_or(0, |m| m.len());
                out.push((path, modified, len));
            }
        }
        Self(out)
    }
}

/// The package directories `root` needs, dependencies first and `root` last.
///
/// Imports (`use <app id>`) are looked up among the package directories in `search`: each entry is a
/// package directory itself or a directory of package directories. With an empty `search`, `root`'s
/// siblings are searched.
pub fn dependency_order(root: &Path, search: &[PathBuf]) -> Result<Vec<PathBuf>, String> {
    dependency_order_with(root, search, &[])
}

/// Where `root`'s imports are looked for: `search`, or `root`'s siblings when it is empty. A root
/// named by itself (`.`, the package's own directory, or `notes` beside it) has an empty parent;
/// its siblings are then the ones of its absolute path.
#[must_use]
pub fn search_of(root: &Path, search: &[PathBuf]) -> Vec<PathBuf> {
    if !search.is_empty() {
        return search.to_vec();
    }
    let parent = match root.parent() {
        Some(parent) if parent.as_os_str().is_empty() => std::path::absolute(root)
            .ok()
            .and_then(|root| root.parent().map(Path::to_path_buf)),
        parent => parent.map(Path::to_path_buf),
    };
    vec![parent.unwrap_or_else(|| PathBuf::from("."))]
}

/// [`dependency_order`], where an import of one of the apps `provided` is no package directory but
/// metadata given otherwise: a native app's published types, an already built module.
///
/// # Errors
/// As [`dependency_order`].
pub fn dependency_order_with(
    root: &Path,
    search: &[PathBuf],
    provided: &[String],
) -> Result<Vec<PathBuf>, String> {
    dependency_order_where(root, search, provided, &|_, _| true)
}

/// [`dependency_order_with`], where `keep` names the files of each package to read: a run that
/// checks one of a package's scenarios resolves imports from the rest of the package and none of
/// its other scenario files, so it reads no scenario it does not check.
///
/// # Errors
/// As [`dependency_order_with`].
pub fn dependency_order_where(
    root: &Path,
    search: &[PathBuf],
    provided: &[String],
    keep: &dyn Fn(&Path, &Path) -> bool,
) -> Result<Vec<PathBuf>, String> {
    let read = |dir: &Path| PackageSource::read_dir_where(dir, &|file| keep(dir, file));
    let search = &search_of(root, search);
    let searched: Vec<String> = search.iter().map(|p| p.display().to_string()).collect();
    let mut packages = vec![(root.to_path_buf(), read(root)?)];
    if by_name(&mut packages, search, provided, &read)? {
        return order_of(&packages, provided, &searched.join(", "));
    }
    // An import no directory names: every package of the search is read, in its order, as
    // before.
    packages.truncate(1);
    for entry in search {
        let candidates: Vec<PathBuf> = if source_paths(entry).is_ok_and(|p| !p.is_empty()) {
            vec![entry.clone()]
        } else {
            let mut dirs: Vec<PathBuf> = std::fs::read_dir(entry)
                .map_err(|e| format!("{}: {e}", entry.display()))?
                .filter_map(Result::ok)
                .map(|e| e.path())
                .filter(|p| p.is_dir() && source_paths(p).is_ok_and(|s| !s.is_empty()))
                .collect();
            dirs.sort();
            dirs
        };
        for dir in candidates {
            if !packages.iter().any(|(known, _)| *known == dir) && !same_dir(&dir, root) {
                let source = read(&dir)?;
                packages.push((dir, source));
            }
        }
    }
    order_of(&packages, provided, &searched.join(", "))
}

/// Read the packages `packages`' imports name, each from the directory its app id names (`use
/// so.tilo.chat` from `chat`, `use so.tilo.migrate.engine` from `migrate-engine`), until every
/// import is read: true when each was found so, its package declaring that id as its own. False
/// leaves the rest to the search over every package, which reads them all.
///
/// So a package reads the packages it uses and no other: what it compiled from is what it read,
/// and an edit to a package beside it that it doesn't use is no input of its build. Reading every
/// package of the search first, a check of one of the 72 apps of `apps/tl` (a scenario's layout,
/// a package's build) read all of their sources, and an edit to any app ran every app's checks
/// again.
fn by_name(
    packages: &mut Vec<(PathBuf, PackageSource)>,
    search: &[PathBuf],
    provided: &[String],
    read: &dyn Fn(&Path) -> Result<PackageSource, String>,
) -> Result<bool, String> {
    let mut known: BTreeSet<String> = BTreeSet::new();
    let mut at = 0;
    while let Some((_, source)) = packages.get(at) {
        at += 1;
        let (app, _, uses) = source.header_with_previously();
        known.extend(app);
        for id in uses {
            if id == crate::host::HOST_APP
                || id == crate::agent::APP
                || provided.contains(&id)
                || known.contains(&id)
            {
                continue;
            }
            let Some(found) = named_package(&id, search, packages, read)? else {
                return Ok(false);
            };
            known.insert(id);
            packages.push(found);
        }
    }
    Ok(true)
}

/// The package declaring `id` as its own in the directory `id` names in `search`, or a search
/// entry that is itself a package (as the search over every package takes it); none where no such
/// directory declares it.
fn named_package(
    id: &str,
    search: &[PathBuf],
    packages: &[(PathBuf, PackageSource)],
    read: &dyn Fn(&Path) -> Result<PackageSource, String>,
) -> Result<Option<(PathBuf, PackageSource)>, String> {
    let segments: Vec<&str> = id.split('.').collect();
    let mut names: Vec<String> = Vec::new();
    // The name after the publisher's (`so.tilo.migrate.engine`'s `migrate-engine`), then the
    // last segment alone.
    for skip in [2, 1] {
        if segments.len() > skip {
            names.push(segments[skip..].join("-"));
        }
    }
    names.extend(segments.last().map(|s| (*s).to_owned()));
    let mut seen = BTreeSet::new();
    names.retain(|name| seen.insert(name.clone()));
    for entry in search {
        let mut dirs: Vec<PathBuf> = names.iter().map(|name| entry.join(name)).collect();
        if source_paths(entry).is_ok_and(|p| !p.is_empty()) {
            dirs = vec![entry.clone()];
        }
        for dir in dirs {
            if !dir.is_dir() || packages.iter().any(|(known, _)| same_dir(known, &dir)) {
                continue;
            }
            if !source_paths(&dir).is_ok_and(|p| !p.is_empty()) {
                continue;
            }
            let source = read(&dir)?;
            if source.header().0.as_deref() == Some(id) {
                return Ok(Some((dir, source)));
            }
        }
    }
    Ok(None)
}

/// The packages the first of `packages` needs, dependencies first and it last, each named by the
/// directory it stands for: the imports of each (`use <app id>`) are looked up among `packages` by the
/// app id it declares, then by an id it was published under before. An import of one of the apps
/// `provided` is metadata given otherwise. `searched` is what a missing import's error names.
///
/// This is [`dependency_order_with`] over packages already read: a host with no disk (a browser
/// page) hands its packages' files over as they are.
///
/// # Errors
/// An import no package declares, or packages that import each other in a cycle.
pub fn order_of(
    packages: &[(PathBuf, PackageSource)],
    provided: &[String],
    searched: &str,
) -> Result<Vec<PathBuf>, String> {
    let Some((root, _)) = packages.first() else {
        return Ok(Vec::new());
    };
    let mut index: HashMap<String, PathBuf> = HashMap::new();
    // The ids packages were published under before: `use` of one finds the package, unless a package
    // still has it as its own id.
    let mut earlier: HashMap<String, PathBuf> = HashMap::new();
    let mut headers: HashMap<PathBuf, Vec<String>> = HashMap::new();
    for (dir, source) in packages {
        if headers.contains_key(dir) {
            continue;
        }
        let (app, previously, uses) = source.header_with_previously();
        if let Some(app) = app {
            index.entry(app).or_insert_with(|| dir.clone());
            for old in previously {
                earlier.entry(old).or_insert_with(|| dir.clone());
            }
        }
        headers.insert(dir.clone(), uses);
    }
    for (old, dir) in earlier {
        index.entry(old).or_insert(dir);
    }
    let mut order = Vec::new();
    let mut state: BTreeMap<PathBuf, bool> = BTreeMap::new();
    let visiting = Visit {
        index: &index,
        headers: &headers,
        searched,
        provided,
    };
    visiting.visit(root, &mut state, &mut order)?;
    Ok(order)
}

pub fn same_dir(a: &Path, b: &Path) -> bool {
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(a), Ok(b)) => a == b,
        _ => a == b,
    }
}

struct Visit<'a> {
    index: &'a HashMap<String, PathBuf>,
    headers: &'a HashMap<PathBuf, Vec<String>>,
    searched: &'a str,
    provided: &'a [String],
}

impl Visit<'_> {
    fn visit(
        &self,
        dir: &Path,
        state: &mut BTreeMap<PathBuf, bool>,
        order: &mut Vec<PathBuf>,
    ) -> Result<(), String> {
        let (index, headers) = (self.index, self.headers);
        match state.get(dir) {
            Some(true) => return Ok(()),
            Some(false) => {
                return Err(format!(
                    "{}: the packages import each other in a cycle",
                    dir.display()
                ));
            }
            None => {}
        }
        state.insert(dir.to_path_buf(), false);
        for app in headers.get(dir).cloned().unwrap_or_default() {
            if app == crate::host::HOST_APP
                || app == crate::agent::APP
                || self.provided.contains(&app)
            {
                continue;
            }
            let Some(dep) = index.get(&app) else {
                return Err(format!(
                    "{}: `use {app}`: no package with that app id in {}; name its directory with --path",
                    dir.display(),
                    self.searched
                ));
            };
            self.visit(dep, state, order)?;
        }
        state.insert(dir.to_path_buf(), true);
        order.push(dir.to_path_buf());
        Ok(())
    }
}

#[derive(Clone, Debug)]
pub struct BuiltPackage {
    pub dir: PathBuf,
    pub source: PackageSource,
    pub compiled: Compiled,
}

#[derive(Clone, Debug)]
pub enum BuildError {
    Read(String),
    Diagnostics {
        dir: PathBuf,
        diags: Vec<Diagnostic>,
    },
}

impl std::fmt::Display for BuildError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Read(message) => f.write_str(message),
            Self::Diagnostics { dir, diags } => {
                let shown = dir.join("app.tl").display().to_string();
                let lines: Vec<String> = diags.iter().map(|d| d.render(&shown)).collect();
                f.write_str(&lines.join("\n"))
            }
        }
    }
}

/// Compiles the package in `root` and the packages it uses, found in `search` ([`search_of`]), in
/// dependency order: an import of one of the apps `published` holds is that metadata (a native app's
/// published types, an already built module), visible to every package.
pub fn compile_package(
    root: &Path,
    search: &[PathBuf],
    published: &[PackageMeta],
    rng: &mut dyn Entropy,
) -> Result<Vec<BuiltPackage>, BuildError> {
    compile_package_for(root, search, published, &[], rng)
}

/// [`compile_package`], where the compile-as pairs say which id a package compiles as: a development
/// build is the device's own app, which is not the id its sources declare.
pub fn compile_package_for(
    root: &Path,
    search: &[PathBuf],
    published: &[PackageMeta],
    compile_as: &[(String, String)],
    rng: &mut dyn Entropy,
) -> Result<Vec<BuiltPackage>, BuildError> {
    let dirs =
        dependency_order_with(root, search, &apps_of(published)).map_err(BuildError::Read)?;
    compile_dirs_as(&dirs, published, compile_as, rng)
}

#[must_use]
pub fn apps_of(published: &[PackageMeta]) -> Vec<String> {
    published.iter().map(|meta| meta.app.clone()).collect()
}

/// [`compile_package_for`], where `keep` names the files of each package to read: a run that
/// checks one of a package's scenarios reads the rest of the package and none of its other
/// scenario files, so an edit to a scenario reruns the check of that scenario alone.
pub fn compile_package_where(
    root: &Path,
    search: &[PathBuf],
    published: &[PackageMeta],
    compile_as: &[(String, String)],
    rng: &mut dyn Entropy,
    keep: &dyn Fn(&Path, &Path) -> bool,
) -> Result<Vec<BuiltPackage>, BuildError> {
    let dirs = dependency_order_where(root, search, &apps_of(published), keep)
        .map_err(BuildError::Read)?;
    compile_in_order_as(
        dirs.iter().map(|dir| {
            let source = PackageSource::read_dir_where(dir, &|file| keep(dir, file))
                .map_err(BuildError::Read)?;
            let ids = read_ids(dir).map_err(BuildError::Read)?;
            Ok((dir.clone(), source, ids))
        }),
        published,
        compile_as,
        rng,
    )
}

/// Compiles the packages in `dirs` in order, each against `extra` (already built modules' metadata) and
/// the packages before it: pass [`dependency_order`]'s result. Nothing is written.
///
/// # Errors
/// The first package that cannot be read or has errors.
pub fn compile_dirs(
    dirs: &[PathBuf],
    extra: &[PackageMeta],
    rng: &mut dyn Entropy,
) -> Result<Vec<BuiltPackage>, BuildError> {
    compile_dirs_as(dirs, extra, &[], rng)
}

/// [`compile_dirs`], where the compile-as pairs say which id a package compiles as.
fn compile_dirs_as(
    dirs: &[PathBuf],
    extra: &[PackageMeta],
    compile_as: &[(String, String)],
    rng: &mut dyn Entropy,
) -> Result<Vec<BuiltPackage>, BuildError> {
    compile_in_order_as(
        dirs.iter().map(|dir| {
            let source = PackageSource::read_dir(dir).map_err(BuildError::Read)?;
            let ids = read_ids(dir).map_err(BuildError::Read)?;
            Ok((dir.clone(), source, ids))
        }),
        extra,
        compile_as,
        rng,
    )
}

/// Compiles packages already read, `(directory, sources, ids lock)`, in the order given, each against
/// `extra` and the packages before it: [`compile_dirs`] over packages a host holds in memory, ordered
/// by [`order_of`].
///
/// # Errors
/// The first package that cannot be read or has errors.
pub fn compile_in_order(
    packages: impl IntoIterator<Item = Result<(PathBuf, PackageSource, IdsLock), BuildError>>,
    extra: &[PackageMeta],
    rng: &mut dyn Entropy,
) -> Result<Vec<BuiltPackage>, BuildError> {
    compile_in_order_as(packages, extra, &[], rng)
}

/// [`compile_in_order`], where the compile-as pairs say which id a package compiles as: every other
/// keeps the id its sources declare.
fn compile_in_order_as(
    packages: impl IntoIterator<Item = Result<(PathBuf, PackageSource, IdsLock), BuildError>>,
    extra: &[PackageMeta],
    compile_as: &[(String, String)],
    rng: &mut dyn Entropy,
) -> Result<Vec<BuiltPackage>, BuildError> {
    let mut out: Vec<BuiltPackage> = Vec::new();
    for package in packages {
        let (dir, source, ids) = package?;
        let mut imports = extra.to_vec();
        imports.extend(out.iter().map(import_meta));
        let app = compile_as
            .iter()
            .find(|(of, _)| source.header().0.as_deref() == Some(of.as_str()))
            .map(|(_, id)| id.as_str());
        let mut compiled =
            compile_package_source_for(&source, &ids, &imports, app, rng).map_err(|diags| {
                BuildError::Diagnostics {
                    dir: dir.clone(),
                    diags,
                }
            })?;
        // A package compiled as another id is still the package its sources declare: what imports
        // it names that id, and finds it under the one it runs as.
        if let Some(declared) = source.header().0.as_deref()
            && app.is_some_and(|app| app != declared)
        {
            compiled.meta.previously.push(declared.to_owned());
        }
        out.push(BuiltPackage {
            dir,
            source,
            compiled,
        });
    }
    Ok(out)
}

/// The modules of the Rust crates `root` and the packages it imports carry (`rust: "rust"`), each
/// built for wasm, by package directory: what a build that runs or ships the packages does before
/// compiling them. Each crate's surface, the types and actions it declares in Rust, is written
/// beside the package's sources as tilolang ([`crate::carried_rust::surface_file`]), so the
/// compile that follows declares them as the package's own; a check, which builds no Rust, reads
/// the same file.
///
/// # Errors
///
/// A package cannot be read, a crate did not build ([`crate::carried_rust::build`]), its surface
/// does not read, or the file could not be written.
pub fn build_rust(
    root: &Path,
    search: &[PathBuf],
    published: &[PackageMeta],
) -> Result<Vec<(PathBuf, Vec<u8>)>, BuildError> {
    let dirs =
        dependency_order_with(root, search, &apps_of(published)).map_err(BuildError::Read)?;
    let mut modules = Vec::new();
    for dir in dirs {
        let Some(rust) = PackageSource::read_dir(&dir)
            .map_err(BuildError::Read)?
            .rust_crate()
        else {
            continue;
        };
        let refused = |why: String| BuildError::Read(format!("{}: {why}", dir.display()));
        let module = crate::carried_rust::build(&dir.join(&rust)).map_err(refused)?;
        let declared = crate::carried_rust::declarations(&module, &rust).map_err(refused)?;
        write_rust_declarations(&dir, &rust, declared)?;
        modules.push((dir, module));
    }
    Ok(modules)
}

/// Write what the package in `dir`'s crate `rust` declares beside its sources
/// ([`crate::carried_rust::surface_file`]), when it changed: `declared`, or no file for a crate
/// that declares nothing in Rust any more. A file the build did not write is the author's own,
/// and stays.
///
/// # Errors
///
/// The file could not be written or removed.
pub fn write_rust_declarations(
    dir: &Path,
    rust: &str,
    declared: Option<String>,
) -> Result<(), BuildError> {
    let file = dir.join(crate::carried_rust::surface_file(rust));
    let refused = |why: std::io::Error| BuildError::Read(format!("{}: {why}", file.display()));
    match declared {
        Some(declared) => {
            if std::fs::read_to_string(&file).ok().as_deref() != Some(declared.as_str()) {
                std::fs::write(&file, declared).map_err(refused)?;
            }
        }
        None => {
            if std::fs::read_to_string(&file)
                .is_ok_and(|text| text.starts_with(crate::carried_rust::SURFACE_HEADER))
            {
                std::fs::remove_file(&file).map_err(refused)?;
            }
        }
    }
    Ok(())
}

/// Carry each module [`build_rust`] built in the module of the package it was built for.
///
/// # Errors
///
/// A package names a crate that was not built with it.
pub fn carry_rust(
    built: &mut [BuiltPackage],
    modules: &[(PathBuf, Vec<u8>)],
) -> Result<(), BuildError> {
    for package in built {
        if package.source.rust_crate().is_none() {
            continue;
        }
        let Some((_, carried)) = modules.iter().find(|(dir, _)| *dir == package.dir) else {
            return Err(BuildError::Read(format!(
                "{}: the package carries a Rust crate, which was not built with it",
                package.dir.display()
            )));
        };
        package.compiled.wasm = crate::meta::with_rust(&package.compiled.wasm, carried);
    }
    Ok(())
}

/// The metadata a package built before is imported by. A package compiled as another id answers to
/// the id its sources declare as well: an importer's `use` of that id resolves, while every
/// reference through it names the id the package was compiled as, which is the id it runs under.
fn import_meta(built: &BuiltPackage) -> PackageMeta {
    let mut meta = built.compiled.meta.clone();
    if let Some(declared) = built.source.header().0
        && declared != meta.app
        && !meta.previously.contains(&declared)
    {
        meta.previously.push(declared);
    }
    meta
}

/// Where a package keeps the catalogue of `locale`: `locales/<locale>.ftl`.
#[must_use]
pub fn locale_path(dir: &Path, locale: &str) -> PathBuf {
    dir.join(crate::messages::LOCALES_DIR)
        .join(format!("{locale}.ftl"))
}

/// Where a package would keep its source catalogue if it committed one: `locales/en-US.ftl`. The
/// build writes it from the sources into the module instead; this names the file a package that
/// still carries one keeps it in, so a check can say it is not what the sources write.
#[must_use]
pub fn catalogue_path(dir: &Path) -> PathBuf {
    locale_path(dir, crate::messages::SOURCE_LOCALE)
}

/// The package's source catalogue, written from its compiled sources: the words its module carries,
/// which a window reads in the source language.
#[must_use]
pub fn catalogue(built: &BuiltPackage) -> String {
    crate::messages::source_catalogue(&built.compiled.meta)
}

/// Whether the package's committed ids lock is what this build writes: the same entries, in the order the
/// tool writes them.
#[must_use]
pub fn ids_current(built: &BuiltPackage) -> bool {
    std::fs::read_to_string(built.dir.join(IDS_FILE))
        .is_ok_and(|old| old == built.compiled.ids.to_text())
}

/// Writes the package's ids lock; `true` when it changed. Every command that mints or writes a
/// lock — a build, a dev run, a new package, and `check --write-ids` — comes through here, so a
/// copied lock is refused where it would be written, before anything moves.
///
/// # Errors
/// The package's checkout cannot be read, a tracked lock cannot be listed or parsed, an id it
/// holds or draws is another package's, or the file cannot be written.
pub fn write_ids(built: &BuiltPackage) -> Result<bool, String> {
    write_ids_checked(built, None)
}

fn write_lock(built: &BuiltPackage) -> Result<bool, String> {
    let path = built.dir.join(IDS_FILE);
    std::fs::write(&path, built.compiled.ids.to_text())
        .map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(true)
}

/// [`write_ids`]'s comparison alone, for a check that writes nothing: refuses an id in the
/// package's committed lock that another of its checkout's tracked locks holds. A package whose
/// checkout cannot be listed has no locks to compare with, and the check passes.
///
/// # Errors
/// A tracked lock cannot be read or parsed, or the ids clash.
pub fn checked_ids(built: &BuiltPackage, checkout: Option<&Path>) -> Result<(), String> {
    compared_with_checkout(built, checkout, false)
}

/// [`write_ids`] for `check --write-ids`: the ids it would write are compared with the checkout's
/// tracked locks before anything moves, so a copied lock is refused where it would be written
/// rather than when two packages load together. A checkout named with `--checkout` that is not the
/// top of one, or cannot be listed, is refused before anything is written.
///
/// # Errors
/// The checkout cannot be listed, a tracked lock cannot be read or parsed, an id clashes, or the
/// file cannot be written.
pub fn write_ids_checked(built: &BuiltPackage, checkout: Option<&Path>) -> Result<bool, String> {
    compared_with_checkout(built, checkout, true)?;
    if ids_current(built) {
        return Ok(false);
    }
    write_lock(built)
}

fn compared_with_checkout(
    built: &BuiltPackage,
    checkout: Option<&Path>,
    write: bool,
) -> Result<(), String> {
    let dir = built
        .dir
        .canonicalize()
        .unwrap_or_else(|_| built.dir.clone());
    let Some(root) = checkout_of(&dir, checkout)? else {
        return Ok(());
    };
    // The committed lock is what a check that writes nothing compares: an id drawn for a
    // declaration the lock lacks yet is never written, so it can hide nothing. A lock that does
    // not parse fails the check rather than reading as one that holds nothing.
    let held = read_ids(&dir)?;
    let compared = if write { &built.compiled.ids } else { &held };
    compared_with_tracked(built, compared, &held, &dir, &root, checkout.is_some())
}

/// Refuses an id of `ids` that another tracked lock of the checkout holds, naming the two
/// packages: a workspace loads its packages into one registry, which refuses an id declared
/// twice. Every clashing id of a lock is named on one line, so a lock that is a copy takes one
/// pass to fix.
///
/// # Errors
/// A tracked lock cannot be listed or does not parse, or an id of `ids` is another package's.
fn compared_with_tracked(
    built: &BuiltPackage,
    ids: &IdsLock,
    committed: &IdsLock,
    dir: &Path,
    root: &Path,
    staged: bool,
) -> Result<(), String> {
    let app = &built.compiled.meta.app;
    let mut refused = Vec::new();
    for (rel, text) in tracked_locks(root, dir, staged)? {
        let held =
            IdsLock::parse(&text).map_err(|e| format!("{}: {e}", root.join(&rel).display()))?;
        let library = rel == format!("{}/{IDS_FILE}", crate::stdlib::IN_TREE);
        let live: HashSet<&str> = held.entries().map(|(_, id)| id).collect();
        let retired: HashSet<&str> = held.retired().map(|(_, id)| id).collect();
        let mut clashes = Vec::new();
        let mut live_clashes = 0;
        for (name, id) in ids.entries() {
            // An id this package already holds in its lock is published data under it, so another
            // lock that keeps it is not a reason to redraw it: Maps keeps the three ids the
            // standard library retired, and a write of its lock passes. Only the library's
            // retired ids are compared, so another lock's copies are another app's to keep.
            let kept = committed.get(name).is_some_and(|old| old == id);
            if live.contains(&id) || (!kept && library && retired.contains(&id)) {
                live_clashes += usize::from(live.contains(&id));
                clashes.push(format!("`{id}` of `{name}`"));
            }
        }
        if clashes.is_empty() {
            continue;
        }
        let other = Path::new(&rel)
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .map_or_else(|| rel.clone(), |parent| parent.display().to_string());
        let listed = clashes.join(", ");
        // A lock the package holds every live id of is a copy: nothing of its own is left in it.
        let copy = live_clashes > 0 && live_clashes == held.entries().count();
        refused.push(format!(
            "{}: `{app}`'s ids {listed} are also `{other}`'s; {}",
            built.dir.display(),
            if copy {
                "a copy: delete it whole"
            } else {
                "packages load together, so remove their lines from app.ids, write fresh ones with `tilolang check --write-ids`, and move their translations to the new keys"
            }
        ));
    }
    if refused.is_empty() {
        Ok(())
    } else {
        Err(refused.join("\n"))
    }
}

/// The checkout whose tracked locks the package is compared with: the one `checkout` names for a
/// copy staged out of it (the top of one), or the one `dir` is in. A package with no `.git` above
/// it has no list.
///
/// # Errors
/// A named checkout is not the top of one, or git cannot name the top of a checkout that is there.
fn checkout_of(dir: &Path, checkout: Option<&Path>) -> Result<Option<PathBuf>, String> {
    let Some(root) = checkout else {
        return top(dir);
    };
    let root = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
    match top(&root)? {
        Some(found) if found == root => Ok(Some(root)),
        Some(found) => Err(format!(
            "{}: not the top of its checkout, which is {}",
            root.display(),
            found.display()
        )),
        None => Err(format!("{}: not in a git checkout", root.display())),
    }
}

/// The top of the checkout `dir` is in, as git names it, or `None` when git's own answer is that
/// it is in no checkout. Only git's "not a git repository", with no `.git` on disk above, is that
/// answer: any other failure is the machine's or the checkout's, reported in git's own words, so
/// a machine without git and a repository git will not read never pass as "no checkout".
/// `GIT_DIR` and `GIT_WORK_TREE` are left out of the child's environment: they say which
/// repository a hook runs for, not the working tree whose tracked locks are paths.
///
/// # Errors
/// git cannot be run, or ran and failed for another reason than "no checkout".
fn top(dir: &Path) -> Result<Option<PathBuf>, String> {
    let out = git(dir, &["rev-parse", "--show-toplevel"], false)?;
    if out.status.success() {
        return Ok(Some(PathBuf::from(
            String::from_utf8_lossy(&out.stdout).trim(),
        )));
    }
    let said = String::from_utf8_lossy(&out.stderr);
    // git says the same of a plain directory and of a repository a broken file leaves unreadable,
    // so the `.git` on disk is what tells the two apart.
    if said.contains("not a git repository")
        && !dir.ancestors().any(|root| root.join(".git").exists())
    {
        return Ok(None);
    }
    Err(format!(
        "{}: git rev-parse --show-toplevel: {}",
        dir.display(),
        said.trim()
    ))
}

/// `git -C root args`, with this process's `GIT_INDEX_FILE` only when `staged`: a commit hook's
/// index holds what the commit stages, and any other run is about the working tree.
///
/// # Errors
/// git cannot be run.
fn git(root: &Path, args: &[&str], staged: bool) -> Result<std::process::Output, String> {
    command(root, staged, args).output().map_err(|e| {
        format!(
            "{}: git is not installed or cannot run: {e}",
            root.display()
        )
    })
}

/// What `git -C root args` lists, or git's own reason it could not.
///
/// # Errors
/// git cannot run, or ran and failed.
fn ls_files(root: &Path, args: &[&str], staged: bool) -> Result<Vec<u8>, String> {
    let out = git(root, args, staged)?;
    if out.status.success() {
        return Ok(out.stdout);
    }
    Err(format!(
        "{}: git {}: {}",
        root.display(),
        args.join(" "),
        String::from_utf8_lossy(&out.stderr).trim()
    ))
}

/// A `git -C root` command; `GIT_DIR` and the working tree are never the caller's, and
/// `GIT_INDEX_FILE` is the caller's only for a staged copy.
fn command(root: &Path, staged: bool, args: &[&str]) -> std::process::Command {
    let mut command = std::process::Command::new("git");
    command
        .arg("-C")
        .arg(root)
        .args(args)
        // git's own words are read, so they are never translated.
        .env("LC_ALL", "C")
        .env("LANGUAGE", "")
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE");
    if !staged {
        command.env_remove("GIT_INDEX_FILE");
    }
    command
}

/// The checkout's tracked locks, through `git ls-files`, each with the content the checkout holds:
/// the index's in a staged run, which is what the commit carries, and the working tree's
/// otherwise. The list is filtered here rather than by a pathspec, which `GIT_LITERAL_PATHSPECS`
/// makes match nothing.
///
/// # Errors
/// git cannot list the checkout or read a staged lock.
fn tracked_locks(root: &Path, dir: &Path, staged: bool) -> Result<Vec<(String, String)>, String> {
    if staged {
        return staged_locks(root, dir);
    }
    let out = ls_files(root, &["ls-files", "-z"], false)?;
    Ok(out
        .split(|byte| *byte == 0)
        .filter(|rel| !rel.is_empty())
        .map(String::from_utf8_lossy)
        .filter(|rel| is_lock(rel) && !is_own(dir, root, rel))
        .filter_map(|rel| {
            std::fs::read_to_string(root.join(&*rel))
                .ok()
                .map(|text| (rel.into_owned(), text))
        })
        .collect())
}

/// The checkout's tracked locks as its index holds them, for a run that stages a copy of a
/// package out of it: the commit carries the index's content, so the locks compared are the
/// index's, whatever the working tree has.
///
/// # Errors
/// git cannot list the index or read a lock from it.
fn staged_locks(root: &Path, dir: &Path) -> Result<Vec<(String, String)>, String> {
    let out = ls_files(root, &["ls-files", "-s", "-z"], true)?;
    let mut rels = Vec::new();
    let mut oids = Vec::new();
    for entry in out.split(|byte| *byte == 0) {
        let Some(tab) = entry.iter().position(|byte| *byte == b'\t') else {
            continue;
        };
        let rel = String::from_utf8_lossy(&entry[tab + 1..]).into_owned();
        if !is_lock(&rel) || is_own(dir, root, &rel) {
            continue;
        }
        let Some(oid) = String::from_utf8_lossy(&entry[..tab])
            .split(' ')
            .nth(1)
            .map(str::to_owned)
        else {
            continue;
        };
        rels.push(rel);
        oids.push(oid);
    }
    let texts = blobs(root, &oids)?;
    Ok(rels.into_iter().zip(texts).collect())
}

/// Whether `rel`, a path from the checkout root, is a lock another app holds: an `app.ids` file
/// that is not a fixture under a `tests` directory. `apps` and `examples` are app roots, so an app
/// named `tests` under one is an app.
fn is_lock(rel: &str) -> bool {
    rel.rsplit('/').next() == Some(IDS_FILE)
        && (!rel.split('/').any(|part| part == "tests")
            || rel.starts_with("apps/")
            || rel.starts_with("examples/"))
}

/// Whether the lock at `rel` is the lock of the package in `dir`: the package's own path, or the
/// path a copy staged out of the checkout sits under. Two packages are never one app, so every
/// other lock is another app's, however its header reads.
fn is_own(dir: &Path, root: &Path, rel: &str) -> bool {
    let Some(parent) = Path::new(rel).parent() else {
        return false;
    };
    if parent.as_os_str().is_empty() {
        dir == root
    } else {
        dir.ends_with(parent)
    }
}

/// The contents of the blobs `oids`, in order, through one `git cat-file --batch`.
///
/// # Errors
/// git cannot run, or does not answer one blob per oid.
fn blobs(root: &Path, oids: &[String]) -> Result<Vec<String>, String> {
    use std::io::{Read as _, Write as _};
    if oids.is_empty() {
        return Ok(Vec::new());
    }
    let say = |why: &dyn std::fmt::Display| format!("{}: git cat-file: {why}", root.display());
    let mut child = command(root, true, &["cat-file", "--batch"])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .map_err(|e| say(&e))?;
    let mut asked = oids.join("\n");
    asked.push('\n');
    child
        .stdin
        .take()
        .ok_or_else(|| say(&"no stdin"))?
        .write_all(asked.as_bytes())
        .map_err(|e| say(&e))?;
    let mut out = Vec::new();
    child
        .stdout
        .take()
        .ok_or_else(|| say(&"no stdout"))?
        .read_to_end(&mut out)
        .map_err(|e| say(&e))?;
    let status = child.wait().map_err(|e| say(&e))?;
    if !status.success() {
        return Err(say(&status));
    }
    let mut texts = Vec::new();
    let mut at = 0;
    while at < out.len() {
        let Some(newline) = out[at..].iter().position(|byte| *byte == b'\n') else {
            break;
        };
        let header = String::from_utf8_lossy(&out[at..at + newline]).into_owned();
        let size: usize = header
            .split(' ')
            .nth(2)
            .and_then(|size| size.parse().ok())
            .ok_or_else(|| say(&header))?;
        let start = at + newline + 1;
        let bytes = out.get(start..start + size).ok_or_else(|| say(&header))?;
        texts.push(String::from_utf8_lossy(bytes).into_owned());
        at = start + size + 1;
    }
    if texts.len() != oids.len() {
        return Err(say(&format!(
            "answered {} of {} locks",
            texts.len(),
            oids.len()
        )));
    }
    Ok(texts)
}
