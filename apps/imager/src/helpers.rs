//! The helpers this binary also runs before the app starts: the privileged writer and
//! the staging helper.

/// One of the helpers the binary also is: it answers `Some(exit code)` for a command line that
/// is its own, `None` for any other.
pub(crate) struct Helper {
    pub run: fn(&[String]) -> Result<Option<i32>, String>,
}

/// Run the first helper `args` is for, answering the exit code the process ends with; `None`
/// when the command line is the installer's own.
pub(crate) fn run(args: &[String]) -> Option<i32> {
    for helper in HELPERS {
        match (helper.run)(args) {
            Ok(None) => {}
            Ok(Some(code)) => return Some(code),
            Err(error) => {
                eprintln!("Error: {error}");
                return Some(1);
            }
        }
    }
    None
}

pub(crate) const HELPERS: &[Helper] = &[
    Helper {
        run: hardware_report,
    },
    #[cfg(feature = "installation")]
    Helper {
        run: |args| crate::setup::staging::capacity_probe::maybe_run(args),
    },
    #[cfg(feature = "installation")]
    Helper {
        run: |args| crate::setup::desktop_worker::maybe_run_desktop_helper(args),
    },
    Helper { run: write_helper },
    Helper {
        run: customize_image,
    },
    #[cfg(feature = "installation")]
    Helper {
        run: |args| crate::setup::staging::helper::maybe_run_staging_helper(args),
    },
    #[cfg(feature = "installation")]
    Helper {
        run: |args| crate::backend::staging::final_bootnext::maybe_run(args),
    },
    #[cfg(feature = "installation")]
    Helper {
        run: |args| crate::setup::staging::cli::maybe_run_staging_request(args),
    },
    Helper { run: package_smoke },
    Helper {
        run: flatpak_probe_smoke,
    },
];

fn hardware_report(args: &[String]) -> Result<Option<i32>, String> {
    if args.get(1).map(String::as_str) != Some("--hardware-report") {
        return Ok(None);
    }
    let [_, _, path] = args else {
        return Err("Usage: imager --hardware-report FILE.json".into());
    };
    save_report(
        std::path::Path::new(path),
        &hardware_report::SupportReport::probe(),
    )?;
    Ok(Some(0))
}

/// Publish a complete, importable report without overwriting a previous scan.
pub(crate) fn save_report(
    path: &std::path::Path,
    report: &hardware_report::SupportReport,
) -> Result<(), String> {
    use std::io::Write as _;

    let bytes = report.to_json()?;
    let checked = hardware_report::SupportReport::import_json(&bytes)?;
    if checked.architecture.is_none() {
        return Err("Could not determine this computer’s processor architecture.".into());
    }
    let directory = path.parent().unwrap_or_else(|| std::path::Path::new("."));
    let mut file = tempfile::NamedTempFile::new_in(directory).map_err(|e| e.to_string())?;
    file.write_all(&bytes).map_err(|e| e.to_string())?;
    file.persist_noclobber(path)
        .map_err(|e| format!("Could not save {}: {}", path.display(), e.error))?;
    Ok(())
}

fn write_helper(args: &[String]) -> Result<Option<i32>, String> {
    crate::write::maybe_run_write_helper(args).map_err(|error| error.to_string())
}

fn customize_image(args: &[String]) -> Result<Option<i32>, String> {
    crate::customize_image::maybe_run(args).map_err(|error| error.to_string())
}

fn package_smoke(args: &[String]) -> Result<Option<i32>, String> {
    Ok(args
        .iter()
        .any(|arg| arg == "--tilo-package-smoke")
        .then_some(0))
}

fn flatpak_probe_smoke(args: &[String]) -> Result<Option<i32>, String> {
    if !args.iter().any(|arg| arg == "--tilo-flatpak-probe-smoke") {
        return Ok(None);
    }
    if !cfg!(feature = "flatpak-media-writer")
        || std::env::var("TILO_IMAGER_FLATPAK").as_deref() != Ok("1")
    {
        return Err("the Flatpak probe smoke test is outside its sandbox".into());
    }
    let drives = crate::backend::probe::probe()
        .ok_or("the Flatpak could not reconcile lsblk with host UDisks2 inventory")?;
    if drives.is_empty() {
        return Err("the Flatpak returned an empty drive inventory".into());
    }
    Ok(Some(0))
}

#[cfg(test)]
mod tests {
    fn args(rest: &[&str]) -> Vec<String> {
        std::iter::once("imager")
            .chain(rest.iter().copied())
            .map(str::to_owned)
            .collect()
    }

    #[test]
    fn helpers_answer_only_their_own_command_lines() {
        assert_eq!(
            super::run(&args(&["--tilo-package-smoke"])),
            Some(0),
            "the packaging probe ends before the app starts"
        );
        assert_eq!(super::run(&args(&["--hardware-report"])), Some(1));
        #[cfg(feature = "installation")]
        assert_eq!(
            super::run(&args(&["--tilo-final-bootnext"])),
            Some(1),
            "a helper's refused command line ends the process with 1"
        );
        #[cfg(not(feature = "installation"))]
        assert_eq!(
            super::run(&args(&["--tilo-final-bootnext"])),
            None,
            "the Tilo app is no staging helper"
        );
        assert_eq!(
            super::run(&args(&["--customize-image"])),
            Some(1),
            "an incomplete customization is refused before GUI startup"
        );
        for app in [&[][..], &["--setup"]] {
            assert_eq!(
                super::run(&args(app)),
                None,
                "the app's own command line starts the app"
            );
        }
    }
}
