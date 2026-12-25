//! Read-only Linux observation from sysfs and procfs.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use super::{
    RawBattery, RawBoard, RawDevice, RawDisk, RawDisplay, RawGraphics, RawIdentity, RawNetwork,
    RawReport, RawSoundCard, SupportReport,
};

pub(super) fn probe() -> SupportReport {
    probe_root(Path::new("/"))
}

pub(super) fn probe_root(root: &Path) -> SupportReport {
    probe_root_for_arch(root, std::env::consts::ARCH)
}

pub(super) fn probe_root_for_arch(root: &Path, architecture: &str) -> SupportReport {
    let sys = root.join("sys");
    let proc = root.join("proc");
    let mut raw = RawReport {
        identity: identity(&sys),
        kernel: read_trim(&proc.join("sys/kernel/osrelease")),
        architecture: Some(architecture.to_owned()),
        ..RawReport::default()
    };
    graphics(&sys, &mut raw.graphics);
    displays(&sys, &mut raw.displays);
    network(&sys, &mut raw.wifi, &mut raw.ethernet);
    bluetooth(&sys, &mut raw.bluetooth);
    sound(&sys, &mut raw.sound_cards);
    cameras(&sys, &mut raw.cameras);
    fingerprint(&sys, &mut raw.fingerprint);
    power(&sys, &mut raw);
    firmware(&sys, &mut raw);
    storage(&sys, &mut raw.disks);
    input(&sys, &mut raw.inputs);
    raw.virtualization = virtualization(&sys, &proc);
    raw.board = board(root);
    raw.into_report()
}

/// The hardware-accelerated virtualization this process could open. A machine
/// without it still installs; the desktop and the apps only lose virtual
/// machines, so this is read as a fact rather than a verdict.
fn virtualization(sys: &Path, proc: &Path) -> Vec<String> {
    let kvm = sys.join("class/misc/kvm");
    if !kvm.exists() {
        return Vec::new();
    }
    // The capability is only usable when the kernel exposes it to this
    // process; a module loaded but unwritable to us is not a promise.
    let mut names = vec!["KVM".to_string()];
    if let Ok(cpuinfo) = std::fs::read_to_string(proc.join("cpuinfo")) {
        if cpuinfo.contains("vmx") {
            names.push("VT-x".to_string());
        } else if cpuinfo.contains("svm") {
            names.push("AMD-V".to_string());
        }
    }
    names
}

/// The board profile the running image was built for. A generic image carries
/// no record, which is a fact in itself: the boot chain is the firmware's.
fn board(root: &Path) -> Option<RawBoard> {
    let document = std::fs::read_to_string(root.join("usr/lib/tilo/hardware-profile.json")).ok()?;
    let parsed: serde_json::Value = serde_json::from_str(&document).ok()?;
    let id = parsed.get("id")?.as_str()?.to_string();
    if id.is_empty() || id == "generic" {
        return None;
    }
    Some(RawBoard {
        id,
        architecture: parsed
            .get("architecture")
            .and_then(|value| value.as_str())
            .map(str::to_string),
        devicetree: parsed
            .get("devicetree")
            .and_then(|value| value.as_str())
            .map(str::to_string),
    })
}

fn identity(sys: &Path) -> RawIdentity {
    let dmi = sys.join("class/dmi/id");
    let get = |name: &str| usable(read_trim(&dmi.join(name)));
    let board_name = get("board_name");
    let product_version = get("product_version");
    let sku = get("product_sku");
    let variant = board_name
        .clone()
        .or(product_version)
        .or_else(|| sku.clone());
    let firmware = [get("bios_vendor"), get("bios_version"), get("bios_date")]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>();
    let mut identity = RawIdentity {
        manufacturer: get("sys_vendor"),
        model: get("product_name"),
        variant,
        board: board_name,
        sku,
        firmware: (!firmware.is_empty()).then(|| firmware.join(" ")),
    };
    if let Ok(compatible) = std::fs::read(sys.join("firmware/devicetree/base/compatible")) {
        identify_platform(&mut identity, &compatible);
    }
    identity
}

// Only copy known platform names. A root compatible list starts with the
// actual board and can end in several less specific family identifiers.
// It describes the running tree, never the SKU or the image to install.
fn identify_platform(identity: &mut RawIdentity, compatible: &[u8]) {
    let Some(list) = compatible.strip_suffix(&[0]) else {
        return;
    };
    let mut entries = list.split(|&byte| byte == 0);
    let Some(board) = entries
        .next()
        .and_then(|bytes| std::str::from_utf8(bytes).ok())
    else {
        return;
    };
    if board.starts_with("apple,") {
        // The board comes first, then its SoC. A family string alone also
        // occurs on non-Mac devices, including Intel Macs' T2 controllers.
        if let Some((soc, model, chip)) = super::architecture::mac_board(board)
            && entries.next() == Some(soc.as_bytes())
        {
            identity.manufacturer = Some("Apple".into());
            identity.model = Some(model.into());
            identity.variant = Some(chip.into());
            identity.board = Some(board.into());
        }
        return;
    }
    let snapdragon = entries.any(|entry| matches!(entry, b"qcom,x1e80100" | b"qcom,x1e78100"));
    let (vendor, model) = if snapdragon {
        identity.variant = Some("Snapdragon X".into());
        let Some(model) = super::architecture::snapdragon_x_board(board) else {
            return;
        };
        // Keep the firmware product and board name. When SMBIOS omits the
        // board, a known tree still lets Imager detect conflicting boot files.
        if identity.manufacturer.is_some() && identity.model.is_some() {
            identity.board.get_or_insert_with(|| board.into());
            return;
        }
        model
    } else {
        // Board-specific SD media takes precedence over generic UEFI product fields.
        match board {
            "raspberrypi,model-zero-2-w" => ("Raspberry Pi", "Zero 2 W"),
            "raspberrypi,3-model-a-plus" => ("Raspberry Pi", "3 Model A+"),
            "raspberrypi,3-model-b" => ("Raspberry Pi", "3 Model B"),
            "raspberrypi,3-model-b-plus" => ("Raspberry Pi", "3 Model B+"),
            "raspberrypi,4-model-b" => ("Raspberry Pi", "4 Model B"),
            "raspberrypi,400" => ("Raspberry Pi", "400"),
            "raspberrypi,4-compute-module" => ("Raspberry Pi", "Compute Module 4"),
            "raspberrypi,5-model-b" => ("Raspberry Pi", "5 Model B"),
            "raspberrypi,5-model-b-d0" => ("Raspberry Pi", "5 Model B (D0)"),
            "xunlong,orangepi-3b-v1.1" => ("Orange Pi", "3B v1.1"),
            "xunlong,orangepi-3b-v2.1" => ("Orange Pi", "3B v2.1"),
            "xunlong,orangepi-5" => ("Orange Pi", "5"),
            "xunlong,orangepi-5-plus" => ("Orange Pi", "5 Plus"),
            "xunlong,orangepi-5-max" => ("Orange Pi", "5 Max"),
            "xunlong,orangepi-5-ultra" => ("Orange Pi", "5 Ultra"),
            "friendlyarm,nanopi-r6c" => ("FriendlyELEC", "NanoPi R6C"),
            "friendlyarm,nanopi-r6s" => ("FriendlyELEC", "NanoPi R6S"),
            "friendlyarm,nanopc-t6" => ("FriendlyELEC", "NanoPC-T6"),
            "friendlyarm,nanopc-t6-lts" => ("FriendlyELEC", "NanoPC-T6 LTS"),
            "hardkernel,odroid-m2" => ("Hardkernel", "ODROID-M2"),
            "armsom,sige7" => ("ArmSoM", "Sige7"),
            "pine64,quartz64-a" => ("PINE64", "Quartz64 Model A"),
            "pine64,quartz64-b" => ("PINE64", "Quartz64 Model B"),
            "radxa,rock-3c" => ("Radxa", "ROCK 3C"),
            "radxa,zero-3e" => ("Radxa", "ZERO 3E"),
            "radxa,zero-3w" => ("Radxa", "ZERO 3W"),
            "radxa,rock-5a" => ("Radxa", "ROCK 5A"),
            "radxa,rock-5b" => ("Radxa", "ROCK 5B"),
            "radxa,rock-5b-plus" => ("Radxa", "ROCK 5B+"),
            "radxa,rock-5t" => ("Radxa", "ROCK 5T"),
            "radxa,rock-5c" => ("Radxa", "ROCK 5C"),
            "radxa,rock-5-itx" => ("Radxa", "ROCK 5 ITX"),
            "friendlyarm,cm3588-nas" => ("FriendlyELEC", "CM3588 NAS"),
            "coolpi,pi-4b" => ("Cool Pi", "4B"),
            "indiedroid,nova" => ("Indiedroid", "Nova"),
            _ => return,
        }
    };
    identity.manufacturer = Some(vendor.into());
    identity.model = Some(model.into());
    identity.board = Some(board.into());
}

fn graphics(sys: &Path, out: &mut Vec<RawGraphics>) {
    for card in entries(&sys.join("class/drm")) {
        let Some(name) = card.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        if !is_card(name) {
            continue;
        }
        let device = card.join("device");
        let driver = driver_of(&device).or_else(|| uevent(&device, "DRIVER"));
        let vendor = read_trim(&device.join("vendor"));
        let id = read_trim(&device.join("device"));
        let primary = read_trim(&device.join("boot_vga")).as_deref() == Some("1");
        let virtual_device = matches!(driver.as_deref(), Some("vkms" | "simpledrm"));
        out.push(RawGraphics {
            name: graphics_name(vendor.as_deref(), id.as_deref(), driver.as_deref(), name),
            driver,
            vendor,
            device: id,
            primary,
            virtual_device,
        });
    }
    if !out.iter().any(|graphics| graphics.primary)
        && let Some(first) = out.first_mut()
    {
        first.primary = true;
    }
}

fn displays(sys: &Path, out: &mut Vec<RawDisplay>) {
    for connector in entries(&sys.join("class/drm")) {
        let Some(name) = connector.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        if !name.starts_with("card") || !name.contains('-') || name.contains("Writeback") {
            continue;
        }
        let Some(status) = read_trim(&connector.join("status")) else {
            continue;
        };
        if status != "connected" && status != "disconnected" {
            continue;
        }
        let connected = status == "connected";
        let enabled = connected
            && read_trim(&connector.join("enabled")).is_none_or(|enabled| enabled != "disabled");
        out.push(RawDisplay {
            name: name
                .split_once('-')
                .map_or_else(|| name.to_string(), |(_, connector)| connector.to_string()),
            internal: Some(internal_connector(name)),
            connected,
            enabled,
        });
    }
}

fn network(sys: &Path, wifi: &mut Vec<RawNetwork>, ethernet: &mut Vec<RawNetwork>) {
    for interface in entries(&sys.join("class/net")) {
        let Some(name) = interface.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        if name == "lo" {
            continue;
        }
        let uevent = interface.join("uevent");
        let devtype = uevent_value(&uevent, "DEVTYPE");
        let wireless = interface.join("wireless").exists()
            || interface.join("phy80211").exists()
            || devtype.as_deref() == Some("wlan");
        if devtype.as_deref() == Some("wwan") {
            continue;
        }
        let device = interface.join("device");
        let adapter = RawNetwork {
            name: name.to_string(),
            driver: driver_of(&device).or_else(|| uevent_value(&uevent, "DRIVER")),
            firmware: read_trim(&device.join("firmware/version"))
                .or_else(|| read_trim(&device.join("version"))),
        };
        if wireless {
            wifi.push(adapter);
        } else {
            ethernet.push(adapter);
        }
    }
}

fn bluetooth(sys: &Path, out: &mut Vec<RawDevice>) {
    for adapter in entries(&sys.join("class/bluetooth")) {
        let Some(name) = adapter.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        if !name.starts_with("hci") {
            continue;
        }
        let device = adapter.join("device");
        out.push(RawDevice {
            name: format!("Bluetooth adapter {name}"),
            driver: driver_of(&device).or_else(|| uevent(&device, "DRIVER")),
            vendor: read_trim(&device.join("idVendor")),
            product: read_trim(&device.join("idProduct")),
            healthy: None,
        });
    }
}

fn sound(sys: &Path, out: &mut Vec<RawSoundCard>) {
    let mut cards = BTreeMap::<u32, RawSoundCard>::new();
    for entry in entries(&sys.join("class/sound")) {
        let Some(name) = entry.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        if let Some(index) = name
            .strip_prefix("card")
            .and_then(|index| index.parse::<u32>().ok())
        {
            let card = cards.entry(index).or_insert_with(|| RawSoundCard {
                name: format!("Sound card {index}"),
                playback: 0,
                capture: 0,
                driver: None,
            });
            if let Some(id) = read_trim(&entry.join("id")) {
                card.name = id;
            }
            card.driver = driver_of(&entry.join("device"))
                .or_else(|| uevent(&entry.join("device"), "DRIVER"));
        } else if let Some((index, direction)) = pcm(name) {
            let card = cards.entry(index).or_insert_with(|| RawSoundCard {
                name: format!("Sound card {index}"),
                playback: 0,
                capture: 0,
                driver: None,
            });
            match direction {
                'p' => card.playback = card.playback.saturating_add(1),
                'c' => card.capture = card.capture.saturating_add(1),
                _ => {}
            }
        }
    }
    out.extend(cards.into_values());
}

fn cameras(sys: &Path, out: &mut Vec<RawDevice>) {
    let mut seen = std::collections::BTreeSet::new();
    let virtual_devices = sys.join("devices/virtual");
    for camera in entries(&sys.join("class/video4linux")) {
        let Some(fallback) = camera.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        // The remote camera feed is a loopback endpoint. It has no physical
        // driver to check, and its user-visible name can match a real camera.
        if camera
            .canonicalize()
            .is_ok_and(|path| path.starts_with(&virtual_devices))
        {
            continue;
        }
        let name = read_trim(&camera.join("name")).unwrap_or_else(|| fallback.to_string());
        if !seen.insert(name.clone()) {
            continue;
        }
        let device = camera.join("device");
        out.push(RawDevice {
            name,
            driver: driver_of(&device).or_else(|| uevent(&device, "DRIVER")),
            vendor: read_trim(&device.join("../idVendor")),
            product: read_trim(&device.join("../idProduct")),
            healthy: None,
        });
    }
}

fn fingerprint(sys: &Path, out: &mut Vec<RawDevice>) {
    let mut seen = std::collections::BTreeSet::new();
    for device in entries(&sys.join("bus/usb/devices")) {
        let product = read_trim(&device.join("product"));
        let manufacturer = read_trim(&device.join("manufacturer"));
        let description = format!(
            "{} {}",
            product.as_deref().unwrap_or_default(),
            manufacturer.as_deref().unwrap_or_default()
        )
        .to_ascii_lowercase();
        if !description.contains("fingerprint") && !description.contains("biometric") {
            continue;
        }
        let name = product
            .or(manufacturer)
            .unwrap_or_else(|| "Fingerprint reader".into());
        if !seen.insert(name.clone()) {
            continue;
        }
        out.push(RawDevice {
            name,
            driver: driver_of(&device).or_else(|| uevent(&device, "DRIVER")),
            vendor: read_trim(&device.join("idVendor")),
            product: read_trim(&device.join("idProduct")),
            healthy: None,
        });
    }
    for input in entries(&sys.join("class/input")) {
        let Some(name) = read_trim(&input.join("name")) else {
            continue;
        };
        if !name.to_ascii_lowercase().contains("fingerprint") || !seen.insert(name.clone()) {
            continue;
        }
        out.push(RawDevice {
            name,
            driver: None,
            vendor: None,
            product: None,
            healthy: None,
        });
    }
}

fn power(sys: &Path, raw: &mut RawReport) {
    for supply in entries(&sys.join("class/power_supply")) {
        let Some(kind) = read_trim(&supply.join("type")) else {
            continue;
        };
        match kind.as_str() {
            "Battery" if raw.battery.is_none() => {
                let full = read_u64(&supply.join("energy_full"))
                    .or_else(|| read_u64(&supply.join("charge_full")));
                let design = read_u64(&supply.join("energy_full_design"))
                    .or_else(|| read_u64(&supply.join("charge_full_design")));
                let health = full.zip(design).and_then(|(full, design)| {
                    let percent = full.checked_mul(100)?.checked_div(design)?;
                    Some(percent.min(100) as u32)
                });
                raw.battery = Some(RawBattery {
                    name: read_trim(&supply.join("model_name")).unwrap_or_else(|| "Battery".into()),
                    capacity: read_u32(&supply.join("capacity")),
                    status: read_trim(&supply.join("status")),
                    health,
                });
            }
            "Mains" | "USB" => {
                let online = read_trim(&supply.join("online")).as_deref() == Some("1");
                raw.ac_online = Some(raw.ac_online.unwrap_or(false) || online);
            }
            _ => {}
        }
    }
    raw.suspend_states = read_trim(&sys.join("power/state"))
        .map(|states| states.split_whitespace().map(str::to_string).collect())
        .unwrap_or_default();
}

fn firmware(sys: &Path, raw: &mut RawReport) {
    raw.uefi = Some(sys.join("firmware/efi").is_dir());
    raw.acpi_tables = sys
        .join("firmware/acpi/tables")
        .read_dir()
        .ok()
        .map(|entries| {
            entries
                .flatten()
                .filter(|entry| entry.path().is_file())
                .count()
        });
    raw.secure_boot = secure_boot(sys);
    raw.tpm = entries(&sys.join("class/tpm")).into_iter().find_map(|tpm| {
        let version = read_trim(&tpm.join("tpm_version_major"))?;
        Some(format!("TPM {version}.0"))
    });
}

fn secure_boot(sys: &Path) -> Option<bool> {
    let efivars = sys.join("firmware/efi/efivars");
    let entry = entries(&efivars).into_iter().find(|entry| {
        entry
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.starts_with("SecureBoot-"))
    })?;
    let bytes = std::fs::read(entry).ok()?;
    bytes.get(4).map(|value| *value == 1)
}

fn storage(sys: &Path, out: &mut Vec<RawDisk>) {
    for disk in entries(&sys.join("class/block")) {
        let Some(name) = disk.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        if disk.join("partition").exists()
            || ["loop", "ram", "zram", "dm-", "md", "sr"]
                .iter()
                .any(|prefix| name.starts_with(*prefix))
        {
            continue;
        }
        let device = disk.join("device");
        if !device.exists() {
            continue;
        }
        let driver = driver_of(&device)
            .or_else(|| driver_of(&device.join("device")))
            .or_else(|| driver_of(&device.join("../device")))
            .or_else(|| uevent(&device, "DRIVER"));
        out.push(RawDisk {
            name: name.to_string(),
            model: read_trim(&device.join("model")).or_else(|| read_trim(&device.join("../model"))),
            size_bytes: read_u64(&disk.join("size")).map(|sectors| sectors.saturating_mul(512)),
            driver,
        });
    }
}

fn input(sys: &Path, out: &mut Vec<String>) {
    for device in entries(&sys.join("class/input")) {
        let Some(name) = read_trim(&device.join("name")) else {
            continue;
        };
        out.push(name);
    }
}

fn pcm(name: &str) -> Option<(u32, char)> {
    let rest = name.strip_prefix("pcmC")?;
    let (index, rest) = rest.split_once('D')?;
    let index = index.parse().ok()?;
    let direction = rest.chars().last()?;
    Some((index, direction))
}

fn is_card(name: &str) -> bool {
    name.strip_prefix("card")
        .is_some_and(|number| !number.is_empty() && number.chars().all(|c| c.is_ascii_digit()))
}

fn internal_connector(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.contains("edp")
        || lower.contains("lvds")
        || lower.contains("dsi")
        || lower.contains("dpi")
}

fn graphics_name(
    vendor: Option<&str>,
    device: Option<&str>,
    driver: Option<&str>,
    fallback: &str,
) -> String {
    let vendor = vendor.map(|vendor| match vendor {
        "0x10de" => "NVIDIA",
        "0x1002" => "AMD",
        "0x8086" => "Intel",
        "0x1af4" => "virtio",
        "0x1b36" => "QEMU",
        "0x5143" => "Qualcomm",
        "0x13b5" => "ARM",
        _ => "Display",
    });
    match (vendor, device) {
        (Some(vendor), Some(device)) => format!("{vendor} graphics ({device})"),
        (Some(vendor), None) => format!("{vendor} graphics"),
        (None, _) => driver.map_or_else(
            || format!("Display adapter {fallback}"),
            |driver| format!("{driver} display adapter"),
        ),
    }
}

fn driver_of(device: &Path) -> Option<String> {
    let target = std::fs::read_link(device.join("driver")).ok()?;
    target
        .file_name()
        .and_then(|name| name.to_str())
        .map(str::to_string)
}

fn uevent(device: &Path, key: &str) -> Option<String> {
    uevent_value(&device.join("uevent"), key)
}

fn uevent_value(path: &Path, key: &str) -> Option<String> {
    let text = std::fs::read_to_string(path).ok()?;
    text.lines().find_map(|line| {
        let (name, value) = line.split_once('=')?;
        (name == key).then(|| value.trim().to_string())
    })
}

fn usable(value: Option<String>) -> Option<String> {
    value.and_then(|value| {
        let value = value.trim().to_string();
        let lower = value.to_ascii_lowercase();
        (!value.is_empty()
            && !matches!(
                lower.as_str(),
                "none"
                    | "not specified"
                    | "to be filled by o.e.m."
                    | "system version"
                    | "default string"
            ))
        .then_some(value)
    })
}

fn read_trim(path: &Path) -> Option<String> {
    let value = std::fs::read_to_string(path).ok()?;
    let value = value.trim();
    (!value.is_empty()).then(|| value.to_string())
}

fn read_u64(path: &Path) -> Option<u64> {
    read_trim(path)?.parse().ok()
}

fn read_u32(path: &Path) -> Option<u32> {
    read_trim(path)?.parse().ok()
}

fn entries(dir: &Path) -> Vec<PathBuf> {
    let mut entries = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .collect::<Vec<_>>();
    entries.sort();
    entries
}
