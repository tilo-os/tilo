//! Item ids for providers whose identity for an item is its path.
//!
//! SFTP, SMB and FTPS have no file ids, only names under a folder: the id is
//! the path relative to the account root (`""` is the root, `"Docs/a.txt"` a
//! file). A provider that keeps a root prefix inside the share concatenates it
//! itself; the ids here never begin or end with `/`.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::{ItemId, Revision};

/// The name a path ends with (`""` for the root).
pub fn name_of(id: &ItemId) -> &str {
    id.as_str().rsplit('/').next().unwrap_or_default()
}

/// The folder a path is in (the root for a top-level item).
pub fn parent_of(id: &ItemId) -> ItemId {
    match id.as_str().rsplit_once('/') {
        Some((parent, _)) => ItemId::new(parent),
        None => ItemId::new(""),
    }
}

/// Whether `name` can be the last part of an id: no separator, no control
/// character, neither `.` nor `..`, and not empty.
pub fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 1024
        && name != "."
        && name != ".."
        && !name.contains('/')
        && !name.chars().any(char::is_control)
}

/// The id of `name` in `parent`, when `name` is one an id can carry.
pub fn child_of(parent: &ItemId, name: &str) -> Option<ItemId> {
    if !valid_name(name) {
        return None;
    }
    let parent = parent.as_str();
    Some(ItemId::new(if parent.is_empty() {
        name.to_owned()
    } else {
        format!("{parent}/{name}")
    }))
}

/// `id` with `root` (a server-side prefix such as `"/home/ada"`) in front, as
/// the provider asks the server. A root of `""` is the server's own root.
pub fn remote_path(root: &str, id: &ItemId) -> String {
    let root = root.trim_end_matches('/');
    match (root.is_empty(), id.as_str()) {
        (true, id) => id.to_owned(),
        (false, "") => root.to_owned(),
        (false, id) => format!("{root}/{id}"),
    }
}

/// The revision these protocols can offer: what the server says about the
/// body, compared for equality only. A provider without entity tags still
/// needs one that changes when the file does.
pub fn revision_of(size: u64, modified: Option<SystemTime>) -> Revision {
    let modified = modified
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |since| {
            since
                .as_nanos()
                .min(u128::from(u64::MAX))
                .try_into()
                .unwrap_or(u64::MAX)
        });
    Revision::new(format!("{size}-{modified}"))
}

/// The size and modification time a [`revision_of`] revision names.
pub fn split_revision(revision: &Revision) -> Option<(u64, u64)> {
    let (size, modified) = revision.as_str().split_once('-')?;
    Some((size.parse().ok()?, modified.parse().ok()?))
}

/// Modified time of a revision, for a server that reports none otherwise.
pub fn revision_modified(revision: &Revision) -> Option<SystemTime> {
    let (_, modified) = split_revision(revision)?;
    UNIX_EPOCH.checked_add(Duration::from_nanos(modified))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_relative_paths() {
        assert_eq!(name_of(&ItemId::new("")), "");
        assert_eq!(name_of(&ItemId::new("Docs/a.txt")), "a.txt");
        assert_eq!(parent_of(&ItemId::new("Docs/a.txt")), ItemId::new("Docs"));
        assert_eq!(parent_of(&ItemId::new("a.txt")), ItemId::new(""));
        assert_eq!(
            child_of(&ItemId::new("Docs"), "a.txt"),
            Some(ItemId::new("Docs/a.txt"))
        );
        assert_eq!(
            child_of(&ItemId::new(""), "a.txt"),
            Some(ItemId::new("a.txt"))
        );
        assert_eq!(child_of(&ItemId::new("Docs"), "../etc"), None);
        assert_eq!(child_of(&ItemId::new("Docs"), ""), None);
    }

    #[test]
    fn a_root_prefix_joins_without_doubling_slashes() {
        assert_eq!(
            remote_path("/home/ada/", &ItemId::new("a.txt")),
            "/home/ada/a.txt"
        );
        assert_eq!(remote_path("/home/ada", &ItemId::new("")), "/home/ada");
        assert_eq!(remote_path("", &ItemId::new("Docs/a.txt")), "Docs/a.txt");
    }

    #[test]
    fn revisions_change_with_size_or_time() {
        let early = UNIX_EPOCH + Duration::from_secs(1_700_000_000);
        let later = early + Duration::from_secs(1);
        assert_ne!(revision_of(1, Some(early)), revision_of(2, Some(early)));
        assert_ne!(revision_of(1, Some(early)), revision_of(1, Some(later)));
        assert_eq!(revision_of(1, Some(early)), revision_of(1, Some(early)));
        let revision = revision_of(7, Some(later));
        assert_eq!(
            split_revision(&revision),
            Some((7, 1_700_000_001_000_000_000))
        );
        assert_eq!(revision_modified(&revision), Some(later));
    }
}
