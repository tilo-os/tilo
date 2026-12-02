//! Settings' pages and the settings on them, found by what they are called while Settings is
//! closed.
//!
//! Each page is one row, found by its name, by what it holds and by the words people use for it
//! in any language Tilo speaks ("wlan" on an English desktop finds Network). A setting people look
//! for by name ("keyboard layout", "tap to click") is a row of its own, offered where it matches
//! better than its page. Both come from the one index Settings' own sidebar reads ([`crate::index`]).
//! A page's row runs the `open-pane` of the page's own row of Settings, and a setting's runs
//! Settings' `show-setting`, told which setting it is: an action Settings publishes, at the address
//! it publishes it on, with the app launched first when it is closed.
//!
//! A palette maps [`Settings::matches`] to its own rows; a device's search answers
//! [`Settings::found`], the same rows as [`Found`], so both read one source.
//!
//! What a setting is set to is not this source's: a setting its section's own verb changes where
//! it stands (its field's setter) is that action, found through the desktop's published actions,
//! and left out here ([`Settings::changing_in_place`]).

use std::borrow::Cow;

/// Settings' `open_pane`, and the parameter it names the page by: its committed surface
/// (`apps/tl/settings`) declares both, and the test below holds these to what it declares.
pub mod open_pane {
    use tilo_actions::{ActionParam, ParamType};

    /// The page `open_pane` shows, by its slug.
    pub static PAGE: ActionParam = ActionParam::optional("page", ParamType::Text, "");
}

/// Settings' `show_setting`, and the parameter it names the setting by: its committed surface
/// (`apps/tl/settings`) declares both, and the test below holds these to what it declares.
pub mod show_setting {
    use tilo_actions::{ActionParam, ParamType};

    /// The setting `show_setting` shows, by its id.
    pub static SETTING: ActionParam = ActionParam::required("setting", ParamType::Text, "");
}

use tilo_resource::search_index::{FOUND_SETTINGS, Found};
use tilo_search::{FieldWeight, ListIndex, MAX_PROVIDER_SCORE, MatchTier, provider_score};

use crate::index;

/// The app whose pages and settings these are.
pub const SETTINGS_APP: &str = "so.tilo.settings";
/// The resource Settings' package publishes to programs (`tl:<app>`): where
/// the actions that open one of its panes are published.
pub const SETTINGS_RESOURCE: &str = "tl:so.tilo.settings";
/// The anchor of a page of Settings, by its slug.
const PAGE_ANCHOR: &str = "settings.section:";
/// The anchor of one setting, by its id.
const SETTING_ANCHOR: &str = "settings.setting:";
/// A page's place that is one of the workspace's agents, by its id: `settings://workspace/agent/<id>`
/// shows that agent's entry under People and access.
const AGENT_PLACE: &str = "workspace/agent/";
/// Settings' action that shows a page; [`open_pane`] is the parameter its declaration names the
/// slug by.
pub const OPEN_PANE_ACTION: &str = "open_pane";
/// Settings' action that shows a setting; [`show_setting`] is the parameter naming it.
pub const SHOW_SETTING_ACTION: &str = "show_setting";

/// Settings the desktop offers as quick actions under the same name
/// ("Wi-Fi", "Volume"): typing the name does the thing there, so a row
/// opening Settings would only outrank it.
const QUICK_ACTION_SETTINGS: &[&str] = &[
    "network.wifi",
    "network.airplane",
    "bluetooth.enabled",
    "sound.volume",
    "sound.mute",
    "display.brightness",
    "notifications.dnd",
];

/// The index's copy, in the desktop's language: every window offers the same
/// settings, so these words ride along in its language instead of deciding it.
static CATALOG: tilo_ui_base::i18n::EmbeddedCatalog = {
    let catalog = tilo_ui_base::i18n::EmbeddedCatalog::new("en-US", index::CATALOGUES)
        .with_system_locale()
        .as_shared();
    #[cfg(test)]
    let catalog = catalog.with_pinned_locale("en-US");
    catalog
};

fn t(key: &str) -> String {
    CATALOG.t(key)
}

struct Row {
    id: String,
    title: String,
    facts: Vec<String>,
    anchor: String,
    /// The page it is on.
    slug: &'static str,
    /// The row of its page, for a setting.
    page: Option<usize>,
}

/// Settings' pages, then the settings on them.
pub struct Settings {
    /// The workspace Settings opens in.
    workspace: String,
    rows: Vec<Row>,
    fields: Vec<Vec<(String, FieldWeight)>>,
    ranker: ListIndex,
}

/// One row [`Settings::matches`] found, with what a surface shows and the rank it found it at.
pub struct Match<'a> {
    /// Stable within the source.
    pub id: &'a str,
    pub title: &'a str,
    /// What the row says under its title.
    pub facts: &'a [String],
    /// The anchor the row shows.
    pub anchor: &'a str,
    /// The page it is on, by slug: a surface draws the page's picture.
    pub slug: &'static str,
    /// The section of the person's settings a page row shows, where it shows one: the resource a
    /// caller that lists resources names the result by, while the row opens Settings at the page.
    pub shows: Option<String>,
    /// On the provider scale, the page leading its setting where both match as well.
    pub score: i32,
}

impl Settings {
    /// The pages and settings, opening Settings in `workspace`.
    #[must_use]
    pub fn new(workspace: impl Into<String>) -> Self {
        Self::changing_in_place(workspace, &|_| false)
    }

    /// Settings' pages in `workspace`, leaving out the settings `published` changes in place: the
    /// ones whose section's verb (their field's setter) is published, which search finds as that
    /// action. A row opening Settings at them would only stand beside the setter itself.
    ///
    /// Every desktop that runs a session offers this one source, so a page finds the pages its own
    /// Settings shows ([`crate::index::Page::here`]) exactly as a computer does.
    #[must_use]
    pub fn of_published(
        workspace: impl Into<String>,
        published: &[tilo_actions::ActionDescriptor],
    ) -> Self {
        let in_place: Vec<&str> = published
            .iter()
            .filter_map(|action| {
                index::changed_by(
                    action.address.resource.as_str(),
                    action.address.action.as_str(),
                )
            })
            .map(|setting| setting.id)
            .collect();
        Self::changing_in_place(workspace, &|id| in_place.contains(&id))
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
        let mut rows = Vec::new();
        let mut fields = Vec::new();
        // A page Settings has not here (a device's hardware, on the web)
        // is not offered, nor any setting on it.
        for page in index::PAGES.iter().filter(|page| page.here()) {
            let title = t(&page.title_key());
            let subtitle = t(&page.subtitle_key());
            let mut found = vec![
                (title.to_lowercase(), FieldWeight::TITLE),
                (subtitle.to_lowercase(), FieldWeight::SUBTITLE),
            ];
            found.extend(
                index::names_in_every_locale(&page.title_key())
                    .into_iter()
                    .chain(index::words_in_every_locale(&page.words_key()))
                    .map(|word| (word, FieldWeight::KEYWORD)),
            );
            fields.push(found);
            rows.push(Row {
                id: format!("page:{}", page.slug),
                title,
                facts: vec![subtitle],
                anchor: format!("{PAGE_ANCHOR}{}", page.slug),
                slug: page.slug,
                page: None,
            });
        }
        for setting in index::SETTINGS {
            if QUICK_ACTION_SETTINGS.contains(&setting.id) || in_place(setting.id) {
                continue;
            }
            let Some((at, page)) = index::PAGES
                .iter()
                .enumerate()
                .find(|(_, page)| page.slug == setting.page && page.here())
            else {
                continue;
            };
            let name = t(&setting.name_key());
            let page_title = t(&page.title_key());
            // A setting named as its page is ("Bluetooth") is found as the
            // page.
            if name.to_lowercase() == page_title.to_lowercase() {
                continue;
            }
            // A setting's name ranks as a word for its page does:
            // "touchpad" finds the page before the touchpad's speed, and
            // "touchpad speed" finds the speed.
            let mut found = vec![(name.to_lowercase(), FieldWeight::KEYWORD)];
            found.extend(
                setting
                    .search_words()
                    .into_iter()
                    .map(|word| (word, FieldWeight::KEYWORD)),
            );
            fields.push(found);
            rows.push(Row {
                id: format!("setting:{}", setting.id),
                title: name,
                facts: vec![page_title],
                anchor: format!("{SETTING_ANCHOR}{}", setting.id),
                slug: page.slug,
                page: Some(at),
            });
        }
        Self {
            workspace: workspace.into(),
            rows,
            fields,
            ranker: ListIndex::default(),
        }
    }

    /// The workspace Settings opens in.
    #[must_use]
    pub fn workspace(&self) -> &str {
        &self.workspace
    }

    /// The pages and settings `needle` finds, in the order this source lists them: a surface
    /// ranks what it merges itself.
    #[must_use]
    pub fn matches(&self, needle: &str) -> Vec<Match<'_>> {
        let needle = needle.trim();
        if needle.is_empty() {
            return Vec::new();
        }
        let ranks = self.ranker.ranks(
            needle,
            self.fields
                .iter()
                .map(|row| row.iter().map(|(text, weight)| (text.as_str(), *weight))),
        );
        self.rows
            .iter()
            .zip(&ranks)
            .filter_map(|(row, rank)| {
                let rank = (*rank)?;
                // A setting its page names better is the page's to show; one the query names as
                // well as its page is listed under it ("microphone" is the Sound page and its
                // Input device both), never hidden behind it.
                let page_rank = row.page.and_then(|page| ranks.get(page).copied().flatten());
                if page_rank.is_some_and(|page| page > rank) {
                    return None;
                }
                let score = provider_score(rank);
                // A page leads a setting that matches as well.
                let score = if row.page.is_some() {
                    score.saturating_sub(1)
                } else {
                    score
                };
                Some(Match {
                    id: &row.id,
                    title: &row.title,
                    facts: &row.facts,
                    anchor: &row.anchor,
                    slug: row.slug,
                    shows: row
                        .page
                        .is_none()
                        .then(|| index::page(row.slug).and_then(index::Page::section))
                        .flatten(),
                    score,
                })
            })
            .collect()
    }

    /// The pages and settings `needle` finds, as the device's search answers a caller who
    /// addresses what it found: each by Settings' action that shows it, best first.
    #[must_use]
    pub fn found(&self, needle: &str) -> Vec<Found> {
        let mut matches = self.matches(needle);
        matches.sort_by_key(|m| std::cmp::Reverse(m.score));
        matches
            .into_iter()
            .map(|m| {
                let opening = opening(m.anchor);
                let mut arguments = serde_json::Map::new();
                if let Some((param, value)) = opening.parameter {
                    arguments.insert(param.name.to_string(), value.into());
                }
                Found {
                    resource: opening.resource.to_owned(),
                    kind: FOUND_SETTINGS.to_owned(),
                    label: m.title.to_owned(),
                    open: opening.action.map(str::to_owned),
                    arguments,
                    shows: m.shows,
                    app: Some(SETTINGS_APP.to_owned()),
                    workspace: Some(self.workspace.clone()),
                    subtitle: m.facts.first().cloned(),
                    // Back on the index's own scale, from the provider's.
                    rank: Some(
                        m.score.saturating_mul(MatchTier::Prefix.percent()) / MAX_PROVIDER_SCORE,
                    ),
                    ..Found::default()
                }
            })
            .collect()
    }
}

/// The action of Settings that shows `anchor`: a page is a row of Settings' own
/// (`settings.section:<slug>`), which its `open_pane` shows, told the slug, and a setting is
/// shown by Settings' `show_setting`, told which setting it is. One of the workspace's agents
/// under its page (`settings.section:workspace/agent/<id>`) is the agent's record, which Settings
/// is opened at as anything is opened in the app that shows it: its window shows the agent where
/// it lists it. An anchor none of these names opens Settings at it. Each argument is named by the
/// parameter Settings' committed surface declares, not by a name written here.
#[must_use]
pub fn opening(anchor: &str) -> Opening<'_> {
    if let Some(agent) = anchor
        .strip_prefix(PAGE_ANCHOR)
        .and_then(|slug| slug.strip_prefix(AGENT_PLACE))
        .filter(|agent| !agent.is_empty() && !agent.contains('/'))
    {
        return Opening {
            resource: SETTINGS_RESOURCE,
            action: None,
            parameter: None,
            anchor: Some(Cow::Owned(format!(
                "workspace:{}/{agent}",
                tilo_actions::remote::WORKSPACE_AGENTS_KIND
            ))),
        };
    }
    if let Some(slug) = anchor.strip_prefix(PAGE_ANCHOR) {
        return Opening {
            resource: SETTINGS_RESOURCE,
            action: Some(OPEN_PANE_ACTION),
            parameter: Some((&open_pane::PAGE, slug)),
            anchor: None,
        };
    }
    if let Some(setting) = anchor.strip_prefix(SETTING_ANCHOR) {
        return Opening {
            resource: SETTINGS_RESOURCE,
            action: Some(SHOW_SETTING_ACTION),
            parameter: Some((&show_setting::SETTING, setting)),
            anchor: None,
        };
    }
    Opening {
        resource: SETTINGS_RESOURCE,
        action: None,
        parameter: None,
        anchor: Some(Cow::Borrowed(anchor)),
    }
}

/// What shows an anchor: the action, the parameter that names it, or the anchor itself.
pub struct Opening<'a> {
    /// The resource the action is of.
    pub resource: &'static str,
    /// The action that shows it, when one does.
    pub action: Option<&'static str>,
    /// The parameter naming it, and the value: an action that takes one.
    pub parameter: Option<(&'static tilo_actions::ActionParam, &'a str)>,
    /// The anchor, when Settings opens at it: what the link names, or the record it stands for.
    pub anchor: Option<Cow<'a, str>>,
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The parameters these name are the ones Settings' committed surface declares: a rename
    /// there fails here rather than leaving an argument that goes nowhere.
    #[test]
    fn the_parameters_are_the_ones_settings_declares() {
        assert_eq!(
            open_pane::PAGE,
            fleet_catalogue::parameters::settings::open_pane::PAGE
        );
        assert_eq!(
            show_setting::SETTING,
            fleet_catalogue::parameters::settings::show_setting::SETTING
        );
    }

    /// The device's search finds a page and a setting as the actions that show them, told the
    /// anchor they name: the same rows a palette lists.
    #[test]
    fn a_page_and_a_setting_are_found_as_their_actions() {
        let settings = Settings::new("workspace");
        let found = settings.found("network");
        let page = found
            .iter()
            .find(|found| {
                found
                    .arguments
                    .get(open_pane::PAGE.name.as_ref())
                    .and_then(|value| value.as_str())
                    == Some("network")
            })
            .unwrap_or_else(|| panic!("network is found: {found:?}"));
        assert_eq!(page.resource, SETTINGS_RESOURCE);
        assert_eq!(page.open.as_deref(), Some(OPEN_PANE_ACTION));
        assert_eq!(page.app.as_deref(), Some(SETTINGS_APP));
        assert_eq!(page.workspace.as_deref(), Some("workspace"));

        let found = Settings::new("workspace").found("keyboard layout");
        let setting = found
            .iter()
            .find(|found| found.label == "Keyboard layout")
            .unwrap_or_else(|| panic!("the layout is found: {found:?}"));
        assert_eq!(setting.open.as_deref(), Some(SHOW_SETTING_ACTION));
        assert_eq!(
            setting
                .arguments
                .get(show_setting::SETTING.name.as_ref())
                .and_then(|value| value.as_str()),
            Some("keyboard.layout")
        );
    }

    /// A link to one of the workspace's agents (`settings://workspace/agent/scout`) opens
    /// Settings at the agent's record, as a search hit opens what it found: Settings' window shows
    /// the agent where it lists it.
    #[test]
    fn a_link_to_an_agent_opens_settings_at_its_record() {
        let opened = opening("settings.section:workspace/agent/scout");
        assert_eq!(opened.action, None);
        assert_eq!(
            opened.anchor.as_deref(),
            Some("workspace:tilo.workspace.agent/scout")
        );
        assert_eq!(
            opening("settings.section:workspace").action,
            Some(OPEN_PANE_ACTION),
            "the page alone is still its pane"
        );
    }
}
