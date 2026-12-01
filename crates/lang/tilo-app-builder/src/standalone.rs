//! What a package's Rust crate outside the Tilo workspace needs to build against the SDK: the
//! SDK's `[patch]` set, its lockfile and its toolchain, for a crate that stands beside the
//! package's sources. All of it is derived from the SDK's own workspace files, read from the
//! checkout the package builds against or, for a git SDK, embedded in this CLI at the commit the
//! dependency is pinned to. A package on the published SDK needs only the toolchain: its crate
//! names its dependencies by version and carries no `[patch]`.

use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

pub const DEFAULT_SDK_GIT: &str = "https://code.tilo.so/tilo/tilo.git";

pub const INSTALL_COMMAND: &str =
    "cargo install --locked --git https://code.tilo.so/tilo/tilo.git tilolang-cli";

/// The Tilo commit this CLI was built from, when the build could see it.
pub const BUILT_FROM_REV: Option<&str> = option_env!("TILO_SDK_REV");

/// The release this CLI was built for (`TILO_CLI_VERSION`, set by the release build), whose SDK
/// crates are published at this same version.
pub const RELEASE: Option<&str> = option_env!("TILO_SDK_RELEASE");

const EMBEDDED_MANIFEST: &str = include_str!("../../../../Cargo.toml");
const EMBEDDED_LOCK: &str = include_str!("../../../../Cargo.lock");
const EMBEDDED_TOOLCHAIN: &str = include_str!("../../../../rust-toolchain.toml");
const EMBEDDED_SDK_MANIFEST: &str = include_str!("../../../../crates/sdk/tilo-app/Cargo.toml");

/// A crate a tilolang package carries, by what it is built as.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PackageCrate {
    /// Its Rust (`rust:`): a wasm module on the `tilolang-rust` SDK, run in the package's sandbox.
    Wasm,
    /// Its native part (`native:`): a program for this machine on the `tilolang-native` SDK.
    Native,
}

impl PackageCrate {
    /// The SDK the crate builds against.
    const fn sdk(self) -> &'static str {
        match self {
            Self::Wasm => "tilolang-rust",
            Self::Native => "tilolang-native",
        }
    }

    /// Where the SDK stands in a checkout.
    const fn sdk_dir(self) -> &'static str {
        match self {
            Self::Wasm => "crates/lang/tilolang-rust",
            Self::Native => "crates/lang/tilolang-native",
        }
    }

    /// What the crate's manifest says it builds, and how.
    const fn build(self) -> &'static str {
        match self {
            Self::Wasm => {
                "# The package's own Rust: `tilolang build` compiles it to wasm32-unknown-unknown and\n\
                 # carries it in the package. `rlib` lets `cargo test` run its tests on this machine.\n\
                 [lib]\ncrate-type = [\"cdylib\", \"rlib\"]\n\n"
            }
            Self::Native => {
                "# The package's native part: `tilolang build` compiles its one program for this\n\
                 # machine and carries it in the package, which a device runs beside its windows.\n\n"
            }
        }
    }

    /// How its release build is made.
    const fn profile(self) -> &'static str {
        match self {
            Self::Wasm => {
                "# A small module: it travels inside the package.\n\
                 [profile.release]\nopt-level = \"s\"\nlto = true\ncodegen-units = 1\n"
            }
            Self::Native => {
                "# A small program: it travels inside the package.\n\
                 [profile.release]\nopt-level = \"s\"\nlto = true\ncodegen-units = 1\nstrip = true\npanic = \"abort\"\n"
            }
        }
    }
}
/// The tilolang runtime a package's program links to run it on this machine, and where it stands
/// in a checkout.
const RUNTIME: &str = "tilolang-process";
const RUNTIME_DIR: &str = "crates/lang/tilolang-process";
/// hakari's feature union spans the whole monorepo; an app gets the empty
/// crate written beside it instead.
const STUBBED: [&str; 1] = ["workspace-hack"];
/// Where that crate is written, from the app's root.
const STUB_DIR: &str = "workspace-hack";
/// The empty `workspace-hack` manifest: the crate unifies features for the
/// whole monorepo and names nothing an app links.
const STUB_MANIFEST: &str = "[package]\nname = \"workspace-hack\"\nversion = \"0.1.0\"\nedition = \"2024\"\nlicense = \"MIT\"\ndescription = \"Empty stand-in for Tilo's hakari crate\"\n";
/// Crates only tests depend on. The lockfile lists a package's
/// dev-dependencies beside its others, so walking it from the SDK would
/// reach whatever an SDK crate's tests start (a server host, its agents and
/// their engines), which no app links.
const TEST_ONLY: [&str; 3] = ["test-server", "tilo-server", "tilolang-tilo"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SdkSource {
    Checkout(PathBuf),
    /// A Tilo repository, pinned to `rev` or following its default branch.
    Git {
        url: String,
        rev: Option<String>,
    },
    /// The published SDK: `tilo-app` from crates.io, or whatever registry
    /// Cargo's source replacement names, at this version requirement.
    Registry {
        version: String,
    },
}

impl SdkSource {
    /// The TOML inline-table body that points a dependency at `member`, a
    /// crate directory relative to the Tilo root.
    fn locate(&self, member: &str) -> String {
        match self {
            Self::Checkout(root) => format!("path = {:?}", root.join(member).to_string_lossy()),
            Self::Git { url, rev } => match rev {
                Some(rev) => format!("git = {url:?}, rev = {rev:?}"),
                None => format!("git = {url:?}"),
            },
            Self::Registry { version } => format!("version = {version:?}"),
        }
    }

    /// Whether the app builds on published crates, which bring no `[patch]`,
    /// lockfile or shared toolkit dylib.
    #[must_use]
    pub fn is_registry(&self) -> bool {
        matches!(self, Self::Registry { .. })
    }

    #[must_use]
    pub fn describe(&self) -> String {
        match self {
            Self::Checkout(root) => format!("checkout {}", root.display()),
            Self::Git {
                url,
                rev: Some(rev),
            } => format!("{url} at {rev}"),
            Self::Git { url, rev: None } => format!("{url} (default branch)"),
            Self::Registry { version } => format!("tilo-app {version} from the registry"),
        }
    }
}

#[derive(Debug, Clone)]
pub struct Baseline {
    manifest: toml::Table,
    lock: String,
    toolchain: toml::Table,
    sdk_version: Option<String>,
}

impl Baseline {
    pub fn embedded() -> Result<Self> {
        Self::parse(
            EMBEDDED_MANIFEST,
            EMBEDDED_LOCK.to_owned(),
            EMBEDDED_TOOLCHAIN,
            EMBEDDED_SDK_MANIFEST,
        )
    }

    /// The files of the checkout at `root`. A file the checkout lacks falls
    /// back to this CLI's copy.
    pub fn from_checkout(root: &Path) -> Result<Self> {
        let read = |relative: &str, embedded: &'static str| {
            std::fs::read_to_string(root.join(relative)).unwrap_or_else(|_| embedded.to_owned())
        };
        Self::parse(
            &read("Cargo.toml", EMBEDDED_MANIFEST),
            read("Cargo.lock", EMBEDDED_LOCK),
            &read("rust-toolchain.toml", EMBEDDED_TOOLCHAIN),
            &read("crates/sdk/tilo-app/Cargo.toml", EMBEDDED_SDK_MANIFEST),
        )
    }

    fn parse(manifest: &str, lock: String, toolchain: &str, sdk_manifest: &str) -> Result<Self> {
        let manifest = toml::from_str(manifest).context("parsing the SDK workspace Cargo.toml")?;
        let toolchain = toml::from_str(toolchain).context("parsing the SDK rust-toolchain.toml")?;
        let sdk_manifest: toml::Table =
            toml::from_str(sdk_manifest).context("parsing the tilo-app Cargo.toml")?;
        let sdk_version = sdk_manifest
            .get("package")
            .and_then(|package| package.get("version"))
            .and_then(toml::Value::as_str)
            .map(str::to_owned);
        Ok(Self {
            manifest,
            lock,
            toolchain,
            sdk_version,
        })
    }

    /// The version of `tilo-app` these files belong to.
    #[must_use]
    pub fn sdk_version(&self) -> Option<&str> {
        self.sdk_version.as_deref()
    }

    fn locked_packages(&self) -> Vec<toml::Value> {
        toml::from_str::<toml::Table>(&self.lock)
            .ok()
            .and_then(|mut lock| lock.remove("package"))
            .and_then(|packages| match packages {
                toml::Value::Array(packages) => Some(packages),
                _ => None,
            })
            .unwrap_or_default()
    }

    /// Every package name reachable from the SDK in the lockfile. Versions are
    /// ignored, so this can only over-approximate.
    fn sdk_closure(packages: &[toml::Value], roots: &[&str]) -> BTreeSet<String> {
        let mut reached = BTreeSet::new();
        let mut pending: Vec<String> = roots.iter().map(|root| (*root).to_owned()).collect();
        while let Some(name) = pending.pop() {
            if TEST_ONLY.contains(&name.as_str()) || !reached.insert(name.clone()) {
                continue;
            }
            // The app builds an empty crate in its place, which reaches nothing.
            if STUBBED.contains(&name.as_str()) {
                continue;
            }
            let dependencies = packages
                .iter()
                .filter(|package| package.get("name").and_then(toml::Value::as_str) == Some(&name))
                .filter_map(|package| package.get("dependencies").and_then(toml::Value::as_array))
                .flatten()
                .filter_map(toml::Value::as_str)
                .filter_map(|dependency| dependency.split(' ').next());
            pending.extend(dependencies.map(str::to_owned));
        }
        reached
    }
}

#[derive(Debug, Clone)]
pub struct Standalone {
    pub source: SdkSource,
    pub baseline: Baseline,
}

impl Standalone {
    /// The `[patch.crates-io]` table for a graph that reaches `closure`: each patch the SDK's
    /// workspace makes that the graph uses, and the empty `workspace-hack`.
    fn patches(&self, closure: &BTreeSet<String>) -> String {
        let mut stubs = Vec::new();
        let mut patches = Vec::new();
        let registry = self.source.is_registry();
        let workspace_patches = self
            .baseline
            .manifest
            .get("patch")
            .and_then(|patch| patch.get("crates-io"))
            .and_then(toml::Value::as_table);
        for (name, patch) in workspace_patches.into_iter().flatten() {
            if registry || !closure.contains(name) {
                continue;
            }
            if STUBBED.contains(&name.as_str()) {
                stubs.push(format!("{name} = {{ path = {STUB_DIR:?} }}\n"));
                continue;
            }
            let location = match patch.get("path").and_then(toml::Value::as_str) {
                Some(path) => self.source.locate(path),
                None => match git_patch(patch) {
                    Some(location) => location,
                    None => continue,
                },
            };
            patches.push(format!("{name} = {{ {location} }}\n"));
        }
        let mut tail = String::new();
        if !(stubs.is_empty() && patches.is_empty()) {
            tail.push_str("\n[patch.crates-io]\n");
            if !stubs.is_empty() {
                tail.push_str(
                    "# The empty crate Tilo's crates name to unify features: the app builds it\n# itself, so a build outside the workspace needs no registry for it.\n",
                );
                tail.extend(stubs);
            }
            if !patches.is_empty() {
                tail.push_str(
                    "# The forks the SDK is built and tested with; see Tilo's vendor/. Cargo warns\n# about one your features do not reach yet. Keep it for when they do.\n",
                );
                tail.extend(patches);
            }
        }
        tail
    }

    /// The files of a package's Rust crate, `crate_name`, from the crate's own directory: its
    /// manifest on the `tilolang-rust` SDK, a Cargo workspace of its own, its toolchain with the
    /// wasm target, and — from a checkout or git — the SDK's lockfile and the `[patch]` set it is
    /// built and tested with.
    ///
    /// The crate stands in `dir`, a directory of the app's: a checkout the app names by a relative
    /// path is that much further from it. A crate that is also the `program` that runs the package
    /// on this machine (`tilolang new --rust-app`) links the tilolang runtime there, and only there.
    pub fn package_rust_files(
        &self,
        crate_name: &str,
        program: Option<&str>,
        dir: &Path,
    ) -> Result<Vec<(PathBuf, String)>> {
        self.package_crate_files(crate_name, dir, PackageCrate::Wasm, program)
    }

    /// [`Self::package_rust_files`] for a package's native part: a program on the
    /// `tilolang-native` SDK, built for this machine.
    pub fn package_native_files(
        &self,
        crate_name: &str,
        dir: &Path,
    ) -> Result<Vec<(PathBuf, String)>> {
        self.package_crate_files(crate_name, dir, PackageCrate::Native, None)
    }

    fn package_crate_files(
        &self,
        crate_name: &str,
        dir: &Path,
        kind: PackageCrate,
        program: Option<&str>,
    ) -> Result<Vec<(PathBuf, String)>> {
        if let SdkSource::Checkout(root) = &self.source
            && root.is_relative()
            && dir.components().next().is_some()
        {
            let up: PathBuf = dir.components().map(|_| "..").collect();
            let nested = Self {
                source: SdkSource::Checkout(up.join(root)),
                baseline: self.baseline.clone(),
            };
            return nested.package_crate_files(crate_name, Path::new(""), kind, program);
        }
        let packages = self.baseline.locked_packages();
        let sdk = kind.sdk();
        let mut roots = vec![sdk];
        let mut runs = String::new();
        if let Some(program) = program {
            if self.source.is_registry() {
                anyhow::bail!(
                    "a package that runs as a program links the tilolang runtime, which is not \
                     published: make it against a Tilo checkout or `--sdk-git`"
                );
            }
            roots.push(RUNTIME);
            runs = format!(
                "# The program that runs the package on this machine (`cargo run`): its window is\n\
                 # the tilolang runtime's, and its Rust this crate, linked in. A build for wasm\n\
                 # builds the library alone.\n\
                 [[bin]]\nname = {program:?}\npath = \"src/main.rs\"\n\n\
                 [target.'cfg(not(target_arch = \"wasm32\"))'.dependencies]\n\
                 {RUNTIME} = {{ {}, features = [\"app-launch\"] }}\n\n",
                self.source.locate(RUNTIME_DIR),
            );
        }
        let closure = Baseline::sdk_closure(&packages, &roots);
        let mut manifest = format!(
            "[package]\nname = {crate_name:?}\nversion = \"0.1.0\"\nedition = \"2024\"\npublish = false\n\n\
             {}[dependencies]\n{sdk} = {{ {} }}\n\n{runs}\
             # A workspace of its own, beside the package's sources.\n[workspace]\n\n{}",
            kind.build(),
            self.source.locate(kind.sdk_dir()),
            kind.profile(),
        );
        manifest.push_str(&self.patches(&closure));
        let mut toolchain = toml::Table::new();
        if let Some(channel) = self
            .baseline
            .toolchain
            .get("toolchain")
            .and_then(|table| table.get("channel"))
        {
            toolchain.insert("channel".to_owned(), channel.clone());
        }
        if kind == PackageCrate::Wasm {
            toolchain.insert(
                "targets".to_owned(),
                toml::Value::Array(vec![crate::PACKAGE_RUST_TARGET.into()]),
            );
        }
        toolchain.insert("profile".to_owned(), "minimal".into());
        let mut document = toml::Table::new();
        document.insert("toolchain".to_owned(), toml::Value::Table(toolchain));
        let toolchain = format!(
            "# The compiler Tilo is built with, and the target the crate is built for, when it is not this machine.\n{}",
            toml::to_string(&document).context("rendering rust-toolchain.toml")?
        );
        let mut files = vec![
            (PathBuf::from("Cargo.toml"), manifest),
            (PathBuf::from("rust-toolchain.toml"), toolchain),
            (PathBuf::from(".gitignore"), "/target\n".to_owned()),
        ];
        if !self.source.is_registry() {
            files.push((PathBuf::from("Cargo.lock"), self.baseline.lock.clone()));
            files.push((
                Path::new(STUB_DIR).join("Cargo.toml"),
                STUB_MANIFEST.to_owned(),
            ));
            files.push((Path::new(STUB_DIR).join("src/lib.rs"), String::new()));
        }
        Ok(files)
    }
}

/// A `[patch]` fork pinned in git, repeated as the workspace pins it.
fn git_patch(patch: &toml::Value) -> Option<String> {
    let url = patch.get("git").and_then(toml::Value::as_str)?;
    let mut location = format!("git = {url:?}");
    for key in ["rev", "tag", "branch"] {
        if let Some(value) = patch.get(key).and_then(toml::Value::as_str) {
            let _ = write!(location, ", {key} = {value:?}");
        }
    }
    Some(location)
}

/// Whether `path` lies in Cargo's own git or registry cache, which Cargo may
/// delete. `cargo install --git` builds this CLI from there.
#[must_use]
pub fn in_cargo_cache(path: &Path) -> bool {
    let components: Vec<_> = path
        .components()
        .map(std::path::Component::as_os_str)
        .collect();
    components.windows(2).any(|pair| {
        matches!(pair, [first, second]
            if (*first == "git" && *second == "checkouts") || (*first == "registry" && *second == "src"))
    })
}
