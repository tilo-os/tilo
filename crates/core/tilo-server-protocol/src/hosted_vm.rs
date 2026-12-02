//! A workspace's hosted VM, as the devices that ask for one and the service that runs it name it:
//! the environment it is and the sizes it comes in.

use std::fmt;

use serde::{Deserialize, Serialize};

/// The environment a workspace's VM is: one per workspace, which runs both its Linux programs and
/// its Browser.
pub const ENVIRONMENT: &str = "default";

/// A VM's machine and disk; the disk outlives every suspend and stop and is freed only by deleting
/// the VM.
#[derive(
    Clone, Copy, Debug, Default, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize, Deserialize,
)]
#[serde(rename_all = "lowercase")]
pub enum VmSize {
    Small,
    #[default]
    Default,
    Large,
    Xlarge,
}

impl VmSize {
    pub const ALL: [Self; 4] = [Self::Small, Self::Default, Self::Large, Self::Xlarge];

    #[must_use]
    pub const fn vcpus(self) -> u32 {
        match self {
            Self::Small => 2,
            Self::Default => 4,
            Self::Large => 8,
            Self::Xlarge => 16,
        }
    }

    #[must_use]
    pub const fn memory_mib(self) -> u64 {
        match self {
            Self::Small => 4 * 1024,
            Self::Default => 8 * 1024,
            Self::Large => 16 * 1024,
            Self::Xlarge => 32 * 1024,
        }
    }

    #[must_use]
    pub const fn disk_gib(self) -> u64 {
        match self {
            Self::Small | Self::Default => 50,
            Self::Large => 110,
            Self::Xlarge => 250,
        }
    }

    #[must_use]
    pub const fn disk_bytes(self) -> u64 {
        self.disk_gib().saturating_mul(1 << 30)
    }

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Small => "small",
            Self::Default => "default",
            Self::Large => "large",
            Self::Xlarge => "xlarge",
        }
    }

    #[must_use]
    pub fn parse(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|size| size.as_str() == name)
    }

    #[must_use]
    pub fn describe(self) -> String {
        format!(
            "{} ({} vCPU, {}, {} disk)",
            self.as_str(),
            self.vcpus(),
            tilo_formats::sized(
                self.memory_mib().saturating_mul(1 << 20),
                tilo_formats::Units::Binary,
                tilo_formats::RegionFormats::default(),
                "en",
            ),
            tilo_formats::sized(
                self.disk_bytes(),
                tilo_formats::Units::Decimal,
                tilo_formats::RegionFormats::default(),
                "en",
            )
        )
    }
}

impl fmt::Display for VmSize {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_match_the_published_table() {
        let table: Vec<_> = VmSize::ALL
            .iter()
            .map(|size| {
                (
                    size.as_str(),
                    size.vcpus(),
                    size.memory_mib(),
                    size.disk_gib(),
                )
            })
            .collect();
        assert_eq!(
            table,
            [
                ("small", 2, 4096, 50),
                ("default", 4, 8192, 50),
                ("large", 8, 16384, 110),
                ("xlarge", 16, 32768, 250),
            ]
        );
        for size in VmSize::ALL {
            assert_eq!(VmSize::parse(size.as_str()), Some(size));
            let json = serde_json::to_string(&size).unwrap();
            assert_eq!(json, format!("\"{size}\""));
        }
        assert_eq!(VmSize::parse("huge"), None);
        assert_eq!(
            VmSize::Large.describe(),
            "large (8 vCPU, 16 GiB, 118.1 GB disk)"
        );
    }
}
