//! Native host architecture for selecting bootable installation media.

// Linux reports the root compatible string. A report from another OS
// may preserve that board ID without the SoC or a processor name.
pub(super) fn snapdragon_x_board(board: &str) -> Option<(&'static str, &'static str)> {
    Some(match board {
        "lenovo,thinkpad-t14s-lcd" => ("Lenovo", "ThinkPad T14s Gen 6 LCD"),
        "lenovo,thinkpad-t14s-oled" => ("Lenovo", "ThinkPad T14s Gen 6 OLED"),
        "lenovo,yoga-slim7x" => ("Lenovo", "Yoga Slim 7x"),
        "asus,vivobook-s15" => ("ASUS", "Vivobook S 15"),
        "asus,zenbook-a14-ux3407ra" => ("ASUS", "Zenbook A14 UX3407RA"),
        "dell,inspiron-14-plus-7441" => ("Dell", "Inspiron 14 Plus 7441"),
        "dell,latitude-7455" => ("Dell", "Latitude 7455"),
        "dell,xps13-9345" => ("Dell", "XPS 13 9345"),
        "hp,elitebook-ultra-g1q" => ("HP", "EliteBook Ultra G1q"),
        "hp,omnibook-x14" => ("HP", "OmniBook X 14-fe0"),
        "medion,sprchrgd14s1" => ("Medion", "SPRCHRGD 14 S1"),
        "microsoft,denali-oled" => ("Microsoft", "Surface Pro 11 OLED"),
        "microsoft,romulus13" => ("Microsoft", "Surface Laptop 7 13.8-inch"),
        "microsoft,romulus15" => ("Microsoft", "Surface Laptop 7 15-inch"),
        _ => return None,
    })
}

/// A Snapdragon X processor or a board that requires its own boot files.
/// A PC can also have a Snapdragon X65 modem or an X1 model name.
#[must_use]
pub fn names_snapdragon_x(text: &str) -> bool {
    let name = text.to_ascii_lowercase().replace("(r)", "");
    if snapdragon_x_board(name.trim()).is_some() {
        return true;
    }
    let mut words = name
        .split(|c: char| !c.is_ascii_alphanumeric() && c != '-')
        .filter(|word| !word.is_empty())
        .peekable();
    while let Some(word) = words.next() {
        // Some Windows reports repeat the SKU after an underscore.
        // The family name alone (e.g. Vivobook S 15) also covers Intel PCs.
        if matches!(word, "s5507qa" | "ux3407ra") {
            return true;
        }
        // Retail codes add a configuration suffix after the model number.
        // Compare whole segments so that similar Intel models stay distinct.
        if matches!(
            word.split('-').next(),
            Some("np940xma" | "np960xma" | "np960xmb" | "940xma" | "960xma" | "960xmb")
        ) || matches!(
            word.strip_prefix("sf14-").and_then(|s| s.split('-').next()),
            Some("11" | "11t")
        ) {
            return true;
        }
        if word == "snapdragon" && matches!(words.peek(), Some(&"x" | &"x2")) {
            return true;
        }
        if let Some(part) = word
            .strip_prefix("x1e")
            .or_else(|| word.strip_prefix("x1p"))
        {
            // X1E80100 and X1E-80-100 are the same part.
            let digits = part.as_bytes();
            if matches!(digits, [_, _, _, _, _] | [b'-', _, _, b'-', _, _, _])
                && digits.iter().filter(|b| b.is_ascii_digit()).count() == 5
            {
                return true;
            }
        }
    }
    false
}

// System Information's Model Identifier survives even when the chip is
// unknown. Only rule out generic media here, never infer a chip or SKU.
// Apple groups the first M1 models under older product-specific prefixes.
fn apple_silicon_identifier(text: &str) -> bool {
    let id = text.trim().to_ascii_lowercase();
    let Some((model, configuration)) = id.split_once(',') else {
        return false;
    };
    let Some(configuration) = configuration.parse::<u8>().ok() else {
        return false;
    };
    matches!(
        (model, configuration),
        ("macbookair10" | "macbookpro17" | "macmini9", 1)
            | ("macbookpro18", 1..=4)
            | ("imac21" | "mac13", 1..=2)
            | ("mac14", 2..=3 | 5..=10 | 12..=15)
            | ("mac15", 3..=14)
            | ("mac16", 1..=3 | 5..=13)
    )
}

/// Recognize a Mac that needs Apple's boot chain. A manual selection can
/// still carry the preparing computer's architecture, so also check the
/// chip in a model name such as "Mac mini (M4, 2024)".
#[must_use]
pub fn is_apple_silicon(architecture: &str, vendor: &str, model: &str, variant: &str) -> bool {
    ["Apple", "Apple Inc.", "Apple Inc"]
        .iter()
        .any(|name| vendor.trim().eq_ignore_ascii_case(name))
        && (architecture == "aarch64"
            || [model, variant].iter().any(|text| {
                apple_silicon_identifier(text)
                    || text
                        .split(|c: char| !c.is_ascii_alphanumeric())
                        .any(|word| {
                            ["M1", "M2", "M3", "M4"]
                                .iter()
                                .any(|chip| word.eq_ignore_ascii_case(chip))
                        })
            }))
}

/// Native boot architecture, including when the process runs under emulation.
/// An unknown processor has no eligible installation media.
///
/// # Errors
/// Returns the Windows detection error if the native machine cannot be queried.
#[cfg(target_os = "windows")]
pub fn native_architecture() -> Result<Option<&'static str>, String> {
    use std::ffi::c_void;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCurrentProcess() -> *mut c_void;
        fn IsWow64Process2(
            process: *mut c_void,
            process_machine: *mut u16,
            native_machine: *mut u16,
        ) -> i32;
    }

    let mut process_machine = 0_u16;
    let mut native_machine = 0_u16;
    // SAFETY: the pseudo-handle is valid for this process; both output pointers
    // refer to live, writable USHORTs for the duration of this synchronous call.
    // IsWow64Process2's native-machine output stays ARM64 even for an x64 app
    // running under Windows emulation (Windows 10 version 1709 and later).
    let detected = unsafe {
        IsWow64Process2(
            GetCurrentProcess(),
            &raw mut process_machine,
            &raw mut native_machine,
        )
    };
    if detected == 0 {
        return Err(format!(
            "Could not detect the Windows host architecture: {}",
            std::io::Error::last_os_error()
        ));
    }
    Ok(windows_catalog_architecture(native_machine))
}

/// An Intel build of Imager can also be running under Rosetta.
///
/// # Errors
/// Returns an error if macOS cannot reliably identify the processor.
#[cfg(all(target_os = "macos", target_arch = "x86_64"))]
pub fn native_architecture() -> Result<Option<&'static str>, String> {
    let mut translated = 0_i32;
    let mut size = std::mem::size_of_val(&translated);
    // SAFETY: the key is NUL-terminated, the writable buffer and length live
    // through the call, and a null new value makes this a read-only query.
    let status = unsafe {
        libc::sysctlbyname(
            c"sysctl.proc_translated".as_ptr(),
            (&raw mut translated).cast(),
            &raw mut size,
            std::ptr::null_mut(),
            0,
        )
    };
    let flag = if status != 0 {
        Err(std::io::Error::last_os_error())
    } else if size == std::mem::size_of_val(&translated) {
        Ok(translated)
    } else {
        Err(std::io::ErrorKind::InvalidData.into())
    };
    mac_architecture(flag).map(Some)
}

#[cfg(any(test, all(target_os = "macos", target_arch = "x86_64")))]
fn mac_architecture(translated: std::io::Result<i32>) -> Result<&'static str, String> {
    // Apple's Rosetta detection contract treats an absent key as native.
    match translated {
        Ok(0) => Ok("x86_64"),
        Ok(1) => Ok("aarch64"),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok("x86_64"),
        Err(error) => Err(format!(
            "Could not detect the Mac host architecture: {error}"
        )),
        Ok(value) => Err(format!("Unexpected Rosetta translation flag: {value}")),
    }
}

/// Native boot architecture supported by the installer, if known.
#[cfg(not(any(
    target_os = "windows",
    all(target_os = "macos", target_arch = "x86_64")
)))]
#[allow(
    clippy::unnecessary_wraps,
    reason = "same interface as fallible Windows and macOS native-architecture detection"
)]
pub fn native_architecture() -> Result<Option<&'static str>, String> {
    Ok(match std::env::consts::ARCH {
        "x86_64" => Some("x86_64"),
        "aarch64" => Some("aarch64"),
        _ => None,
    })
}

#[cfg(any(target_os = "windows", test))]
fn windows_catalog_architecture(native_machine: u16) -> Option<&'static str> {
    match native_machine {
        0x8664 => Some("x86_64"),
        0xaa64 => Some("aarch64"),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn intel_mac_build_selects_media_for_the_physical_processor() {
        use std::io::ErrorKind;
        assert_eq!(mac_architecture(Ok(1)).unwrap(), "aarch64");
        assert_eq!(mac_architecture(Ok(0)).unwrap(), "x86_64");
        assert_eq!(
            mac_architecture(Err(ErrorKind::NotFound.into())).unwrap(),
            "x86_64"
        );
        assert!(mac_architecture(Err(ErrorKind::PermissionDenied.into())).is_err());
        assert!(mac_architecture(Ok(2)).is_err());
    }

    #[test]
    fn host_architecture_selects_only_matching_catalog_entries() {
        {
            assert_eq!(windows_catalog_architecture(0xaa64), Some("aarch64"));
            assert_eq!(windows_catalog_architecture(0x8664), Some("x86_64"));
        }

        {
            for native_machine in [0, 0x014c, 0x01c4, 0xa641, 0xffff] {
                assert_eq!(windows_catalog_architecture(native_machine), None);
            }
        }

        {
            assert!(native_architecture().is_ok());
        }
    }
}
