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
//! `profile`, either a home or the top of a system), else the first one found on the disks this
//! computer has open.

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

/// The home a step of this source reads: `given`, else the one the person chose before, else the
/// first one found.
fn home(cx: &Cx<'_>, row: &'static Row, given: Option<&str>) -> Result<OldHome> {
    if let Some(given) = given.filter(|given| Path::new(given).is_absolute()) {
        return named_home(Path::new(given));
    }
    if let Some(kept) = cx.place.field::<PathBuf>(row.key, FROM)?
        && kept.is_dir()
    {
        return named_home(&kept);
    }
    old_system::found_here()
        .into_iter()
        .next()
        .ok_or_else(|| anyhow!(NONE_FOUND))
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

/// The folders of `review`: those it lists by their paths.
fn folders(review: &Review) -> Review {
    Review {
        items: review
            .items
            .iter()
            .filter(|item| item.kind == "folder" && item.key.starts_with('/'))
            .cloned()
            .collect(),
        unreadable: Vec::new(),
        ..review.clone()
    }
}

/// What the home `old` kept, as one review.
#[must_use]
pub fn review_of(old: &OldHome, source: &str) -> Review {
    let mut items: Vec<Item> = Vec::new();
    let mut unreadable = Vec::new();
    for (path, familiar) in old.folders() {
        let title = path
            .file_name()
            .map_or_else(String::new, |name| name.to_string_lossy().into_owned());
        items.push(files::item(
            &old.home,
            &path.to_string_lossy(),
            &title,
            familiar,
        ));
    }
    if old.os == old_system::Os::Windows {
        // A folder Windows keeps is listed once, as what Windows keeps it as.
        for item in super::windows::on_disk(&old.home) {
            match items.iter_mut().find(|known| known.key == item.key) {
                Some(known) => {
                    known.title = item.title;
                    known.note = item.note;
                }
                None => items.push(item),
            }
        }
    }
    let browsers = super::browsers::review(&old.home, &old.home.join(".config"));
    unreadable.extend(browsers.unreadable);
    let live = browsers.live;
    items.extend(prefixed(browsers.items, BROWSERS));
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
    Review {
        source: source.to_owned(),
        title: format!("What {} kept", old.label()),
        handle: old.home.display().to_string(),
        items,
        unreadable,
        live,
    }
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
            here: Some(json!(found.iter().map(OldHome::label).collect::<Vec<_>>())),
            next: Some(format!("tilo migrate review {}", row.key)),
            ..Here::default()
        }
    }

    fn connect(&self, cx: &Cx<'_>, row: &'static Row, how: Connecting<'_>) -> Result<Value> {
        let named = how
            .url
            .ok_or_else(|| anyhow!("name the old system's folder, or one person's home in it"))?;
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
        let old = OldHome::at(Path::new(&review.handle)).map_err(|why| {
            anyhow!("the old system is no longer here ({why}): open its drive again")
        })?;
        let mail = mail_choices(&old.home, review)?;
        let folders = folders(review);
        if !folders.chosen().is_empty() {
            let sink = sink.ok_or_else(|| anyhow!("files have nowhere to go"))?;
            files::land(
                &Local {
                    home: old.home.clone(),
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
