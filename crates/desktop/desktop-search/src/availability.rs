//! What the manifest registry knows about each Tilo application: where it
//! runs, its category, and the other names and words people know it by,
//! from the fleet's compiled manifest metadata (`fleet-catalogue`).
//!
//! A desktop offers only the apps it can run. An app that cannot run here is
//! not listed with a reason: offering Terminal in a browser tab, where
//! choosing it can only fail, is noise at best and a broken promise at worst.

use fleet_catalogue::FleetApp;

/// Every application in the manifest registry.
#[must_use]
pub fn catalog() -> &'static [FleetApp] {
    fleet_catalogue::apps()
}

/// The registry's entry for the app `package_id`, if it lists it.
fn entry_for(package_id: &str) -> Option<&'static FleetApp> {
    // A local build publishes the same apps under `dev.tilo.`.
    fleet_catalogue::metadata(package_id)
}

/// The app's name, as the registry knows it.
#[must_use]
pub fn name_for(package_id: &str) -> Option<&'static str> {
    entry_for(package_id).map(|app| app.name)
}

/// The keywords the registry knows for the app `package_id` — empty for an
/// app it does not list.
#[must_use]
pub fn keywords_for(package_id: &str) -> &'static [&'static str] {
    entry_for(package_id).map_or(&[], |app| app.keywords)
}

/// What the app is for, in the registry's one line ("Email over IMAP and SMTP") — empty for
/// an app it does not list.
#[must_use]
pub fn tagline_for(package_id: &str) -> &'static str {
    entry_for(package_id).map_or("", |app| app.tagline)
}

/// The app's name in the other languages the registry knows ("Dateien",
/// "Rechner") — empty for an app it does not list.
#[must_use]
pub fn names_for(package_id: &str) -> &'static [&'static str] {
    entry_for(package_id).map_or(&[], |app| app.names)
}

/// The category the app's manifest declares ("Office"), if the registry
/// lists it with one.
#[must_use]
pub fn category_for(package_id: &str) -> Option<&'static str> {
    entry_for(package_id)
        .map(|app| app.category)
        .filter(|category| !category.is_empty())
}

/// Whether the app `package_id` runs on any of `host`, the platforms a
/// desktop provides. An app the registry does not list is one the desktop
/// found to run itself (a node's app, an installed package), so it runs.
#[must_use]
pub fn runs_on(package_id: &str, host: &[&str]) -> bool {
    entry_for(package_id).is_none_or(|app| declares_any(app.platforms, host))
}

/// Whether an app declaring `platforms` runs on a desktop providing `host`.
fn declares_any(platforms: &[&str], host: &[&str]) -> bool {
    platforms.iter().any(|p| host.contains(p))
}

/// Why the app `package_id` does not open on a desktop that runs none of
/// its platforms (`here`: "the browser"), in words for the window that
/// stands in its place: where it runs instead. A window can name such an
/// app when it comes from someone else's desktop, or one of the person's
/// own on another device.
#[must_use]
pub fn runs_elsewhere(package_id: &str, here: &str) -> String {
    let Some(app) = entry_for(package_id) else {
        return format!("This app isn't part of Tilo in {here}");
    };
    where_it_runs(app.name, app.platforms, here)
}

/// Where the app `name`, declaring `platforms`, runs instead of `here`.
fn where_it_runs(name: &str, platforms: &[&str], here: &str) -> String {
    if platforms
        .iter()
        .any(|platform| matches!(*platform, "linux" | "macos"))
    {
        format!("{name} runs in Tilo on a computer, not in {here}")
    } else if platforms.contains(&"tilo-os") {
        format!("{name} runs on Tilo OS, not in {here}")
    } else {
        format!("{name} doesn't run in {here}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(id: &str) -> &'static FleetApp {
        entry_for(id).unwrap_or_else(|| panic!("the registry lists {id}"))
    }

    tilo_test_env::scenario! {
        fn where_an_app_runs_and_what_it_is_come_from_its_manifest;

        phase each_platform_runs_only_the_apps_that_declare_it;
        {
            let terminal = app("so.tilo.terminal");
            assert!(terminal.platforms.contains(&"web"));
            assert!(runs_on(terminal.id, &["web"]));
            assert!(runs_on(terminal.id, &["macos"]));
            assert!(runs_on(terminal.id, &["tilo-os", "linux"]));
            assert!(runs_on("dev.tilo.terminal", &["linux"]), "a local build");
            assert!(runs_on("dev.tilo.terminal", &["web"]));
            assert!(
                runs_on("node-app:7", &["web"]),
                "not the registry's to judge"
            );

            let web: Vec<_> = catalog()
                .iter()
                .filter(|app| runs_on(app.id, &["web"]))
                .collect();
            assert!(!web.is_empty());
            assert!(web.iter().all(|app| app.platforms.contains(&"web")));
        }

        phase an_app_a_desktop_cannot_run_is_not_offered_there_and_says_where_it_runs;
        {
            // An app whose manifest names fewer platforms than Tilo runs on: a browser tab,
            // which provides none of them, does not offer it, and a window standing in its
            // place there says where it runs instead. Every app the registry lists runs in a
            // browser tab today, so the apps here are described by the platforms they declare.
            let computer: &[&str] = &["linux", "macos"];
            assert!(!declares_any(computer, &["web"]));
            assert!(computer.iter().all(|platform| declares_any(computer, &[platform])));
            assert_eq!(
                where_it_runs("Bridge", computer, "the browser"),
                "Bridge runs in Tilo on a computer, not in the browser"
            );
            let os: &[&str] = &["tilo-os"];
            assert!(!declares_any(os, &["web", "macos"]));
            assert!(declares_any(os, &["tilo-os", "linux"]));
            assert_eq!(
                where_it_runs("Kiosk", os, "the browser"),
                "Kiosk runs on Tilo OS, not in the browser"
            );
            assert_eq!(
                where_it_runs("Kiosk", &[], "the browser"),
                "Kiosk doesn't run in the browser"
            );
            // The registry's own apps are judged by the same rule.
            for app in catalog() {
                assert_eq!(runs_on(app.id, &["web"]), declares_any(app.platforms, &["web"]));
            }
            assert_eq!(
                runs_elsewhere("node-app:7", "the browser"),
                "This app isn't part of Tilo in the browser"
            );
        }

        phase categories_come_from_the_manifest;
        {
            assert_eq!(category_for("so.tilo.calendar"), Some("Office"));
            assert_eq!(category_for("dev.tilo.calendar"), Some("Office"));
            assert_eq!(category_for("node-app:7"), None);
        }
    }
}
