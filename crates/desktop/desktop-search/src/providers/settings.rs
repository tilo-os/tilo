//! Settings' pages and the settings on them, as a palette source.
//!
//! The rows come from Settings' own index, read once in `settings_store::search` so the palette
//! and the device's search find the same pages and settings: here they are shown as the palette's
//! [`Hit`]s, each drawing its page's picture. A row runs the `open-pane` of the page's own row of
//! Settings, or Settings' `show-setting`, told which setting it is, as the action Settings
//! publishes at the address it publishes it on, with the app launched first when it is closed.

use std::borrow::Cow;
use ui::search::system::ResourceKind;

use crate::model::{Hit, InvokeTarget, Source, Target};

use settings_store::search;
pub use settings_store::search::{
    OPEN_PANE_ACTION, SETTINGS_APP, SETTINGS_RESOURCE, SHOW_SETTING_ACTION,
};

/// The kind Settings' rows are grouped under, in the desktop's language.
#[must_use]
pub fn settings_kind() -> ResourceKind {
    ResourceKind::Custom(crate::i18n::t("search-kind-settings"))
}

/// The picture of each page: the one Settings' sidebar shows beside it.
fn page_icon(slug: &str) -> Option<tilo_ui_base::icons::Icon> {
    use tilo_ui_base::icons::Icon;
    Some(match slug {
        "network" => Icon::Wifi,
        "bluetooth" => Icon::Bluetooth,
        "devices_sync" => Icon::Cloud,
        "sound" => Icon::Volume2,
        "speakers" => Icon::Speaker,
        "displays" => Icon::Monitor,
        "keyboard" | "keyboard_shortcuts" => Icon::Keyboard,
        "pointing" => Icon::Mouse,
        "spelling" => Icon::Type,
        "time_date" => Icon::Calendar,
        "users" | "workspace" => Icon::Users,
        "printers" => Icon::Printer,
        "power" => Icon::Battery,
        "appearance" => Icon::Palette,
        "accessibility" => Icon::Eye,
        "notifications" => Icon::Bell,
        "default-apps" => Icon::LayoutGrid,
        "storage" => Icon::HardDrive,
        "usage" => Icon::BarChart,
        "billing" => Icon::Landmark,
        "external_accounts" => Icon::Mail,
        "agent_models" => Icon::Sparkles,
        "region_formats" => Icon::Globe,
        "permissions" => Icon::Shield,
        "updates" => Icon::Refresh,
        "about" => Icon::Info,
        _ => return None,
    })
}

/// Settings' pages and settings, over the one set of rows the settings store reads.
pub struct Settings {
    inner: search::Settings,
}

impl Settings {
    /// The pages and settings, opening Settings in `workspace`.
    #[must_use]
    pub fn new(workspace: impl Into<String>) -> Self {
        Self {
            inner: search::Settings::new(workspace),
        }
    }

    /// Settings' pages in `workspace`, leaving out the settings `published` changes in place: the
    /// ones whose section's verb (their field's setter) is published, which search finds as that
    /// action. A row opening Settings at them would only stand beside the setter itself.
    ///
    /// Every desktop that runs a session offers this one source, so a page finds the pages its own
    /// Settings shows ([`settings_store::index::Page::here`]) exactly as a computer does.
    #[must_use]
    pub fn of_published(
        workspace: impl Into<String>,
        published: &[tilo_actions::ActionDescriptor],
    ) -> Self {
        Self {
            inner: search::Settings::of_published(workspace, published),
        }
    }

    /// [`Self::new`], leaving out the settings `in_place` names by id: those
    /// a published setter changes in place, which search finds as that
    /// action. A row opening Settings at them would only stand beside the
    /// setter itself.
    #[must_use]
    pub fn changing_in_place(
        workspace: impl Into<String>,
        in_place: &dyn Fn(&str) -> bool,
    ) -> Self {
        Self {
            inner: search::Settings::changing_in_place(workspace, in_place),
        }
    }
}

/// The action of Settings that shows `anchor`, run in `workspace`: a page is a row of Settings'
/// own (`settings.section:<slug>`), which its `open_pane` shows, told the slug, and a setting is
/// shown by Settings' `show_setting`, told which setting it is. An anchor neither names opens
/// Settings at it. Each argument is named by the parameter Settings' committed surface declares,
/// not by a name typed here.
#[must_use]
pub fn opening(workspace: &str, anchor: &str) -> InvokeTarget {
    let opened = search::opening(anchor);
    match (opened.action, opened.parameter) {
        (Some(action), Some((param, value))) => {
            InvokeTarget::action(SETTINGS_APP, workspace, opened.resource, action)
                .with_argument(param, value)
        }
        _ => InvokeTarget::open(
            SETTINGS_APP,
            workspace,
            opened.resource,
            opened
                .anchor
                .map_or_else(|| anchor.to_owned(), Cow::into_owned),
        ),
    }
}

impl Source for Settings {
    fn id(&self) -> &'static str {
        "settings-pages"
    }

    fn name(&self) -> String {
        crate::i18n::t("search-kind-settings")
    }

    /// The pages and settings `needle` finds. A setting is offered only
    /// where it matches better than its page: "battery" is the Power page,
    /// "charge limit" the setting on it.
    fn query(&self, needle: &str) -> Vec<Hit> {
        self.inner
            .matches(needle)
            .into_iter()
            .map(|found| Hit {
                row: None,
                preview: None,
                faces: Vec::new(),
                outcome: None,
                kind: settings_kind(),
                provider: self.id().into(),
                id: found.id.to_owned(),
                title: found.title.to_owned(),
                subtitle: None,
                facts: found.facts.to_vec(),
                score: found.score,
                icon: page_icon(found.slug),
                target: Target::Invoke(Box::new(opening(self.inner.workspace(), found.anchor))),
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_catalogue::parameters::settings::{open_pane, show_setting};
    use settings_store::index;

    /// The notification switch Settings publishes is offered as the action "Notification
    /// banners", with every language's word for it as a keyword. A query finds it by a word
    /// of its own name, typed whole or begun, never by the first letters of a word in
    /// another language: "Ben" is a person, not those banners.
    #[test]
    fn a_setting_is_found_by_its_name_and_not_by_the_first_letters_of_a_translation() {
        let setting = index::SETTINGS
            .iter()
            .find(|setting| setting.id == "notifications.banners")
            .expect("Settings indexes notification banners");
        let keywords = setting.search_words();
        let row = (
            "Notification banners",
            keywords.as_slice(),
            Some("Notifications"),
        );
        let found = |needle| crate::rank::published_action_match_scores(needle, [row])[0].is_some();
        assert!(
            !found("Ben"),
            "the German name does not surface it: {keywords:?}"
        );
        assert!(found("ban"), "the English name does: {keywords:?}");
        assert!(found("banners"), "{keywords:?}");
        assert!(found("toasts"), "a word people use for it: {keywords:?}");
    }

    /// The target of `hit`, as (resource, action, argument) of the action it runs.
    fn opens(hit: &Hit) -> (String, String, Option<(String, String)>) {
        let Target::Invoke(target) = &hit.target else {
            panic!("a settings row runs one of Settings' actions by address");
        };
        assert_eq!(target.app, SETTINGS_APP);
        (
            target.address.resource.clone(),
            target.address.action.clone(),
            target
                .arguments
                .iter()
                .next()
                .map(|(name, value)| (name.clone(), value.as_str().unwrap_or_default().to_owned())),
        )
    }

    tilo_test_env::scenario! {
        fn settings_pages_and_settings_are_found_by_name_and_run_their_own_actions;

        phase a_page_is_found_by_its_name_in_any_language_and_its_row_shows_it;
        // A page is a row of Settings' own, and shows through the action that
        // row publishes: nothing is asked of Settings' `open`, which a page
        // does not offer.
        {
            let settings = Settings::new("workspace");
            for needle in ["network", "wlan"] {
                let hits = settings.query(needle);
                let page = hits
                    .iter()
                    .find(|hit| hit.id == "page:network")
                    .unwrap_or_else(|| panic!("{needle} finds Network"));
                assert_eq!(
                    opens(page),
                    (
                        SETTINGS_RESOURCE.to_owned(),
                        OPEN_PANE_ACTION.to_owned(),
                        Some((open_pane::PAGE.name.to_string(), "network".to_owned()))
                    ),
                    "the page's own row shows it, told which page"
                );
                assert_eq!(page.icon, Some(tilo_ui_base::icons::Icon::Wifi));
            }
            assert!(settings.query("").is_empty());
        }

        phase a_setting_named_leads_its_page_and_settings_shows_it;
        {
            let settings = Settings::new("workspace");
            let hits = settings.query("keyboard layout");
            let best = hits
                .iter()
                .max_by_key(|hit| hit.score)
                .expect("the layout is found");
            assert_eq!(best.id, "setting:keyboard.layout");
            assert_eq!(
                opens(best),
                (
                    SETTINGS_RESOURCE.to_owned(),
                    SHOW_SETTING_ACTION.to_owned(),
                    Some((
                        show_setting::SETTING.name.to_string(),
                        "keyboard.layout".to_owned()
                    ))
                )
            );
            assert!(
                settings
                    .query("wifi")
                    .iter()
                    .all(|hit| hit.id != "setting:network.wifi"),
                "a quick action answers Wi-Fi"
            );
        }

        phase a_word_merely_beginning_alike_finds_no_page;
        // A page is found by its name in every language it is known by, never
        // by a word merely beginning alike: "hello" is not "hell" (light), so
        // it finds neither Appearance nor Brightness.
        {
            let settings = Settings::new("workspace");
            assert!(settings.query("hello").is_empty());
            assert!(
                settings
                    .query("theme")
                    .iter()
                    .any(|hit| hit.id == "page:appearance"),
                "the theme is Appearance"
            );
        }

        phase a_setting_changed_where_it_stands_is_left_to_its_action;
        // A setting whose section's verb is published is found as that action, which is the
        // change itself: a row opening Settings at it would only stand beside it.
        {
            let switch = tilo_actions::ResourceSpec::new(
                "settings/input",
                "settings.input",
                "Input",
            )
            .with_action(tilo_actions::ActionSpec::immediate_encoded(
                "choose-layout",
                "Keyboard layout",
                tilo_actions::ExecutionLocus::ClientLocal,
                tilo_actions::EncodedAction {
                    type_id: "test.setting".into(),
                    payload: Vec::new(),
                },
            ));
            let published = tilo_actions::api::survey(&[switch]);
            let offered = |settings: &Settings| {
                settings
                    .query("keyboard layout")
                    .into_iter()
                    .any(|hit| hit.id == "setting:keyboard.layout")
            };
            assert!(offered(&Settings::new("workspace")), "Settings offers it");
            assert!(
                !offered(&Settings::of_published("workspace", &published)),
                "the change is the row"
            );
        }
    }

    /// Settings is found by the words people use for what they want, in the top three: the
    /// page or the setting the word means, never only one of its neighbours.
    #[test]
    fn the_words_people_use_find_the_setting_or_page_they_mean() {
        let settings = Settings::new("workspace");
        // The volume is not among them: it is a quick action, which the words for it find
        // (`the_words_people_use_find_the_quick_action_that_does_it`).
        for (query, expected) in [
            ("resolution", "Resolution"),
            ("refresh rate", "Refresh rate"),
            ("portrait", "Rotation"),
            ("narrator", "Screen reader"),
            ("wallpaper", "Wallpaper"),
            ("hotkey", "Keyboard shortcuts"),
            ("tethering", "Wi-Fi hotspot"),
            ("microphone", "Input device"),
            ("compose", "Compose key"),
            ("data usage", "Data usage"),
            ("bandwidth", "Data usage"),
        ] {
            let found: Vec<String> = settings
                .query(query)
                .into_iter()
                .take(3)
                .map(|hit| hit.title)
                .collect();
            assert!(
                found.iter().any(|title| title == expected),
                "`{query}` should find {expected}, found {found:?}"
            );
        }
    }
}
