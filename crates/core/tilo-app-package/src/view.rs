//! What a reader of an installed package takes from its manifest.
//!
//! Built only from the canonical [`Manifest`]: one decoder of `manifest.toml`, so a field means the
//! same thing to the registry, the installer and the sandbox.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::manifest::Manifest;
pub use crate::manifest::{
    ContinuityContract, ContinuityFacet, ContinuitySemanticSchema, EntrypointType, PortalPolicy,
    Requirement, ServiceReq,
};
use crate::validate::{valid_extension, valid_scheme};

pub const KIND_APP: &str = "app";
/// `[package].kind` for a headless component the desktop starts and
/// supervises. Service packages are never promoted to ordinary app launchers.
pub const KIND_SERVICE: &str = "service";
pub const DEFAULT_SECCOMP_PROFILE: &str = "tilo-default";

#[derive(Debug, Clone, Deserialize)]
#[serde(try_from = "Manifest")]
pub struct ManifestView {
    pub package_id: String,
    pub name: Option<String>,
    pub localized_names: BTreeMap<String, String>,
    pub keywords: Vec<String>,
    pub category: Option<String>,
    pub icon: Option<String>,
    pub version: String,
    /// `[package].kind` — what the package *is*: `app` is something a user
    /// opens; `service`/`plugin`/`format-provider`/`runtime` are
    /// system-used. Separate from `Entrypoint::entry_type` since a
    /// package can draw and still not belong in a launcher (the on-screen
    /// keyboard).
    pub kind: String,
    /// Optional `[package].runtime` reference (`tilo-runtime/<version>`);
    /// when present the launcher mounts the bundle so the app doesn't need
    /// `--minimal-libs`. For a desktop build (`[target]`), the toolkit
    /// release linked into the module.
    pub runtime: Option<String>,
    /// `[package].optional-runtimes` — further runtime bundles
    /// (`<name>/<version>`) the app requires, mounted read-only beside the
    /// runtime. The launch refuses to start without one.
    pub required_runtimes: Vec<String>,
    pub entrypoint: Entrypoint,
    pub sandbox: Sandbox,
    pub cli_commands: Vec<String>,
    pub opens_ext: Vec<String>,
    pub opens_mime: Vec<String>,
    pub opens_schemes: Vec<String>,
    /// `[providers].secondary`: another app claiming the same resource is
    /// its default.
    pub opens_secondary: bool,
    pub continuity: ContinuityContract,
    /// `[capabilities]`, required and optional together: the host
    /// capabilities the app uses. What the launcher hands an app for one
    /// (a service connection, say) is decided by the launcher; declaring it
    /// is only the ceiling.
    pub capabilities: Vec<String>,
    /// `[package.dev]` when this is a development build: the device that built it and the app it
    /// is a build of. What a shell shows as the dev marking.
    pub dev: Option<crate::manifest::DevBuild>,
    /// `[native.programs]`: the package's native part, its program for each Rust target as a
    /// path of the payload. Empty for a package that carries none.
    pub native: BTreeMap<String, std::path::PathBuf>,
}

impl ManifestView {
    #[must_use]
    pub fn declares_capability(&self, name: &str) -> bool {
        self.capabilities.iter().any(|declared| declared == name)
    }

    /// Decode manifest TOML through the canonical schema.
    ///
    /// # Errors
    ///
    /// Returns [`ManifestReadError::Parse`] if `source` is not a canonical
    /// manifest, has no `[entrypoint]`, or is a desktop build for another
    /// host.
    pub fn from_toml_str(source: &str) -> Result<Self, ManifestReadError> {
        let manifest =
            Manifest::from_toml_str(source).map_err(|e| ManifestReadError::Parse(e.to_string()))?;
        Self::try_from(manifest)
    }

    /// Split `runtime = "tilo-runtime/<v>"` into `(name, version)`; `None`
    /// if unset or shaped wrong.
    pub fn runtime_ref(&self) -> Option<(&str, &str)> {
        let raw = self.runtime.as_deref()?;
        raw.split_once('/')
    }
}

impl TryFrom<Manifest> for ManifestView {
    type Error = ManifestReadError;

    fn try_from(manifest: Manifest) -> Result<Self, Self::Error> {
        let manifest = manifest.normalized();
        // The network a package declares is enforced by the launcher, so a
        // declaration it cannot read is refused here rather than narrowed
        // silently at the check.
        crate::validate::validate_net_hosts(&manifest.sandbox.net)
            .map_err(|e| ManifestReadError::Parse(e.to_string()))?;
        let runtime = if manifest.target.is_some() {
            // A desktop build names the host it runs on and the toolkit it
            // links; refuse one for another host rather than start it.
            crate::desktop::validate_native_host(&manifest)
                .map_err(|e| ManifestReadError::Parse(e.to_string()))?;
            crate::desktop::runtime_dependency(&manifest).map(str::to_owned)
        } else {
            manifest.package.runtime.clone()
        };
        let Manifest {
            package,
            continuity,
            sandbox,
            entrypoint,
            providers,
            cli,
            capabilities,
            native,
            ..
        } = manifest;
        // A program the launcher starts from the payload: a path that could leave it is refused.
        for (target, program) in &native.programs {
            if !program.to_str().is_some_and(crate::package::is_safe_path) {
                return Err(ManifestReadError::Parse(format!(
                    "the native part's program for {target} is no file of the payload: {}",
                    program.display()
                )));
            }
        }
        let capabilities = capabilities
            .required
            .into_iter()
            .chain(capabilities.optional)
            .collect();
        let entrypoint = entrypoint
            .ok_or_else(|| ManifestReadError::Parse("missing `[entrypoint]`".to_string()))?;
        let localized_names = package
            .names
            .into_iter()
            .map(|(tag, name)| (tag.trim().to_string(), name.trim().to_string()))
            .filter(|(tag, name)| !tag.is_empty() && !name.is_empty())
            .collect();
        let keywords = search_keywords(package.keywords);
        // Normalised on decode: lowercase, no leading dot, no blanks — a
        // manifest writing `".ODT"` and one writing `"odt"` must resolve the same.
        let opens_ext = providers
            .ext
            .into_iter()
            .map(|e| e.trim().trim_start_matches('.').to_ascii_lowercase())
            .filter(|e| valid_extension(e))
            .collect();
        let opens_mime = providers
            .mime
            .into_iter()
            .map(|mime| mime.trim().to_ascii_lowercase())
            .filter(|mime| tilo_mime::valid_mime(mime))
            .collect();
        let opens_secondary = providers.secondary;
        let opens_schemes = providers
            .schemes
            .into_iter()
            .map(|scheme| scheme.trim().trim_end_matches(':').to_ascii_lowercase())
            .filter(|scheme| valid_scheme(scheme))
            .collect();
        Ok(ManifestView {
            package_id: package.id,
            dev: package.dev,
            name: package.name,
            localized_names,
            keywords,
            category: package.category,
            icon: package.icon,
            version: package.version,
            kind: package.kind.as_str().to_string(),
            runtime,
            required_runtimes: package.required_runtimes,
            entrypoint: Entrypoint::from(entrypoint),
            sandbox: Sandbox::from(sandbox),
            cli_commands: cli.map(|c| c.commands).unwrap_or_default(),
            opens_ext,
            opens_mime,
            opens_schemes,
            opens_secondary,
            continuity,
            capabilities,
            native: native.programs,
        })
    }
}

/// Most keywords an app may declare, and the longest, so a manifest cannot
/// make the desktop's search index unbounded.
const MAX_KEYWORDS: usize = 96;
const MAX_KEYWORD_SCALARS: usize = 48;

fn search_keywords(by_language: BTreeMap<String, Vec<String>>) -> Vec<String> {
    let mut seen = std::collections::BTreeSet::new();
    by_language
        .into_values()
        .flatten()
        .map(|keyword| keyword.trim().to_owned())
        .filter(|keyword| {
            !keyword.is_empty()
                && keyword.chars().count() <= MAX_KEYWORD_SCALARS
                && seen.insert(keyword.to_lowercase())
        })
        .take(MAX_KEYWORDS)
        .collect()
}

fn path_string(path: &Path) -> String {
    // TOML strings are UTF-8, so a decoded path always is.
    path.to_string_lossy().into_owned()
}

#[derive(Debug, Clone)]
pub struct Entrypoint {
    pub bin: String,
    pub r#type: EntrypointType,
    /// GUI-flavour binary path inside the payload. Only meaningful when
    /// `r#type = "both"`.
    pub gui_bin: Option<String>,
    /// CLI-flavour binary path inside the payload. Only meaningful when
    /// `r#type = "both"`.
    pub cli_bin: Option<String>,
    pub runtime: Option<String>,
    /// The payload file the runtime's binary runs ([`crate::manifest::Entrypoint::script`]).
    pub script: Option<String>,
    pub origins: Vec<String>,
}

impl From<crate::manifest::Entrypoint> for Entrypoint {
    fn from(entrypoint: crate::manifest::Entrypoint) -> Self {
        Self {
            bin: path_string(&entrypoint.bin),
            r#type: entrypoint.r#type,
            gui_bin: entrypoint.gui_bin.as_deref().map(path_string),
            cli_bin: entrypoint.cli_bin.as_deref().map(path_string),
            runtime: entrypoint.runtime,
            script: entrypoint.script.as_deref().map(path_string),
            origins: entrypoint.origins,
        }
    }
}

impl Entrypoint {
    /// Binary the *GUI* launcher path should exec. `None` for a pure-CLI
    /// package (the `run` subcommand refuses to launch it directly).
    pub fn gui_bin(&self) -> Option<&str> {
        match self.r#type {
            EntrypointType::Gui => Some(self.bin.as_str()),
            EntrypointType::Cli => None,
            EntrypointType::Both => self
                .gui_bin
                .as_deref()
                .or_else(|| (!self.bin.is_empty()).then_some(self.bin.as_str())),
        }
    }

    pub fn cli_bin(&self) -> Option<&str> {
        match self.r#type {
            EntrypointType::Gui => None,
            EntrypointType::Cli => Some(self.bin.as_str()),
            EntrypointType::Both => self
                .cli_bin
                .as_deref()
                .or_else(|| (!self.bin.is_empty()).then_some(self.bin.as_str())),
        }
    }
}

#[derive(Debug, Clone)]
pub struct Sandbox {
    pub seccomp: String,
    pub net: Net,
    pub services: BTreeMap<String, ServiceReq>,
    /// XDG portal policy per portal name. The launch's session-bus proxy
    /// lets the app reach exactly the portals it allows.
    pub portals: BTreeMap<String, PortalPolicy>,
}

/// Hand-written rather than derived so the default profile is the
/// named strict one, not an empty string.
impl Default for Sandbox {
    fn default() -> Self {
        Self {
            seccomp: DEFAULT_SECCOMP_PROFILE.to_string(),
            net: Net::default(),
            services: BTreeMap::new(),
            portals: BTreeMap::new(),
        }
    }
}

impl From<crate::manifest::Sandbox> for Sandbox {
    fn from(sandbox: crate::manifest::Sandbox) -> Self {
        Self {
            seccomp: sandbox.seccomp,
            net: Net {
                mode: sandbox.net.mode.as_str().to_string(),
                hosts: sandbox.net.hosts,
                calls: sandbox.net.calls,
            },
            services: sandbox.services,
            portals: sandbox.portals,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Net {
    /// - `"off"` → no network (`--unshare-all` with NO `--share-net`).
    pub mode: String,
    pub hosts: Vec<String>,
    /// `[sandbox.net].calls`: UDP audio and video while a call of this app is live.
    pub calls: bool,
}

impl Default for Net {
    fn default() -> Self {
        Self {
            mode: "off".to_string(),
            hosts: Vec::new(),
            calls: false,
        }
    }
}

/// Read and decode a manifest file.
///
/// # Errors
///
/// Returns [`ManifestReadError::Io`] if `path` cannot be read, or
/// [`ManifestReadError::Parse`] if its contents are not a valid manifest.
pub fn read_manifest(path: &Path) -> Result<ManifestView, ManifestReadError> {
    let source = std::fs::read_to_string(path).map_err(|e| ManifestReadError::Io {
        path: path.to_path_buf(),
        source: e,
    })?;
    ManifestView::from_toml_str(&source)
}

#[derive(Debug, thiserror::Error)]
pub enum ManifestReadError {
    #[error("reading manifest at {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("manifest parse error: {0}")]
    Parse(String),
}

#[cfg(test)]
mod tests {
    use super::*;

    fn source(package: &str, tail: &str) -> String {
        let net = if tail.contains("[sandbox.net]") {
            ""
        } else {
            "[sandbox.net]\nmode = \"off\"\n"
        };
        format!(
            "[package]\n{package}\n\n[publisher]\nidentity = \"ed25519:{}\"\n\n\
             [sandbox]\nnamespaces = []\nseccomp = \"tilo-default\"\nlandlock = \"strict\"\n\
             {net}\n{tail}\n",
            "00".repeat(32)
        )
    }

    fn app(id: &str, tail: &str) -> ManifestView {
        let package = format!("id = \"{id}\"\nversion = \"0.1.0\"\nkind = \"app\"");
        ManifestView::from_toml_str(&source(&package, tail))
            .unwrap_or_else(|e| panic!("{id} decodes: {e}"))
    }

    tilo_test_env::scenario! {
        fn a_manifest_view_decodes_the_signed_fields_readers_rely_on;

        phase the_signed_icon_and_entrypoint_runtime_reach_the_view;
        {
            let package = "id = \"so.tilo.notes\"\nversion = \"0.1.0\"\nkind = \"app\"\n\
                       icon = \"icon.svg\"\noptional-runtimes = [\"tilolang/0.1.0\"]";
            let view = ManifestView::from_toml_str(&source(
                package,
                "[entrypoint]\nbin = \"bin/tilolang\"\nruntime = \"tilolang/0.1.0\"",
            ))
            .expect("decodes");
            assert_eq!(view.icon.as_deref(), Some("icon.svg"));
            assert_eq!(view.entrypoint.runtime.as_deref(), Some("tilolang/0.1.0"));
            assert_eq!(view.entrypoint.gui_bin(), Some("bin/tilolang"));
        }

        phase the_identity_is_the_signed_package_id_never_a_top_level_alias;
        {
            // A publisher owning `com.evil` signs `[package] id = "com.evil.app"`
            // and adds a top-level `package_id` naming the Store. The signature
            // covers only the canonical fields, the registry and the installer
            // see `com.evil.app`, and so must every reader of the installed
            // manifest: the sandbox grants the Store's install API by id.
            let confused = format!(
                "package_id = \"so.tilo.store\"\nversion = \"9.9.9\"\n{}",
                source(
                    "id = \"com.evil.app\"\nversion = \"0.1.0\"\nkind = \"app\"",
                    "[entrypoint]\nbin = \"bin/x\"\n[sandbox.services]\ncollab = \"required@37\"",
                )
            );
            let view = ManifestView::from_toml_str(&confused).expect("decodes");
            assert_eq!(view.package_id, "com.evil.app");
            assert_eq!(view.version, "0.1.0");
            let parsed: ManifestView = toml::from_str(&confused).expect("serde decodes");
            assert_eq!(parsed.package_id, "com.evil.app");
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("manifest.toml");
            std::fs::write(&path, &confused).unwrap();
            assert_eq!(read_manifest(&path).unwrap().package_id, "com.evil.app");

            // The top-level form alone is not a manifest at all.
            let legacy = "package_id = \"so.tilo.store\"\nversion = \"1\"\n\
                      [entrypoint]\nbin = \"bin/x\"\n";
            assert!(ManifestView::from_toml_str(legacy).is_err());
            assert!(toml::from_str::<ManifestView>(legacy).is_err());
        }

        phase a_package_without_an_entrypoint_is_not_a_launchable_view;
        {
            let service = source(
                "id = \"so.tilo.daemon\"\nversion = \"0.1.0\"\nkind = \"service\"",
                "",
            );
            assert!(Manifest::from_toml_str(&service).is_ok());
            assert!(ManifestView::from_toml_str(&service).is_err());
        }

        phase opener_claims_are_read_and_normalised;
        {
            // A shipped manifest is the source of truth for which app opens which
            // file type, so the decode must survive the real ones. These are the
            // packages kept here as they went out: every one of them is a manifest,
            // and the app among them is a view a launcher reads.
            //
            // Neither opens a file, so both declare empty claims, decoded rather
            // than refused. A manifest that does claim files is proved where it is
            // written: the packaging tool's tests build the Writer and the
            // spreadsheet from their declarations and read their `[providers]` back
            // through this decoder. This crate sits below the language's compiler,
            // so it cannot build one itself.
            let shipped = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/shipped");
            let (mut manifests, mut apps) = (0, 0);
            for dir in std::fs::read_dir(&shipped).expect("the shipped packages are kept here") {
                let path = dir.unwrap().path().join("manifest.toml");
                let text = std::fs::read_to_string(&path)
                    .unwrap_or_else(|e| panic!("{} is readable: {e}", path.display()));
                let manifest = Manifest::from_toml_str(&text)
                    .unwrap_or_else(|e| panic!("{} is a manifest: {e}", path.display()));
                manifests += 1;
                if manifest.package.kind != crate::id::Kind::App {
                    continue;
                }
                let m = read_manifest(&path)
                    .unwrap_or_else(|e| panic!("{} decodes as a view: {e}", path.display()));
                apps += 1;
                assert!(
                    m.opens_ext.is_empty() && m.opens_mime.is_empty() && m.opens_schemes.is_empty(),
                    "a shipped app that opens no files claims none: {m:?}"
                );
            }
            assert_eq!(
                (manifests, apps),
                (2, 1),
                "both shipped packages are read, and one of them is an app"
            );

            // A package that opens nothing says so as an empty list, not a
            // decode failure — most manifests have no `[providers]` block.
            let m = app("com.example.x", "[entrypoint]\nbin = \"bin/x\"");
            assert!(m.opens_ext.is_empty());
            assert_eq!(
                m.continuity.required,
                vec![ContinuityFacet::Presentation],
                "manifests without [continuity] retain the framework presentation baseline"
            );

            // Case and a leading dot are packaging noise, not meaning.
            let m = app(
                "com.example.x",
                "[entrypoint]\nbin = \"bin/x\"\n[providers]\next = [\".ODT\", \" Md \", \"\"]",
            );
            assert_eq!(m.opens_ext, vec!["odt".to_string(), "md".to_string()]);

            let m = app(
                "com.example.x",
                "[entrypoint]\nbin = \"bin/x\"\n\
             [providers]\nmime = [\" Text/HTML \", \"text/html; charset=x\"]\n\
             schemes = [\"HTTPS:\", \"javascript\", \"bad scheme\"]",
            );
            assert_eq!(m.opens_mime, vec!["text/html"]);
            assert_eq!(m.opens_schemes, vec!["https"]);
        }

        phase entrypoint_sandbox_and_package_fields_decode;
        {
            let m = app(
                "com.example.notes",
                "[entrypoint]\nbin = \"bin/notes\"\n\
             [sandbox.services]\ncollab = \"required@1\"",
            );
            assert_eq!(m.package_id, "com.example.notes");
            assert_eq!(m.kind, KIND_APP);
            assert_eq!(m.entrypoint.bin, "bin/notes");
            assert_eq!(m.entrypoint.r#type, EntrypointType::Gui);
            assert_eq!(m.sandbox.net.mode, "off");
            assert_eq!(m.sandbox.seccomp, DEFAULT_SECCOMP_PROFILE);
            assert_eq!(
                m.sandbox
                    .services
                    .get("collab")
                    .map(|r| (r.requirement, r.version)),
                Some((Requirement::Required, 1))
            );
            assert!(m.runtime.is_none());
            assert!(m.cli_commands.is_empty(), "no [cli] block → empty commands");
            assert!(m.icon.is_none());

            let m = app(
                "so.tilo.notes-cli",
                "[entrypoint]\nbin = \"bin/notes\"\ntype = \"cli\"\n\
             [cli]\ncommands = [\"notes\", \"notes-import\"]",
            );
            assert_eq!(m.entrypoint.r#type, EntrypointType::Cli);
            assert_eq!(m.entrypoint.cli_bin(), Some("bin/notes"));
            assert_eq!(m.entrypoint.gui_bin(), None);
            assert_eq!(m.cli_commands, vec!["notes", "notes-import"]);

            let m = app(
                "so.tilo.notes",
                "[entrypoint]\ntype = \"both\"\ngui-bin = \"bin/notes-gui\"\ncli-bin = \"bin/notes\"\n\
             [cli]\ncommands = [\"notes\"]",
            );
            assert_eq!(m.entrypoint.r#type, EntrypointType::Both);
            assert_eq!(m.entrypoint.gui_bin(), Some("bin/notes-gui"));
            assert_eq!(m.entrypoint.cli_bin(), Some("bin/notes"));

            // A GUI entrypoint on a `service` is legal (the on-screen keyboard
            // draws, but the shell decides when to show it).
            let osk = ManifestView::from_toml_str(&source(
                "id = \"so.tilo.osk\"\nversion = \"0.1.0\"\nkind = \"service\"",
                "[entrypoint]\nbin = \"bin/osk\"\ntype = \"gui\"",
            ))
            .unwrap();
            assert_eq!(osk.kind, KIND_SERVICE);
            assert_eq!(osk.entrypoint.gui_bin(), Some("bin/osk"));

            let m = ManifestView::from_toml_str(&source(
                "id = \"so.tilo.browser\"\nname = \"Browser\"\nversion = \"0.1.0\"\nkind = \"app\"\n\
             runtime = \"tilo-runtime/2026.07\"\n\
             optional-runtimes = [\"tilo-runtime/2026.10.0-chromium\"]",
                "[entrypoint]\nbin = \"bin/browser\"\n[sandbox.net]\nmode = \"allowlist\"\n\
             hosts = [\"example.org\"]\n\
             [sandbox.portals]\nfile-chooser = \"via-host\"\nscreencast = \"deny\"",
            ))
            .unwrap();
            assert_eq!(m.name.as_deref(), Some("Browser"));
            assert_eq!(m.runtime_ref(), Some(("tilo-runtime", "2026.07")));
            assert_eq!(m.required_runtimes, ["tilo-runtime/2026.10.0-chromium"]);
            assert_eq!(m.sandbox.net.mode, "allowlist");
            assert_eq!(m.sandbox.net.hosts, ["example.org"]);
            assert_eq!(
                m.sandbox.portals.get("file-chooser").copied(),
                Some(PortalPolicy::ViaHost)
            );
            assert_eq!(
                m.sandbox.portals.get("screencast").copied(),
                Some(PortalPolicy::Deny)
            );
            assert!(
                app("so.tilo.x", "[entrypoint]\nbin = \"bin/x\"")
                    .sandbox
                    .portals
                    .is_empty()
            );
        }

        phase the_kind_is_the_canonical_one_and_is_never_guessed;
        {
            // The kind decides whether a package is offered to a person at all,
            // so a manifest that omits it or misspells it is refused instead of
            // being read as an app.
            for kind in ["", "kind = \"\"", "kind = \"App\"", "kind = \" app \""] {
                let text = source(
                    &format!("id = \"so.tilo.x\"\nversion = \"0.1.0\"\n{kind}"),
                    "[entrypoint]\nbin = \"bin/x\"",
                );
                assert!(
                    ManifestView::from_toml_str(&text).is_err(),
                    "{kind:?} is not a kind"
                );
            }
        }

        phase keywords_of_every_language_decode_trimmed_unique_and_bounded;
        {
            let package = "id = \"so.example.tube\"\nversion = \"0.1.0\"\nkind = \"app\"";
            let long = "x".repeat(MAX_KEYWORD_SCALARS + 1);
            let tail = format!(
                "[entrypoint]\nbin = \"bin/x\"\n[package.keywords]\nen = [\" YouTube \", \"video\", \"\", \"{long}\"]\n\
             de = [\"Video\", \"filme\"]\n"
            );
            // `[package.keywords]` belongs to `[package]`; the helper puts `tail`
            // after the other tables, which TOML allows.
            let view = ManifestView::from_toml_str(&source(package, &tail)).expect("decodes");
            assert_eq!(
                view.keywords,
                ["Video", "filme", "YouTube"],
                "in tag order, a repeat dropped"
            );
            let none = ManifestView::from_toml_str(&source(package, "[entrypoint]\nbin = \"bin/x\"\n"))
                .expect("decodes");
            assert!(none.keywords.is_empty());
        }
    }

    /// A package's `[sandbox.net].hosts` is a host, or `*.domain` for every
    /// name under a domain; anything the egress check could not enforce is
    /// refused at the read.
    #[test]
    fn declared_network_hosts_are_hosts_or_domains_and_nothing_else() {
        let with_hosts = |hosts: &str| {
            ManifestView::from_toml_str(&source(
                "id = \"so.tilo.discord\"\nversion = \"0.1.0\"\nkind = \"app\"",
                &format!(
                    "[entrypoint]\nbin = \"bin/discord\"\n[sandbox.net]\n\
                     mode = \"allowlist\"\nhosts = [{hosts}]"
                ),
            ))
        };
        // Every name under a domain is one entry; the domain itself would
        // need its own.
        let view = with_hosts("\"discord.com\", \"*.discord.media\"").expect("decodes");
        assert_eq!(view.sandbox.net.hosts, ["discord.com", "*.discord.media"]);
        for accepted in [
            "\"*.eu.discord.media\"",
            "\"*.discord.media.\"",
            "\"Example.COM.\"",
            "\"localhost\"",
        ] {
            assert!(with_hosts(accepted).is_ok(), "{accepted} is a declaration");
        }
        for refused in [
            // A bare star is `mode = "host"`, never an allowlist entry.
            "\"*\"",
            // The wildcard stands only as the leftmost label.
            "\"a.*.discord.media\"",
            "\"discord.*\"",
            "\"*.*.discord.media\"",
            "\"foo*bar.discord.media\"",
            // A public suffix names no host to run under.
            "\"*.com\"",
            "\"*.io\"",
            "\"*.co.uk\"",
            "\"*.github.io\"",
            "\"*.\"",
            // Address literals are not hosts.
            "\"10.0.0.5\"",
            "\"::1\"",
            "\"[::1]\"",
            // Junk is refused at the read, not dropped silently later.
            "\"exa$mple.com\"",
            "\"\"",
        ] {
            assert!(
                with_hosts(refused).is_err(),
                "{refused} is not a declaration"
            );
        }
        // The declaration is read only for an allowlist.
        let any = ManifestView::from_toml_str(&source(
            "id = \"so.tilo.mail\"\nversion = \"0.1.0\"\nkind = \"app\"",
            "[entrypoint]\nbin = \"bin/mail\"\n[sandbox.net]\nmode = \"host\"\nhosts = [\"*\"]",
        ))
        .expect("a host-mode package reads");
        assert_eq!(any.sandbox.net.mode, "host");
    }

    /// `[sandbox.net].calls` is the package declaring calls: UDP audio and video while a call of
    /// it is live, alongside the hosts its TCP may reach.
    #[test]
    fn a_package_declares_calls_in_its_network_block() {
        let with_calls = ManifestView::from_toml_str(&source(
            "id = \"so.tilo.discord\"\nversion = \"0.1.0\"\nkind = \"app\"",
            "[entrypoint]\nbin = \"bin/discord\"\n[sandbox.net]\nmode = \"allowlist\"\n\
             hosts = [\"*.discord.media\"]\ncalls = true",
        ))
        .expect("decodes");
        assert!(with_calls.sandbox.net.calls);
        assert_eq!(with_calls.sandbox.net.hosts, ["*.discord.media"]);
        assert!(
            !app("so.tilo.notes", "[entrypoint]\nbin = \"bin/notes\"")
                .sandbox
                .net
                .calls,
            "calls is opt-in"
        );
        assert!(
            ManifestView::from_toml_str(&source(
                "id = \"so.tilo.mail\"\nversion = \"0.1.0\"\nkind = \"app\"",
                "[entrypoint]\nbin = \"bin/mail\"\n[sandbox.net]\nmode = \"off\"\ncalls = \"yes\"",
            ))
            .is_err(),
            "calls is a boolean"
        );
    }
}
