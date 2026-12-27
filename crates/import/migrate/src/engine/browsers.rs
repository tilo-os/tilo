//! Browsers on this computer as a migration source: each profile's bookmarks, history and saved
//! passwords, read by the installer's readers ([`crate::browsers`],
//! [`browser_continuity`]) and landed through the apps' own actions: bookmarks into the person's
//! library in Browser (`import_bookmarks`), history into their history there
//! (`import_history`), each password into the workspace's vault, where Passwords lists it
//! (`workspace/vault#add`, whose secret is a parameter that is never kept or printed; Passwords'
//! own `save_login` asks the person to type it), and the sites each profile is signed
//! in to as the workspace's website sign-ins (`workspace/mail-accounts#add-website-session`,
//! whose cookies are a secret parameter too): the person's own Browser window takes them, so
//! they are signed in to those sites in Tilo, and Slack and Discord open signed in, each in a
//! window of its own.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;

use anyhow::{Result, anyhow};
use browser_continuity::imported_folders::NodeKind;
use browser_continuity::imports::{ImportBatch, ImportBundle};
use browser_continuity::sessions::{Cookie, Service};
use serde_json::{Value, json};
use zeroize::Zeroizing;

use super::registry::Row;
use super::state::{Item, Review};
use super::{Cx, Here, Landed, Lander, Source};
use crate::browsers::{self, BrowserProfile, Engine};

/// The browsers on this computer.
pub struct Browsers;

impl Source for Browsers {
    fn here(&self, _: &Cx<'_>, row: &'static Row) -> Here {
        Here {
            next: Some(format!("tilo migrate review {}", row.key)),
            ..Here::default()
        }
    }

    fn review(&self, cx: &Cx<'_>, row: &'static Row, _: Option<&str>) -> Result<Review> {
        let mut review = review(cx.home, &config_dir(cx.home));
        super::keep_chosen(&mut review, cx.place.review(row.key)?.as_ref());
        Ok(review)
    }

    fn summary(&self, _: &'static Row, review: &Review) -> String {
        summary(review)
    }

    fn land(
        &self,
        cx: &Cx<'_>,
        _: &'static Row,
        review: &Review,
        _: Option<&super::files::Sink>,
        lander: &mut Lander<'_>,
    ) -> Result<()> {
        land(cx.home, &config_dir(cx.home), review, lander)
    }
}

const IMPORT_BOOKMARKS: &str = "browser#import_bookmarks";
const IMPORT_HISTORY: &str = "browser#import_history";
const SAVE_LOGIN: &str = "workspace/vault#add";
/// The workspace's accounts' action that keeps a website sign-in.
const ADD_WEBSITE_SESSION: &str = "add-website-session";
/// The most rows one import carries, so its arguments stay well under what one call takes.
const ROWS_PER_CALL: usize = 4_000;
/// The parts of a profile a review lists.
const PARTS: [&str; 4] = ["bookmarks", "history", "passwords", "sign-ins"];

/// What one profile holds.
struct Read {
    bookmarks: Option<ImportBundle>,
    history: Option<ImportBundle>,
    logins: Result<Vec<crate::thunderbird::SavedLogin>, Sealed>,
    sign_ins: Result<Vec<Cookie>, crate::thunderbird::LoginsError>,
}

/// Why a profile's passwords were not read: sealed by a system other than this one, which opens
/// them only while it runs, or for a reason of their own.
enum Sealed {
    On(&'static str),
    Not(String),
}

impl std::fmt::Display for Sealed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::On(system) => write!(
                f,
                "{system} keeps them locked to its own sign-in; the migration on {system} \
                 brings them while it runs"
            ),
            Self::Not(why) => f.write_str(why),
        }
    }
}

/// Now, in Unix seconds: what a cookie's expiry is measured against.
pub(crate) fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| {
            i64::try_from(since.as_secs()).unwrap_or(i64::MAX)
        })
}

/// The config directory of this computer's home `home`.
fn config_dir(home: &Path) -> std::path::PathBuf {
    std::env::var_os("XDG_CONFIG_HOME")
        .map(std::path::PathBuf::from)
        .filter(|dir| dir.is_absolute())
        .unwrap_or_else(|| home.join(".config"))
}

/// The key a review lists `profile` under: `firefox/default-release`, `google-chrome/Default`.
fn key_of(profile: &BrowserProfile) -> String {
    let browser = profile.browser.to_ascii_lowercase().replace(' ', "-");
    match profile.label.split_once(" · ") {
        Some((_, name)) => format!("{browser}/{name}"),
        // A browser of one profile (Safari) is listed by its name alone.
        None => browser,
    }
}

/// A native browser and its Flatpak often have identically named profiles. Match
/// the case folding of `Review::choose`, and never number profiles by discovery order.
/// Keep unambiguous keys unchanged for existing journals and command-line choices.
fn profiles_by_key(home: &Path, config: &Path) -> BTreeMap<String, BrowserProfile> {
    let mut groups = BTreeMap::<String, Vec<BrowserProfile>>::new();
    for profile in browsers::profiles(home, config) {
        groups
            .entry(key_of(&profile).to_ascii_lowercase())
            .or_default()
            .push(profile);
    }
    let mut profiles = BTreeMap::new();
    for group in groups.into_values() {
        let shared = group.len() > 1;
        for mut profile in group {
            let mut key = key_of(&profile);
            if shared {
                let path = profile
                    .directory
                    .strip_prefix(home)
                    .unwrap_or(&profile.directory);
                let id = blake3::hash(path.as_os_str().as_encoded_bytes());
                key = format!("@{id}/{key}");
                profile.label = format!("{} ({})", profile.label, path.display());
            }
            profiles.insert(key, profile);
        }
    }
    profiles
}

// The review inventories all parts. On import, don't reopen a keyring or
// cookie database for someone who chose only bookmarks or history.
fn read(profile: &BrowserProfile, wants: impl Fn(&str) -> bool) -> Read {
    use browser_continuity::sources::{
        GrantedProfile, parse_chromium_bookmarks_bundle, parse_chromium_history_bundle,
        parse_firefox_places_selected_bundle, parse_safari_bookmarks_bundle,
        parse_safari_history_bundle,
    };
    let bookmarks = wants("bookmarks");
    let history = wants("history");
    let granted = std::fs::File::open(&profile.directory)
        .and_then(GrantedProfile::from_directory)
        .ok();
    let (bookmarks, history) = match (&granted, profile.engine) {
        (None, _) => (None, None),
        _ if !bookmarks && !history => (None, None),
        (Some(granted), Engine::Firefox) => {
            let places = parse_firefox_places_selected_bundle(granted, bookmarks, history).ok();
            match places {
                Some(bundle) if bookmarks && history => (
                    Some(bundle.bookmark_bundle()),
                    Some(bundle.history_bundle()),
                ),
                _ if bookmarks => (places, None),
                _ => (None, places),
            }
        }
        (Some(granted), Engine::Chromium) => (
            bookmarks
                .then(|| parse_chromium_bookmarks_bundle(granted))
                .and_then(Result::ok),
            history
                .then(|| parse_chromium_history_bundle(granted))
                .and_then(Result::ok),
        ),
        (Some(granted), Engine::Safari) => (
            bookmarks
                .then(|| parse_safari_bookmarks_bundle(granted))
                .and_then(Result::ok),
            history
                .then(|| parse_safari_history_bundle(granted))
                .and_then(Result::ok),
        ),
    };
    Read {
        bookmarks,
        history,
        logins: match profile.sealed_by {
            _ if !wants("passwords") => Ok(Vec::new()),
            Some(system) if !browsers::runs_here(system) => Err(Sealed::On(system)),
            _ => browsers::saved_logins(profile).map_err(|error| Sealed::Not(error.to_string())),
        },
        sign_ins: match profile.sealed_by {
            _ if !wants("sign-ins") => Ok(Vec::new()),
            Some(system) => Err(crate::thunderbird::LoginsError::Unreadable(format!(
                "{system} keeps the sites {} is signed in to locked to its own sign-in, so they \
                 come over only from {system} itself",
                profile.browser
            ))),
            None => browsers::sign_ins::sign_ins(profile, now()),
        },
    }
}

fn bookmark_count(bundle: &ImportBundle) -> usize {
    bundle
        .chunks
        .iter()
        .map(|chunk| chunk.bookmarks.len())
        .sum()
}

fn history_count(bundle: &ImportBundle) -> usize {
    bundle.chunks.iter().map(|chunk| chunk.history.len()).sum()
}

/// What a person reads of the sign-ins `cookies` bring beside their own window: the services
/// that open signed in, each in a window of its own.
fn sign_ins_note(profile: &BrowserProfile, cookies: &[Cookie]) -> Option<String> {
    let services: Vec<&str> = browsers::sign_ins::sessions(cookies)
        .iter()
        .filter(|(service, _)| *service != Service::Web)
        .map(|(service, _)| service.label())
        .collect();
    let windows = match services.as_slice() {
        [] => None,
        [one] => Some(format!(
            "{one} also becomes an account of the workspace, opening signed in in a window of \
             its own"
        )),
        many => Some(format!(
            "{} also become accounts of the workspace, each opening signed in in a window of \
             its own",
            many.join(" and ")
        )),
    };
    let lasting = session_only_said(profile, cookies);
    match (windows, lasting) {
        (Some(windows), Some(lasting)) => Some(format!("{windows}. {lasting}")),
        (windows, lasting) => windows.or(lasting),
    }
}

/// What becomes of the sign-ins `profile` keeps only until its browser closes: a Chromium-family
/// browser's come over and last until Browser closes, as they did there; Firefox and Safari
/// never write theirs down, so they stay behind.
fn session_only_said(profile: &BrowserProfile, cookies: &[Cookie]) -> Option<String> {
    if profile.engine != Engine::Chromium {
        return Some(format!(
            "Sites {} keeps you signed in to only until it closes stay there: sign in to them \
             again in Browser",
            profile.browser
        ));
    }
    let session_only: Vec<Cookie> = cookies
        .iter()
        .filter(|cookie| cookie.expires_unix_seconds.is_none())
        .cloned()
        .collect();
    match browsers::sign_ins::site_count(&session_only) {
        0 => None,
        1 => Some(format!(
            "1 site kept you signed in only until {} closed: it stays signed in until Browser \
             closes",
            profile.browser
        )),
        sites => Some(format!(
            "{sites} sites kept you signed in only until {} closed: they stay signed in until \
             Browser closes",
            profile.browser
        )),
    }
}

/// The kind of the items that name an account a profile was signed in to, which Migrations
/// offers to connect through the account's own sign-in once a run is done. Nothing of them is
/// brought in: the browser's cookies are no grant for the account's mail, calendars and files.
pub const ACCOUNT_TO_CONNECT: &str = "account-to-connect";

/// Only sign-ins actually imported can suggest providers. A mailbox hint
/// comes from saved passwords, so it requires that separate selection too.
fn accounts_to_connect(
    key: &str,
    profile: &BrowserProfile,
    cookies: &[Cookie],
    logins: &[crate::thunderbird::SavedLogin],
) -> Vec<Item> {
    let mut accounts = browsers::sign_ins::accounts(cookies);
    if browsers::sign_ins::discord_signed_in(profile) {
        accounts.push(browsers::sign_ins::Account::Discord);
    }
    accounts
        .into_iter()
        .map(|account| Item {
            key: format!("{key}/account/{}", account.key()),
            kind: ACCOUNT_TO_CONNECT.to_owned(),
            title: account.label().to_owned(),
            count: 0,
            counts: String::new(),
            within: Some(key.to_owned()),
            chosen: false,
            note: browsers::sign_ins::address_of(account, logins),
        })
        .collect()
}

/// The providers a completed import can offer to connect separately.
fn accounts_said(accounts: &[Item]) -> Option<String> {
    let mut names: Vec<&str> = accounts.iter().map(|item| item.title.as_str()).collect();
    names.sort_unstable();
    names.dedup();
    let (last, rest) = names.split_last()?;
    let listed = if rest.is_empty() {
        (*last).to_owned()
    } else {
        format!("{} and {last}", rest.join(", "))
    };
    Some(format!(
        "These browsers were also signed in to {listed}: connect them as the workspace's \
         accounts in Migrations, each through its own sign-in page"
    ))
}

/// `tilo migrate review browsers`: each profile in `home`, whose config directory is `config`, and
/// its bookmarks, history, passwords and the sites it is signed in to.
pub fn review(home: &Path, config: &Path) -> Review {
    use crate::thunderbird::LoginsError;
    let mut items = Vec::new();
    let mut unreadable = Vec::new();
    let mut live = Vec::new();
    for (key, profile) in profiles_by_key(home, config) {
        let held = read(&profile, |_| true);
        let mut parts = Vec::new();
        if let Some(bundle) = &held.bookmarks {
            parts.push(("bookmarks", bookmark_count(bundle), None));
        }
        if let Some(bundle) = &held.history {
            parts.push(("history", history_count(bundle), None));
        }
        match &held.logins {
            Ok(logins) => parts.push(("passwords", logins.len(), None)),
            Err(Sealed::Not(why)) if why.contains("saved no") || why.contains("no passwords") => {}
            Err(Sealed::Not(why)) => {
                unreadable.push(format!("{}: passwords: {why}", profile.label));
            }
            // Whether it saved any is the sealed database's to say: the line stands for a
            // profile that has one.
            Err(Sealed::On(system)) if profile.directory.join("Login Data").is_file() => {
                live.push(format!(
                    "{system} keeps {}'s saved passwords locked to its own sign-in: start the \
                     migration on {system} while it runs to bring them",
                    profile.browser
                ));
            }
            Err(Sealed::On(_)) => {}
        }
        match &held.sign_ins {
            Ok(cookies) => parts.push((
                "sign-ins",
                browsers::sign_ins::site_count(cookies),
                sign_ins_note(&profile, cookies),
            )),
            Err(LoginsError::NoneSaved) => {}
            Err(LoginsError::Locked) => unreadable.push(format!(
                "{}: sign-ins: the system keyring keeps their key locked; unlock it (sign in to \
                 the desktop the browser runs on), then review again",
                profile.label
            )),
            Err(LoginsError::Unreadable(why)) => {
                unreadable.push(format!("{}: sign-ins: {why}", profile.label));
            }
        }
        let total = parts.iter().map(|(_, count, _)| count).sum();
        items.push(Item {
            key: key.clone(),
            kind: "browser-profile".to_owned(),
            title: profile.label.clone(),
            count: total,
            counts: "things".to_owned(),
            within: None,
            chosen: false,
            note: None,
        });
        for (part, count, note) in parts {
            items.push(Item {
                key: format!("{key}/{part}"),
                kind: part.to_owned(),
                title: format!("{} {part}", profile.label),
                count,
                counts: if part == "sign-ins" { "sites" } else { part }.to_owned(),
                within: Some(key.clone()),
                chosen: false,
                note,
            });
        }
    }
    Review {
        source: "browsers".to_owned(),
        title: "Local browsers".to_owned(),
        handle: home.display().to_string(),
        items,
        unreadable,
        live,
    }
}

/// What bringing `review` over brings, in a few words.
#[must_use]
pub fn summary(review: &Review) -> String {
    use super::services::counted;

    let chosen = review.chosen();
    let mut parts = Vec::new();
    for kind in ["bookmarks", "history", "passwords", "sign-ins"] {
        let count: usize = chosen
            .iter()
            .filter(|item| item.kind == kind)
            .map(|item| item.count)
            .sum();
        if count > 0 {
            parts.push(match kind {
                "history" => format!("{} of history", counted(count, "pages")),
                "sign-ins" => format!("sign-ins to {}", counted(count, "sites")),
                _ => counted(count, kind),
            });
        }
    }
    match parts.as_slice() {
        [] => "Browser data".to_owned(),
        [only] => format!("Import {only}"),
        [first @ .., last] => format!("Import {} and {last}", first.join(", ")),
    }
}

/// `bundle` in pieces each one call carries: the whole bundle when it is small, so a
/// bookmark folder tree comes with it.
fn pieces(bundle: &ImportBundle) -> Result<Vec<ImportBundle>> {
    let rows: usize = bundle
        .chunks
        .iter()
        .map(|chunk| chunk.bookmarks.len().saturating_add(chunk.history.len()))
        .sum();
    if rows <= ROWS_PER_CALL {
        return Ok(vec![bundle.clone()]);
    }
    let mut bookmarks: Vec<_> = bundle
        .chunks
        .iter()
        .flat_map(|chunk| chunk.bookmarks.clone())
        .collect();
    let mut history: Vec<_> = bundle
        .chunks
        .iter()
        .flat_map(|chunk| chunk.history.clone())
        .collect();
    let mut pieces = Vec::new();
    let mut part = 0_u64;
    while !bookmarks.is_empty() || !history.is_empty() {
        let take_bookmarks = bookmarks.len().min(ROWS_PER_CALL);
        let take_history = history
            .len()
            .min(ROWS_PER_CALL.saturating_sub(take_bookmarks));
        // Each piece is a source of its own, so a piece imported again is not counted twice
        // and pieces never stand for one another.
        let mut source = blake3::Hasher::new();
        source.update(&bundle.source);
        source.update(&part.to_le_bytes());
        part = part.saturating_add(1);
        pieces.push(
            ImportBundle::from_batch(ImportBatch {
                source: *source.finalize().as_bytes(),
                bookmarks: bookmarks.drain(..take_bookmarks).collect(),
                history: history.drain(..take_history).collect(),
            })
            .map_err(|error| anyhow!("a browser import did not take shape: {error}"))?,
        );
    }
    Ok(pieces)
}

/// The folder each page `bundle` keeps a bookmark of was filed in, as a path in the person's
/// library (`Work/Reading`). The browser's own top folders (its bar, its other bookmarks) are
/// left out, so what stood in them stands at the top. A page filed twice keeps its first folder.
fn folders_of(bundle: &ImportBundle) -> BTreeMap<String, String> {
    let Some(tree) = &bundle.imported_tree else {
        return BTreeMap::new();
    };
    let by_id: HashMap<&str, _> = tree
        .nodes
        .iter()
        .map(|node| (node.id.as_str(), node))
        .collect();
    let mut folders = BTreeMap::new();
    for node in &tree.nodes {
        let NodeKind::Bookmark { url } = &node.kind else {
            continue;
        };
        let mut path = Vec::new();
        let mut parent = node.parent.as_deref().and_then(|id| by_id.get(id));
        // A kept tree is checked whole as it is read, so it ends at a top folder; the walk is
        // bounded by its size all the same.
        while let Some(folder) = parent.filter(|_| path.len() < tree.nodes.len()) {
            let Some(above) = folder.parent.as_deref() else {
                break;
            };
            path.push(folder.title.as_str());
            parent = by_id.get(above);
        }
        path.reverse();
        folders.entry(url.clone()).or_insert_with(|| path.join("/"));
    }
    folders
}

/// `piece`'s bookmarks (`part` `bookmarks`) or visits as Browser's own import reads them:
/// `{"bookmarks": [{"url", "title", "folder"}]}`, `{"visits": [{"url", "title", "last",
/// "count"}]}`. A bookmark stands in the folder `folders` names for its page.
fn for_browser(piece: &ImportBundle, part: &str, folders: &BTreeMap<String, String>) -> String {
    let chunks = piece.chunks.iter();
    let value = if part == "bookmarks" {
        let rows: Vec<Value> = chunks
            .flat_map(|chunk| &chunk.bookmarks)
            .map(
                |row| match folders.get(&row.url).filter(|f| !f.is_empty()) {
                    Some(folder) => json!({"url": row.url, "title": row.title, "folder": folder}),
                    None => json!({"url": row.url, "title": row.title}),
                },
            )
            .collect();
        json!({ "bookmarks": rows })
    } else {
        let rows: Vec<Value> = chunks
            .flat_map(|chunk| &chunk.history)
            .map(|row| {
                json!({
                    "url": row.url,
                    "title": row.title,
                    "last": row.last_visit,
                    "count": row.visit_count,
                })
            })
            .collect();
        json!({ "visits": rows })
    };
    value.to_string()
}

/// Each batch has one stable journal key, but its receipt counts the
/// individual rows delivered to Browser, including on a repeat import.
fn land_pages(
    key: &str,
    held: &Read,
    wants: impl Fn(&str) -> bool,
    lander: &mut Lander<'_>,
) -> Result<()> {
    for (part, bundle, action) in [
        ("bookmarks", &held.bookmarks, IMPORT_BOOKMARKS),
        ("history", &held.history, IMPORT_HISTORY),
    ] {
        if !wants(part) {
            continue;
        }
        let bundle = bundle.as_ref().ok_or_else(|| {
            anyhow!(
                "Couldn’t read the selected {part}. Close the browser and review the profile again."
            )
        })?;
        lander.open("browser");
        let folders = if part == "bookmarks" {
            folders_of(bundle)
        } else {
            BTreeMap::new()
        };
        for (index, piece) in pieces(bundle)?.iter().enumerate() {
            let (kind, count) = if part == "bookmarks" {
                ("bookmarks", bookmark_count(piece))
            } else {
                ("pages of history", history_count(piece))
            };
            let encoded = for_browser(piece, part, &folders);
            let named = format!(
                "{key}/{part}/{index}/{}",
                blake3::hash(encoded.as_bytes()).to_hex()
            );
            lander.once_of(&named, kind, count, |workspace, invocation| {
                workspace.act(invocation, action, json!({"bundle": encoded}))?;
                Ok(Landed::One)
            })?;
        }
    }
    Ok(())
}

/// Bring the chosen parts of each chosen profile over, each a step of the lander's invocation.
///
/// # Errors
/// A selected profile changed, the migration was stopped, or the workspace refused.
pub fn land(home: &Path, config: &Path, review: &Review, lander: &mut Lander<'_>) -> Result<()> {
    let profiles = profiles_by_key(home, config);
    let mut chosen = BTreeSet::new();
    let mut suggestions = Vec::new();
    for item in review.chosen() {
        let Some(parent) = &item.within else { continue };
        if !profiles.contains_key(parent) {
            anyhow::bail!(
                "The browser profiles changed. Review them again before importing {}.",
                item.title
            );
        }
        chosen.insert(item.key.as_str());
    }
    for (key, profile) in profiles {
        let wants = |part: &str| chosen.contains(format!("{key}/{part}").as_str());
        if !PARTS.iter().any(|part| wants(part)) {
            continue;
        }
        let held = read(&profile, wants);
        land_pages(&key, &held, wants, lander)?;
        if wants("passwords") {
            let logins = held.logins.as_deref().map_err(|why| {
                anyhow!(
                    "{}'s passwords can't be read ({why}). Close the browser, or for a primary \
                     password export them from the browser, then start again",
                    profile.label
                )
            })?;
            lander.open("passwords");
            for login in logins {
                let name = site_of(&login.origin);
                lander.once(
                    &format!("{key}/login/{}/{}", login.origin, login.username),
                    "passwords",
                    |workspace, invocation| {
                        workspace.act(
                            invocation,
                            SAVE_LOGIN,
                            json!({
                                "kind": "login",
                                "title": name,
                                "belongsTo": [login.origin],
                                "username": login.username,
                                "secret": login.password.as_str(),
                            }),
                        )?;
                        Ok(Landed::One)
                    },
                )?;
            }
        }
        if wants("sign-ins") {
            let cookies = held.sign_ins.map_err(|why| {
                anyhow!(
                    "{}'s sign-ins can't be read ({why}). Close the browser, or unlock the \
                     system keyring, then start again",
                    profile.label
                )
            })?;
            land_sign_ins(&profile, &key, &cookies, lander)?;
            let logins = held.logins.as_deref().unwrap_or_default();
            let accounts = accounts_to_connect(&key, &profile, &cookies, logins);
            if review.source == "disk" {
                suggestions.extend(super::disk::browser_items(accounts));
            } else {
                suggestions.extend(accounts);
            }
        }
    }
    // The same mailbox can appear in several profiles. Keep distinct
    // addresses, but offer each provider/address pair just once.
    let mut seen = BTreeSet::new();
    suggestions.retain(|item| {
        seen.insert((
            item.title.clone(),
            item.note.as_deref().unwrap_or_default().to_lowercase(),
        ))
    });
    if let Some(said) = accounts_said(&suggestions) {
        (lander.told)(super::Told::AccountSuggestions(suggestions))?;
        lander.say(&said);
    }
    Ok(())
}

/// Keep the sign-ins `cookies` of `profile` (listed under `key`) as the workspace's website
/// sign-ins: one for each service that opens in a window of its own, and every cookie in as
/// few as hold them for the person's own Browser window. Each is the workspace's account of it,
/// named after the profile, so bringing the profile over again keeps the newer cookies in place
/// of the older ones.
fn land_sign_ins(
    profile: &BrowserProfile,
    key: &str,
    cookies: &[Cookie],
    lander: &mut Lander<'_>,
) -> Result<()> {
    let profile_id = blake3::hash(key.as_bytes()).to_hex();
    let profile_id = profile_id.get(..16).unwrap_or_default();
    let mut part = 0_usize;
    let mut sites = BTreeSet::new();
    for (service, session) in browsers::sign_ins::sessions(cookies) {
        let (id, title, site) = if service == Service::Web {
            part = part.saturating_add(1);
            let title = if part == 1 {
                format!("Sign-ins from {}", profile.label)
            } else {
                format!("Sign-ins from {} ({part})", profile.label)
            };
            let site = session
                .first()
                .map(|cookie| format!("https://{}/", cookie.host))
                .unwrap_or_default();
            (format!("web-{profile_id}-{part}"), title, site)
        } else {
            (
                format!("{}-{profile_id}", service.as_str()),
                format!("{} (from {})", service.label(), profile.label),
                service.url().to_owned(),
            )
        };
        let encoded = Zeroizing::new(serde_json::to_string(&session)?);
        let named = format!(
            "{key}/sign-ins/{id}/{}",
            blake3::hash(encoded.as_bytes()).to_hex()
        );
        let count = browsers::sign_ins::count_new_sites(&session, &mut sites);
        lander.once_of(&named, "sign-ins", count, |workspace, _| {
            workspace.person(
                super::thunderbird::MAIL_ACCOUNTS,
                ADD_WEBSITE_SESSION,
                json!({
                    "id": id,
                    "title": title,
                    "service": service.as_str(),
                    "site": site,
                    "cookies": encoded.as_str(),
                }),
            )?;
            Ok(Landed::One)
        })?;
    }
    Ok(())
}

/// What a login is called in the vault: the site it signs in to.
fn site_of(origin: &str) -> String {
    url::Url::parse(origin)
        .ok()
        .and_then(|url| url.domain().map(str::to_owned))
        .unwrap_or_else(|| origin.to_owned())
}

#[cfg(test)]
mod tests {
    use super::super::state::Place;
    use super::super::tests::test_env::{Recorded, Told, land_as};
    use super::super::writer::Invocation;
    use super::*;

    /// Switching from sign-ins to bookmarks only keeps folders and leaves sessions behind.
    #[test]
    fn bookmarks_keep_the_folders_they_were_filed_in() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("home");
        let config = home.join(".config");
        crate::browsers::sign_ins::tests::chromium_home(&home, now());
        let profile = config.join("chromium/Default");
        std::fs::write(
            profile.join("Bookmarks"),
            r#"{"roots":{"bookmark_bar":{"id":"1","type":"folder","name":"Bookmarks bar","children":[
                {"id":"2","type":"url","url":"https://example.org/top","name":"Top"},
                {"id":"3","type":"folder","name":"Work","children":[
                    {"id":"4","type":"folder","name":"Reading","children":[
                        {"id":"5","type":"url","url":"https://example.org/deep","name":"Deep"}]}]}]}}}"#,
        )
        .unwrap();
        let place = Place::at(&dir.path().join("state"));
        let mut review = review(&home, &config);
        let sessions = review
            .items
            .iter()
            .find(|item| item.kind == "sign-ins")
            .unwrap()
            .key
            .clone();
        review.choose(&[sessions], true, true).unwrap();
        assert!(review.chosen().iter().any(|item| item.kind == "sign-ins"));
        let key = review
            .items
            .iter()
            .find(|item| item.kind == "bookmarks")
            .expect("the profile's bookmarks are listed")
            .key
            .clone();
        review.choose(&[key], true, true).unwrap();
        place.keep_review(&review).unwrap();
        let invocation = Invocation {
            id: "run-1".into(),
            title: summary(&review),
        };
        let mut workspace = Recorded::default();
        let receipt = land_as(
            &place,
            "browsers",
            &invocation,
            &mut workspace,
            &mut Told::default(),
            |lander| land(&home, &config, &review, lander),
        )
        .unwrap();
        assert_eq!(receipt.brought.get("bookmarks"), Some(&2));
        assert!(workspace.websites.is_empty());
        let imported = workspace.of(IMPORT_BOOKMARKS);
        assert_eq!(imported.len(), 1, "{:?}", workspace.actions);
        let bundle: Value = serde_json::from_str(imported[0]["bundle"].as_str().unwrap()).unwrap();
        let folder_of = |url: &str| {
            bundle["bookmarks"]
                .as_array()
                .unwrap()
                .iter()
                .find(|row| row["url"] == url)
                .map_or_else(
                    || panic!("{url} is imported: {bundle}"),
                    |row| row["folder"].clone(),
                )
        };
        assert_eq!(folder_of("https://example.org/top"), Value::Null);
        assert_eq!(folder_of("https://example.org/deep"), "Work/Reading");
    }

    #[test]
    fn firefox_history_survives_a_broken_unselected_bookmark_table() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("home");
        let config = home.join(".config");
        crate::browsers::sign_ins::tests::firefox_home(&home, now());
        let db = rusqlite::Connection::open(
            home.join(".mozilla/firefox/p.default-release/places.sqlite"),
        )
        .unwrap();
        db.execute_batch(
            "CREATE TABLE moz_places(id INTEGER PRIMARY KEY, url TEXT, title TEXT,
                last_visit_date INTEGER, visit_count INTEGER);
             INSERT INTO moz_places VALUES(1, 'https://example.org/', 'Visited', 19000000, 4);
             CREATE TABLE moz_bookmarks(id INTEGER, parent INTEGER, position INTEGER,
                title TEXT, type INTEGER, fk INTEGER);",
        )
        .unwrap();
        let mut scan = review(&home, &config);
        let history = scan
            .items
            .iter()
            .find(|item| item.kind == "history")
            .unwrap()
            .key
            .clone();
        scan.choose(&[history], true, true).unwrap();
        assert_eq!(summary(&scan), "Import 1 page of history");
        db.execute_batch("DROP TABLE moz_bookmarks").unwrap();

        let place = Place::at(&dir.path().join("state"));
        place.keep_review(&scan).unwrap();
        let invocation = Invocation {
            id: "run".into(),
            title: summary(&scan),
        };
        let mut workspace = Recorded::default();
        let import = |workspace: &mut Recorded| {
            land_as(
                &place,
                "browsers",
                &invocation,
                workspace,
                &mut Told::default(),
                |lander| land(&home, &config, &scan, lander),
            )
        };
        let receipt = import(&mut workspace).unwrap();
        assert_eq!(receipt.brought.get("pages of history"), Some(&1));
        assert_eq!(workspace.of(IMPORT_HISTORY).len(), 1);
        assert!(workspace.of(IMPORT_BOOKMARKS).is_empty());
        db.execute_batch("DROP TABLE moz_places").unwrap();
        assert!(import(&mut workspace).is_err());
    }

    #[test]
    fn same_named_firefox_profiles_only_bring_the_selected_sign_ins() {
        use crate::browsers::sign_ins::tests::{firefox_home, firefox_signed_in};

        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("home");
        let config = home.join(".config");
        let flatpak = home.join(".var/app/org.mozilla.firefox");
        firefox_home(&home, now());
        firefox_home(&flatpak, now());
        firefox_signed_in(&flatpak, now(), &[("session", ".example.org")]);

        let mut scan = review(&home, &config);
        let sites: Vec<_> = scan
            .items
            .iter()
            .filter(|item| item.kind == "sign-ins")
            .collect();
        assert_eq!(sites.len(), 2);
        assert_ne!(sites[0].title, sites[1].title);
        let picked = sites
            .iter()
            .find(|item| item.title.contains("org.mozilla.firefox"))
            .unwrap();
        let key = picked.key.clone();
        scan.choose(&[key], true, true).unwrap();
        assert_eq!(
            scan.chosen()
                .iter()
                .filter(|item| item.kind == "sign-ins")
                .count(),
            1
        );

        let run = |state: &str, workspace: &mut Recorded| {
            let place = Place::at(&dir.path().join(state));
            place.keep_review(&scan).unwrap();
            let invocation = Invocation {
                id: state.into(),
                title: summary(&scan),
            };
            land_as(
                &place,
                "browsers",
                &invocation,
                workspace,
                &mut Told::default(),
                |lander| land(&home, &config, &scan, lander),
            )
        };
        let mut workspace = Recorded::default();
        run("selected", &mut workspace).unwrap();
        assert_eq!(
            workspace.websites.len(),
            2,
            "only one Slack and one web session"
        );
        assert!(
            workspace
                .websites
                .iter()
                .any(|session| { session["cookies"].as_str().unwrap().contains("example.org") })
        );

        // The other Firefox must never be substituted when the selected one disappears.
        std::fs::rename(&flatpak, dir.path().join("unmounted")).unwrap();
        let mut empty = Recorded::default();
        assert!(
            run("missing", &mut empty)
                .unwrap_err()
                .to_string()
                .contains("Review")
        );
        assert!(empty.websites.is_empty());
    }

    /// A Firefox profile signed in to Slack and GitHub, reviewed and its sign-ins chosen, lands
    /// as the person's own requests to keep them: Slack's cookies as Slack's account, and every
    /// cookie as the sign-ins the person's own Browser window takes. Landing it again keeps
    /// nothing twice.
    #[test]
    fn a_profiles_sign_ins_become_the_workspaces_website_sign_ins() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("home");
        crate::browsers::sign_ins::tests::firefox_home(&home, now());
        let place = Place::at(&dir.path().join("state"));
        let mut review = review(&home, &home.join(".config"));
        let item = review
            .items
            .iter()
            .find(|item| item.kind == "sign-ins")
            .expect("the profile's sign-ins are listed");
        assert_eq!(item.key, "firefox/default-release/sign-ins");
        assert_eq!((item.count, item.counts.as_str()), (2, "sites"));
        assert!(
            item.note
                .as_deref()
                .is_some_and(|note| note.starts_with("Slack also becomes an account")),
            "{item:?}"
        );
        review
            .choose(&["firefox/default-release/sign-ins".to_owned()], true, true)
            .unwrap();
        place.keep_review(&review).unwrap();
        assert_eq!(summary(&review), "Import sign-ins to 2 sites");

        let invocation = Invocation {
            id: "run-1".into(),
            title: summary(&review),
        };
        let mut workspace = Recorded::default();
        let mut told = Told::default();
        land_as(
            &place,
            "browsers",
            &invocation,
            &mut workspace,
            &mut told,
            |lander| land(&home, &home.join(".config"), &review, lander),
        )
        .unwrap();
        let kept: Vec<(&str, &str, &str)> = workspace
            .websites
            .iter()
            .map(|asked| {
                (
                    asked["service"].as_str().unwrap(),
                    asked["title"].as_str().unwrap(),
                    asked["site"].as_str().unwrap(),
                )
            })
            .collect();
        assert_eq!(
            kept,
            [
                (
                    "slack",
                    "Slack (from Firefox · default-release)",
                    "https://app.slack.com/"
                ),
                (
                    "web",
                    "Sign-ins from Firefox · default-release",
                    "https://github.com/"
                ),
            ]
        );
        let cookies = |at: usize| -> Vec<Cookie> {
            serde_json::from_str(workspace.websites[at]["cookies"].as_str().unwrap()).unwrap()
        };
        assert_eq!(cookies(0).len(), 1);
        assert_eq!(cookies(0)[0].value, "slack-session");
        let web: Vec<String> = cookies(1).iter().map(|c| c.value.clone()).collect();
        assert_eq!(web, ["gh-session", "slack-session"]);
        assert!(
            workspace.actions.is_empty(),
            "no app is asked: sign-ins are the person's own requests"
        );

        let mut again = Recorded::default();
        land_as(
            &place,
            "browsers",
            &invocation,
            &mut again,
            &mut told,
            |lander| land(&home, &home.join(".config"), &review, lander),
        )
        .unwrap();
        assert!(again.websites.is_empty(), "nothing is kept twice");
    }

    /// What becomes of the sign-ins a browser keeps only until it closes is said where they are
    /// chosen: a Chromium profile's come over for Browser's session, and Firefox's stay.
    #[test]
    fn a_review_says_what_becomes_of_sign_ins_kept_only_until_the_browser_closes() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("home");
        crate::browsers::sign_ins::tests::firefox_home(&home, now());
        crate::browsers::sign_ins::tests::chromium_home(&home, now());
        let review = review(&home, &home.join(".config"));
        let note = |key: &str| -> String {
            review
                .items
                .iter()
                .find(|item| item.key == key)
                .and_then(|item| item.note.clone())
                .unwrap_or_default()
        };
        assert_eq!(
            note("chromium/Default/sign-ins"),
            "Discord also becomes an account of the workspace, opening signed in in a window of \
             its own. 1 site kept you signed in only until Chromium closed: it stays signed in \
             until Browser closes"
        );
        assert!(
            note("firefox/default-release/sign-ins").ends_with(
                "Sites Firefox keeps you signed in to only until it closes stay there: sign in \
                 to them again in Browser"
            ),
            "{}",
            note("firefox/default-release/sign-ins")
        );
    }
}
