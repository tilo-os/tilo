//! Public names for handing off a hardware report to the installation guide.
//! These identify documentation only. They never select an installation target.

use crate::DestinationIdentity;

// The Model Identifier on macOS and the root compatible on Linux describe
// the same Mac. Include only models with an external disk in apple-usb.toml.
const MAC_GUIDES: &[(&str, &str)] = &[
    ("MacBookAir10,1", "apple,j313"),
    ("Mac14,2", "apple,j413"),
    ("Mac14,15", "apple,j415"),
    ("Mac15,12", "apple,j613"),
    ("Mac15,13", "apple,j615"),
    ("Mac16,12", "apple,j713"),
    ("Mac16,13", "apple,j715"),
    ("MacBookPro17,1", "apple,j293"),
    ("MacBookPro18,1", "apple,j316s"),
    ("MacBookPro18,3", "apple,j314s"),
    ("MacBookPro18,2", "apple,j316c"),
    ("MacBookPro18,4", "apple,j314c"),
    ("Mac14,7", "apple,j493"),
    ("Mac14,9", "apple,j414s"),
    ("Mac14,10", "apple,j416s"),
    ("Mac14,5", "apple,j414c"),
    ("Mac14,6", "apple,j416c"),
    ("Mac15,3", "apple,j504"),
    ("Mac15,6", "apple,j514s"),
    ("Mac15,7", "apple,j516s"),
    ("Mac15,8", "apple,j514c"),
    ("Mac15,9", "apple,j516c"),
    ("Mac15,10", "apple,j514m"),
    ("Mac15,11", "apple,j516m"),
    ("Mac16,1", "apple,j604"),
    ("Macmini9,1", "apple,j274"),
    ("Mac14,3", "apple,j473"),
    ("Mac14,12", "apple,j474s"),
    ("Mac16,10", "apple,j773g"),
    ("Mac13,1", "apple,j375c"),
    ("Mac13,2", "apple,j375d"),
    ("Mac14,13", "apple,j475c"),
    ("Mac14,14", "apple,j475d"),
    ("Mac15,14", "apple,j575d"),
    ("Mac16,9", "apple,j575c"),
    ("iMac21,1", "apple,j456"),
    ("iMac21,2", "apple,j457"),
    ("Mac15,4", "apple,j433"),
    ("Mac15,5", "apple,j434"),
    ("Mac16,2", "apple,j623"),
    ("Mac16,3", "apple,j624"),
    ("Mac14,8", "apple,j180d"),
];

// These models have an identification page only. Keep them out of the
// external disk catalogue until a matching boot path has been verified.
const MAC_MODELS_ONLY: &[(&str, &str)] = &[
    ("Mac16,5", "apple,j616c"),
    ("Mac16,6", "apple,j614c"),
    ("Mac16,7", "apple,j616s"),
    ("Mac16,8", "apple,j614s"),
    ("Mac16,11", "apple,j773s"),
];

/// Catalogue details for an installation guide. A match is not a hardware scan.
#[derive(Clone, Copy, Debug)]
pub struct MacGuide {
    pub identifier: &'static str,
    compatible: &'static str,
    pub product: &'static str,
    pub chip: &'static str,
}

impl MacGuide {
    /// Resolve typed text to public catalogue values only.
    #[must_use]
    pub fn for_identifier(text: &str) -> Option<Self> {
        Self::find(|id, _| id.eq_ignore_ascii_case(text.trim()))
    }

    fn find(matches: impl Fn(&str, &str) -> bool) -> Option<Self> {
        let &(identifier, compatible) = MAC_GUIDES
            .iter()
            .chain(MAC_MODELS_ONLY)
            .find(|(id, board)| matches(id, board))?;
        let (.., product, chip) = crate::architecture::mac_board(compatible)?;
        Some(Self {
            identifier,
            compatible,
            product,
            chip,
        })
    }

    #[must_use]
    pub fn has_external_disk(self) -> bool {
        MAC_GUIDES.contains(&(self.identifier, self.compatible))
    }
}

impl DestinationIdentity {
    fn matched_mac(&self) -> Option<MacGuide> {
        if self.manufacturer.as_deref()? != "Apple" {
            return None;
        }
        let model = self.model.as_deref()?;
        let board = self.board.as_deref();
        let mac = MacGuide::find(|id, compatible| {
            board.map_or(model == id, |value| value == compatible)
        })?;
        let variant = self.variant.as_deref()?;
        if (board.is_some() && model != mac.product)
            || variant.strip_prefix("Apple ").unwrap_or(variant) != mac.chip
        {
            return None;
        }
        Some(mac)
    }

    /// A catalogue identifier for the model page, independent of disk availability.
    #[must_use]
    pub fn mac_identifier(&self) -> Option<&'static str> {
        self.matched_mac().map(|mac| mac.identifier)
    }

    /// Product and chip for a recognized Mac, leaving the raw identifier in the report.
    #[must_use]
    pub fn mac_model(&self) -> Option<(&'static str, &'static str)> {
        self.matched_mac().map(|mac| (mac.product, mac.chip))
    }

    /// Return a public guide key only when the scan agrees with the catalogue.
    /// Never include free-form firmware fields in a link.
    #[must_use]
    pub fn development_guide(&self) -> Option<String> {
        let vendor = self.manufacturer.as_deref()?;
        let model = self.model.as_deref()?;
        let board = self.board.as_deref();
        if vendor == "Apple" {
            let mac = self.matched_mac()?;
            return mac
                .has_external_disk()
                .then(|| mac.compatible.replace(',', "-"));
        }
        let (manufacturer, product, guide) = sd_board(board?)?;
        if (vendor, model) != (manufacturer, product)
            || self.sku.is_some()
            || self.variant.is_some()
        {
            return None;
        }
        guide.map(str::to_owned)
    }
}

/// A partial board identity can rule out generic media even when it cannot
/// identify a carrier or revision precisely enough to recommend a disk.
#[must_use]
pub fn requires_board_media(vendor: &str, model: &str, board: &str) -> bool {
    let board = board.trim().to_ascii_lowercase();
    if sd_board(&board).is_some() {
        return true;
    }
    let vendor = vendor.trim().to_ascii_lowercase();
    let model = model.trim().to_ascii_lowercase();
    let family = match vendor.as_str() {
        "raspberry pi"
        | "raspberry pi foundation"
        | "raspberry pi ltd"
        | "raspberry pi trading ltd"
        | "orange pi"
        | "xunlong"
        | "friendlyelec"
        | "friendlyarm"
        | "armsom"
        | "cool pi"
        | "coolpi"
        | "indiedroid" => true,
        "hardkernel" => model.starts_with("odroid-"),
        "pine64" => model.starts_with("quartz64") || model.starts_with("soquartz"),
        "radxa" => ["rock", "zero", "cm3", "compute module 3"]
            .iter()
            .any(|prefix| model.starts_with(prefix)),
        _ => false,
    };
    family
        || [
            "raspberrypi,",
            "xunlong,orangepi-",
            "friendlyarm,",
            "coolpi,",
            "indiedroid,",
            "armsom,",
            "hardkernel,odroid-",
            "pine64,quartz64-",
            "pine64,soquartz",
            "radxa,rock-",
            "radxa,zero-",
            "radxa,cm3",
        ]
        .iter()
        .any(|prefix| board.starts_with(prefix))
}

// A compute module cannot identify its carrier, and a generic Pi 5
// compatible does not identify the silicon revision.
pub(super) fn sd_board(board: &str) -> Option<(&'static str, &'static str, Option<&'static str>)> {
    Some(match board {
        "raspberrypi,model-zero-2-w" => ("Raspberry Pi", "Zero 2 W", None),
        "raspberrypi,3-model-a-plus" => ("Raspberry Pi", "3 Model A+", None),
        "raspberrypi,3-model-b" => ("Raspberry Pi", "3 Model B", None),
        "raspberrypi,3-model-b-plus" => ("Raspberry Pi", "3 Model B+", None),
        "raspberrypi,4-model-b" => ("Raspberry Pi", "4 Model B", Some("raspberry-pi-4b")),
        "raspberrypi,400" => ("Raspberry Pi", "400", Some("raspberry-pi-400")),
        "raspberrypi,500" => ("Raspberry Pi", "500", Some("raspberry-pi-500")),
        "raspberrypi,4-compute-module" => ("Raspberry Pi", "Compute Module 4", None),
        "raspberrypi,5-model-b" => ("Raspberry Pi", "5 Model B", None),
        "raspberrypi,5-model-b-d0" => ("Raspberry Pi", "5 Model B (D0)", Some("raspberry-pi-5-d0")),
        "xunlong,orangepi-3b-v1.1" => ("Orange Pi", "3B v1.1", Some("orangepi-3b-v1-1")),
        "xunlong,orangepi-3b-v2.1" => ("Orange Pi", "3B v2.1", Some("orangepi-3b-v2-1")),
        "xunlong,orangepi-5" => ("Orange Pi", "5", Some("orangepi-5")),
        "xunlong,orangepi-5b" => ("Orange Pi", "5B", Some("orangepi-5b")),
        "xunlong,orangepi-5-plus" => ("Orange Pi", "5 Plus", Some("orangepi-5-plus")),
        "xunlong,orangepi-5-max" => ("Orange Pi", "5 Max", Some("orangepi-5-max")),
        "xunlong,orangepi-5-ultra" => ("Orange Pi", "5 Ultra", Some("orangepi-5-ultra")),
        "friendlyarm,nanopi-r6c" => ("FriendlyELEC", "NanoPi R6C", Some("nanopi-r6c")),
        "friendlyarm,nanopi-r6s" => ("FriendlyELEC", "NanoPi R6S", Some("nanopi-r6s")),
        "friendlyarm,nanopc-t6" => ("FriendlyELEC", "NanoPC-T6", Some("nanopc-t6")),
        "friendlyarm,nanopc-t6-lts" => ("FriendlyELEC", "NanoPC-T6 LTS", Some("nanopc-t6-lts")),
        "hardkernel,odroid-m1s" => ("Hardkernel", "ODROID-M1S", Some("odroid-m1s")),
        "hardkernel,odroid-m2" => ("Hardkernel", "ODROID-M2", Some("odroid-m2")),
        "armsom,sige7" => ("ArmSoM", "Sige7", Some("armsom-sige7")),
        "pine64,quartz64-a" => ("PINE64", "Quartz64 Model A", Some("quartz64-a")),
        "pine64,quartz64-b" => ("PINE64", "Quartz64 Model B", Some("quartz64-b")),
        "pine64,soquartz-cm4io" => ("PINE64", "SOQuartz on CM4 IO", Some("soquartz-cm4")),
        "radxa,cm3-io" => ("Radxa", "CM3 on CM3 IO", Some("radxa-cm3-io")),
        "radxa,rock-3c" => ("Radxa", "ROCK 3C", Some("rock-3c")),
        "radxa,zero-3e" => ("Radxa", "ZERO 3E", Some("radxa-zero-3e")),
        "radxa,zero-3w" => ("Radxa", "ZERO 3W", Some("radxa-zero-3w")),
        "radxa,rock-5a" => ("Radxa", "ROCK 5A", Some("rock-5a")),
        "radxa,rock-5b" => ("Radxa", "ROCK 5B", Some("rock-5b")),
        "radxa,rock-5b-plus" => ("Radxa", "ROCK 5B+", Some("rock-5b-plus")),
        "radxa,rock-5t" => ("Radxa", "ROCK 5T", Some("rock-5t")),
        "radxa,rock-5c" => ("Radxa", "ROCK 5C", Some("rock-5c")),
        "radxa,rock-5-itx" => ("Radxa", "ROCK 5 ITX", Some("rock-5-itx")),
        "friendlyarm,cm3588-nas" => ("FriendlyELEC", "CM3588 NAS", Some("cm3588-nas")),
        "coolpi,pi-4b" => ("Cool Pi", "4B", Some("coolpi-4b")),
        "indiedroid,nova" => ("Indiedroid", "Nova", Some("indiedroid-nova")),
        _ => return None,
    })
}
