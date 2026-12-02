//! Windows compatibility on demand, as the desktop sees it: the payload (FEX with an
//! x86 guest root on ARM, Proton) is a downloaded system extension like any other.

use std::path::Path;

use crate::extension::{self, ExtensionAction, ExtensionId, ExtensionState};
pub use crate::extension::{ExtensionStatus, Progress};

pub const ID: &str = "windows-compat";
/// The one sysext part of the extension.
pub const PART: &str = "tilo-windows-compat";
/// Files whose presence means the merged payload is there; the compatibility service and the Windows VM
/// definition both name them. An x86 extension carries Proton; an ARM extension carries the x86
/// guest root Wine is translated from and plans no Proton, so the runner marker differs.
pub const PAYLOAD_MARKERS: [&str; 2] = if cfg!(target_arch = "aarch64") {
    [
        "/usr/lib/tilo/windows-runners/x86",
        "/usr/share/virtio-win/virtio-win.iso",
    ]
} else {
    [
        "/usr/lib/tilo/windows-runners/proton",
        "/usr/share/virtio-win/virtio-win.iso",
    ]
};

#[must_use]
pub fn id() -> ExtensionId {
    ExtensionId::known(ID)
}

pub use crate::extension::ExtensionAction as WindowsSupportAction;

/// Whether the payload is merged under `root` (`/` on a device).
#[must_use]
pub fn payload_present_under(root: &Path) -> bool {
    PAYLOAD_MARKERS
        .iter()
        .all(|marker| root.join(marker.trim_start_matches('/')).exists())
}

#[must_use]
pub fn payload_present() -> bool {
    payload_present_under(Path::new("/"))
}

/// What a person is told before the first download, read from the image's own catalogue entry.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SizeDisclosure {
    pub download_bytes: u64,
    pub installed_bytes: u64,
}

impl SizeDisclosure {
    #[must_use]
    pub fn parse(catalogue: &str) -> Option<Self> {
        let value: serde_json::Value = serde_json::from_str(catalogue).ok()?;
        let size = value.get("size")?;
        let bytes = |key: &str| size.get(key).and_then(serde_json::Value::as_u64);
        let disclosure = Self {
            download_bytes: bytes("download_bytes")?,
            installed_bytes: bytes("installed_bytes")?,
        };
        (disclosure.download_bytes > 0 && disclosure.installed_bytes > 0).then_some(disclosure)
    }

    #[must_use]
    pub fn read() -> Option<Self> {
        Self::parse(&std::fs::read_to_string(id().catalogue_path()).ok()?)
    }

    /// The bytes a disclosure states, rounded up to the next 100 MB: a download a person is
    /// asked to accept must never be understated.
    #[must_use]
    pub fn rounded(bytes: u64) -> u64 {
        bytes.div_ceil(100_000_000).saturating_mul(100_000_000)
    }

    /// The download this disclosure offers, rounded up.
    #[must_use]
    pub fn download_bytes_rounded(self) -> u64 {
        Self::rounded(self.download_bytes)
    }

    #[must_use]
    pub fn sentence(&self) -> String {
        format!(
            "Windows support is a separate download of about {} that needs about {} of \
             disk space. It is fetched from Tilo, checked against Tilo's signature and added \
             beside the system. It is only installed because you asked for it.",
            tilo_formats::sized_source(
                Self::rounded(self.download_bytes),
                tilo_formats::Units::Decimal
            ),
            tilo_formats::sized_source(
                Self::rounded(self.installed_bytes),
                tilo_formats::Units::Decimal
            ),
        )
    }
}

/// Proof that the disclosure was put in front of the person before they chose to install. [`install`]
/// takes one, so nothing downloads without it.
#[derive(Debug)]
pub struct Consent(());

impl Consent {
    /// The person chose to install with `disclosure` in front of them.
    #[must_use]
    pub const fn shown(_disclosure: &SizeDisclosure) -> Self {
        Self(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Readiness {
    Ready,
    /// Not installed; installing needs the person's consent and this figure.
    NeedsInstall(SizeDisclosure),
    Installing(Option<Progress>),
    /// The person opted in while offline; it installs once online.
    WaitingForNetwork,
    Failed(String, SizeDisclosure),
    /// This system cannot install it (a host session, or an image whose catalogue does not carry the
    /// extension).
    NotOffered,
}

impl Readiness {
    /// Pure, so every state is testable.
    #[must_use]
    pub fn from_facts(
        payload_present: bool,
        offered: Option<SizeDisclosure>,
        status: &ExtensionStatus,
    ) -> Self {
        if payload_present {
            return Self::Ready;
        }
        let Some(disclosure) = offered else {
            return Self::NotOffered;
        };
        match status.state {
            ExtensionState::Installing | ExtensionState::Removing => {
                Self::Installing(status.progress.clone())
            }
            ExtensionState::WaitingForNetwork => Self::WaitingForNetwork,
            ExtensionState::Failed if !status.last_error.is_empty() => {
                Self::Failed(status.last_error.clone(), disclosure)
            }
            ExtensionState::NotInstalled | ExtensionState::Installed | ExtensionState::Failed => {
                Self::NeedsInstall(disclosure)
            }
        }
    }

    #[must_use]
    pub fn read() -> Self {
        let offered = extension::available(&id())
            .then(SizeDisclosure::read)
            .flatten();
        Self::from_facts(payload_present(), offered, &ExtensionStatus::read(&id()))
    }

    /// For the states that need the person to act, it names the action.
    #[must_use]
    pub fn message(&self) -> String {
        match self {
            Self::Ready => "Windows support is installed.".into(),
            Self::NeedsInstall(disclosure) => format!(
                "Windows support is not installed. Install it to run Windows apps or create a \
                 Windows VM. {}",
                disclosure.sentence()
            ),
            Self::Installing(Some(progress)) if !progress.label.is_empty() => format!(
                "Installing Windows support: {} (step {} of {}).",
                progress.label, progress.step, progress.steps
            ),
            Self::Installing(_) => "Installing Windows support\u{2026}".into(),
            Self::WaitingForNetwork => {
                "Windows support installs by itself once this device is online.".into()
            }
            Self::Failed(error, _) => {
                format!("Windows support could not be installed: {error}. You can try again.")
            }
            Self::NotOffered => "Windows support cannot be installed on this system.".into(),
        }
    }

    #[must_use]
    pub fn can_install(&self) -> bool {
        matches!(self, Self::NeedsInstall(_) | Self::Failed(..))
    }
}

impl Readiness {
    /// Primary first; empty while the helper works and where nothing can be installed.
    #[must_use]
    pub fn offered_actions(&self) -> Vec<WindowsSupportAction> {
        match self {
            Self::Installing(_) | Self::NotOffered => Vec::new(),
            // Installed, or opted in and waiting for a network: withdrawing it is all that is left to
            // offer.
            Self::WaitingForNetwork | Self::Ready => vec![WindowsSupportAction::Remove],
            Self::Failed(..) => vec![WindowsSupportAction::Install, WindowsSupportAction::Remove],
            Self::NeedsInstall(_) => vec![WindowsSupportAction::Install],
        }
    }

    /// An install asked for but not yet picked up by the helper fills an empty bar.
    #[must_use]
    pub fn progress_fraction(&self) -> Option<f32> {
        match self {
            Self::Installing(progress) => Some(progress.as_ref().map_or(0.0, Progress::fraction)),
            _ => None,
        }
    }

    #[must_use]
    pub fn progress_label(&self) -> Option<(String, u32, u32)> {
        match self {
            Self::Installing(Some(progress)) if !progress.label.is_empty() => {
                Some((progress.label.clone(), progress.step, progress.steps))
            }
            _ => None,
        }
    }

    #[must_use]
    pub fn progress_bytes(&self) -> Option<(u64, u64)> {
        match self {
            Self::Installing(Some(progress)) => progress.bytes(),
            _ => None,
        }
    }
}

#[must_use]
pub fn available() -> bool {
    extension::available(&id())
}

/// Downloads, verifies and merges the extension.
pub fn install(_consent: &Consent) -> Result<(), String> {
    extension::run(ExtensionAction::Install, &id())
}

/// Removes the extension and everything it added; Windows capsules and VM disks are not touched.
pub fn remove() -> Result<(), String> {
    extension::run(ExtensionAction::Remove, &id())
}

pub fn run(action: WindowsSupportAction) -> Result<(), String> {
    extension::run(action, &id())
}

/// Calls `on_change` whenever the helper rewrites the extension's status, until the watch is dropped.
pub fn watch(
    on_change: impl Fn() + Send + 'static,
) -> Result<tilo_files::native::ChangeWatch, String> {
    extension::watch(&id(), on_change)
}

#[cfg(test)]
mod tests {
    use super::*;

    const CATALOGUE: &str = include_str!(
        "../../../../os/usr/share/tilo/system-extensions/sysext.d/windows-compat.json"
    );

    fn disclosure() -> SizeDisclosure {
        SizeDisclosure {
            download_bytes: 2_518_488_726,
            installed_bytes: 2_518_488_726,
        }
    }

    tilo_test_env::scenario! {
        fn windows_compatibility_discloses_its_size_and_offers_what_each_state_needs;

        phase the_shipped_catalogue_entry_carries_the_disclosure;
        {
            let shipped = SizeDisclosure::parse(CATALOGUE).expect("size disclosure in the catalogue");
            assert_eq!(shipped, disclosure());
            assert_eq!(shipped.sentence().matches("about 2.6 GB").count(), 2, "{}", shipped.sentence());
        }

        phase a_catalogue_without_sizes_discloses_nothing;
        {
            assert_eq!(SizeDisclosure::parse(r#"{"id":"windows-compat"}"#), None);
            assert_eq!(
                SizeDisclosure::parse(r#"{"size":{"download_bytes":0,"installed_bytes":5}}"#),
                None
            );
            assert_eq!(SizeDisclosure::parse("not json"), None);
        }

        phase sizes_round_up_never_down;
        {
            assert_eq!(SizeDisclosure::rounded(1_900_000_001), 2_000_000_000);
            assert_eq!(
                tilo_formats::sized_source(SizeDisclosure::rounded(1_900_000_001), tilo_formats::Units::Decimal),
                "2 GB"
            );
            assert_eq!(SizeDisclosure::rounded(3_100_000_000), 3_100_000_000);
            assert_eq!(
                tilo_formats::sized_source(SizeDisclosure::rounded(3_100_000_000), tilo_formats::Units::Decimal),
                "3.1 GB"
            );
        }

        phase the_payload_is_present_only_when_every_marker_is;
        {
            let root = tempfile::tempdir().unwrap();
            assert!(!payload_present_under(root.path()));
            let runner = root.path().join(PAYLOAD_MARKERS[0].trim_start_matches('/'));
            std::fs::create_dir_all(&runner).unwrap();
            assert!(
                !payload_present_under(root.path()),
                "virtio media is missing"
            );
            std::fs::create_dir_all(root.path().join("usr/share/virtio-win")).unwrap();
            std::fs::write(root.path().join("usr/share/virtio-win/virtio-win.iso"), b"").unwrap();
            assert!(payload_present_under(root.path()));
        }

        phase readiness_covers_every_state_and_names_the_action;
        {
            let offered = Some(disclosure());
            let status = |json: &str| ExtensionStatus::parse(json);
            assert_eq!(
                Readiness::from_facts(true, None, &ExtensionStatus::default()),
                Readiness::Ready,
                "the files decide, whatever the status says"
            );
            let needs = Readiness::from_facts(false, offered, &status(r#"{"state":"not-installed"}"#));
            assert_eq!(needs, Readiness::NeedsInstall(disclosure()));
            assert!(needs.can_install());
            assert!(needs.message().contains("not installed"));
            assert!(needs.message().contains("about 2.6 GB"));
            assert!(matches!(
                Readiness::from_facts(false, offered, &status(r#"{"state":"installing"}"#)),
                Readiness::Installing(None)
            ));
            assert_eq!(
                Readiness::from_facts(
                    false,
                    offered,
                    &status(r#"{"state":"waiting-for-network"}"#)
                ),
                Readiness::WaitingForNetwork
            );
            let failed = Readiness::from_facts(
                false,
                offered,
                &status(r#"{"state":"failed","last_error":"offline"}"#),
            );
            assert!(failed.can_install(), "a failure offers installing again");
            assert!(failed.message().contains("offline"));
            assert_eq!(
                Readiness::from_facts(false, None, &status(r#"{"state":"not-installed"}"#)),
                Readiness::NotOffered
            );
            assert!(!Readiness::NotOffered.can_install());
        }

        phase every_readiness_state_offers_only_the_actions_that_help;
        {
            let offered = Some(disclosure());
            let status = |json: &str| ExtensionStatus::parse(json);
            let needs = Readiness::from_facts(false, offered, &status(r#"{"state":"not-installed"}"#));
            assert_eq!(needs.offered_actions(), vec![WindowsSupportAction::Install]);
            let failed = Readiness::from_facts(
                false,
                offered,
                &status(r#"{"state":"failed","last_error":"offline"}"#),
            );
            assert_eq!(
                failed.offered_actions(),
                vec![WindowsSupportAction::Install, WindowsSupportAction::Remove]
            );
            assert_eq!(
                Readiness::from_facts(
                    false,
                    offered,
                    &status(r#"{"state":"waiting-for-network"}"#)
                )
                .offered_actions(),
                vec![WindowsSupportAction::Remove]
            );
            assert_eq!(
                Readiness::Ready.offered_actions(),
                vec![WindowsSupportAction::Remove]
            );
            let working = Readiness::from_facts(
                false,
                offered,
                &status(
                    r#"{"state":"installing","desired":true,"progress":{"step":2,"steps":5,"label":"Downloading","bytes":20000000,"total":40000000}}"#,
                ),
            );
            assert!(
                working.offered_actions().is_empty(),
                "nothing to press mid-install"
            );
            // Step 2 of 5, half of its download done: one step done plus half.
            assert_eq!(working.progress_fraction(), Some(0.3));
            assert_eq!(
                working.progress_label(),
                Some(("Downloading".to_string(), 2, 5))
            );
            assert_eq!(working.progress_bytes(), Some((20_000_000, 40_000_000)));
            assert!(needs.progress_fraction().is_none());
            assert!(Readiness::NotOffered.offered_actions().is_empty());
            assert!(!Readiness::NotOffered.can_install());
        }

        phase it_uses_the_generic_extension_units_and_status;
        {
            assert_eq!(
                ExtensionAction::Install.unit(&id()),
                "tilo-extension@install:windows-compat.service"
            );
            assert_eq!(
                id().status_path(),
                Path::new("/var/lib/tilo/extensions/windows-compat.json")
            );
        }
    }
}
