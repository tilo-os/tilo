//! `app install <file.tapp | URL>` and `app update <app> --from <file>`:
//! a package that did not come from a repository.
//!
//! The rule is the app host's: a valid signature from a publisher this
//! person trusts installs; a valid signature from a self-signed or unknown
//! publisher asks once, naming the publisher as unverified. With no terminal
//! to ask on, that is refused unless `--yes` is given. The installer stays
//! the one verifier: it says who signed the file here, and each device's
//! package cache verifies the same bytes again when it installs the version
//! the workspace records.

use std::io::{BufRead, IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use app_cli::install::{DownloadProgress, staging_dir};
use clap::Args;

/// How a package file is accepted; shared by `install` and `update --from`.
#[derive(Debug, Args, Clone, Default)]
pub struct FileTrust {
    /// Install a package file from an unverified publisher without asking.
    /// Needed where there is no terminal to ask on. It installs as an
    /// ordinary app all the same, given only what its package asks for.
    #[arg(long, short = 'y', alias = "allow-self-signed")]
    pub yes: bool,
    /// Accept a package file only if this publisher (64 hex characters)
    /// signed it; that publisher then counts as trusted.
    #[arg(long, alias = "expect-publisher", value_name = "KEY")]
    pub require_publisher: Option<String>,
    /// Accept a package file only if its package root is this hash (64 hex
    /// characters).
    #[arg(long, alias = "expect-package-root", value_name = "HASH")]
    pub require_package_root: Option<String>,
    /// Accept a package file only if this trusted attestor vouches for it.
    #[arg(long, alias = "expect-attestor", value_name = "ID")]
    pub require_attestor: Option<String>,
}

impl FileTrust {
    /// The first of these options given, for saying it only applies to a
    /// package file.
    pub fn file_only_flag(&self) -> Option<&'static str> {
        [
            (self.yes, "--yes"),
            (self.require_publisher.is_some(), "--require-publisher"),
            (
                self.require_package_root.is_some(),
                "--require-package-root",
            ),
            (self.require_attestor.is_some(), "--require-attestor"),
        ]
        .into_iter()
        .find_map(|(given, flag)| given.then_some(flag))
    }
}

/// Whether `source` names a package file or a link to one rather than an
/// app in a repository: a URL, an existing file, or anything ending in
/// `.tapp` (so a mistyped path says the file is missing, not that no
/// repository has an app by that name).
pub fn is_package_source(source: &str) -> bool {
    is_url(source)
        || Path::new(source)
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("tapp"))
        || Path::new(source).is_file()
}

fn is_url(source: &str) -> bool {
    source.starts_with("https://") || source.starts_with("http://")
}

/// What the package installer says about a file.
#[derive(Debug, serde::Deserialize)]
pub struct Verdict {
    pub id: String,
    pub name: String,
    pub version: String,
    pub publisher: String,
    /// `trusted` or `unverified`.
    #[serde(rename = "verdict")]
    pub signer: String,
}

impl Verdict {
    fn verified(&self) -> bool {
        self.signer == "trusted"
    }
}

/// A package file ready to hand to the installer: the person's own file,
/// or a download staged in the cache (removed when this drops).
struct Source {
    path: PathBuf,
    /// The download's staging file, removed with this.
    _downloaded: Option<app_cli::install::StagingFile>,
}

fn fetch(source: &str, on_progress: &mut dyn FnMut(DownloadProgress)) -> Result<Source, String> {
    if !is_url(source) {
        let path = PathBuf::from(source);
        if !path.is_file() {
            return Err(format!("{source}: no such package file"));
        }
        return Ok(Source {
            path,
            _downloaded: None,
        });
    }
    let dir = staging_dir().ok_or("no cache directory to download the package into")?;
    app_cli::install::sweep_abandoned_downloads(&dir);
    let file = app_cli::install::StagingFile::claim(&dir, "download")
        .map_err(|error| format!("{}: {error}", dir.display()))?;
    let staged = Source {
        path: file.path().to_path_buf(),
        _downloaded: Some(file),
    };
    app_cli::install::download_reporting(source, &staged.path, on_progress)
        .map_err(|error| format!("could not download {source}: {error}"))?;
    Ok(staged)
}

/// Ask the package installer who signed `path`, in this process.
fn check(path: &Path, trust: &FileTrust) -> Result<Verdict, String> {
    let flags = crate::install_cmd::TrustFlags {
        require_package_root: trust.require_package_root.clone(),
        require_publisher: trust.require_publisher.clone(),
        require_attestor: trust.require_attestor.clone(),
        // Self-signed is a verdict here, not a refusal: the person is asked below, and
        // `--yes` answers for them.
        allow_self_signed: true,
    };
    let verdict = crate::install_cmd::file_verdict(path, &flags)
        .map_err(crate::install_cmd::refusal_words)?;
    serde_json::from_value(verdict)
        .map_err(|error| format!("the installer's verdict was unreadable: {error}"))
}

/// The words of the install question, in the person's language: the catalogue beside this
/// crate, English where a translation lacks a message.
pub(crate) fn words(key: &str, args: &[(&str, &str)]) -> String {
    use tilo_history::Messages as _;
    const SOURCE: &str = include_str!("../../../locales/en-US.ftl");
    const TRANSLATIONS: &[(&str, &str)] = &[("de-DE", include_str!("../../../locales/de-DE.ftl"))];
    let shipped = ["en-US", "de-DE"];
    let preference = settings_store::appearance::preferred_language();
    let locale = tilo_history::window_language(preference.as_deref(), &shipped);
    let mut sources = Vec::new();
    if let Some((_, translated)) = TRANSLATIONS.iter().find(|(tag, _)| *tag == locale) {
        sources.push(*translated);
    }
    sources.push(SOURCE);
    let mut fluent = tilo_history::FluentArgs::new();
    for (name, value) in args {
        fluent.set(*name, *value);
    }
    tilo_history::Catalogue::new(&locale, &sources)
        .format(key, &fluent)
        .unwrap_or_else(|| key.to_owned())
}

/// What the question says of an unverified publisher: who the file is, and the short
/// fingerprint of the key that signed it, which a person compares with the one its maker gave.
fn unverified_sentence(verdict: &Verdict) -> String {
    let key = tilo_app_package::trust::short_fingerprint(&verdict.publisher);
    words(
        "install-unverified",
        &[
            ("app", &verdict.name),
            ("version", &verdict.version),
            ("key", &key),
        ],
    )
}

/// Whether an unverified package may go ahead: `--yes`, or a yes typed at the prompt. Without a
/// terminal and without `--yes`, no. Either way it installs as an ordinary app: `--yes` answers
/// this one question and gives it nothing more.
fn accepted(verdict: &Verdict, trust: &FileTrust) -> Result<(), String> {
    if verdict.verified() || trust.yes {
        return Ok(());
    }
    let sentence = unverified_sentence(verdict);
    if let Some(attestor) = &trust.require_attestor {
        // An attestor was demanded; asking would quietly drop the demand.
        let more = words("install-unverified-attestor", &[("attestor", attestor)]);
        return Err(format!("{sentence} {more}"));
    }
    if !(std::io::stdin().is_terminal() && std::io::stderr().is_terminal()) {
        return Err(format!(
            "{sentence} {}",
            words("install-unverified-pass-yes", &[])
        ));
    }
    eprint!(
        "{sentence}\n{}\n{} ",
        words("install-unverified-ordinary", &[]),
        words("install-unverified-ask", &[])
    );
    let _ = std::io::stderr().flush();
    let mut answer = String::new();
    std::io::stdin()
        .lock()
        .read_line(&mut answer)
        .map_err(|error| format!("could not read the answer: {error}"))?;
    let answer = answer.trim().to_lowercase();
    if matches!(answer.as_str(), "y" | "yes" | "j" | "ja") {
        Ok(())
    } else {
        Err(words("install-unverified-declined", &[]))
    }
}

/// What to do with a checked file.
pub enum Change<'a> {
    Install,
    /// Update the installed app with this id from the file.
    Update(&'a str),
}

/// Install or update from a package file or link, asking about an
/// unverified publisher first.
pub fn apply(
    source: &str,
    change: &Change<'_>,
    trust: &FileTrust,
    on_progress: &mut dyn FnMut(DownloadProgress),
) -> ExitCode {
    match prepare(source, change, trust, on_progress) {
        Ok((file, verdict)) => {
            // The runtimes the package names travel with it, the same way an install from the
            // Store brings them: a file is no reason to land an app this computer cannot run.
            let runtime = app_cli::install::tapp_manifest(&file.path).and_then(|manifest| {
                app_cli::install::ensure_runtimes(&verdict.id, &manifest, None, on_progress)
            });
            match runtime {
                Ok(()) => run_installer(&file.path),
                Err(error) => {
                    eprintln!("app: {}", error.user_message());
                    ExitCode::FAILURE
                }
            }
        }
        Err(error) => {
            eprintln!("app: {error}");
            ExitCode::FAILURE
        }
    }
}

fn prepare(
    source: &str,
    change: &Change<'_>,
    trust: &FileTrust,
    on_progress: &mut dyn FnMut(DownloadProgress),
) -> Result<(Source, Verdict), String> {
    let file = fetch(source, on_progress)?;
    let verdict = check(&file.path, trust)?;
    if let Change::Update(id) = change
        && verdict.id != *id
    {
        return Err(format!("{source} is {}, not {id}", verdict.id));
    }
    accepted(&verdict, trust)?;
    Ok((file, verdict))
}

/// Install the package file at `path` in the workspace, as an ordinary app whoever signed it: an
/// update is the same install over the version the workspace runs, which the workspace refuses
/// while it keeps that version, or when another key signed the file.
fn run_installer(path: &Path) -> ExitCode {
    crate::store_verbs::answered(app_cli::device::install_file(path, false))
}
