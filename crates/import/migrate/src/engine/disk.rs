//! An old system left on a disk, as a migration source: Windows, macOS or Linux that ran on this
//! computer before Tilo, on a partition beside it or on a drive attached to it, read from its
//! folders with nothing of it running ([`crate::old_system`]).
//!
//! One review lists everything a person's home there kept: its folders (the familiar ones chosen
//! until the person chooses), the folders Windows keeps elsewhere ([`super::windows::on_disk`]),
//! every browser profile ([`super::browsers`]) and every Thunderbird profile
//! ([`super::thunderbird`]); and of an old Linux, its settings and hidden files
//! ([`super::settings`]), the accounts it was signed in to ([`super::accounts`]) and its Flatpak
//! apps ([`super::flatpaks`]), which the Store gets again where it has them. Each lands through
//! the engine that reads it on a running system, so a folder from the disk is copied as a folder
//! here is, and a browser's bookmarks reach Browser as a running browser's do.
//!
//! Which home is read: the one the person named (`connect disk --url <path>`, or a review's
//! `profile`, either a home or the top of a system), else the only one on the open disks.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use anyhow::{Result, anyhow, bail};
use serde_json::{Value, json};

use super::files::{self, Local};
use super::registry::Row;
use super::state::{Item, Journal, Review};
use super::{Connecting, Cx, Here, Lander, Source};
use crate::old_system::{self, OldHome};

/// An old system on a disk.
pub struct Disk;

/// Where the person's choice of home is kept, beside the source's review.
const FROM: &str = "from";

/// The prefixes a browser's and Thunderbird's items are listed under, apart from folders, which
/// are listed by their paths.
const BROWSERS: &str = "browsers:";
const MAIL: &str = "thunderbird:";
const SETTINGS: &str = "settings:";
const ACCOUNTS: &str = "accounts:";
const FLATPAKS: &str = "flatpaks:";

/// The home `named` names: a home, or the top of a system holding one person's home.
fn named_home(named: &Path) -> Result<OldHome> {
    if let Some(os) = old_system::system_at(named) {
        let homes = old_system::homes_of(named, os);
        return match homes.as_slice() {
            [home] => Ok(home.clone()),
            [] => bail!("{} holds {} but no one's home", named.display(), os.label()),
            several => bail!(
                "{} holds the homes of {}: name one of them",
                named.display(),
                several
                    .iter()
                    .map(|home| home.home.display().to_string())
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        };
    }
    OldHome::at(named).map_err(|why| anyhow!(why))
}

/// A missing selection must never redirect a review to someone else's home.
fn home(cx: &Cx<'_>, row: &'static Row, given: Option<&str>) -> Result<OldHome> {
    if let Some(given) = given.filter(|value| !value.is_empty()) {
        let path = Path::new(given);
        if !path.is_absolute() {
            bail!("Choose a home by its full path.");
        }
        return named_home(path);
    }
    if let Some(kept) = cx.place.field::<PathBuf>(row.key, FROM)? {
        return OldHome::at(&kept).map_err(|_| {
            anyhow!("The selected home is unavailable. Reconnect its drive or choose another home.")
        });
    }
    only_home(old_system::found_here())
}

pub(super) fn only_home(mut found: Vec<OldHome>) -> Result<OldHome> {
    if found.len() > 1 {
        bail!(
            "Choose a home in Migrations or use `tilo migrate connect disk --url <home>` with a path from `tilo migrate sources`."
        );
    }
    found.pop().ok_or_else(|| anyhow!(NONE_FOUND))
}

/// A connect can redirect the next review, never an already reviewed selection.
pub(super) fn check_selection(cx: &Cx<'_>, review: &Review) -> Result<()> {
    if let Some(selected) = cx.place.field::<PathBuf>(&review.source, FROM)?
        && selected != Path::new(&review.handle)
    {
        bail!("The selected home changed. Review the disk again before bringing anything in.");
    }
    Ok(())
}

const NONE_FOUND: &str = "No Windows, macOS or Linux is on the disks this computer has open. \
                          Open the drive that holds it in Files first, or name its folder: \
                          `tilo migrate connect disk --url <folder>`";

/// The keys of `items` under `prefix`, with it taken off: what the engine that reads them lists.
fn under(review: &Review, prefix: &str) -> Review {
    Review {
        source: review.source.clone(),
        title: review.title.clone(),
        handle: review.handle.clone(),
        items: review
            .items
            .iter()
            .filter_map(|item| {
                let key = item.key.strip_prefix(prefix)?;
                Some(Item {
                    key: key.to_owned(),
                    within: item
                        .within
                        .as_deref()
                        .and_then(|within| within.strip_prefix(prefix))
                        .map(str::to_owned),
                    ..item.clone()
                })
            })
            .collect(),
        unreadable: Vec::new(),
        live: Vec::new(),
    }
}

/// `items` listed under `prefix`.
fn prefixed(items: Vec<Item>, prefix: &str) -> impl Iterator<Item = Item> {
    items.into_iter().map(move |item| Item {
        key: format!("{prefix}{}", item.key),
        within: item.within.map(|within| format!("{prefix}{within}")),
        ..item
    })
}

/// Browser choices and their account suggestions share a profile key on disk.
pub(super) fn browser_items(items: Vec<Item>) -> impl Iterator<Item = Item> {
    prefixed(items, BROWSERS)
}

/// The folders of `review`: those it lists by their paths.
fn folders(review: &Review) -> Review {
    let mut items = Vec::new();
    for folder in review
        .items
        .iter()
        .filter(|item| item.kind == "folder" && item.key.starts_with('/'))
    {
        let path = Path::new(&folder.key);
        let mut item = folder.clone();
        if let Ok(relative) = path.strip_prefix(&review.handle)
            && relative.components().count() > 1
        {
            item.key = relative.to_string_lossy().into_owned();
        }
        items.push(item);
    }
    Review {
        items,
        unreadable: Vec::new(),
        ..review.clone()
    }
}

/// Count a folder only up to the next independently selectable folder.
fn reviewed_folders(old: &OldHome, transfer: bool) -> Vec<Item> {
    let windows = if old.os == old_system::Os::Windows && !transfer {
        super::windows::on_disk(&old.home)
    } else {
        Vec::new()
    };
    let folders = old.folders();
    let tree = files::DiskFolders {
        local: Local {
            home: old.home.clone(),
        },
        roots: folders
            .iter()
            .map(|(path, _)| path.clone())
            .chain(windows.iter().map(|item| PathBuf::from(&item.key)))
            .collect(),
    };
    let mut items = Vec::with_capacity(folders.len());
    for (path, familiar) in folders {
        let title = path
            .strip_prefix(&old.home)
            .unwrap_or(&path)
            .to_string_lossy();
        items.push(files::folder_item(
            &tree,
            &path.to_string_lossy(),
            &title,
            familiar,
        ));
    }

    // A folder Windows keeps is listed once, as what Windows keeps it as.
    for item in windows {
        match items.iter_mut().find(|known| known.key == item.key) {
            Some(known) => {
                known.title = item.title;
                known.note = item.note;
            }
            None => items.push(item),
        }
    }
    items
}

/// What the home `old` kept, as one review.
#[must_use]
pub fn review_of(old: &OldHome, source: &str) -> Review {
    let transfer = old_system::is_transfer_home(&old.home);
    let mut review = Review {
        source: source.to_owned(),
        title: format!("{} on {}", old.person, old.os.label()),
        handle: old.home.display().to_string(),
        items: reviewed_folders(old, transfer),
        unreadable: Vec::new(),
        live: Vec::new(),
    };
    // A folder in an Imager transfer that resembles an app profile
    // does not authorize discovery of its accounts.
    if transfer {
        return review;
    }
    let items = &mut review.items;
    let unreadable = &mut review.unreadable;
    let browsers = super::browsers::review(&old.home, &old.home.join(".config"));
    unreadable.extend(browsers.unreadable);
    review.live = browsers.live;
    items.extend(browser_items(browsers.items));
    if old.os == old_system::Os::Linux {
        match super::settings::hidden_files(&old.home, source) {
            Ok(settings) => {
                unreadable.extend(settings.unreadable);
                items.extend(prefixed(settings.items, SETTINGS));
            }
            Err(why) => unreadable.push(format!("Settings: {why:#}")),
        }
        let (accounts, unread) = super::accounts::kept_in(&old.home);
        unreadable.extend(unread);
        items.extend(prefixed(accounts, ACCOUNTS));
        items.extend(prefixed(super::flatpaks::on_disk(&old.home), FLATPAKS));
    }
    let scan = crate::thunderbird::scan(&old.home);
    unreadable.extend(
        scan.problems
            .iter()
            .map(|why| format!("Thunderbird: {why}")),
    );
    let mut seen = BTreeSet::new();
    let mut labels = BTreeMap::<_, usize>::new();
    for profile in &scan.reviewed {
        if !seen.insert(&profile.profile.source_id) {
            continue;
        }
        let mut mail = super::thunderbird::profile_review(profile);
        unreadable.extend(mail.unreadable);
        if scan.reviewed.len() > 1 {
            let label = &profile.profile.label;
            let occurrence = labels.entry(label).or_default();
            *occurrence = occurrence.saturating_add(1);
            let label = if *occurrence == 1 {
                label.clone()
            } else {
                format!("{label} ({occurrence})")
            };
            for item in &mut mail.items {
                item.title = format!("{label} · {}", item.title);
            }
        }
        items.extend(prefixed(mail.items, &format!("{MAIL}{}:", mail.handle)));
    }
    review
}

struct MailChoice<'a> {
    profile: crate::thunderbird::ThunderbirdProfile,
    chosen: BTreeSet<&'a str>,
}

/// Resolve every selection before importing. Older reviews with no profile ID cannot
/// safely identify a book or account by name alone.
fn mail_choices<'a>(home: &Path, review: &'a Review) -> Result<Vec<MailChoice<'a>>> {
    let mut groups = BTreeMap::<_, BTreeSet<_>>::new();
    for key in review
        .chosen()
        .into_iter()
        .filter_map(|item| item.key.strip_prefix(MAIL))
    {
        let (id, item) = key
            .split_once(':')
            .ok_or_else(|| anyhow!("review the disk again to choose a Thunderbird profile"))?;
        groups.entry(id).or_default().insert(item);
    }
    if groups.is_empty() {
        return Ok(Vec::new());
    }
    let mut choices = Vec::new();
    for profile in crate::thunderbird::discover(home).map_err(|why| anyhow!(why))? {
        if let Some(chosen) = groups.remove(profile.source_id.as_str()) {
            choices.push(MailChoice { profile, chosen });
        }
    }
    if !groups.is_empty() {
        bail!("a Thunderbird profile changed or moved. Review the disk again");
    }
    Ok(choices)
}

/// Account name and drive normally suffice. Use the path only to distinguish
/// identically named profiles on identically named volumes.
pub(super) fn profiles(found: &[OldHome]) -> Vec<Value> {
    let mut counts = BTreeMap::<_, usize>::new();
    let mut choices = Vec::new();
    for home in found {
        // A lossy path could resolve to a different account when sent back by the app.
        let Some(path) = home.home.to_str() else {
            continue;
        };
        let system = home.os.label();
        let volume = home
            .home
            .parent()
            .and_then(Path::parent)
            .and_then(Path::file_name)
            .and_then(|name| name.to_str());
        let key = (&home.person, system, volume.filter(|name| *name != system));
        let count = counts.entry(key).or_default();
        *count = count.saturating_add(1);
        choices.push((home, path, key));
    }
    choices
        .into_iter()
        .map(|(home, path, key)| {
            let (person, system, volume) = key;
            let location = match volume {
                _ if counts.get(&key).is_some_and(|count| *count > 1) => path.to_owned(),
                Some(name) => format!("{system} · {name}"),
                None => system.to_owned(),
            };
            json!({"person": person, "location": location, "path": path, "label": home.label()})
        })
        .collect()
}

impl Source for Disk {
    fn here(&self, _: &Cx<'_>, row: &'static Row) -> Here {
        let found = old_system::found_here();
        if found.is_empty() {
            return Here {
                unavailable: Some(NONE_FOUND.to_owned()),
                ..Here::default()
            };
        }
        Here {
            here: Some(Value::Array(profiles(&found))),
            next: Some(if found.len() == 1 {
                format!("tilo migrate review {}", row.key)
            } else {
                format!("tilo migrate connect {} --url <home>", row.key)
            }),
            ..Here::default()
        }
    }

    fn connect(&self, cx: &Cx<'_>, row: &'static Row, how: Connecting<'_>) -> Result<Value> {
        if (cx.running)(row.key) {
            bail!("Wait for the current import to finish or stop it before changing drives.");
        }
        let named = how
            .url
            .ok_or_else(|| anyhow!("name the old system's folder, or one person's home in it"))?;
        if !Path::new(named).is_absolute() {
            bail!("Choose a home by its full path.");
        }
        let old = named_home(Path::new(named))?;
        cx.place.keep_field(row.key, FROM, &old.home)?;
        Ok(json!({
            "source": row.key,
            "said": format!(
                "{} is read next; next: tilo migrate review {}",
                old.label(),
                row.key
            ),
        }))
    }

    fn review(&self, cx: &Cx<'_>, row: &'static Row, given: Option<&str>) -> Result<Review> {
        if (cx.running)(row.key) {
            bail!("Wait for the current import to finish or stop it before reviewing the drive.");
        }
        let old = home(cx, row, given)?;
        cx.place.keep_field(row.key, FROM, &old.home)?;
        let mut review = review_of(&old, row.key);
        // What the person chose stays chosen while the review is of the same home; a home read
        // for the first time starts with its familiar folders chosen.
        if let Some(kept) = cx.place.review(row.key)?
            && kept.handle == review.handle
        {
            super::keep_chosen(&mut review, Some(&kept));
        }
        Ok(review)
    }

    fn summary(&self, _: &'static Row, review: &Review) -> String {
        let chosen = review.chosen();
        let files: usize = chosen
            .iter()
            .filter(|item| item.kind == "folder")
            .map(|item| item.count)
            .sum();
        let has = |prefix: &str| chosen.iter().any(|item| item.key.starts_with(prefix));
        let mut what = vec![super::services::counted(files, "files")];
        for (prefix, said) in [
            (BROWSERS, "browser data"),
            (MAIL, "Thunderbird"),
            (SETTINGS, "settings"),
            (ACCOUNTS, "accounts"),
            (FLATPAKS, "apps"),
        ] {
            if has(prefix) {
                what.push(said.to_owned());
            }
        }
        format!("Bring {} from {}", what.join(", "), review.handle)
    }

    /// Only a run that copies folders or settings needs somewhere to put them.
    fn files_under(&self, _: &'static Row, review: &Review) -> Option<&'static str> {
        (!folders(review).chosen().is_empty() || !under(review, SETTINGS).chosen().is_empty())
            .then_some("")
    }

    fn acts(&self, review: &Review) -> bool {
        review.chosen().iter().any(|item| {
            [BROWSERS, MAIL, ACCOUNTS, FLATPAKS]
                .iter()
                .any(|prefix| item.key.starts_with(prefix))
        })
    }

    fn land(
        &self,
        cx: &Cx<'_>,
        _: &'static Row,
        review: &Review,
        sink: Option<&files::Sink>,
        lander: &mut Lander<'_>,
    ) -> Result<()> {
        check_selection(cx, review)?;
        let old = OldHome::at(Path::new(&review.handle)).map_err(|why| {
            anyhow!("the old system is no longer here ({why}): open its drive again")
        })?;
        let mail = mail_choices(&old.home, review)?;
        let folders = folders(review);
        if !folders.chosen().is_empty() {
            let sink = sink.ok_or_else(|| anyhow!("files have nowhere to go"))?;
            files::land(
                &files::DiskFolders {
                    local: Local {
                        home: old.home.clone(),
                    },
                    roots: folders
                        .items
                        .iter()
                        .map(|item| old.home.join(&item.key))
                        .collect(),
                },
                &folders,
                sink,
                cx.place,
                lander,
            )?;
        }
        let browsers = under(review, BROWSERS);
        if !browsers.chosen().is_empty() {
            super::browsers::land(&old.home, &old.home.join(".config"), &browsers, lander)?;
        }
        for MailChoice { profile, chosen } in mail {
            let prefix = format!("{MAIL}{}:", profile.source_id);
            super::thunderbird::land_profile(&old.home, &profile, &chosen, &prefix, lander)?;
        }
        let settings = under(review, SETTINGS);
        if !settings.chosen().is_empty() {
            let sink = sink.ok_or_else(|| anyhow!("files have nowhere to go"))?;
            files::land(
                &Local {
                    home: old.home.clone(),
                },
                &settings,
                &sink.under(super::settings::UNDER),
                cx.place,
                lander,
            )?;
        }
        let accounts = under(review, ACCOUNTS);
        if !accounts.chosen().is_empty() {
            super::accounts::connect_chosen(&old.home, &accounts, lander)?;
        }
        let apps = under(review, FLATPAKS);
        if !apps.chosen().is_empty() {
            super::flatpaks::get_from_store(&apps.chosen(), lander)?;
        }
        Ok(())
    }

    fn landed(&self, _: &Cx<'_>, _: &'static Row, journal: &Journal) -> Result<usize> {
        Ok(journal
            .brought
            .values()
            .sum::<usize>()
            .saturating_add(journal.already_there))
    }
}
