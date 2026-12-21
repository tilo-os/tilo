//! A computer's old system, left on a disk: Windows, macOS or Linux that ran before Tilo did, on
//! a partition of this computer or a drive attached to it. Its homes are read from their folders
//! as they lie on the disk, with nothing of that system running, so what a person kept there can
//! still come over after Tilo is installed beside it, or after the drive was taken out of the old
//! computer.
//!
//! A system is found by its layout: Windows by `Windows/System32` and `Users`, macOS by `Users`
//! beside `Library`, Linux by `etc/os-release` beside `home`. A home is told apart the same way
//! ([`OldHome::at`]), so a home handed over by its path is read as what it is.
//!
//! The installer can bring a person's folders along on the medium it writes: it lays them out
//! as their system kept them, under [`BROUGHT`] in the home of the account that signs in first,
//! and names that system in the file [`BROUGHT_FROM`] beside them. They are found as a disk's
//! are, so the first start offers them and the migration copies them in, with no network.

use std::path::{Component, Path, PathBuf};

use crate::known_folders::{KnownFolderKind, xdg_entry_is_configured};
use crate::pinned::PinnedDirectory;

/// Where, in the home of the account that signs in first, the installer leaves the folders a
/// person brought on its medium, laid out as their system kept them.
pub const BROUGHT: &str = ".local/share/tilo/brought";
/// The file beside brought folders that names the system they come from, as [`Os::label`] says
/// it.
pub const BROUGHT_FROM: &str = "brought-from";

/// Which system a home was kept by: it decides where its things are inside it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Os {
    Windows,
    MacOs,
    Linux,
}

impl Os {
    /// What a person calls it.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Windows => "Windows",
            Self::MacOs => "macOS",
            Self::Linux => "Linux",
        }
    }

    /// The system `label` names, as [`Self::label`] says it.
    #[must_use]
    pub fn named(label: &str) -> Option<Self> {
        [Self::Windows, Self::MacOs, Self::Linux]
            .into_iter()
            .find(|os| os.label() == label.trim())
    }

    /// The folder of a system's top its people's homes are in.
    #[must_use]
    pub const fn homes(self) -> &'static str {
        match self {
            Self::Windows | Self::MacOs => "Users",
            Self::Linux => "home",
        }
    }

    /// The familiar folders a home of this system keeps, by their names in it.
    #[must_use]
    pub const fn familiar_folders(self) -> &'static [&'static str] {
        match self {
            Self::Windows | Self::Linux => &[
                "Desktop",
                "Documents",
                "Downloads",
                "Music",
                "Pictures",
                "Videos",
            ],
            Self::MacOs => &[
                "Desktop",
                "Documents",
                "Downloads",
                "Movies",
                "Music",
                "Pictures",
            ],
        }
    }
}

/// One person's home on an old system's disk.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OldHome {
    pub os: Os,
    /// The home's folder.
    pub home: PathBuf,
    /// The name of the account it is the home of.
    pub person: String,
}

/// Imager carries individual folders. A folder called `Library` or
/// `AppData` in this transfer is itself a selection.
pub(crate) fn is_transfer_home(path: &Path) -> bool {
    path.parent()
        .and_then(Path::parent)
        .is_some_and(|root| root.ends_with(BROUGHT))
}

impl OldHome {
    /// Prefer the enclosing system's layout. A transfer may contain only the
    /// folders the person picked, without `AppData` or `Library` to identify it.
    /// Fall back to the profile's own contents for a standalone home.
    ///
    /// # Errors
    /// `path` is not a folder or the installer transfer lost its source record.
    pub fn at(path: &Path) -> Result<Self, String> {
        if !path.is_dir() {
            return Err(format!("{} is not a folder", path.display()));
        }
        let enclosing = path.parent().and_then(|homes| {
            let name = homes.file_name()?.to_str()?;
            if !matches!(name, "Users" | "home") {
                return None;
            }
            system_at(homes.parent()?).filter(|os| os.homes() == name)
        });
        let os = if let Some(os) = enclosing {
            os
        } else if is_transfer_home(path) {
            return Err("The installer transfer no longer identifies its original system.".into());
        } else if path.join("AppData").is_dir() || path.join("NTUSER.DAT").is_file() {
            Os::Windows
        } else if path.join("Library/Preferences").is_dir() {
            Os::MacOs
        } else {
            Os::Linux
        };
        let person = path
            .file_name()
            .map_or_else(String::new, |name| name.to_string_lossy().into_owned());
        Ok(Self {
            os,
            home: path.to_path_buf(),
            person,
        })
    }

    /// How a person recognises it: `ada on Windows (/run/media/ada/Windows)`.
    #[must_use]
    pub fn label(&self) -> String {
        format!(
            "{} on {} ({})",
            self.person,
            self.os.label(),
            self.home.display()
        )
    }

    /// The folders this home keeps a person's things in, at the paths they lie at: its familiar
    /// folders, then every other visible folder of it.
    #[must_use]
    pub fn folders(&self) -> Vec<(PathBuf, bool)> {
        let Ok(entries) = std::fs::read_dir(&self.home) else {
            return Vec::new();
        };
        let mut visible = entries
            .filter_map(Result::ok)
            .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
            .filter(|entry| self.visible_folder(&entry.file_name()))
            .map(|entry| entry.path())
            .collect::<std::collections::BTreeSet<_>>();
        let mut familiar = if self.os == Os::Linux && !is_transfer_home(&self.home) {
            self.linux_folders()
        } else {
            self.os
                .familiar_folders()
                .iter()
                .map(|name| self.home.join(name))
                .collect()
        };
        familiar.sort();
        let mut folders: Vec<(PathBuf, bool)> = Vec::new();
        // Parents sort before descendants. Two settings can name the same tree.
        for path in familiar {
            if (visible.remove(&path)
                || (path.parent() != Some(&self.home)
                    && PinnedDirectory::open_absolute(&path).is_ok()))
                && !folders.iter().any(|(parent, _)| path.starts_with(parent))
            {
                folders.push((path, true));
            }
        }
        folders.extend(visible.into_iter().map(|path| (path, false)));
        folders
    }

    fn visible_folder(&self, name: &std::ffi::OsStr) -> bool {
        name.to_str().is_some_and(|name| {
            !name.starts_with('.')
                && (is_transfer_home(&self.home) || !self.kept_by_the_system(name))
        })
    }

    /// Resolve the old profile's settings in its original namespace, then rebase only
    /// visible paths inside that home. Never consult the importing person's environment.
    fn linux_folders(&self) -> Vec<PathBuf> {
        let config = match PinnedDirectory::open_absolute(&self.home.join(".config"))
            .and_then(|dir| dir.open_regular("user-dirs.dirs".as_ref(), false, false))
            .and_then(|file| {
                crate::bounded::read_bounded_string(file, 128 * 1024, || {
                    std::io::ErrorKind::FileTooLarge.into()
                })
            }) {
            Ok(config) => config,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
            // A present but unreadable profile might disable a conventional folder.
            // Leave all visible folders available for manual selection.
            Err(_) => return Vec::new(),
        };
        let original = Path::new("/home").join(&self.person);
        KnownFolderKind::ALL
            .into_iter()
            .filter_map(|kind| {
                if !xdg_entry_is_configured(&config, kind) {
                    return Some(self.home.join(kind.label()));
                }
                let path = kind
                    .xdg_dir()
                    .resolve_from(None, Some(config.as_bytes()), &original)?;
                let relative = path.strip_prefix(&original).ok()?;
                if relative.as_os_str().is_empty()
                    || !relative.components().all(
                        |part| matches!(part, Component::Normal(name) if self.visible_folder(name)),
                    )
                {
                    return None;
                }
                Some(self.home.join(relative))
            })
            .collect()
    }

    /// Whether the folder `name` of the home is the system's own rather than the person's.
    fn kept_by_the_system(&self, name: &str) -> bool {
        match self.os {
            Os::Windows => matches!(
                name,
                "AppData"
                    | "Application Data"
                    | "Cookies"
                    | "Local Settings"
                    | "NetHood"
                    | "PrintHood"
                    | "Recent"
                    | "SendTo"
                    | "Start Menu"
                    | "Templates"
                    | "My Documents"
                    | "IntelGraphicsProfiles"
                    | "MicrosoftEdgeBackups"
            ),
            Os::MacOs => matches!(name, "Library" | "Applications" | "Public"),
            Os::Linux => matches!(name, "snap"),
        }
    }
}

/// Which system the folder `root` is the top of, when it is the top of one.
#[must_use]
pub fn system_at(root: &Path) -> Option<Os> {
    if root.join(BROUGHT_FROM).symlink_metadata().is_ok() {
        let file = PinnedDirectory::open_absolute(root)
            .ok()?
            .open_regular(BROUGHT_FROM.as_ref(), false, false)
            .ok()?;
        let named = tilo_files::read_from(file, 64).ok()?;
        return Os::named(std::str::from_utf8(&named).ok()?)
            .filter(|os| root.join(os.homes()).is_dir());
    }
    if root.join("Windows/System32").is_dir() && root.join("Users").is_dir() {
        Some(Os::Windows)
    } else if root.join("Users").is_dir() && root.join("Library").is_dir() {
        Some(Os::MacOs)
    } else if root.join("etc/os-release").is_file() && root.join("home").is_dir() {
        Some(Os::Linux)
    } else {
        None
    }
}

/// The people's homes of the system whose top is `root`, by the accounts that had them; the
/// system's own (`Public`, `Default`, `Shared`) are not a person's.
#[must_use]
pub fn homes_of(root: &Path, os: Os) -> Vec<OldHome> {
    let homes = root.join(os.homes());
    let Ok(entries) = std::fs::read_dir(&homes) else {
        return Vec::new();
    };
    let mut found: Vec<OldHome> = entries
        .filter_map(Result::ok)
        // A link (`All Users`, `Default User`) is the system's way to an account, not one.
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .filter(|entry| {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            !name.starts_with('.')
                && (root.ends_with(BROUGHT)
                    || !matches!(
                        &*name,
                        "Public"
                            | "Default"
                            | "Default User"
                            | "All Users"
                            | "defaultuser0"
                            | "WDAGUtilityAccount"
                            | "Shared"
                            | "Guest"
                            | "lost+found"
                    ))
        })
        .map(|entry| OldHome {
            os,
            home: entry.path(),
            person: entry.file_name().to_string_lossy().into_owned(),
        })
        .collect();
    found.sort_by(|a, b| a.home.cmp(&b.home));
    found
}

/// Every old system's homes under `roots`: each root that is the top of a system, and each
/// folder right under a root that is (a drive's mount folder holding its volumes).
#[must_use]
pub fn find(roots: &[PathBuf]) -> Vec<OldHome> {
    let mut found = Vec::new();
    let mut look = |root: &Path| {
        if let Some(os) = system_at(root) {
            for home in homes_of(root, os) {
                if !found.contains(&home) {
                    found.push(home);
                }
            }
            return true;
        }
        false
    };
    for root in roots {
        if look(root) {
            continue;
        }
        let Ok(entries) = std::fs::read_dir(root) else {
            continue;
        };
        let mut below: Vec<PathBuf> = entries
            .filter_map(Result::ok)
            .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
            .map(|entry| entry.path())
            .collect();
        below.sort();
        for path in below {
            look(&path);
        }
    }
    found
}

/// The folders this computer mounts other disks' volumes under, for the person running this:
/// where the drives service and the desktop open a drive (`/run/media/<account>`), and the
/// traditional `/media` and `/mnt`; and the folders the installer brought along ([`BROUGHT`]).
#[must_use]
pub fn mounted() -> Vec<PathBuf> {
    let mut roots: Vec<PathBuf> = Vec::new();
    if let Some(home) = std::env::var_os("HOME").filter(|home| !home.is_empty()) {
        roots.push(PathBuf::from(home).join(BROUGHT));
    }
    #[cfg(unix)]
    {
        let account = std::env::var("USER")
            .ok()
            .filter(|name| !name.is_empty() && !name.contains('/'));
        if let Some(account) = account {
            roots.push(PathBuf::from("/run/media").join(account));
        }
        roots.push(PathBuf::from("/media"));
        roots.push(PathBuf::from("/mnt"));
    }
    roots.retain(|root| root.is_dir());
    roots
}

/// The old systems' homes found on this computer's mounted disks.
#[must_use]
pub fn found_here() -> Vec<OldHome> {
    find(&mounted())
}

/// The old system on this computer, by what a person calls it (`Windows`): one whose homes lie on
/// a disk it has open, or a partition that holds one and is not open yet (Windows' NTFS data
/// partition, macOS's APFS or HFS+ volume), as the kernel and udev describe its block devices.
#[must_use]
pub fn on_this_computer() -> Option<&'static str> {
    if let Some(home) = found_here().first() {
        return Some(home.os.label());
    }
    partition_holding_one(Path::new("/sys/class/block"), Path::new("/run/udev/data")).map(Os::label)
}

/// GPT's type of Windows' data partitions.
const MICROSOFT_BASIC_DATA: &str = "ebd0a0a2-b9e5-4433-87c0-68b6b72699c7";
/// The smallest NTFS data partition taken for a system's: smaller ones hold a recovery image or
/// a person's files, not Windows.
const SMALLEST_WINDOWS: u64 = 32 << 30;

/// The system a partition among `sys_block`'s block devices holds, read from what udev keeps of
/// each under `udev` (`b<major>:<minor>`).
fn partition_holding_one(sys_block: &Path, udev: &Path) -> Option<Os> {
    let mut entries: Vec<PathBuf> = std::fs::read_dir(sys_block)
        .ok()?
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.join("partition").is_file())
        .collect();
    entries.sort();
    entries.into_iter().find_map(|partition| {
        let number = std::fs::read_to_string(partition.join("dev")).ok()?;
        let facts = std::fs::read_to_string(udev.join(format!("b{}", number.trim()))).ok()?;
        let fact = |name: &str| {
            facts.lines().find_map(|line| {
                line.strip_prefix("E:")?
                    .strip_prefix(name)?
                    .strip_prefix('=')
                    .map(str::to_ascii_lowercase)
            })
        };
        let bytes = std::fs::read_to_string(partition.join("size"))
            .ok()
            .and_then(|sectors| sectors.trim().parse::<u64>().ok())
            .map_or(0, |sectors| sectors.saturating_mul(512));
        match fact("ID_FS_TYPE").as_deref() {
            Some("ntfs")
                if fact("ID_PART_ENTRY_TYPE").as_deref() == Some(MICROSOFT_BASIC_DATA)
                    && bytes >= SMALLEST_WINDOWS =>
            {
                Some(Os::Windows)
            }
            Some("apfs" | "hfsplus") => Some(Os::MacOs),
            _ => None,
        }
    })
}

#[cfg(any(test, feature = "fixture"))]
pub mod fixture;

#[cfg(test)]
mod tests {
    use super::*;

    fn dirs(root: &Path, paths: &[&str]) {
        for path in paths {
            std::fs::create_dir_all(root.join(path)).unwrap();
        }
    }

    #[test]
    fn each_system_is_told_by_its_layout_and_only_peoples_homes_are_found() {
        let media = tempfile::tempdir().unwrap();
        let windows = media.path().join("Windows-SSD");
        dirs(
            &windows,
            &[
                "Windows/System32",
                "Users/ada/AppData/Local",
                "Users/ada/Documents",
                "Users/Public/Documents",
                "Users/Default/AppData",
            ],
        );
        let mac = media.path().join("Macintosh HD - Data");
        dirs(
            &mac,
            &["Library", "Users/bea/Library/Preferences", "Users/Shared"],
        );
        let linux = media.path().join("fedora");
        dirs(&linux, &["etc", "home/cy/Documents"]);
        std::fs::write(linux.join("etc/os-release"), "NAME=Fedora\n").unwrap();
        dirs(media.path(), &["USB-STICK/photos"]);

        let found = find(&[media.path().to_path_buf()]);
        let named: Vec<(Os, &str)> = found
            .iter()
            .map(|home| (home.os, home.person.as_str()))
            .collect();
        assert_eq!(
            named,
            [(Os::MacOs, "bea"), (Os::Windows, "ada"), (Os::Linux, "cy")]
        );
        assert_eq!(
            OldHome::at(&windows.join("Users/ada")).unwrap().os,
            Os::Windows
        );
        assert_eq!(OldHome::at(&mac.join("Users/bea")).unwrap().os, Os::MacOs);
        assert_eq!(OldHome::at(&linux.join("home/cy")).unwrap().os, Os::Linux);
        assert!(OldHome::at(&media.path().join("nothing")).is_err());
    }

    #[test]
    fn folders_the_installer_brought_are_found_as_the_system_they_come_from() {
        let home = tempfile::tempdir().unwrap();
        let brought = home.path().join(BROUGHT);
        dirs(&brought, &["Users/ada/Documents", "Users/ada/Pictures"]);
        std::fs::write(brought.join(BROUGHT_FROM), "Windows\n").unwrap();

        let found = find(std::slice::from_ref(&brought));
        let [ada] = found.as_slice() else {
            panic!("one home: {found:?}");
        };
        assert_eq!((ada.os, ada.person.as_str()), (Os::Windows, "ada"));
        let folders: Vec<PathBuf> = ada.folders().into_iter().map(|(path, _)| path).collect();
        assert_eq!(
            folders,
            [
                brought.join("Users/ada/Documents"),
                brought.join("Users/ada/Pictures")
            ]
        );
        std::fs::write(brought.join(BROUGHT_FROM), "BeOS").unwrap();
        assert!(find(&[brought]).is_empty(), "a system it does not know");
    }

    #[test]
    fn windows_is_found_on_a_partition_not_open_yet_by_its_data_partition() {
        let machine = tempfile::tempdir().unwrap();
        let (sys, udev) = (machine.path().join("sys"), machine.path().join("udev"));
        std::fs::create_dir_all(&udev).unwrap();
        let partition = |name: &str, dev: &str, gib: u64, facts: &str| {
            let at = sys.join(name);
            std::fs::create_dir_all(&at).unwrap();
            std::fs::write(at.join("partition"), "1\n").unwrap();
            std::fs::write(at.join("dev"), format!("{dev}\n")).unwrap();
            std::fs::write(at.join("size"), format!("{}\n", gib * 2 * 1024 * 1024)).unwrap();
            std::fs::write(udev.join(format!("b{dev}")), facts).unwrap();
        };
        let data = format!("E:ID_FS_TYPE=ntfs\nE:ID_PART_ENTRY_TYPE={MICROSOFT_BASIC_DATA}\n");
        // A small NTFS data partition (a USB stick's, a recovery image) is no system.
        partition("sda1", "8:1", 8, &data);
        partition("nvme0n1p1", "259:1", 1, "E:ID_FS_TYPE=vfat\n");
        assert_eq!(partition_holding_one(&sys, &udev), None);
        partition("nvme0n1p3", "259:3", 200, &data);
        assert_eq!(partition_holding_one(&sys, &udev), Some(Os::Windows));
    }

    #[cfg(unix)]
    #[test]
    fn linux_folder_settings_cannot_select_hidden_external_or_linked_data() {
        use std::os::unix::fs::symlink;
        let root = tempfile::tempdir().unwrap();
        dirs(
            root.path(),
            &[
                "ada/.config",
                "ada/.ssh",
                "ada/snap/data",
                "bea/Photos",
                "ada/Other",
            ],
        );
        let home = OldHome::at(&root.path().join("ada")).unwrap();
        symlink(root.path().join("bea"), home.home.join("Link")).unwrap();
        let config = home.home.join(".config/user-dirs.dirs");
        std::fs::write(
            &config,
            r#"
XDG_DESKTOP_DIR="$HOME/Link"
XDG_DOCUMENTS_DIR="$HOME/Link/Photos"
XDG_PICTURES_DIR="/home/bea/Photos"
XDG_MUSIC_DIR="$HOME/.ssh"
XDG_DOWNLOAD_DIR="$HOME/snap/data"
XDG_VIDEOS_DIR="$HOME/../bea/Photos"
"#,
        )
        .unwrap();
        let expected = [(home.home.join("Other"), false)];
        assert_eq!(home.folders(), expected);
        std::fs::remove_file(&config).unwrap();
        let outside = root.path().join("bea/settings");
        std::fs::write(&outside, r#"XDG_DOCUMENTS_DIR="$HOME/Other""#).unwrap();
        symlink(outside, config).unwrap();
        std::fs::create_dir(home.home.join("Documents")).unwrap();
        assert_eq!(
            home.folders(),
            [
                (home.home.join("Documents"), false),
                (home.home.join("Other"), false)
            ]
        );
    }

    #[test]
    fn a_windows_home_offers_the_persons_folders_and_not_the_systems() {
        let root = tempfile::tempdir().unwrap();
        dirs(
            root.path(),
            &[
                "AppData/Roaming",
                "Documents",
                "Pictures",
                "Saved Games",
                "Start Menu",
                ".vscode",
            ],
        );
        let home = OldHome::at(root.path()).unwrap();
        let folders: Vec<(String, bool)> = home
            .folders()
            .into_iter()
            .map(|(path, familiar)| {
                (
                    path.file_name().unwrap().to_string_lossy().into_owned(),
                    familiar,
                )
            })
            .collect();
        assert_eq!(
            folders,
            [
                ("Documents".to_owned(), true),
                ("Pictures".to_owned(), true),
                ("Saved Games".to_owned(), false),
            ]
        );
    }
}
