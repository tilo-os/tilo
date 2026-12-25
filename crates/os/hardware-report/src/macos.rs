//! Model and boot information only. A missing device inventory does not mean
//! a Mac lacks graphics, a screen or storage.

use super::{RawIdentity, RawReport, SupportReport, bounded};

#[cfg(target_os = "macos")]
pub(super) fn probe() -> SupportReport {
    report(
        super::native_architecture().ok().flatten(),
        read_string(c"hw.model"),
        read_string(c"machdep.cpu.brand_string"),
    )
}

#[cfg(target_os = "macos")]
fn read_string(key: &std::ffi::CStr) -> Option<String> {
    let mut bytes = [0_u8; super::MAX_FIELD_CHARS + 1];
    let mut length = bytes.len();
    // SAFETY: key is NUL-terminated, length bounds the writable buffer and
    // a null new value makes this a read-only request.
    let status = unsafe {
        libc::sysctlbyname(
            key.as_ptr(),
            bytes.as_mut_ptr().cast(),
            &raw mut length,
            std::ptr::null_mut(),
            0,
        )
    };
    if status != 0 {
        return None;
    }
    let value = std::str::from_utf8(bytes.get(..length)?).ok()?;
    Some(value.trim_end_matches('\0').trim().to_owned())
}

fn report(arch: Option<&str>, model: Option<String>, chip: Option<String>) -> SupportReport {
    RawReport {
        mac_boot_only: true,
        identity: RawIdentity {
            manufacturer: Some("Apple".into()),
            model: model.filter(|s| bounded(s)),
            variant: chip.filter(|s| bounded(s)),
            ..RawIdentity::default()
        },
        architecture: arch.map(str::to_owned),
        ..RawReport::default()
    }
    .into_report()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ComponentKind, ReportSource};

    #[test]
    fn a_mac_report_carries_the_model_and_chip_to_the_preparing_computer() {
        let mac = report(
            Some("aarch64"),
            Some("MacBookAir10,1".into()),
            Some("Apple M1".into()),
        );
        let imported = SupportReport::import_json(&mac.to_json().unwrap()).unwrap();
        assert_eq!(imported.identity.source, ReportSource::Imported);
        assert_eq!(imported.identity.label(), "Apple MacBookAir10,1 (Apple M1)");
        assert_eq!(imported.architecture.as_deref(), Some("aarch64"));
        assert_eq!(
            imported.identity.development_guide().as_deref(),
            Some("apple-j313")
        );
        assert!(imported.blocks_install());
        assert_eq!(imported.summary().unsupported, 1);
        assert_eq!(
            imported.attention().next().unwrap().kind,
            ComponentKind::Boot
        );
    }

    #[test]
    fn incomplete_identification_never_invents_a_specific_mac() {
        for model in [None, Some(" ".into()), Some("Mac\n1".into())] {
            let mac = report(Some("aarch64"), model, Some("Apple M4".into()));
            assert!(mac.validate().is_err());
        }
        let intel = report(
            Some("x86_64"),
            Some("Macmini8,1".into()),
            Some("Intel".into()),
        );
        intel.validate().unwrap();
        assert_eq!(intel.summary().unverified, 1);
        assert!(!intel.blocks_install());
    }
}
