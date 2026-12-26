//! Native host architecture for selecting bootable installation media.

// Linux reports the root compatible string. A report from another OS
// may preserve that board ID without the SoC or a processor name.
pub(super) fn snapdragon_x_board(board: &str) -> Option<(&'static str, &'static str)> {
    match board {
        "lenovo,thinkpad-t14s-lcd" => Some(("Lenovo", "ThinkPad T14s Gen 6 LCD")),
        "lenovo,thinkpad-t14s-oled" => Some(("Lenovo", "ThinkPad T14s Gen 6 OLED")),
        "lenovo,yoga-slim7x" => Some(("Lenovo", "Yoga Slim 7x")),
        "dell,xps13-9345" => Some(("Dell", "XPS 13 9345")),
        _ => EXPORT_MODELS
            .iter()
            .find(|entry| entry.board == board)
            .map(|entry| (entry.vendor, entry.model)),
    }
}

// A firmware export guide never names a public disk. Keep its profile independent
// of the Linux compatible (e.g. Zenbook and Medion spell them differently).
struct ExportModel {
    board: &'static str,
    vendor: &'static str,
    model: &'static str,
    profile: &'static str,
}

const EXPORT_MODELS: &[ExportModel] = &[
    ExportModel {
        board: "asus,vivobook-s15",
        vendor: "ASUS",
        model: "Vivobook S 15",
        profile: "x1e80100-asus-vivobook-s15",
    },
    ExportModel {
        board: "asus,zenbook-a14-ux3407ra",
        vendor: "ASUS",
        model: "Zenbook A14 UX3407RA",
        profile: "x1e80100-asus-zenbook-a14",
    },
    ExportModel {
        board: "dell,inspiron-14-plus-7441",
        vendor: "Dell",
        model: "Inspiron 14 Plus 7441",
        profile: "x1e80100-dell-inspiron-14-plus-7441",
    },
    ExportModel {
        board: "dell,latitude-7455",
        vendor: "Dell",
        model: "Latitude 7455",
        profile: "x1e80100-dell-latitude-7455",
    },
    ExportModel {
        board: "hp,elitebook-ultra-g1q",
        vendor: "HP",
        model: "EliteBook Ultra G1q",
        profile: "x1e80100-hp-elitebook-ultra-g1q",
    },
    ExportModel {
        board: "hp,omnibook-x14",
        vendor: "HP",
        model: "OmniBook X 14-fe0",
        profile: "x1e80100-hp-omnibook-x14",
    },
    ExportModel {
        board: "medion,sprchrgd14s1",
        vendor: "Medion",
        model: "SPRCHRGD 14 S1",
        profile: "x1e80100-medion-sprchrgd-14-s1",
    },
    ExportModel {
        board: "microsoft,denali-oled",
        vendor: "Microsoft",
        model: "Surface Pro 11 OLED",
        profile: "x1e80100-microsoft-denali-oled",
    },
    ExportModel {
        board: "microsoft,romulus13",
        vendor: "Microsoft",
        model: "Surface Laptop 7 13.8-inch",
        profile: "x1e80100-microsoft-romulus13",
    },
    ExportModel {
        board: "microsoft,romulus15",
        vendor: "Microsoft",
        model: "Surface Laptop 7 15-inch",
        profile: "x1e80100-microsoft-romulus15",
    },
];

impl super::SupportReport {
    /// Public documentation key for a laptop that needs a private Windows driver export.
    /// This does not authorize writing media or collecting firmware.
    #[must_use]
    pub fn firmware_guide(&self) -> Option<&'static str> {
        let id = &self.identity;
        if self.architecture.as_deref() != Some("aarch64")
            || !names_snapdragon_x(id.variant.as_deref()?)
        {
            return None;
        }
        let vendor = id.manufacturer.as_deref()?.trim().to_ascii_lowercase();
        let vendor = match vendor.as_str() {
            "dell inc." => "dell",
            "asustek computer inc." => "asus",
            "microsoft corporation" => "microsoft",
            other => other,
        };
        let name = id.model.as_deref()?.trim().to_ascii_lowercase();
        let product = name
            .strip_prefix(vendor)
            .and_then(|s| s.strip_prefix(' '))
            .unwrap_or(&name);
        let board = id.board.as_deref().filter(|b| b.contains(','));
        let sku = id.sku.as_deref().unwrap_or_default().to_ascii_lowercase();
        let mut matches = EXPORT_MODELS.iter().filter(|entry| {
            vendor.eq_ignore_ascii_case(entry.vendor) && entry.matches(product, board, &sku)
        });
        let entry = matches.next()?;
        if matches.next().is_some() || board.is_some_and(|b| b != entry.board) {
            return None;
        }
        Some(entry.profile)
    }
}

impl ExportModel {
    fn matches(&self, product: &str, board: Option<&str>, sku: &str) -> bool {
        // Linux reports the exact product from the device tree. A Windows
        // family alone identifies neither an ASUS processor nor a Surface panel.
        let exact = self.model.eq_ignore_ascii_case(product);
        let has_code = |code| {
            product
                .split(|c: char| !c.is_ascii_alphanumeric() && c != '-')
                .any(|word| word == code)
        };
        match self.board {
            "asus,vivobook-s15" => has_code("s5507qa") || (exact && board == Some(self.board)),
            "asus,zenbook-a14-ux3407ra" => has_code("ux3407ra"),
            "hp,elitebook-ultra-g1q" => {
                exact || product == "elitebook ultra g1q 14 inch notebook pc"
            }
            "hp,omnibook-x14" => exact || product == "omnibook x 14-fe0xxx",
            "microsoft,romulus13" | "microsoft,romulus15" => {
                if sku.is_empty() {
                    return exact && board == Some(self.board);
                }
                surface_laptop_board(sku) == Some(self.board)
                    && (exact
                        || matches!(product, "surface laptop 7" | "surface laptop, 7th edition"))
            }
            "microsoft,denali-oled" => exact && board == Some(self.board) && sku.is_empty(),
            _ => exact,
        }
    }
}

fn surface_laptop_board(sku: &str) -> Option<&'static str> {
    match sku {
        "surface_laptop_7th_edition_2036" | "surface_laptop_7th_edition_for_business_2036" => {
            Some("microsoft,romulus13")
        }
        "surface_laptop_7th_edition_2037" | "surface_laptop_7th_edition_for_business_2037" => {
            Some("microsoft,romulus15")
        }
        _ => None,
    }
}

/// A Snapdragon X processor or a board that requires its own boot files.
/// A PC can also have a Snapdragon X65 modem or an X1 model name.
#[must_use]
pub fn names_snapdragon_x(text: &str) -> bool {
    let name = text.to_ascii_lowercase().replace("(r)", "");
    // Windows can report the same Surface family for different processors.
    // Only complete system SKUs rule out generic media without a CPU name.
    // https://learn.microsoft.com/surface/surface-system-sku-reference
    if snapdragon_x_board(name.trim()).is_some()
        || surface_laptop_board(name.trim()).is_some()
        || matches!(
            name.trim(),
            "surface_pro_11th_edition_2076"
                | "surface_pro_11th_edition_for_business_2085"
                | "surface_pro_with_5g_11th_edition_2077"
                | "surface_pro_with_5g_11th_edition_2078"
                | "surface_pro_with_5g_11th_edition_for_business_2077"
                | "surface_pro_with_5g_11th_edition_for_business_2078"
        )
    {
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

/// Known Apple silicon root compatibles and their expected chips (Linux
/// bindings/arm/apple.yaml). A board alone rules out generic media. Naming
/// a Mac in a Linux scan also requires the matching chip.
pub(super) fn mac_board(board: &str) -> Option<(&'static str, &'static str, &'static str)> {
    Some(match board.strip_prefix("apple,")? {
        "j274" => ("apple,t8103", "Mac mini", "M1"),
        "j293" => ("apple,t8103", "MacBook Pro 13″", "M1"),
        "j313" => ("apple,t8103", "MacBook Air", "M1"),
        "j456" | "j457" => ("apple,t8103", "iMac 24″", "M1"),
        "j314s" | "j316s" => ("apple,t6000", "MacBook Pro", "M1 Pro"),
        "j314c" | "j316c" => ("apple,t6001", "MacBook Pro", "M1 Max"),
        "j375c" => ("apple,t6001", "Mac Studio", "M1 Max"),
        "j375d" => ("apple,t6002", "Mac Studio", "M1 Ultra"),
        "j413" | "j415" => ("apple,t8112", "MacBook Air", "M2"),
        "j473" => ("apple,t8112", "Mac mini", "M2"),
        "j493" => ("apple,t8112", "MacBook Pro 13″", "M2"),
        "j414s" | "j416s" => ("apple,t6020", "MacBook Pro", "M2 Pro"),
        "j474s" => ("apple,t6020", "Mac mini", "M2 Pro"),
        "j414c" | "j416c" => ("apple,t6021", "MacBook Pro", "M2 Max"),
        "j475c" => ("apple,t6021", "Mac Studio", "M2 Max"),
        "j180d" => ("apple,t6022", "Mac Pro", "M2 Ultra"),
        "j475d" => ("apple,t6022", "Mac Studio", "M2 Ultra"),
        "j433" | "j434" => ("apple,t8122", "iMac 24″", "M3"),
        "j504" => ("apple,t8122", "MacBook Pro 14″", "M3"),
        "j613" | "j615" => ("apple,t8122", "MacBook Air", "M3"),
        "j514s" | "j516s" => ("apple,t6030", "MacBook Pro", "M3 Pro"),
        "j514c" | "j516c" => ("apple,t6031", "MacBook Pro", "M3 Max"),
        "j514m" | "j516m" => ("apple,t6034", "MacBook Pro", "M3 Max"),
        "j575d" => ("apple,t6032", "Mac Studio", "M3 Ultra"),
        "j604" => ("apple,t8132", "MacBook Pro 14″", "M4"),
        "j623" | "j624" => ("apple,t8132", "iMac 24″", "M4"),
        "j713" | "j715" => ("apple,t8132", "MacBook Air", "M4"),
        "j773g" => ("apple,t8132", "Mac mini", "M4"),
        "j614s" | "j616s" => ("apple,t6040", "MacBook Pro", "M4 Pro"),
        "j773s" => ("apple,t6040", "Mac mini", "M4 Pro"),
        "j614c" | "j616c" => ("apple,t6041", "MacBook Pro", "M4 Max"),
        "j575c" => ("apple,t6041", "Mac Studio", "M4 Max"),
        _ => return None,
    })
}

// System Information's Model Identifier survives even when the chip is
// unknown. Only rule out generic media here, never infer a chip or SKU.
// Apple groups the first M1 models under older product-specific prefixes.
fn apple_silicon_identifier(text: &str) -> bool {
    let id = text.trim().to_ascii_lowercase();
    if mac_board(&id).is_some() {
        return true;
    }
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
    if apple_silicon_identifier(model) || apple_silicon_identifier(variant) {
        return true;
    }
    ["Apple", "Apple Inc.", "Apple Inc"]
        .iter()
        .any(|name| vendor.trim().eq_ignore_ascii_case(name))
        && (architecture == "aarch64"
            || [model, variant].iter().any(|text| {
                text.split(|c: char| !c.is_ascii_alphanumeric())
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
