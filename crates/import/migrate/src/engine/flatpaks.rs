//! The Flatpak apps installed on this computer, as a migration source: each is installed again
//! through the Store's own action (`get_flatpaks`), from the repositories its catalogue reads, on
//! the device the person uses, with signature checks as any install has; those the Store has no
//! app of are said by name. What the apps keep (`~/.var/app`) comes with the home's settings
//! ([`super::settings`]). An old Linux on a disk lists the apps it had the same way
//! ([`on_disk`]).

use std::path::Path;

use anyhow::Result;
use serde_json::{Value, json};

use super::registry::Row;
use super::state::{Item, Review};
use super::{Cx, Here, Lander, Source};

/// The remote the Store installs from.
const FLATHUB: &str = "flathub";

/// One installed app.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Installed {
    id: String,
    name: String,
    origin: String,
}

/// The Flatpak apps on this computer.
pub struct Flatpaks;

impl Source for Flatpaks {
    fn here(&self, _: &Cx<'_>, row: &'static Row) -> Here {
        match installed() {
            Ok(apps) if apps.is_empty() => Here {
                unavailable: Some("this computer has no Flatpak apps".to_owned()),
                ..Here::default()
            },
            Ok(apps) => Here {
                here: Some(json!(format!("{} app(s)", apps.len()))),
                next: Some(format!("tilo migrate review {}", row.key)),
                ..Here::default()
            },
            Err(why) => Here {
                unavailable: Some(why),
                ..Here::default()
            },
        }
    }

    fn review(&self, cx: &Cx<'_>, row: &'static Row, _: Option<&str>) -> Result<Review> {
        let (apps, unreadable) = match installed() {
            Ok(apps) => (apps, Vec::new()),
            Err(why) => (Vec::new(), vec![why]),
        };
        let items = apps
            .into_iter()
            .map(|app| Item {
                note: (app.origin != FLATHUB).then(|| {
                    format!(
                        "Installed from {}, not Flathub: add that repository in the Store first",
                        app.origin
                    )
                }),
                key: app.id,
                kind: "app".to_owned(),
                title: app.name,
                count: 1,
                counts: "apps".to_owned(),
                within: None,
                chosen: false,
            })
            .collect();
        let mut review = Review {
            source: row.key.to_owned(),
            title: "Flatpak apps on this computer".to_owned(),
            handle: String::new(),
            items,
            unreadable,
            live: Vec::new(),
        };
        super::keep_chosen(&mut review, cx.place.review(row.key)?.as_ref());
        Ok(review)
    }

    fn summary(&self, _: &'static Row, review: &Review) -> String {
        let chosen: Vec<&str> = review
            .chosen()
            .iter()
            .map(|item| item.title.as_str())
            .collect();
        format!(
            "Install {}: {}",
            super::counted(chosen.len(), "apps"),
            chosen.join(", ")
        )
    }

    fn land(
        &self,
        _: &Cx<'_>,
        _: &'static Row,
        review: &Review,
        _: Option<&super::files::Sink>,
        lander: &mut Lander<'_>,
    ) -> Result<()> {
        get_from_store(&review.chosen(), lander)
    }
}

/// Get the apps `chosen` names (each item's key its Flatpak id, its title its name) from the
/// Store, in one ask: each it offers is got as its Get does; the rest are said by name, for the
/// person to find another way, and are not counted as brought.
///
/// # Errors
/// The migration was stopped, or the Store refused.
pub(super) fn get_from_store(chosen: &[&Item], lander: &mut Lander<'_>) -> Result<()> {
    let wanted: Vec<&&Item> = chosen
        .iter()
        .filter(|item| !lander.has(&item.key))
        .collect();
    let already = chosen.len().saturating_sub(wanted.len());
    if wanted.is_empty() {
        return lander.count("apps", 0, already);
    }
    lander.open("store");
    let ids: Vec<&str> = wanted.iter().map(|item| item.key.as_str()).collect();
    let (workspace, run) = lander.workspace()?;
    let answer = workspace.act(run, GET_FLATPAKS, json!({ "ids": ids }))?;
    let missing: Vec<&str> = answer
        .result()
        .and_then(Value::as_array)
        .map(|ids| ids.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    let (lacking, got): (Vec<&&Item>, Vec<&&Item>) = wanted
        .into_iter()
        .partition(|item| missing.contains(&item.key.as_str()));
    lander.note(got.iter().map(|item| item.key.clone()))?;
    lander.count("apps", got.len(), already)?;
    if !lacking.is_empty() {
        let names: Vec<&str> = lacking.iter().map(|item| item.title.as_str()).collect();
        lander.say(&format!(
            "The Store has no app of {}: find {} another way",
            names.join(", "),
            if names.len() == 1 { "it" } else { "them" }
        ));
    }
    Ok(())
}

/// The Store's action that gets Flatpak apps by their ids.
const GET_FLATPAKS: &str = "store#get_flatpaks";

/// The Flatpak apps the old Linux whose home is `home` had: the person's own, in the home, and
/// the system's, when the home is in the system's own `home` folder. Each as a review's item.
#[must_use]
pub(super) fn on_disk(home: &Path) -> Vec<Item> {
    let mut places = vec![home.join(".local/share/flatpak/app")];
    if let Some(system) = home
        .parent()
        .filter(|parent| parent.file_name().is_some_and(|name| name == "home"))
        .and_then(Path::parent)
    {
        places.push(system.join("var/lib/flatpak/app"));
    }
    let mut apps: Vec<Installed> = Vec::new();
    for place in places {
        let Ok(entries) = std::fs::read_dir(&place) else {
            continue;
        };
        for entry in entries.filter_map(std::result::Result::ok) {
            let id = entry.file_name().to_string_lossy().into_owned();
            if !plain(&id) || apps.iter().any(|app| app.id == id) {
                continue;
            }
            let desktop = entry.path().join(format!(
                "current/active/export/share/applications/{id}.desktop"
            ));
            let name = std::fs::read_to_string(desktop)
                .ok()
                .and_then(|text| {
                    text.lines()
                        .find_map(|line| line.strip_prefix("Name="))
                        .map(|name| name.trim().to_owned())
                })
                .filter(|name| !name.is_empty() && name.len() <= 255)
                .unwrap_or_else(|| id.clone());
            apps.push(Installed {
                id,
                name,
                origin: String::new(),
            });
        }
    }
    apps.sort_by_key(|app| app.name.to_lowercase());
    apps.into_iter()
        .map(|app| Item {
            key: app.id,
            kind: "app".to_owned(),
            title: app.name,
            count: 1,
            counts: "apps".to_owned(),
            within: None,
            chosen: false,
            note: None,
        })
        .collect()
}

/// Whether `value` is a plain Flatpak name: letters, digits, `.`, `_` and `-`, never an option.
fn plain(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 255
        && !value.starts_with(['-', '.'])
        && value
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
}

/// The apps `flatpak` lists, in every installation of this computer.
#[cfg(target_os = "linux")]
fn installed() -> Result<Vec<Installed>, String> {
    let mut command = std::process::Command::new("flatpak");
    command.args(["list", "--app", "--columns=application,name,origin"]);
    let Ok(output) = bounded_command::run_prepared(
        command,
        None,
        1024 * 1024,
        std::time::Duration::from_secs(20),
    ) else {
        // No Flatpak here is no app.
        return parse("");
    };
    if !output.status.success() {
        return Err("Flatpak didn't list its apps".to_owned());
    }
    parse(&String::from_utf8_lossy(&output.stdout))
}

/// Flatpak is Linux's.
#[cfg(not(target_os = "linux"))]
fn installed() -> Result<Vec<Installed>, String> {
    parse("")
}

/// `flatpak list`'s rows: id, name and origin, tab-separated, each app once.
fn parse(listed: &str) -> Result<Vec<Installed>, String> {
    let mut apps: Vec<Installed> = Vec::new();
    for line in listed.lines().filter(|line| !line.trim().is_empty()) {
        let mut columns = line.split('\t').map(str::trim);
        let (Some(id), Some(name), Some(origin)) = (columns.next(), columns.next(), columns.next())
        else {
            return Err("Flatpak listed an app Tilo can't read".to_owned());
        };
        if !plain(id) || !plain(origin) {
            return Err(format!("Flatpak listed an app Tilo can't read: {id}"));
        }
        if !apps.iter().any(|app| app.id == id) {
            apps.push(Installed {
                id: id.to_owned(),
                name: if name.is_empty() { id } else { name }.to_owned(),
                origin: origin.to_owned(),
            });
        }
    }
    Ok(apps)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_app_is_listed_once_with_where_it_came_from() {
        let apps = parse(
            "org.videolan.VLC\tVLC\tflathub\norg.videolan.VLC\tVLC\tflathub\ncom.example.Tool\t\tcompany\n",
        )
        .unwrap();
        assert_eq!(apps.len(), 2);
        assert_eq!(apps[1].name, "com.example.Tool");
        assert_eq!(apps[1].origin, "company");
        assert!(parse("org.example.App\tApp\t--user\n").is_err());
        assert!(parse("").unwrap().is_empty());
    }
}
