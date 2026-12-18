//! Which system interfaces this OS serves, and whether a package fits it.

use std::path::{Path, PathBuf};

use registry_types::interfaces::{InterfaceRequirement, ProvidedInterfaces, Unmet};
use tilo_app_package::Manifest;

use crate::dev_env::dev_override;

pub const SYSTEM_INTERFACES_FILE: &str = "/usr/share/tilo/system-interfaces.toml";
/// Names another declaration instead of [`SYSTEM_INTERFACES_FILE`], in
/// builds that honour developer overrides ([`crate::dev_env::DEV_ENV_OVERRIDES`]).
pub const SYSTEM_INTERFACES_ENV: &str = "TILO_SYSTEM_INTERFACES";

#[derive(Debug, thiserror::Error)]
pub enum InterfacesError {
    #[error("reading {path}: {source}")]
    Read {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("{path} is not a system-interface declaration: {detail}")]
    Parse { path: PathBuf, detail: String },
}

pub fn system_interfaces_path() -> PathBuf {
    dev_override(SYSTEM_INTERFACES_ENV)
        .map_or_else(|| PathBuf::from(SYSTEM_INTERFACES_FILE), PathBuf::from)
}

/// The declaration at `path`; `None` when there is none.
pub fn read_interfaces(path: &Path) -> Result<Option<ProvidedInterfaces>, InterfacesError> {
    let raw = match std::fs::read_to_string(path) {
        Ok(raw) => raw,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(source) => {
            return Err(InterfacesError::Read {
                path: path.to_path_buf(),
                source,
            });
        }
    };
    parse_interfaces(&raw)
        .map(Some)
        .map_err(|detail| InterfacesError::Parse {
            path: path.to_path_buf(),
            detail,
        })
}

/// Parse a declaration's TOML.
///
/// # Errors
///
/// Returns the reason when `raw` is not a declaration, names a malformed
/// interface, service or version, lists a runtime service under a name that
/// is an interface of its own, lists runtime services without serving the
/// runtime interface, or names an oldest runtime version it does not serve.
pub fn parse_interfaces(raw: &str) -> Result<ProvidedInterfaces, String> {
    let provided: ProvidedInterfaces = toml::from_str(raw).map_err(|error| error.to_string())?;
    for (name, version) in &provided.interfaces {
        InterfaceRequirement::new(name, *version).map_err(|error| error.to_string())?;
    }
    for service in &provided.runtime.services {
        if !registry_types::interfaces::valid_interface_name(service) {
            return Err(format!("runtime service {service:?} is not a service name"));
        }
        if provided.interfaces.contains_key(service) {
            return Err(format!(
                "{service} is an interface of its own and a runtime service"
            ));
        }
    }
    if !provided.runtime.services.is_empty()
        && !provided
            .interfaces
            .contains_key(registry_types::interfaces::RUNTIME_INTERFACE)
    {
        return Err("runtime services are listed but the runtime interface is not".into());
    }
    if let Some(oldest) = provided.runtime.oldest {
        let current = provided.version(registry_types::interfaces::RUNTIME_INTERFACE);
        if oldest == 0 || current.is_none_or(|current| oldest > current) {
            return Err(format!(
                "the runtime interface's oldest served version {oldest} is not a version this \
                 system serves{}",
                current.map_or_else(String::new, |current| format!(" (runtime = {current})"))
            ));
        }
    }
    Ok(provided)
}

/// The declaration this build serves: the tree's `system-interfaces.toml`, read when it was
/// built, so no component judges apps by a declaration another component ships it.
const DECLARATION: &str = include_str!("../../../../os/usr/share/tilo/system-interfaces.toml");

/// The interfaces this OS serves; `None` on a host that declares none.
///
/// This build's own declaration, not the image's file: a component swapped onto another image
/// judges apps by what it was built for, and a generation whose components disagree is refused
/// before it runs (`tilo-device-steps`). A developer override names a file instead; one that
/// cannot be read is reported on stderr once and treated as absent, since judging packages
/// against a guess would refuse ones that work.
#[allow(
    clippy::print_stderr,
    reason = "a one-time operator warning; the reader may run before tracing is initialised"
)]
#[expect(
    clippy::expect_used,
    reason = "the carried declaration is a checked repository file"
)]
pub fn system_interfaces() -> Option<ProvidedInterfaces> {
    if dev_override(SYSTEM_INTERFACES_ENV).is_none() {
        // Parsed once: the declaration is a constant, and a device asks for it with nearly every
        // content it reads ([`crate::Catalog::from_env`]).
        static CARRIED: std::sync::OnceLock<ProvidedInterfaces> = std::sync::OnceLock::new();
        return Some(
            CARRIED
                .get_or_init(|| {
                    parse_interfaces(DECLARATION).expect("the carried declaration parses")
                })
                .clone(),
        );
    }
    match read_interfaces(&system_interfaces_path()) {
        Ok(provided) => provided,
        Err(error) => {
            static WARNED: std::sync::Once = std::sync::Once::new();
            WARNED.call_once(|| eprintln!("package-store: {error}"));
            None
        }
    }
}

/// The interface versions `manifest` speaks that `provided` does not serve
/// ([`Manifest::interface_versions`]). Empty when it fits, or when there is
/// no declaration to judge by.
pub fn unmet(provided: Option<&ProvidedInterfaces>, manifest: &Manifest) -> Vec<Unmet> {
    provided.map_or_else(Vec::new, |provided| {
        provided.unmet(&manifest.interface_versions())
    })
}

#[derive(Debug, thiserror::Error)]
#[error(
    "{package} {version} needs system interfaces this Tilo does not provide: {unmet}.\n  \
     It was built for another version of Tilo. Update the system first, or keep the \
     version you have."
)]
pub struct InterfacesUnmet {
    package: String,
    version: String,
    unmet: String,
}

/// Refuse a package that requires a system interface version this OS does not serve: installed, it
/// could not work, and it would sit in front of the image's copy that does.
///
/// # Errors
/// Returns [`InterfacesUnmet`] if this system declares incompatible interfaces.
pub fn fits_os(manifest: &Manifest) -> Result<(), InterfacesUnmet> {
    let provided = system_interfaces();
    let unmet = unmet(provided.as_ref(), manifest);
    if unmet.is_empty() {
        return Ok(());
    }
    Err(InterfacesUnmet {
        package: manifest.package.id.clone(),
        version: manifest.package.version.clone(),
        unmet: registry_types::interfaces::describe_unmet(&unmet),
    })
}

pub fn unmet_at(provided: Option<&ProvidedInterfaces>, manifest_path: &Path) -> Vec<Unmet> {
    let Some(provided) = provided else {
        return Vec::new();
    };
    let mut unmet = std::fs::read_to_string(manifest_path)
        .ok()
        .and_then(|raw| Manifest::from_toml_str(&raw).ok())
        .map_or_else(Vec::new, |manifest| unmet(Some(provided), &manifest));
    unmet.extend(package_format_unmet(manifest_path));
    unmet
}

/// The interface name an installed package's recorded format is judged as.
pub const PACKAGE_INTERFACE: &str = "package";

/// An installed package whose signed record, beside its manifest, is at a
/// package format this build does not read
/// ([`tilo_app_package::tapp::READABLE_FORMATS`]): another Tilo build
/// installed it. Like an app built for another interface version it is
/// behind or ahead of this one, and its next install replaces it
/// ([`crate::integrity::record_current`]).
fn package_format_unmet(manifest_path: &Path) -> Option<Unmet> {
    let signed = manifest_path
        .parent()?
        .join(crate::layout::SIGNED_ROOT_FILE);
    let bytes = std::fs::read(signed).ok()?;
    let format = tilo_app_package::SignedRoot::format_of(&bytes)?;
    (!tilo_app_package::tapp::READABLE_FORMATS.contains(&format)).then(|| Unmet {
        requirement: format!("{PACKAGE_INTERFACE}@{format}"),
        provided: Some(tilo_app_package::TAPP_FORMAT_VERSION),
        oldest: Some(tilo_app_package::TAPP_FORMAT_VERSION),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const SETTINGS: &str = r#"
[package]
id = "so.tilo.settings"
version = "2.0.0"
kind = "app"

[publisher]
identity = "ed25519:0000000000000000000000000000000000000000000000000000000000000000"
signature = ""

[sandbox]
namespaces = ["user"]
seccomp = "tilo-default"
landlock = "strict"

[sandbox.net]
mode = "off"

[sandbox.services]
collab = "optional@1"
system = "required@2"
"#;

    tilo_test_env::scenario! {
        fn interface_versions_are_judged;

        phase a_package_fits_only_the_versions_the_image_serves;
        {
            let manifest = Manifest::from_toml_str(SETTINGS).unwrap();
            let os = |system: u32, runtime: u32| {
                parse_interfaces(&format!(
                    "[interfaces]\nsystem = {system}\nruntime = {runtime}\n\n\
                 [runtime]\nservices = [\"collab\"]\n"
                ))
                .unwrap()
            };

            let older = unmet(Some(&os(1, 1)), &manifest);
            assert_eq!(older.len(), 1);
            assert_eq!(
                older[0].to_string(),
                "system@2 (this system provides system@1)"
            );
            assert!(unmet(Some(&os(2, 1)), &manifest).is_empty());
            let runtime_moved = unmet(Some(&os(2, 2)), &manifest);
            assert_eq!(
                runtime_moved[0].to_string(),
                "collab@1 (this system provides collab@2)"
            );
            assert!(registry_types::interfaces::package_is_behind(
                &runtime_moved
            ));
            assert!(unmet(None, &manifest).is_empty());

            // A build against the runtime version before the current one runs
            // where the image still serves it, and is behind where it does not.
            let ranged = parse_interfaces(
                "[interfaces]\nsystem = 2\nruntime = 2\n\n\
                 [runtime]\nservices = [\"collab\"]\noldest = 1\n",
            )
            .unwrap();
            assert!(
                unmet(Some(&ranged), &manifest).is_empty(),
                "the previous runtime version is served"
            );
            assert_eq!(
                unmet(Some(&os(2, 2)), &manifest)[0].to_string(),
                "collab@1 (this system provides collab@2)"
            );
        }

        phase declarations_are_read_strictly_and_absence_is_not_an_error;
        {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("system-interfaces.toml");
            assert!(read_interfaces(&path).unwrap().is_none());

            std::fs::write(&path, "[interfaces]\nsystem = 1\n").unwrap();
            let provided = read_interfaces(&path).unwrap().unwrap();
            assert_eq!(provided.version("system"), Some(1));

            std::fs::write(
                &path,
                "[interfaces]\nruntime = 2\n\n[runtime]\nservices = [\"collab\"]\noldest = 1\n",
            )
            .unwrap();
            let ranged = read_interfaces(&path).unwrap().unwrap();
            assert_eq!(ranged.served("collab"), Some((1, 2)));

            for bad in [
                "system = 1\n",
                "[interfaces]\nsystem = [1]\n",
                "[interfaces]\nsystem = [1, 2]\n",
                "[interfaces]\nsystem = 0\n",
                "[interfaces]\n\"Sys tem\" = 1\n",
                "[interfaces]\nsystem = \"1\"\n",
                "[interfaces]\nsystem = 1\n[runtime]\nservices = [\"collab\"]\n",
                "[interfaces]\nruntime = 1\nsystem = 1\n[runtime]\nservices = [\"system\"]\n",
                "[interfaces]\nruntime = 2\n[runtime]\nservices = [\"collab\"]\noldest = 3\n",
                "[interfaces]\nruntime = 2\n[runtime]\nservices = [\"collab\"]\noldest = 0\n",
                "[interfaces]\nsystem = 1\n[runtime]\noldest = 1\n",
            ] {
                std::fs::write(&path, bad).unwrap();
                assert!(read_interfaces(&path).is_err(), "{bad:?} parsed");
            }
        }

        phase an_installed_row_is_judged_by_its_manifest;
        {
            let dir = tempfile::tempdir().unwrap();
            let manifest = dir.path().join("manifest.toml");
            std::fs::write(&manifest, SETTINGS).unwrap();
            let old_os = parse_interfaces("[interfaces]\nsystem = 1\n").unwrap();
            assert_eq!(unmet_at(Some(&old_os), &manifest).len(), 2);
            assert!(unmet_at(Some(&old_os), &dir.path().join("missing.toml")).is_empty());
        }

        phase an_installed_record_is_judged_by_the_formats_this_build_reads;
        // An installed package is judged by the formats this build reads, not
        // by the one it writes: the store's apps are still published at
        // package format 1, and such a record is current. A record at a format
        // this build does not read was installed by another Tilo build, and is
        // behind or ahead like an app built for another interface version.
        {
            let dir = tempfile::tempdir().unwrap();
            let manifest = dir.path().join("manifest.toml");
            std::fs::write(&manifest, SETTINGS).unwrap();
            let os = parse_interfaces("[interfaces]\nsystem = 2\n").unwrap();
            let current = unmet_at(Some(&os), &manifest).len();
            let root = |format: u32| {
                let mut bytes = b"TLOPKG\0\0".to_vec();
                bytes.extend(format.to_le_bytes());
                bytes.resize(tilo_app_package::SIGNED_ROOT_LEN, 0);
                bytes
            };
            let signed = dir.path().join(crate::layout::SIGNED_ROOT_FILE);
            for format in tilo_app_package::tapp::READABLE_FORMATS {
                std::fs::write(&signed, root(format)).unwrap();
                assert_eq!(
                    unmet_at(Some(&os), &manifest).len(),
                    current,
                    "format {format} is read"
                );
            }
            let newer = tilo_app_package::TAPP_FORMAT_VERSION + 1;
            std::fs::write(&signed, root(newer)).unwrap();
            let unmet = unmet_at(Some(&os), &manifest);
            assert_eq!(unmet.len(), current + 1);
            let format = unmet.last().unwrap();
            assert_eq!(format.requirement, format!("package@{newer}"));
            assert_eq!(
                format.behind(),
                registry_types::interfaces::Behind::System
            );
        }
    }

    /// A component judges apps by the declaration it was built with, not by a file another one
    /// ships it: no device declares anything at the path this test host runs on.
    #[test]
    fn the_build_carries_the_declaration_it_judges_apps_by() {
        let provided = system_interfaces().expect("the carried declaration");
        assert!(provided.version("system").is_some());
        assert!(provided.version("runtime").is_some());
    }
}
