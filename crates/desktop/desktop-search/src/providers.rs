//! Portable sources: everything a desktop can search without a compositor.
//! Each takes a snapshot the host collects when search opens, of what is
//! published (resources, actions, the desktop's model) or what a service
//! answers; none reads a host's own chrome state.

mod app_actions;
pub mod ask_agent;
#[cfg(feature = "catalogue")]
pub mod catalogue;
pub mod device_rows;
pub mod downloaded;
pub mod happening;
pub mod host_actions;
pub mod host_apps;
pub mod hosted;
pub mod jobs;
pub mod people;
pub mod places;
pub mod references;
pub mod resource_options;
#[cfg(feature = "settings")]
pub mod settings;
pub mod tree;
pub mod waiting;

use std::collections::BTreeMap;
use std::sync::{Mutex, PoisonError};

use tilo_actions::{ActionAddress, ResourceSpec};
use ui::search::{PagePoll, PendingToken, SearchQuery};

use crate::model::{ActionTarget, Hit, LaunchPlace, Source, Target};
use crate::rank;
pub use app_actions::Actions;
pub use host_actions::HostActions;
pub use resource_options::{LISTS, ResourceList, ResourceLists, ResourceOption, ResourceSource};
use ui::search::system::{MAX_PROVIDER_SCORE, ResourceKind};

/// How long a search waits on a source whose answer comes from elsewhere (a workspace's host,
/// its catalogue, a record index, an application's own search) before it no longer counts the
/// answer as coming: an answer that never arrives holds nothing back, as [`Source::waiting`]
/// promises. The rows answered in time are the search's answer, and later ones join when they
/// come; a search never ends saying it is still searching for an answer nothing will bring.
pub const ANSWER_PATIENCE: tilo_process_services::time::Duration =
    tilo_process_services::time::Duration::from_secs(2);

/// An application the desktop can open. A desktop lists only the apps it
/// can run ([`crate::availability::runs_on`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppEntry {
    pub id: String,
    pub title: String,
    /// What kind of app it is ("Office"); the registry's when not given.
    pub category: Option<String>,
}

/// Applications, each offered under its own name. A row says what the app
/// is (its category), never its package id: the id
/// tells builds apart for a developer, a person recognises the name. The id
/// stays searchable.
pub struct Applications {
    entries: Vec<AppEntry>,
    /// Each app's searchable text, built once with the list.
    fields: Vec<Vec<(String, tilo_ui_base::text_match::FieldWeight)>>,
    /// The apps' searchable text, indexed while it stays the same.
    ranker: tilo_ui_base::text_match::ListIndex,
}

impl Applications {
    #[must_use]
    pub fn new(mut entries: Vec<AppEntry>) -> Self {
        for app in &mut entries {
            if app.category.is_none() {
                app.category = crate::availability::category_for(&app.id).map(str::to_owned);
            }
        }
        let fields = entries
            .iter()
            .map(|app| rank::application_fields(&app.title, &app.id, app.category.as_deref()))
            .collect();
        Self {
            entries,
            fields,
            ranker: tilo_ui_base::text_match::ListIndex::default()
                .with_ranks(ui::search::system::application_ranks),
        }
    }
}

impl Source for Applications {
    fn id(&self) -> &'static str {
        "applications"
    }

    fn browse_rank(&self) -> u8 {
        crate::model::BROWSE_RANK_APPS
    }

    fn name(&self) -> String {
        crate::i18n::t("search-source-apps")
    }

    fn query(&self, needle: &str) -> Vec<Hit> {
        let browsing = needle.trim().is_empty();
        // The provider scale counts every match from a name begun up as perfect; among those,
        // an app named by the word (or whose purpose it is) stands before one that only keeps
        // it as a keyword, and every later order keeps that.
        let exact = rank::raw_ranks(&self.ranker, needle, &self.fields);
        let mut hits: Vec<(i32, Hit)> = self
            .entries
            .iter()
            .zip(exact)
            .filter_map(|(app, exact)| {
                let exact = exact?;
                let matched = ui::search::system::provider_score(exact);
                Some((
                    exact,
                    Hit {
                        row: None,
                        preview: None,
                        faces: Vec::new(),
                        outcome: None,
                        kind: ResourceKind::Application,
                        provider: self.id().into(),
                        id: app.id.clone(),
                        title: app.title.clone(),
                        subtitle: app.category.clone(),
                        facts: Vec::new(),
                        score: if browsing {
                            ui::search::system::starting_point_rank(&app.id)
                        } else {
                            matched
                        },
                        icon: None,
                        target: Target::Launch {
                            app: app.id.clone(),
                            place: LaunchPlace::Focus,
                        },
                    },
                ))
            })
            .collect();
        hits.sort_by_key(|(exact, _)| std::cmp::Reverse(*exact));
        hits.into_iter().map(|(_, hit)| hit).collect()
    }
}

/// A window open on the desktop.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WindowEntry {
    pub tab: u64,
    pub title: String,
    /// The app showing it: its name, and its package id for its glyph.
    pub app_title: String,
    pub app: Option<String>,
    /// Facts about it: who holds it, where it is, and what tells it from a
    /// window titled the same.
    pub place: Vec<String>,
}

pub const WINDOWS_KIND: &str = "Windows";

/// Open windows; choosing one focuses it.
pub struct Windows(pub Vec<WindowEntry>);

impl Source for Windows {
    fn id(&self) -> &'static str {
        "desktop-windows"
    }

    fn browse_rank(&self) -> u8 {
        crate::model::BROWSE_RANK_WINDOWS
    }

    fn name(&self) -> String {
        crate::i18n::t("search-source-windows")
    }

    fn query(&self, needle: &str) -> Vec<Hit> {
        self.0
            .iter()
            .filter_map(|window| {
                let score = if needle.trim().is_empty() {
                    60
                } else {
                    rank::window_match_score(needle, &[&window.title, &window.app_title])?
                };
                Some(Hit {
                    row: None,
                    preview: None,
                    faces: Vec::new(),
                    outcome: None,
                    kind: ResourceKind::Custom(WINDOWS_KIND.into()),
                    provider: self.id().into(),
                    id: window.tab.to_string(),
                    title: window.title.clone(),
                    subtitle: None,
                    facts: window.place.clone(),
                    score,
                    icon: None,
                    target: Target::Window {
                        tab: window.tab,
                        app: window.app.clone(),
                    },
                })
            })
            .collect()
    }
}

/// A host command the palette offers (new a workspace, close the focused
/// window, …).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandSpec {
    pub id: String,
    pub title: String,
    pub subtitle: Option<String>,
    /// The command's own picture, as the action that declares it gives one:
    /// the same glyph its menu row wears.
    pub icon: Option<tilo_ui_base::icons::Icon>,
    /// Whether the empty card lists it: what a person may want to do from
    /// here without having asked for anything (making a workspace, joining
    /// one), never closing a window or leaving the workspace.
    pub unasked: bool,
}

/// The host's commands, each ranked by its title and what it says it does.
pub struct Commands {
    specs: Vec<CommandSpec>,
    /// Each command's searchable text, built once with the list.
    fields: Vec<Vec<(String, tilo_ui_base::text_match::FieldWeight)>>,
    /// The commands' searchable text, indexed while it stays the same: one
    /// index for the list, so a keystroke ranks every command at once rather
    /// than building an index per command.
    ranker: tilo_ui_base::text_match::ListIndex,
}

impl Commands {
    #[must_use]
    pub fn new(commands: Vec<CommandSpec>) -> Self {
        let fields = commands
            .iter()
            .map(|command| {
                vec![
                    (
                        command.title.clone(),
                        tilo_ui_base::text_match::FieldWeight::TITLE,
                    ),
                    (
                        command.subtitle.clone().unwrap_or_default(),
                        tilo_ui_base::text_match::FieldWeight::SUBTITLE,
                    ),
                ]
            })
            .collect();
        Self {
            specs: commands,
            fields,
            ranker: tilo_ui_base::text_match::ListIndex::default(),
        }
    }
}

impl Source for Commands {
    fn id(&self) -> &'static str {
        "desktop-commands"
    }

    fn browse_rank(&self) -> u8 {
        crate::model::BROWSE_RANK_ACTIONS
    }

    fn name(&self) -> String {
        crate::i18n::t("search-source-commands")
    }

    fn query(&self, needle: &str) -> Vec<Hit> {
        // Nothing typed lists the commands that stand unasked, in the order
        // the shell offers them: what makes something first, and what only
        // takes something away or is looked for by name never. Typing finds
        // every one of them. Each stands below the one before it, and one
        // the person chose before rises above the rest.
        let browsing = needle.trim().is_empty();
        let ranks = if browsing {
            Vec::new()
        } else {
            rank::rank_rows(&self.ranker, needle, &self.fields)
        };
        self.specs
            .iter()
            .enumerate()
            .filter_map(|(at, command)| {
                let score = if browsing {
                    if !command.unasked {
                        return None;
                    }
                    let at = i32::try_from(at).unwrap_or(MAX_PROVIDER_SCORE);
                    MAX_PROVIDER_SCORE.saturating_sub(at)
                } else {
                    ranks.get(at).copied().flatten()?
                };
                Some(Hit {
                    row: None,
                    preview: None,
                    faces: Vec::new(),
                    outcome: None,
                    kind: ResourceKind::Action,
                    provider: self.id().into(),
                    id: command.id.clone(),
                    title: command.title.clone(),
                    subtitle: command.subtitle.clone(),
                    facts: Vec::new(),
                    score,
                    icon: command.icon,
                    target: Target::Command {
                        id: command.id.clone(),
                    },
                })
            })
            .collect()
    }
}

/// Every resource of `resources`, nested ones included, by id.
fn index(resources: &[ResourceSpec]) -> BTreeMap<String, &ResourceSpec> {
    fn visit<'a>(resource: &'a ResourceSpec, out: &mut BTreeMap<String, &'a ResourceSpec>) {
        out.entry(resource.id.as_str().to_owned())
            .or_insert(resource);
        for child in &resource.children {
            visit(child, out);
        }
    }
    let mut out = BTreeMap::new();
    for resource in resources {
        visit(resource, &mut out);
    }
    out
}

fn action_target(resource: &ResourceSpec, action: &str) -> Option<ActionTarget> {
    let spec = resource
        .actions
        .iter()
        .find(|spec| spec.id == action)
        .filter(|spec| spec.contract.a_person_can_take_now())?;
    Some(ActionTarget {
        resource: resource.id.clone(),
        resource_kind: resource.kind.clone(),
        resource_label: resource.label.clone(),
        spec: spec.clone(),
        preset: None,
    })
}

/// What one app publishes in one workspace, as the session's action host lists
/// it: inert descriptors, and what each resource they act on is.
#[derive(Clone, Debug, PartialEq)]
pub struct PublishedActions {
    pub app: String,
    /// The workspace it publishes them in.
    pub workspace: String,
    pub actions: Vec<tilo_actions::ActionDescriptor>,
    /// What the resources the actions act on are, by resource id, for those
    /// whose type says ([`types_of`]): what a query naming a type matches.
    pub types: BTreeMap<String, tilo_actions::ResourceType>,
}

impl PublishedActions {
    /// Everything `resources` publish, as `app` publishes it in `workspace`.
    #[must_use]
    pub fn of(app: &str, workspace: &str, resources: &[ResourceSpec]) -> Self {
        Self {
            app: app.to_owned(),
            workspace: workspace.to_owned(),
            actions: tilo_actions::api::survey(resources),
            types: types_of(resources),
        }
    }

    /// What the fleet's app `app` (called `name`) offers while closed, invoked in `workspace`;
    /// `None` for an app the fleet does not know or that offers nothing.
    #[must_use]
    pub fn offered_by(app: &str, name: &str, workspace: &str) -> Option<Self> {
        let actions: Vec<_> = fleet_catalogue::metadata(app)?
            .actions()
            .map(|offer| tilo_actions::ActionDescriptor::offered(&fleet_offer(offer), name))
            .collect();
        (!actions.is_empty()).then(|| Self {
            app: app.to_owned(),
            workspace: workspace.to_owned(),
            actions,
            types: BTreeMap::new(),
        })
    }

    /// The app's name, as the registry's metadata (`fleet-catalogue`) gives it; `None` for an app the
    /// fleet does not know.
    #[must_use]
    pub fn app_name(&self) -> Option<&'static str> {
        fleet_catalogue::metadata(&self.app).map(|app| app.name)
    }

    /// The other words the app is known by, from the registry's metadata
    /// (`fleet-catalogue`): "youtube" for Tube, "channel", "videos". A query naming
    /// one names the app, so "youtube videos of mkbhd" is the video
    /// client's channel, whatever the app is titled. Empty for an app the
    /// fleet does not know.
    #[must_use]
    pub fn keywords(&self) -> &'static [&'static str] {
        fleet_catalogue::metadata(&self.app).map_or(&[], |app| app.keywords)
    }
}

/// `offer` as the fleet's compiled-in manifests declare it.
fn fleet_offer(offer: fleet_catalogue::FleetAction) -> tilo_actions::published::Offer<'static> {
    use tilo_actions::{ActionKind, OperationKind};
    let given = |text: &'static str| (!text.is_empty()).then_some(text);
    let asks: Vec<tilo_actions::published::OfferParam<'static>> = boxed_asks(offer);
    tilo_actions::published::Offer {
        resource: offer.resource,
        resource_kind: given(offer.resource_kind).unwrap_or(offer.resource),
        action: offer.action,
        label: offer.label,
        description: given(offer.description),
        kind: match offer.kind {
            "read" => ActionKind::Read,
            "outside" => ActionKind::Outside,
            _ => ActionKind::Undoable,
        },
        operation: match offer.operation {
            "document" => OperationKind::Document,
            "view" => OperationKind::View,
            _ => OperationKind::Effect,
        },
        confirm: offer.confirm,
        asks,
        keywords: offer.keywords().collect(),
        icon: given(offer.icon),
    }
}

/// The values a fleet offer asks for, as slices of the compiled-in manifest's own text.
fn boxed_asks(
    offer: fleet_catalogue::FleetAction,
) -> Vec<tilo_actions::published::OfferParam<'static>> {
    offer
        .asks()
        .map(|param| tilo_actions::published::OfferParam {
            name: param.name,
            ty: param.ty,
            description: (!param.description.is_empty()).then_some(param.description),
        })
        .collect()
}

/// The actions installed apps offer while closed, in `workspace`: those of
/// each app in `offered` that publishes nothing there now. What an app
/// publishes, live or kept from when it last ran, is what it offers; its
/// manifest's offers stand in only until it has opened.
pub fn with_offers(
    mut published: Vec<PublishedActions>,
    offered: impl IntoIterator<Item = PublishedActions>,
) -> Vec<PublishedActions> {
    let offered: Vec<PublishedActions> = offered
        .into_iter()
        .filter(|offers| {
            !published.iter().any(|live| {
                live.app == offers.app
                    && (live.workspace == offers.workspace || offers.workspace.is_empty())
            })
        })
        .collect();
    published.extend(offered);
    published
}

/// What each resource of `resources` and their children is, by resource id,
/// for those whose type says ([`ResourceSpec::resource_type`]).
#[must_use]
pub fn types_of(resources: &[ResourceSpec]) -> BTreeMap<String, tilo_actions::ResourceType> {
    fn walk(resource: &ResourceSpec, out: &mut BTreeMap<String, tilo_actions::ResourceType>) {
        if let Some(named) = &resource.resource_type {
            out.insert(resource.id.as_str().to_owned(), named.clone());
        }
        for child in &resource.children {
            walk(child, out);
        }
    }
    let mut out = BTreeMap::new();
    for resource in resources {
        walk(resource, &mut out);
    }
    out
}

/// The parameter a create action's one line of typed text fills, when the action is a capture
/// ([`tilo_actions::CAPTURE_TAG`]): "call landlord fri 10am" runs with the action's own field
/// types reading the rest. An action that only takes one line of text is no capture.
fn capture_param(action: &tilo_actions::ActionDescriptor) -> Option<&str> {
    let declared = action
        .contract
        .tags
        .iter()
        .any(|tag| tag == tilo_actions::CAPTURE_TAG);
    (declared && action.prompt_param().is_some())
        .then_some(action.entry_param())
        .flatten()
}

/// How strongly the workspace's captures are offered for text that names
/// none of them: below every row that matches — a message found by its words,
/// an app, a setting — so a sentence still has somewhere to go without pushing
/// out what the person typed to find.
const CAPTURE_SCORE: i32 = 1;

/// The actions providers publish through the session's action host, the
/// same surface their own controls, agents and other devices invoke:
/// ranked by label, other words and what they act on, run by address.
pub struct Published(pub Vec<PublishedActions>);

/// The workspace's captures: the create actions that take one line a person
/// types ([`capture_param`]), offered before anything is typed so writing
/// something down needs no app, and asked what was typed word for word — a
/// sentence is their line, never a query.
pub struct Captures(pub Vec<PublishedActions>);

impl Published {
    /// The id of one action's row.
    fn row_id(published: &PublishedActions, address: &ActionAddress) -> String {
        format!(
            "{}\u{1f}{}\u{1f}{}\u{1f}{}",
            published.app, published.workspace, address.resource, address.action
        )
    }

    /// `action` as `published` lists it, in `provider`'s group, ranked
    /// `score`, run with `arguments`.
    fn row(
        provider: &str,
        published: &PublishedActions,
        action: &tilo_actions::ActionDescriptor,
        score: i32,
        arguments: serde_json::Map<String, serde_json::Value>,
    ) -> Hit {
        Hit {
            row: None,
            preview: None,
            faces: Vec::new(),
            outcome: None,
            kind: ResourceKind::Action,
            provider: provider.into(),
            id: Self::row_id(published, &action.address),
            title: action.action_label.clone(),
            // The app whose action it is: "Delete row" alone does not say what it deletes, and
            // two apps may offer the same words. An app the fleet does not name says what its
            // action does instead, where that says more than its name.
            subtitle: published.app_name().map(str::to_owned).or_else(|| {
                action.description.clone().filter(|description| {
                    crate::model::spoken(description) != crate::model::spoken(&action.action_label)
                })
            }),
            facts: Vec::new(),
            score,
            icon: action
                .icon
                .as_deref()
                .and_then(tilo_ui_base::icons::Icon::from_name),
            target: Target::Invoke(Box::new(crate::model::InvokeTarget {
                arguments,
                descriptor: Some(action.clone()),
                ..crate::model::InvokeTarget::action(
                    &published.app,
                    &published.workspace,
                    action.address.resource.as_str(),
                    action.address.action.as_str(),
                )
            })),
        }
    }
}

/// Equal matches: the action that does it in one step before the one asking
/// for input, and a switch before a view of the same thing.
fn strongest_first(hits: &mut [Hit]) {
    hits.sort_by_key(|hit| {
        let descriptor = match &hit.target {
            Target::Invoke(target) => target.descriptor.as_ref(),
            _ => None,
        };
        let one_step = descriptor.is_some_and(|action| action.params.is_empty());
        let toggles = descriptor.is_some_and(|action| action.state.toggles);
        (
            std::cmp::Reverse(hit.score),
            2_i32
                .saturating_sub(i32::from(one_step))
                .saturating_sub(i32::from(toggles)),
        )
    });
}

impl Source for Published {
    fn id(&self) -> &'static str {
        "published-actions"
    }

    fn name(&self) -> String {
        crate::i18n::t("search-source-published-actions")
    }

    fn browse_rank(&self) -> u8 {
        crate::model::BROWSE_RANK_ACTIONS
    }

    fn query(&self, needle: &str) -> Vec<Hit> {
        // Nothing typed: every provider's actions would bury everything
        // else, so the card holds the captures ([`Captures`]) alone.
        if needle.trim().is_empty() {
            return Vec::new();
        }
        let offered: Vec<_> = self
            .0
            .iter()
            .flat_map(|published| {
                published
                    .actions
                    .iter()
                    .filter(|action| action.contract.a_person_can_take_now())
                    .map(move |action| (published, action))
            })
            .collect();
        let scores = rank::published_action_match_scores(
            needle,
            offered.iter().map(|(_, action)| {
                let shows_item = (action.address.action == crate::model::OPEN_ACTION)
                    .then_some(action.resource_label.as_str());
                (
                    action.action_label.as_str(),
                    action.keywords.as_slice(),
                    shows_item,
                )
            }),
        );
        // The nouns of every type each app publishes, by app: a word naming
        // one is about that app's things.
        let mut kin: BTreeMap<&str, Vec<&tilo_actions::Noun>> = BTreeMap::new();
        for named in self.0.iter().flat_map(|published| published.types.values()) {
            let nouns = kin.entry(named.app.one.as_str()).or_default();
            if !nouns.contains(&&named.noun) {
                nouns.push(&named.noun);
            }
        }
        let mut hits = Vec::new();
        for ((published, action), score) in offered.into_iter().zip(scores) {
            // A resource is found by what it is as well as by what it is
            // called: "my mails" opens mail's Inbox, which no word of it
            // names.
            let by_type = (action.address.action == crate::model::OPEN_ACTION)
                .then(|| published.types.get(action.address.resource.as_str()))
                .flatten()
                .and_then(|named| {
                    let kin = kin
                        .get(named.app.one.as_str())
                        .into_iter()
                        .flatten()
                        .copied()
                        .filter(|noun| **noun != named.noun);
                    ui::search::system::type_match_score_with(
                        needle,
                        named,
                        kin,
                        published.keywords(),
                        |rest| {
                            rank::action_match_score(
                                rest,
                                &action.action_label,
                                &action.keywords,
                                &action.resource_label,
                            )
                        },
                    )
                });
            let Some(score) = score.max(by_type) else {
                continue;
            };
            let set = set_values(action);
            if set.is_empty() {
                hits.push(Self::row(
                    self.id(),
                    published,
                    action,
                    score,
                    serde_json::Map::new(),
                ));
            }
            for value in set {
                let mut row = Self::row(
                    self.id(),
                    published,
                    action,
                    score,
                    serde_json::Map::from_iter([(value.param, value.value)]),
                );
                row.id = format!("{}\u{1f}{}", row.id, value.label);
                row.title = format!("{}: {}", row.title, value.label);
                hits.push(row);
            }
        }
        strongest_first(&mut hits);
        hits
    }
}

/// One value a row of a choosing action sets: the parameter, its value, and the name the row
/// gives it in its title.
struct SetValue {
    param: String,
    value: serde_json::Value,
    label: String,
}

/// The values `action`'s rows set, when what it asks for is one value among three or more named
/// ones ([`tilo_actions::ActionParam::choice_label`]): "Light or dark" sets light, dark or
/// automatic. A row that asks nothing would run the action without the one thing it needs, so
/// there is a row for each value it does not hold now, named by it. Empty for an action that
/// asks for anything else, which runs as it is. A switch between two is not among them: the
/// source that keeps it (Settings, or [`Switches`] for a search source) offers the row that flips
/// it in place, and a second row of the same title here would stand in for it and close search.
fn set_values(action: &tilo_actions::ActionDescriptor) -> Vec<SetValue> {
    let mut choosing = action
        .params
        .iter()
        .filter_map(|param| Some((param, labelled_values(param)?)));
    let (Some((param, values)), None) = (choosing.next(), choosing.next()) else {
        return Vec::new();
    };
    // Every other parameter must be one the action can go without.
    if action
        .params
        .iter()
        .any(|other| other.required && other.name != param.name)
    {
        return Vec::new();
    }
    let now = action.state.badge.as_deref();
    let json = |value: &str| match param.ty {
        tilo_actions::ParamType::Boolean
        | tilo_actions::ParamType::Integer
        | tilo_actions::ParamType::Number => {
            tilo_failure::ignored!(
                "a flag or number an action's state shows is read as written; words stay words",
                serde_json::from_str(value).unwrap_or_else(|_| value.into())
            )
        }
        _ => serde_json::Value::String(value.to_owned()),
    };
    let name = param.name.to_string();
    values
        .into_iter()
        .filter(|(_, label)| Some(label.as_str()) != now)
        .map(|(value, label)| SetValue {
            param: name.clone(),
            value: json(&value),
            label,
        })
        .collect()
}

/// The values `param` takes, each with the name a person reads it by, in the order it declares
/// them; `None` for a parameter that names fewer than three.
fn labelled_values(param: &tilo_actions::ActionParam) -> Option<Vec<(String, String)>> {
    let labels = param
        .schema
        .as_deref()?
        .get(tilo_actions::CHOICE_LABELS_ANNOTATION)?
        .as_object()?;
    let values: Vec<(String, String)> = labels
        .iter()
        .filter_map(|(value, label)| Some((value.clone(), label.as_str()?.to_owned())))
        .collect();
    (values.len() > 2).then_some(values)
}

impl Source for Captures {
    fn id(&self) -> &'static str {
        "captures"
    }

    fn name(&self) -> String {
        crate::i18n::t("search-source-captures")
    }

    fn browse_rank(&self) -> u8 {
        crate::model::BROWSE_RANK_ACTIONS
    }

    /// What the person typed is the line, word for word: "call the landlord"
    /// is the task, and the words a query never has to match are part of it.
    fn verbatim(&self) -> bool {
        true
    }

    fn query(&self, needle: &str) -> Vec<Hit> {
        let typed = needle.trim();
        let offered: Vec<_> = self
            .0
            .iter()
            .flat_map(|published| {
                published
                    .actions
                    .iter()
                    .filter(|action| capture_param(action).is_some())
                    .map(move |action| (published, action))
            })
            .collect();
        let scores = if typed.is_empty() {
            offered.iter().map(|_| Some(MAX_PROVIDER_SCORE)).collect()
        } else {
            rank::action_match_scores(
                needle,
                offered.iter().map(|(_, action)| {
                    (
                        action.action_label.as_str(),
                        action.keywords.as_slice(),
                        action.resource_label.as_str(),
                    )
                }),
            )
        };
        let mut hits = Vec::new();
        for ((published, action), score) in offered.into_iter().zip(scores) {
            // A capture the text names none of still answers it: what the
            // person typed is its line.
            let score = score.unwrap_or(CAPTURE_SCORE);
            // What a person typed is the line the capture runs with, not a
            // step to type it into again.
            let mut arguments = serde_json::Map::new();
            if !typed.is_empty()
                && let Some(param) = capture_param(action)
            {
                arguments.insert(
                    param.to_owned(),
                    serde_json::Value::String(typed.to_owned()),
                );
            }
            hits.push(Published::row(
                self.id(),
                published,
                action,
                score,
                arguments,
            ));
        }
        strongest_first(&mut hits);
        hits
    }
}

/// The palette kind for an application provider's group label, from the resource kind its
/// app tags its records with (`tube.video`).
#[must_use]
pub fn content_kind(label: &str) -> ResourceKind {
    match label {
        "Notes" => ResourceKind::Note,
        "Files" => ResourceKind::File,
        "Folders" => ResourceKind::Folder,
        "Videos" => ResourceKind::Video,
        "Playlists" => ResourceKind::Playlist,
        "Creators" => ResourceKind::Creator,
        "Records" | "Resources" | "Open resources" => ResourceKind::Record,
        other => ResourceKind::Custom(other.to_owned()),
    }
}

/// A provider matched this hit by something other than its visible
/// names (a body, a tag): still a match, below any named one.
const CONTENT_MATCH_SCORE: i32 = 10;

/// What open applications find through their own search providers (a
/// notebook's pages, a mailbox's messages). Only hits addressing an action
/// the application currently exports are offered: a provider discovers,
/// it never grants.
///
/// An application may answer a query later than it is asked (a video
/// service's results, a row offering to search the service for what was
/// typed): its provider hands back a pending token, and [`Self::poll`] tells
/// the palette once the answer is in, so the rows are built again.
pub struct Content {
    providers: Vec<Box<dyn ui::search::SearchProvider>>,
    resources: Vec<ResourceSpec>,
    /// The part of the application a search it opened is narrowed to (a
    /// [`ui::widget::search_request::ScopeDecl`] anchor).
    scope: Option<String>,
    limit: usize,
    /// Whether nothing typed asks the providers for what they list unasked
    /// (a file manager's places, a notebook's notes).
    browse: bool,
    /// The answers still coming, by provider, and when each was asked: an
    /// answer still out after [`ANSWER_PATIENCE`] no longer holds the
    /// search. Held behind a lock so the source is `Send + Sync` however a
    /// frame and a worker share one.
    pending: Mutex<Vec<(usize, PendingToken, tilo_process_services::time::Instant)>>,
}

impl Content {
    pub fn new(
        providers: Vec<Box<dyn ui::search::SearchProvider>>,
        resources: Vec<ResourceSpec>,
    ) -> Self {
        Self {
            providers,
            resources,
            scope: None,
            limit: 16,
            browse: false,
            pending: Mutex::default(),
        }
    }

    /// With nothing typed, list what the providers list unasked: a search
    /// of one window shows what it holds before anything is typed, as the
    /// app shows it.
    #[must_use]
    pub fn browsing(mut self) -> Self {
        self.browse = true;
        self
    }

    /// Narrow every query to `scope`, one part of the application.
    #[must_use]
    pub fn within(mut self, scope: Option<String>) -> Self {
        self.scope = scope;
        self
    }

    /// Ask the providers whose answers were still coming. Returns whether
    /// one arrived, so the query should run again. An answer out for longer
    /// than [`ANSWER_PATIENCE`] is no longer waited for: it is forgotten,
    /// and its rows join nothing.
    pub fn poll(&self) -> bool {
        let mut pending = self.pending.lock().unwrap_or_else(PoisonError::into_inner);
        let waiting = std::mem::take(&mut *pending);
        drop(pending);
        let now = tilo_process_services::time::now();
        let mut arrived = false;
        let mut still = Vec::new();
        for (at, token, asked) in waiting {
            if now.saturating_duration_since(asked) >= ANSWER_PATIENCE {
                continue;
            }
            let Some(provider) = self.providers.get(at) else {
                continue;
            };
            match provider.poll_page(&token) {
                PagePoll::Pending => still.push((at, token, asked)),
                PagePoll::Ready(_) | PagePoll::Answered(_) => arrived = true,
            }
        }
        *self.pending.lock().unwrap_or_else(PoisonError::into_inner) = still;
        arrived
    }

    /// Whether an answer is still coming: one asked less than
    /// [`ANSWER_PATIENCE`] ago. An answer nothing brings holds nothing back.
    pub fn waiting(&self) -> bool {
        let now = tilo_process_services::time::now();
        self.pending
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .any(|(.., asked)| now.saturating_duration_since(*asked) < ANSWER_PATIENCE)
    }
}

impl Source for Content {
    fn id(&self) -> &'static str {
        "app-content"
    }

    fn name(&self) -> String {
        crate::i18n::t("search-source-app-content")
    }

    fn query(&self, needle: &str) -> Vec<Hit> {
        if needle.trim().is_empty() && !self.browse {
            return Vec::new();
        }
        let resources = index(&self.resources);
        let places = parent_labels(&self.resources);
        let mut query = SearchQuery::new(needle);
        if let Some(scope) = &self.scope {
            query = query.within(scope.clone());
        }
        let asked = tilo_process_services::time::now();
        // A provider still answering keeps the moment it was first asked: a query that asks it
        // again (a frame that asks the source again) does not start its patience over, so an
        // answer nothing brings still stops being waited for.
        // Read and let go: the same lock is taken again below to keep what is still coming, and
        // a guard held across the providers deadlocked the thread that asked (the session's loop).
        let before = self
            .pending
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        let first_asked = |at: usize| {
            before
                .iter()
                .find(|(provider, ..)| *provider == at)
                .map_or(asked, |(.., asked)| *asked)
        };
        let mut pending = Vec::new();
        let mut hits = Vec::new();
        for (at, provider) in self.providers.iter().enumerate() {
            let page = provider.search_page(&query, None, self.limit, self.limit);
            if let Some(token) = page.pending {
                pending.push((at, token, first_asked(at)));
            }
            for result in &page.results {
                // A hit naming no action of its own (a video, a search of
                // the app's service) opens through the app's `open`, at the
                // hit's anchor, as picking it inside the app does.
                let (address, anchor) = match result.action_address() {
                    Some(address) => (address, None),
                    None => match provider.open_action() {
                        Some(open) => (open, Some(result.action_id.clone())),
                        None => continue,
                    },
                };
                let resolved;
                let resource = if let Some(resource) = resources.get(&address.resource) {
                    *resource
                } else {
                    let Some(found) = provider.resolve_action_resource(&address) else {
                        continue;
                    };
                    resolved = found;
                    &resolved
                };
                let Some(mut target) = action_target(resource, &address.action) else {
                    continue;
                };
                // Where the item lives and what it is, as its app declared
                // it: the notebook a page is in, the folder a file is in,
                // what the app says about the item itself.
                let mut facts = Vec::new();
                if let Some(detail) = resource
                    .presentation
                    .as_ref()
                    .and_then(|presentation| presentation.detail.clone())
                {
                    facts.push(detail);
                }
                let named = anchor.as_deref().unwrap_or(address.resource.as_str());
                if let Some(place) = places.get(named) {
                    facts.push(place.clone());
                }
                if let Some(name) = resource.app().and_then(crate::availability::name_for) {
                    facts.push(name.to_owned());
                }
                let icon = result.icon.or_else(|| {
                    resource.app().map(|app| {
                        tilo_ui_base::icons::app_glyph(app, crate::availability::category_for(app))
                    })
                });
                let mut id = key(&address);
                if let Some(anchor) = anchor {
                    let Some(param) = target.spec.params().first() else {
                        continue;
                    };
                    id = format!("{id}\u{1f}{anchor}");
                    target.preset = Some((param.name.to_string(), anchor));
                }
                let score = rank::record_match_score(needle, &result.title, &address.resource)
                    .unwrap_or(CONTENT_MATCH_SCORE)
                    .min(MAX_PROVIDER_SCORE);
                hits.push(Hit {
                    row: result.row.clone(),
                    preview: result.preview.clone(),
                    faces: Vec::new(),
                    outcome: None,
                    kind: content_kind(&result.kind),
                    provider: self.id().into(),
                    id,
                    title: result.title.clone(),
                    subtitle: result.subtitle.clone(),
                    facts,
                    score,
                    icon,
                    target: Target::Action(Box::new(target)),
                });
            }
        }
        *self.pending.lock().unwrap_or_else(PoisonError::into_inner) = pending;
        hits
    }
}

/// What each item in the resource tree lives in, by the id of the item: the
/// label of the resource that holds it (the notebook of a page, a
/// workspace's app).
fn parent_labels(resources: &[ResourceSpec]) -> BTreeMap<String, String> {
    fn visit(resource: &ResourceSpec, holder: Option<&str>, out: &mut BTreeMap<String, String>) {
        if let Some(holder) = holder {
            out.entry(resource.id.as_str().to_owned())
                .or_insert_with(|| holder.to_owned());
        }
        for child in &resource.children {
            visit(child, Some(resource.label.as_str()), out);
        }
    }
    let mut out = BTreeMap::new();
    for resource in resources {
        visit(resource, None, &mut out);
    }
    out
}

fn key(address: &ActionAddress) -> String {
    format!("{}\u{1f}{}", address.resource, address.action)
}

/// The kind worked-out answers are grouped under, in the desktop's
/// language.
#[must_use]
pub fn answers_kind() -> ResourceKind {
    ResourceKind::Custom(crate::i18n::t("search-kind-answers"))
}

/// How long fetched exchange rates answer without saying how old they are.
const RATES_STALE_SECS: u64 = 24 * 60 * 60;

/// What was typed, worked out ([`crate::answers`]): a sum, a conversion or
/// an amount of money, which choosing copies, and an address, which
/// choosing opens. Rows are addressed by what they answer (`sum:12*7`), so
/// a row resolves without the query that found it.
#[derive(Default)]
pub struct Answers {
    /// The exchange rates the host last fetched; money is answered only
    /// with them.
    pub rates: Option<crate::answers::currency::Rates>,
    /// Now, in Unix seconds: how old the rates are.
    pub now: u64,
}

impl Answers {
    /// The rows answering `typed`.
    fn answers(&self, typed: &str) -> Vec<Hit> {
        use crate::answers::{address, evaluate, format_number, units};
        use crate::i18n::t_args;
        let typed = typed.trim();
        if typed.is_empty() {
            return Vec::new();
        }
        let kind = answers_kind();
        let answer = |id: &str, title: String, subtitle: Option<String>, target: Target| Hit {
            row: None,
            preview: None,
            faces: Vec::new(),
            outcome: None,
            kind: kind.clone(),
            provider: self.id().into(),
            id: format!("{id}:{typed}"),
            title,
            subtitle,
            facts: Vec::new(),
            score: MAX_PROVIDER_SCORE,
            icon: None,
            target,
        };
        let sum =
            |expression: String| t_args("search-answer-sum", &[("expression", expression.into())]);
        let mut out = Vec::new();
        if let Some(value) = evaluate(typed) {
            let text = format_number(value);
            out.push(answer(
                "sum",
                text.clone(),
                Some(sum(typed.to_owned())),
                Target::Copy { text },
            ));
        }
        if let Some(conversion) = units::convert(typed) {
            out.push(answer(
                "unit",
                conversion.to.clone(),
                Some(sum(conversion.from)),
                Target::Copy {
                    text: conversion.to,
                },
            ));
        }
        if let Some(rates) = &self.rates
            && let Some((from, to)) = crate::answers::currency::convert(typed, rates)
        {
            let age = self.now.saturating_sub(rates.fetched_at);
            let subtitle = if age > RATES_STALE_SECS {
                t_args(
                    "search-answer-money-stale",
                    &[
                        ("amount", from.into()),
                        (
                            "age",
                            tilo_ui_base::format::relative(i64::try_from(age).unwrap_or(i64::MAX))
                                .into(),
                        ),
                    ],
                )
            } else {
                sum(from)
            };
            out.push(answer(
                "money",
                to.clone(),
                Some(subtitle),
                Target::Copy { text: to },
            ));
        }
        if let Some((uri, shown)) = address(typed) {
            out.push(answer(
                "address",
                t_args("search-answer-open-address", &[("address", shown.into())]),
                None,
                Target::Open {
                    uri,
                    fallback: None,
                },
            ));
        }
        out
    }
}

impl Source for Answers {
    fn id(&self) -> &'static str {
        "quick-answers"
    }

    fn name(&self) -> String {
        crate::i18n::t("search-kind-answers")
    }

    /// Asked what was typed, word for word.
    fn verbatim(&self) -> bool {
        true
    }

    fn query(&self, needle: &str) -> Vec<Hit> {
        self.answers(needle)
    }
}

/// The kind "Search the web for …" is grouped under, in the desktop's
/// language.
#[must_use]
pub fn web_kind() -> ResourceKind {
    ResourceKind::Custom(crate::i18n::t("search-kind-web"))
}

/// The kind the web services named in a query are grouped under, in the
/// desktop's language.
#[must_use]
pub fn websites_kind() -> ResourceKind {
    ResourceKind::Custom(crate::i18n::t("search-kind-websites"))
}

/// The kind the answer to a question is grouped under, in the desktop's
/// language.
#[must_use]
pub fn ask_kind() -> ResourceKind {
    ResourceKind::Custom(crate::i18n::t("search-kind-ask"))
}

/// A service row's score when the query names the service alone: below an
/// exact name's, so an app named the same way still leads.
const SERVICE_SCORE: i32 = 60;

/// What a service row gives way at the merge when an app serves the same
/// service (Tube for `YouTube`): enough that the app's row leads the service
/// named alone.
const SERVED_SERVICE_YIELD: f32 = -1.5;

/// The web as a source ([`crate::answers::web`]): "Search the web for …"
/// for every query, last, and the web services a query names ("youtube
/// cats").
///
/// A web search is handed to the browser as `web+search:`, which runs it on
/// the engine the person chose, and opens on
/// [`crate::answers::web::FALLBACK_ENGINE`] where nothing takes that scheme
/// (a desktop inside a web browser). A service a Tilo app serves (Tube for
/// `YouTube`) is searched in that app while it is installed
/// ([`Self::app_for_scheme`]), on the web otherwise.
pub struct WebSearch {
    /// The installed app that claims a URI scheme, by name; `None` when
    /// none does.
    pub app_for_scheme: fn(&str) -> Option<String>,
}

impl Default for WebSearch {
    fn default() -> Self {
        Self {
            app_for_scheme: |_| None,
        }
    }
}

impl WebSearch {
    /// Whether `hit` is the web search offered for every query, which says
    /// nothing about whether the query matched anything.
    #[must_use]
    pub fn is_every_query_row(hit: &Hit) -> bool {
        hit.provider == "web" && hit.id.starts_with("search:")
    }

    fn web_search_row(&self, query: &str) -> Hit {
        use crate::answers::web::{fallback_search_url, web_search_uri};
        Hit {
            // The row says the query back: nothing in it is a match.
            row: Some(ui::search::SearchRow::echoing_query()),
            preview: None,
            faces: Vec::new(),
            outcome: None,
            kind: web_kind(),
            provider: self.id().into(),
            // [`Self::is_every_query_row`] knows it by these.
            id: format!("search:{query}"),
            title: crate::i18n::t_args("search-web-for", &[("query", query.into())]),
            subtitle: Some(crate::i18n::t("search-web-subtitle")),
            facts: Vec::new(),
            score: 1,
            icon: Some(tilo_ui_base::icons::Icon::Globe),
            target: Target::Open {
                uri: web_search_uri(query),
                fallback: Some(fallback_search_url(query)),
            },
        }
    }

    /// The service named alone: opens its site.
    fn service_row(&self, service: &'static crate::answers::web::Service) -> Hit {
        Hit {
            row: None,
            preview: None,
            faces: Vec::new(),
            outcome: None,
            kind: websites_kind(),
            provider: self.id().into(),
            id: format!("service:{}", service.id),
            title: service.name.into(),
            subtitle: Some(service.domain.into()),
            facts: Vec::new(),
            score: SERVICE_SCORE,
            icon: Some(service.icon),
            target: Target::Open {
                uri: service.home.into(),
                fallback: None,
            },
        }
    }

    /// "Search `service` for `query`": in the app that serves it when one
    /// is installed, on the web otherwise.
    fn service_search_row(
        &self,
        service: &'static crate::answers::web::Service,
        query: &str,
    ) -> Hit {
        let web = service.web_search(query);
        let in_app = service
            .app_search(query)
            .and_then(|(uri, scheme)| Some((uri, (self.app_for_scheme)(scheme)?)));
        let (subtitle, target) = match in_app {
            Some((uri, app)) => (
                app,
                // Removed since the row was built: the web serves.
                Target::Open {
                    uri,
                    fallback: Some(web),
                },
            ),
            None => (
                service.domain.to_owned(),
                Target::Open {
                    uri: web,
                    fallback: None,
                },
            ),
        };
        Hit {
            // The row says `query` back: nothing in it is a match.
            row: Some(ui::search::SearchRow::echoing_query()),
            preview: None,
            faces: Vec::new(),
            outcome: None,
            kind: websites_kind(),
            provider: self.id().into(),
            id: format!("query:{}:{query}", service.id),
            title: crate::i18n::t_args(
                "search-web-service-for",
                &[("service", service.name.into()), ("query", query.into())],
            ),
            subtitle: Some(subtitle),
            facts: Vec::new(),
            score: MAX_PROVIDER_SCORE,
            icon: Some(service.icon),
            target,
        }
    }
}

impl Source for WebSearch {
    fn id(&self) -> &'static str {
        "web"
    }

    fn name(&self) -> String {
        crate::i18n::t("search-kind-web")
    }

    /// Asked what was typed, word for word.
    fn verbatim(&self) -> bool {
        true
    }

    fn query(&self, needle: &str) -> Vec<Hit> {
        use crate::answers::web::{Named, named};
        let typed = needle.trim();
        if typed.is_empty() {
            return Vec::new();
        }
        let mut out = Vec::new();
        match named(typed) {
            Some(Named::Search(service, query)) => {
                out.push(self.service_search_row(service, &query));
            }
            Some(Named::Service(service)) => out.push(self.service_row(service)),
            None => {}
        }
        out.push(self.web_search_row(typed));
        out
    }

    /// "Search the web for …" answers every query and says it back, so the
    /// merge ranks it a fallback, after every row that matched. A query naming
    /// a service is worth what the row's title typed whole is, which keeps
    /// that row among the matches; a service named alone yields to the app
    /// that serves it.
    fn intent(&self, hit: &Hit) -> f32 {
        let Some((row, rest)) = hit.id.split_once(':') else {
            return 0.0;
        };
        match row {
            "query" => {
                ui::search::system::lexical_strength(&hit.title, &hit.kind, &hit.title, None)
            }
            "service"
                if crate::answers::web::Service::by_id(rest)
                    .is_some_and(|service| service.app.is_some()) =>
            {
                SERVED_SERVICE_YIELD
            }
            _ => 0.0,
        }
    }
}

pub const RECENT_KIND: &str = "Recent";

/// What this palette opened lately, newest first, offered while the query
/// is empty.
#[derive(Clone, Default)]
pub struct Recents(pub Vec<Hit>);

/// How many recent choices a palette remembers.
pub const MAX_RECENTS: usize = 6;

impl Recents {
    /// Remember `hit` as the newest choice. An answer or a web search is
    /// what one query typed came to, nothing to go back to.
    pub fn record(&mut self, hit: &Hit) {
        if matches!(
            hit.target,
            Target::Copy { .. }
                | Target::Open { .. }
                | Target::Cancel { .. }
                | Target::Prefer { .. }
        ) {
            return;
        }
        self.0
            .retain(|recent| !(recent.provider == hit.provider && recent.id == hit.id));
        self.0.insert(0, hit.clone());
        self.0.truncate(MAX_RECENTS);
    }
}

impl Source for Recents {
    fn id(&self) -> &'static str {
        "recent"
    }

    fn browse_rank(&self) -> u8 {
        crate::model::BROWSE_RANK_RECENT
    }

    fn name(&self) -> String {
        crate::i18n::t("search-source-recent")
    }

    fn query(&self, needle: &str) -> Vec<Hit> {
        if !needle.trim().is_empty() {
            return Vec::new();
        }
        self.0
            .iter()
            .enumerate()
            .map(|(position, hit)| Hit {
                // A row chosen before is drawn as its app drew it, as it was
                // when it was chosen.
                kind: ResourceKind::Custom(RECENT_KIND.into()),
                provider: self.id().into(),
                id: format!("{}\u{1f}{}", hit.provider, hit.id),
                score: MAX_PROVIDER_SCORE
                    .saturating_sub(i32::try_from(position).unwrap_or(MAX_PROVIDER_SCORE)),
                ..hit.clone()
            })
            .collect()
    }
}

/// The sources search asks, as the rows that switch each off and on again:
/// a row per source, saying what it shows now and flipping it, so what a
/// person wants to stop finding is one search away.
///
/// The rows come from the sources this search was built from, each named
/// as the person knows it; the actions source stays whatever is switched,
/// because it is how anything is done from search.
pub struct Switches {
    /// The switchable sources, as `(id, name)`, in search's own order.
    sources: Vec<(String, String)>,
    preferences: crate::preferences::SearchPreferences,
    /// Each switch's row, as `(title, detail)`, in the order of `sources`:
    /// what it says, worded once when the switches are built.
    rows: Vec<(String, String)>,
    /// What each switch is found by, in the order of `sources`.
    fields: Vec<Vec<(String, tilo_ui_base::text_match::FieldWeight)>>,
}

impl Switches {
    /// The switches for `sources`, each shown as it stands in `preferences`.
    #[must_use]
    pub fn new(
        sources: Vec<(String, String)>,
        preferences: &crate::preferences::SearchPreferences,
    ) -> Self {
        let keywords = crate::i18n::t("search-source-keywords");
        let rows: Vec<(String, String)> = sources
            .iter()
            .map(|(id, name)| {
                let (title, detail) = if preferences.enabled(id) {
                    ("search-source-disable", "search-source-disable-detail")
                } else {
                    ("search-source-enable", "search-source-enable-detail")
                };
                let source = [("source", name.as_str().into())];
                (
                    crate::i18n::t_args(title, &source),
                    crate::i18n::t_args(detail, &source),
                )
            })
            .collect();
        let fields = rows
            .iter()
            .map(|(title, detail)| {
                vec![
                    (title.clone(), tilo_ui_base::text_match::FieldWeight::TITLE),
                    (
                        detail.clone(),
                        tilo_ui_base::text_match::FieldWeight::SUBTITLE,
                    ),
                    (
                        keywords.clone(),
                        tilo_ui_base::text_match::FieldWeight::KEYWORD,
                    ),
                ]
            })
            .collect();
        Self {
            sources,
            preferences: preferences.clone(),
            rows,
            fields,
        }
    }
}

impl Source for Switches {
    fn id(&self) -> &'static str {
        "search-sources"
    }

    fn name(&self) -> String {
        crate::i18n::t("search-source-switches")
    }

    fn query(&self, needle: &str) -> Vec<Hit> {
        // What is asked for by name, not browsed: a switch is nothing to
        // look at while nothing is typed.
        if needle.trim().is_empty() {
            return Vec::new();
        }
        // One index over every switch, built where the search asks them.
        let ranks = rank::rank_rows(
            &tilo_ui_base::text_match::ListIndex::default(),
            needle,
            &self.fields,
        );
        self.sources
            .iter()
            .zip(&self.rows)
            .zip(ranks)
            .filter_map(|(((id, _), (title, detail)), score)| {
                let enabled = self.preferences.enabled(id);
                let score = score?;
                let (title, detail) = (title.clone(), detail.clone());
                Some(Hit {
                    row: None,
                    preview: None,
                    faces: Vec::new(),
                    outcome: None,
                    kind: ResourceKind::Action,
                    provider: self.id().into(),
                    id: id.clone(),
                    title,
                    subtitle: Some(detail),
                    facts: Vec::new(),
                    score,
                    icon: None,
                    target: Target::Prefer {
                        source: id.clone(),
                        enabled: !enabled,
                    },
                })
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::search;
    use tilo_actions::Availability;

    fn apps() -> Applications {
        Applications::new(vec![
            AppEntry {
                id: "so.tilo.sheets".into(),
                title: "Sheets".into(),
                category: Some("Office".into()),
            },
            AppEntry {
                id: "so.tilo.notes".into(),
                title: "Notes".into(),
                category: Some("Office".into()),
            },
        ])
    }

    tilo_test_env::scenario! {
        fn an_app_is_found_by_its_name_its_words_and_its_keywords;

        phase an_app_row_says_what_the_app_is_never_its_package_id;
        {
            let apps = Applications::new(vec![
                AppEntry {
                    id: "so.tilo.calendar".into(),
                    title: "Calendar".into(),
                    category: None,
                },
                AppEntry {
                    id: "node-app:3".into(),
                    title: "Terminal".into(),
                    category: None,
                },
                AppEntry {
                    id: "com.example.unknown".into(),
                    title: "Unknown".into(),
                    category: None,
                },
            ]);
            for needle in ["", "calendar", "term", "unknown"] {
                for hit in apps.query(needle) {
                    let subtitle = hit.subtitle.as_deref().unwrap_or_default();
                    assert!(
                        !subtitle.contains(&hit.id) && !subtitle.contains("so.tilo"),
                        "{needle:?}: {subtitle:?}"
                    );
                    assert!(!hit.title.contains(&hit.id), "{needle:?}: {}", hit.title);
                }
            }
            let subtitle = |needle: &str, id: &str| {
                apps.query(needle)
                    .into_iter()
                    .find(|hit| hit.id == id)
                    .and_then(|hit| hit.subtitle)
            };
            assert_eq!(subtitle("", "so.tilo.calendar").as_deref(), Some("Office"));
            assert_eq!(
                subtitle("cal", "so.tilo.calendar").as_deref(),
                Some("Office")
            );
            assert_eq!(subtitle("", "com.example.unknown"), None);
            assert!(!apps.query("so.tilo.calendar").is_empty());
        }

        phase a_name_begun_or_a_word_of_it_leads_a_keyword_or_a_fragment;
        {
            let everywhere = apps_on(&["linux", "macos", "web", "tilo-os"], Vec::new());
            // "term" begins Terminal's name; it only begins Calendar's German
            // keyword ("Termin").
            let term = ranked_ids(&everywhere, "term");
            assert_eq!(term.first().map(String::as_str), Some("so.tilo.terminal"));
            let calendar = term.iter().position(|id| id == "so.tilo.calendar");
            assert!(calendar.is_none_or(|at| at > 0), "{term:?}");
            // A word of the name ("Editor" of "Hex Editor") leads an app whose
            // name only contains the letters.
            let editor = ranked_ids(&everywhere, "editor");
            let first = everywhere
                .entries
                .iter()
                .find(|app| Some(&app.id) == editor.first())
                .expect("something is an editor");
            assert!(
                first
                    .title
                    .to_lowercase()
                    .split_whitespace()
                    .any(|word| word == "editor"),
                "{editor:?}"
            );

            // Terminal runs in a page too, so a browser offers its own and a
            // node's beside it, both found by "term".
            let browser = apps_on(
                &["web"],
                vec![AppEntry {
                    id: "node-app:3".into(),
                    title: "Terminal".into(),
                    category: None,
                }],
            );
            let term = ranked_ids(&browser, "term");
            assert!(term.iter().any(|id| id == "so.tilo.terminal"), "{term:?}");
            assert!(term.iter().any(|id| id == "node-app:3"), "{term:?}");
        }

        phase typing_an_app_name_puts_its_launch_first;
        {
            let windows = Windows(vec![WindowEntry {
                tab: 7,
                title: "Budget sheets".into(),
                app_title: "Notes".into(),
                app: None,
                place: vec!["Workspace".into(), "Main".into()],
            }]);
            let groups = search("sheets", &[&apps(), &windows], 10, &|_| 0.0);
            let first = &groups[0].results[0];
            assert_eq!(first.title, "Sheets");
            assert_eq!(
                first.target,
                Target::Launch {
                    app: "so.tilo.sheets".into(),
                    place: LaunchPlace::Focus,
                }
            );
            assert!(groups.iter().any(|g| g.kind.label() == WINDOWS_KIND));
        }

        phase registry_apps_are_found_by_the_words_people_use;
        {
            let apps = registry_apps();
            // An app is found by a word that names it begun: what it is called,
            // and what else people call it ("youtube" for Tube, "posteingang" for
            // Mail), in any language. A near miss does not find it: half the
            // catalogue's names are one edit apart ("notes", "nodes"), and a
            // launch row that is not the app is worse than none.
            for (query, id) in [
                ("tube", "so.tilo.tube"),
                ("youtube", "so.tilo.tube"),
                ("Youtube", "so.tilo.tube"),
                ("mail", "so.tilo.mail"),
                ("email", "so.tilo.mail"),
                ("e-mail", "so.tilo.mail"),
                ("posteingang", "so.tilo.mail"),
                ("preferences", "so.tilo.settings"),
                ("excel", "so.tilo.sheets"),
                ("taschenrechner", "so.tilo.calculator"),
                // The names of the products an app stands in for are words people use for it:
                // a person who used to keep their music in iTunes asks for it by that name, and
                // what opens is Music.
                ("itunes", "so.tilo.music"),
                ("kdenlive", "so.tilo.video-editor"),
                ("google photos", "so.tilo.photos"),
                ("okular", "so.tilo.pdf-viewer"),
                // A name of several words is found by its initials: `pv` for PDF Viewer.
                ("pv", "so.tilo.pdf-viewer"),
                ("writer", "so.tilo.word-processor"),
            ] {
                assert_eq!(
                    first_app(&apps, query).as_deref(),
                    Some(id),
                    "{query:?} should lead with {id}"
                );
            }
            assert_eq!(first_app(&apps, "yotube"), None, "a typo names no app");
        }

        phase an_app_named_by_a_keyword_leads_a_note_that_merely_has_the_word;
        {
            struct Notes;
            impl Source for Notes {
                fn id(&self) -> &'static str {
                    "notes"
                }
                fn query(&self, needle: &str) -> Vec<Hit> {
                    vec![Hit {
                        row: None,
                        preview: None,
                        faces: Vec::new(),
                        outcome: None,
                        kind: ResourceKind::Note,
                        provider: "notes".into(),
                        id: "n".into(),
                        title: needle.into(),
                        subtitle: None,
                        facts: Vec::new(),
                        score: MAX_PROVIDER_SCORE,
                        icon: None,
                        target: Target::Window { tab: 1, app: None },
                    }]
                }
            }
            let apps = registry_apps();
            let groups = search("youtube", &[&Notes, &apps], 0, &|_| 0.0);
            assert_eq!(groups[0].results[0].id, "so.tilo.tube");
        }

        phase an_empty_query_gives_applications_no_launch_intent;
        {
            // Launch intent is a reading of what was typed: with nothing typed,
            // the recent rows the person chose lead the app list.
            let apps = apps();
            let mut recents = Recents::default();
            recents.record(&apps.query("notes").remove(0));
            let groups = search("", &[&apps, &recents], 0, &|_| 0.0);
            assert_eq!(groups[0].kind.label(), RECENT_KIND);
        }
    }

    /// The apps of the registry that run on `host`, as a desktop there
    /// lists them, plus `extra`.
    fn apps_on(host: &[&str], extra: Vec<AppEntry>) -> Applications {
        Applications::new(
            crate::availability::catalog()
                .iter()
                .filter(|app| crate::availability::runs_on(app.id, host))
                .map(|app| AppEntry {
                    id: app.id.into(),
                    title: app.name.into(),
                    category: None,
                })
                .chain(extra)
                .collect(),
        )
    }

    fn ranked_ids(apps: &Applications, query: &str) -> Vec<String> {
        search(query, &[apps], 0, &|_| 0.0)
            .into_iter()
            .flat_map(|group| group.results)
            .map(|hit| hit.id)
            .collect()
    }

    fn resource_with_action(
        id: &str,
        label: &str,
        action: &str,
        action_label: &str,
    ) -> ResourceSpec {
        let mut resource = ResourceSpec::new(id, "notes.page", label);
        resource
            .actions
            .push(tilo_actions::ActionSpec::immediate_encoded(
                action,
                action_label,
                tilo_actions::ExecutionLocus::ClientLocal,
                tilo_actions::EncodedAction {
                    type_id: "test.action".into(),
                    payload: Vec::new(),
                },
            ));
        resource
    }

    /// The verbs a person may do from an empty card, in the order the shell
    /// offers them: making something and bringing someone in, then locking
    /// the screen. What only takes something away or closes the computer is
    /// not listed unasked, and typing still finds every one of them.
    fn verb(id: &str, title: &str, icon: tilo_ui_base::icons::Icon, unasked: bool) -> CommandSpec {
        CommandSpec {
            id: id.into(),
            title: title.into(),
            subtitle: None,
            icon: Some(icon),
            unasked,
        }
    }

    tilo_test_env::scenario! {
        fn the_workspaces_verbs_and_recents_are_browsed_and_matched;

        phase empty_query_browses_apps_windows_and_the_workspaces_own_verbs;
        {
            let actions = Actions(vec![resource_with_action(
                "p1",
                "Groceries",
                "open",
                "Open page",
            )]);
            let windows = Windows(vec![WindowEntry {
                tab: 1,
                title: "Notes".into(),
                app_title: "Notes".into(),
                app: None,
                place: vec!["Workspace".into()],
            }]);
            let commands = Commands::new(vec![
                verb(
                    "session-host-new-workspace",
                    "New workspace",
                    tilo_ui_base::icons::Icon::Plus,
                    true,
                ),
                verb(
                    "session-host-join-workspace",
                    "Join a workspace",
                    tilo_ui_base::icons::Icon::Link,
                    true,
                ),
                verb(
                    "session-host-leave-workspace",
                    "Leave workspace",
                    tilo_ui_base::icons::Icon::ArrowUpRight,
                    false,
                ),
                verb(
                    "desktop.close-window",
                    "Close window",
                    tilo_ui_base::icons::Icon::X,
                    false,
                ),
                verb("session-host-lock", "Lock", tilo_ui_base::icons::Icon::Lock, true),
            ]);
            let groups = search("", &[&apps(), &windows, &actions, &commands], 0, &|_| 0.0);
            let kinds: Vec<&str> = groups.iter().map(|g| g.kind.label()).collect();
            assert!(kinds.contains(&"Apps"));
            assert!(kinds.contains(&WINDOWS_KIND));
            assert!(kinds.contains(&"Actions"));
            let listed: Vec<&str> = groups
                .iter()
                .flat_map(|group| &group.results)
                .map(|hit| hit.title.as_str())
                .collect();
            assert!(
                !listed.contains(&"Open page"),
                "an open app's actions take no room unasked: {listed:?}"
            );
            let verbs = groups
                .iter()
                .find(|group| group.kind.label() == "Actions")
                .map(|group| {
                    group
                        .results
                        .iter()
                        .map(|hit| (hit.title.as_str(), hit.icon))
                        .collect::<Vec<_>>()
                });
            assert_eq!(
                verbs.as_deref(),
                Some(
                    [
                        ("New workspace", Some(tilo_ui_base::icons::Icon::Plus)),
                        ("Join a workspace", Some(tilo_ui_base::icons::Icon::Link)),
                        ("Lock", Some(tilo_ui_base::icons::Icon::Lock)),
                    ]
                    .as_slice()
                ),
                "the empty card offers making and joining, then locking, each wearing its own glyph"
            );
            // Typed, the verbs the empty card keeps back are found like any other.
            let typed = |needle: &str| -> Vec<String> {
                commands
                    .query(needle)
                    .into_iter()
                    .map(|hit| hit.title)
                    .collect()
            };
            assert_eq!(typed("leave"), ["Leave workspace"]);
            assert_eq!(typed("close"), ["Close window"]);
            assert_eq!(typed("new workspace"), ["New workspace"]);
        }

        phase the_workspaces_verbs_keep_the_shells_order_under_what_was_chosen;
        // Nothing typed offers the workspace's own verbs in the order the shell
        // gives them; one the person chose before rises above the rest.
        {
            let commands = Commands::new(vec![
                verb(
                    "session-host-new-workspace",
                    "New workspace",
                    tilo_ui_base::icons::Icon::Plus,
                    true,
                ),
                verb(
                    "session-host-workspace-settings",
                    "Workspace settings",
                    tilo_ui_base::icons::Icon::Settings,
                    true,
                ),
            ]);
            let titles = |commands: &Commands| -> Vec<String> {
                commands
                    .query("")
                    .into_iter()
                    .map(|hit| hit.title)
                    .collect()
            };
            assert_eq!(titles(&commands), ["New workspace", "Workspace settings"]);
            let chosen = |hit: &Hit| {
                if hit.title == "Workspace settings" {
                    0.5
                } else {
                    0.0
                }
            };
            let groups = search("", &[&commands], 0, &chosen);
            let listed: Vec<&str> = groups
                .iter()
                .flat_map(|group| &group.results)
                .map(|hit| hit.title.as_str())
                .collect();
            assert_eq!(listed, ["Workspace settings", "New workspace"]);
        }

        phase recents_lead_an_empty_query_newest_first;
        {
            let mut recents = Recents::default();
            let launch = apps().query("sheets").remove(0);
            let notes = apps().query("notes").remove(0);
            recents.record(&launch);
            recents.record(&notes);
            recents.record(&launch);
            let groups = search("", &[&apps(), &recents], 0, &|_| 0.0);
            assert_eq!(groups[0].kind.label(), RECENT_KIND);
            let titles: Vec<&str> = groups[0].results.iter().map(|h| h.title.as_str()).collect();
            assert_eq!(titles, ["Sheets", "Notes"]);
            assert!(recents.query("sheets").is_empty());
        }

        phase commands_match_their_title;
        {
            let commands = Commands::new(vec![verb(
                "desktop.close-window",
                "Close window",
                tilo_ui_base::icons::Icon::X,
                false,
            )]);
            assert_eq!(commands.query("close").len(), 1);
            assert!(commands.query("launch").is_empty());
            // Nothing typed leaves it out: closing this window is looked for by
            // name, it is not offered to someone who typed nothing.
            assert!(commands.query(" ").is_empty());
        }
    }

    tilo_test_env::scenario! {
        fn an_action_is_found_by_what_it_says_only_while_it_can_run;

        phase app_actions_are_found_by_label_and_resource;
        {
            let actions = Actions(vec![resource_with_action(
                "page-1",
                "Groceries",
                "archive",
                "Archive page",
            )]);
            let hits = actions.query("archive");
            assert_eq!(hits.len(), 1);
            let Target::Action(target) = &hits[0].target else {
                panic!("an action hit runs an action");
            };
            assert_eq!(target.address(), ActionAddress::new("page-1", "archive"));
            assert_eq!(hits[0].subtitle.as_deref(), Some("Groceries"));
            assert_eq!(actions.query("groceries").len(), 1);
            assert!(actions.query("zebra").is_empty());
        }

        phase an_action_is_found_by_what_its_row_says_and_an_items_by_the_item;
        // An item's kind is its collection's field and an action's id is a
        // name for code, so neither finds an action: "messages" must not offer
        // every action on every message of a chat. An item's actions come with
        // the item named, never once per item for the action's own label.
        {
            let topics = ["Lunch plans", "Quarterly budget", "Holiday photos"];
            let messages = topics.iter().enumerate().map(|(n, topic)| {
                let mut message = resource_with_action(
                    &format!("so.tilo.chat/messages/{n}"),
                    topic,
                    "pin-message",
                    "Pin message",
                );
                message.kind = "so.tilo.chat.messages".into();
                message
            });
            let chat = resource_with_action("so.tilo.chat", "Chat", "report", "Report a problem")
                .with_children(messages);
            let actions = Actions(vec![chat]);
            assert!(actions.query("messages").is_empty());
            assert!(actions.query("pin-message").is_empty());
            assert!(actions.query("pin").is_empty(), "not once per message");
            let budget = actions.query("quarterly budget");
            assert_eq!(budget.len(), 1);
            assert_eq!(
                budget.first().map(|hit| hit.title.as_str()),
                Some("Pin message")
            );
            assert_eq!(actions.query("report").len(), 1, "the record's own action");
        }

        phase an_unavailable_action_is_not_offered_even_by_its_name;
        {
            let mut resource = resource_with_action("r", "Doc", "print", "Print");
            resource.actions[0].type_mut().contract.availability = Availability::Unavailable {
                code: "offline".into(),
                reason: "Offline".into(),
            };
            let actions = Actions(vec![resource]);
            assert!(actions.query("prin").is_empty());
            assert!(actions.query("print").is_empty());
        }

        phase an_action_the_host_publishes_is_offered_only_while_it_can_run;
        // The same of a row an app publishes through the session's action host: an event's `Invite`
        // with no event selected takes no row, so what a person typed that names it finds the
        // workspace's own invite instead.
        {
            let mut event = typed(
                "calendar.event:1",
                "Standup",
                ("event", "events"),
                ("Calendar", "events"),
                false,
                &[("invite", "Invite")],
            );
            let invite = event
                .actions
                .iter_mut()
                .find(|action| action.id == "invite")
                .expect("the event offers its invite");
            invite.type_mut().contract.availability = Availability::Unavailable {
                code: "selection_empty".into(),
                reason: "Select an event first".into(),
            };
            let mut available = event.clone();
            let invite = available
                .actions
                .iter_mut()
                .find(|action| action.id == "invite")
                .expect("the event offers its invite");
            invite.type_mut().contract.availability = Availability::Available;
            let runs = Published(vec![PublishedActions::of(
                "so.tilo.calendar",
                "workspace",
                &[available],
            )]);
            assert_eq!(
                runs.query("invite")
                    .iter()
                    .map(|hit| hit.title.as_str())
                    .collect::<Vec<_>>(),
                ["Invite"],
                "the action that can run is a row"
            );
            let published = Published(vec![PublishedActions::of(
                "so.tilo.calendar",
                "workspace",
                &[event],
            )]);
            assert!(
                published.query("invite").is_empty(),
                "an action with nothing to act on takes no row"
            );
        }
    }

    struct Pages;
    impl ui::search::SearchProvider for Pages {
        fn name(&self) -> &'static str {
            "Notes"
        }
        fn search(&self, query: &str) -> Vec<ui::search::SearchResult> {
            ["Groceries", "Trip plan", "Hidden"]
                .into_iter()
                .filter(|title| title.to_lowercase().contains(&query.to_lowercase()))
                .map(|title| {
                    let resource = if title == "Hidden" { "gone" } else { title };
                    ui::search::SearchResult::for_action(
                        "Notes",
                        title,
                        ActionAddress::new(resource, "open"),
                    )
                })
                .collect()
        }
    }

    tilo_test_env::scenario! {
        fn an_apps_content_is_found_by_title_and_type_and_opens_through_the_app;

        phase application_content_is_found_by_title_and_opens_through_its_action;
        {
            let resources = vec![
                resource_with_action("Groceries", "Groceries", "open", "Open"),
                resource_with_action("Trip plan", "Trip plan", "open", "Open"),
            ];
            let content = Content::new(vec![Box::new(Pages)], resources);
            let hits = content.query("trip");
            assert_eq!(hits.len(), 1);
            assert_eq!(hits[0].kind, ResourceKind::Note);
            assert_eq!(hits[0].title, "Trip plan");
            assert!(
                matches!(&hits[0].target, Target::Action(t) if t.address() == ActionAddress::new("Trip plan", "open"))
            );
            // A hit whose address the application no longer exports is dropped.
            assert!(content.query("hidden").is_empty());
        }

        phase an_apps_answer_that_comes_later_is_shown_once_it_arrives;
        {
            let arrived = std::rc::Rc::new(std::cell::Cell::new(false));
            let asked = std::rc::Rc::default();
            let service = Service {
                arrived: std::rc::Rc::clone(&arrived),
                asked: std::rc::Rc::clone(&asked),
            };
            let resources = vec![resource_with_action("videos", "Videos", "search", "Search")];
            let content =
                Content::new(vec![Box::new(service)], resources).within(Some("library:videos".into()));
            assert!(content.query("lofi").is_empty(), "nothing has arrived yet");
            assert!(content.waiting());
            assert!(!content.poll(), "still coming");
            arrived.set(true);
            assert!(content.poll(), "the answer is in");
            let hits = content.query("lofi");
            assert_eq!(
                hits.first().map(|hit| hit.title.as_str()),
                Some("Search the service for “lofi”")
            );
            assert!(!content.waiting());
            assert!(
                asked
                    .borrow()
                    .iter()
                    .all(|(text, scope)| text == "lofi" && scope.as_deref() == Some("library:videos")),
                "the app is asked within the part of it the search was opened for: {asked:?}"
            );
        }

        phase a_hit_naming_no_action_opens_through_the_apps_open_at_its_anchor;
        {
            struct Closed;
            impl ui::search::SearchProvider for Closed {
                fn name(&self) -> &'static str {
                    "Closed"
                }
                fn search(&self, query: &str) -> Vec<ui::search::SearchResult> {
                    Library.search(query)
                }
            }
            let mut library = ResourceSpec::new("videos", "videos.library", "Videos");
            // As the framework publishes it: a view taking the anchor.
            library.actions = vec![
                tilo_actions::ActionSpec::typed_operation(
                    "open",
                    "Open",
                    "Item to open",
                    tilo_actions::OperationKind::View,
                    "test.open",
                    vec![tilo_actions::ActionParam::required(
                        "anchor",
                        tilo_actions::ParamType::Text,
                        "Item to open",
                    )],
                    |_| tilo_actions::EncodedAction {
                        type_id: "test.open".into(),
                        payload: Vec::new(),
                    },
                )
                .of_kind(tilo_actions::ActionKind::Read),
            ];
            let content = Content::new(vec![Box::new(Library)], vec![library]);
            let hits = content.query("lofi");
            let Some(Target::Action(target)) = hits.first().map(|hit| &hit.target) else {
                panic!("the hit opens through an action: {hits:?}");
            };
            assert_eq!(hits[0].title, "Search the service for “lofi”");
            assert_eq!(target.address(), ActionAddress::new("videos", "open"));
            assert_eq!(
                target.preset,
                Some(("anchor".to_owned(), "videos.search:lofi".to_owned()))
            );
            // Without an `open`, such a hit is not offered: nothing could open it.
            assert!(
                Content::new(vec![Box::new(Closed)], Vec::new())
                    .query("lofi")
                    .is_empty()
            );
        }

        phase my_mails_opens_mails_root;
        // "my mails" means Mail's root, which a place shows through its place view, the inbox's
        // list: the view is the app's to declare, the resource the search's to find.
        {
            for asked in ["my mails", "mails", "mail", "Mail", "open Mail"] {
                let found = opened(asked, &mail());
                assert_eq!(
                    found.first().map(String::as_str),
                    Some("mail"),
                    "{asked:?} names Mail, its root first: {found:?}"
                );
                assert_eq!(
                    found.len(),
                    6,
                    "{asked:?} names every resource of mail: {found:?}"
                );
            }
        }

        phase notes_opens_the_default_notebook;
        {
            let found = opened("notes", &[notes(), mail()].concat());
            assert_eq!(
                found.first().map(String::as_str),
                Some("notebook"),
                "the notes app's root leads its notes: {found:?}"
            );
            assert!(
                found.iter().all(|resource| !resource.starts_with("mail")),
                "nothing of mail is a note: {found:?}"
            );
        }

        phase a_title_beats_a_type_named_like_it;
        {
            let shopping = typed(
                "shop",
                "Weekly shop",
                ("grocery", "groceries"),
                ("Shopping", "shoppings"),
                true,
                &[],
            );
            let found = opened("Groceries", &[notes(), vec![shopping]].concat());
            assert_eq!(
                found.get(..2),
                Some(&["notebook/groceries".to_owned(), "shop".to_owned()][..]),
                "the note called Groceries, then the list of groceries: {found:?}"
            );
        }

        phase a_query_naming_an_apps_things_finds_the_channel_by_its_name;
        // "youtube videos of <channel>": "of" is filler, "youtube" names the client and "videos"
        // a type of it, so the channel's name is what must match. The channel the client
        // publishes is found by it, and the video that names it; a video that does not is not.
        {
            let app = ("YouTube", "youtubes");
            let resources = [
                typed("channel", "MKBHD", ("channel", "channels"), app, false, &[]),
                typed(
                    "tour",
                    "Studio tour with MKBHD",
                    ("video", "videos"),
                    app,
                    false,
                    &[],
                ),
                typed(
                    "other",
                    "Bread at home",
                    ("video", "videos"),
                    app,
                    false,
                    &[],
                ),
            ];
            let found = opened("youtube videos of mkbhd", &resources);
            assert_eq!(found, ["channel", "tour"], "{found:?}");
            assert_eq!(
                opened("youtube videos", &resources).len(),
                2,
                "the videos, not the channel"
            );
        }

        phase a_type_and_a_title_together_find_the_one_they_both_name;
        {
            let found = opened("mail archive", &mail());
            assert_eq!(found.first().map(String::as_str), Some("mail/archive"));
        }
    }

    /// An app whose rows for a query arrive after it is asked, as a
    /// framework app's do: it takes the query in on its next frame, then
    /// offers to search its service for it ("Search `YouTube` for …").
    /// Each query the app was asked, with the part of it it was narrowed to.
    type Asked = std::rc::Rc<std::cell::RefCell<Vec<(String, Option<String>)>>>;

    struct Service {
        arrived: std::rc::Rc<std::cell::Cell<bool>>,
        asked: Asked,
    }
    impl ui::search::SearchProvider for Service {
        fn name(&self) -> &'static str {
            "Videos"
        }
        fn search(&self, _: &str) -> Vec<ui::search::SearchResult> {
            Vec::new()
        }
        fn search_page(
            &self,
            query: &SearchQuery,
            _: Option<&ui::search::SearchCursor>,
            _: usize,
            _: usize,
        ) -> ui::search::SearchPage {
            self.asked
                .borrow_mut()
                .push((query.text().to_owned(), query.scope().map(str::to_owned)));
            if !self.arrived.get() {
                let mut page = ui::search::SearchPage::empty();
                page.pending = Some(PendingToken::new(1));
                return page;
            }
            let row = ui::search::SearchResult::for_action(
                "Videos",
                format!("Search the service for “{}”", query.text()),
                ActionAddress::new("videos", "search"),
            );
            ui::search::SearchPage::of(vec![row], None)
        }
        fn poll_page(&self, _: &PendingToken) -> PagePoll {
            if self.arrived.get() {
                PagePoll::Answered(ui::search::SearchPage::empty())
            } else {
                PagePoll::Pending
            }
        }
    }

    /// An app whose hits name no action: it opens them at their anchor
    /// through its `open`.
    struct Library;
    impl ui::search::SearchProvider for Library {
        fn name(&self) -> &'static str {
            "Videos"
        }
        fn search(&self, query: &str) -> Vec<ui::search::SearchResult> {
            vec![ui::search::SearchResult::new(
                "Videos",
                format!("Search the service for “{query}”"),
                format!("videos.search:{query}"),
            )]
        }
        fn open_action(&self) -> Option<ActionAddress> {
            Some(ActionAddress::new("videos", "open"))
        }
    }

    /// Every app of the manifest registry, as the portable desktop lists them.
    fn registry_apps() -> Applications {
        Applications::new(
            crate::availability::catalog()
                .iter()
                .map(|app| AppEntry {
                    id: app.id.into(),
                    title: app.name.into(),
                    category: (!app.category.is_empty()).then(|| app.category.into()),
                })
                .collect(),
        )
    }

    fn first_app(apps: &Applications, query: &str) -> Option<String> {
        let groups = search(query, &[apps], 0, &|_| 0.0);
        let hit = groups.first()?.results.first()?;
        Some(hit.id.clone())
    }

    #[test]
    fn a_query_against_every_registry_app_builds_no_searchable_text() {
        let apps = registry_apps();
        let built = crate::rank::FIELD_BUILDS.with(std::cell::Cell::get);
        assert_eq!(built, apps.entries.len(), "each app's text is built once");
        for query in [
            "",
            "youtube",
            "email",
            "einstellungen",
            "setings",
            "wp",
            "rechner neu",
        ] {
            let _ = search(query, &[&apps], 12, &|_| 0.0);
        }
        assert_eq!(
            crate::rank::FIELD_BUILDS.with(std::cell::Cell::get),
            built,
            "a keystroke only searches the text built with the list"
        );
    }

    #[test]
    fn a_query_against_every_registry_app_stays_under_two_milliseconds() {
        let apps = registry_apps();
        let _ = apps.query("warm");
        for query in ["youtube", "email", "einstellungen", "setings", "wp"] {
            // The least of the tries: the rest is the machine's other work.
            let best = (0..25)
                .map(|_| {
                    let started = std::time::Instant::now();
                    let _ = search(query, &[&apps], 12, &|_| 0.0);
                    started.elapsed()
                })
                .min()
                .unwrap_or_default();
            println!("{query:?}: best of 25 took {best:?}");
            // 2 ms optimised; the unoptimised test profile runs this code
            // several times slower.
            let budget =
                std::time::Duration::from_millis(if cfg!(debug_assertions) { 10 } else { 2 });
            assert!(
                best < budget,
                "{query:?} took {best:?} against the registry (budget {budget:?})"
            );
        }
    }

    /// The rows `needle` comes to over the applications and the answers,
    /// as `(title, target)` in the order the palette shows them.
    fn answered(needle: &str) -> Vec<(String, Target)> {
        search(
            needle,
            &[&apps(), &Answers::default(), &WebSearch::default()],
            0,
            &|_| 0.0,
        )
        .into_iter()
        .flat_map(|group| group.results)
        .map(|hit| (hit.title, hit.target))
        .collect()
    }

    tilo_test_env::scenario! {
        fn answers_and_web_searches_follow_what_the_query_names;

        phase a_sum_and_a_conversion_lead_and_are_copied;
        {
            let rows = answered("12*7");
            assert_eq!(
                rows.first(),
                Some(&("84".to_owned(), Target::Copy { text: "84".into() }))
            );
            let rows = answered("5 km in miles");
            assert_eq!(
                rows.first(),
                Some(&(
                    "3.1069 mi".to_owned(),
                    Target::Copy {
                        text: "3.1069 mi".into()
                    }
                ))
            );
            let hit = Answers::default().query("5 km in miles").remove(0);
            assert_eq!(hit.subtitle.as_deref(), Some("5 km ="));
            assert_eq!(hit.id, "unit:5 km in miles");
        }

        phase every_query_can_be_searched_on_the_web_after_what_it_names;
        {
            let rows = answered("sheets");
            assert_eq!(
                rows.first().map(|(title, _)| title.as_str()),
                Some("Sheets")
            );
            assert_eq!(
                rows.last(),
                Some(&(
                    "Search the web for sheets".to_owned(),
                    Target::Open {
                        uri: "web+search:sheets".into(),
                        fallback: Some("https://duckduckgo.com/?q=sheets".into()),
                    }
                )),
                "the web comes last"
            );
            let rows = answered("youtube cats");
            assert_eq!(
                rows.first(),
                Some(&(
                    "Search YouTube for cats".to_owned(),
                    Target::Open {
                        uri: "https://www.youtube.com/results?search_query=cats".into(),
                        fallback: None,
                    }
                )),
                "a query naming a service searches it first"
            );
            assert!(WebSearch::default().query("   ").is_empty());
            assert!(Answers::default().query("   ").is_empty());
        }

        phase a_row_that_says_the_query_back_declares_it;
        // The rows that say the query back — to the web, to a service — are found by nothing, and
        // say so, so the palette sets off no span of the person's own words in them. A service
        // named alone is a result and keeps its match.
        {
            let echoes = |hit: &Hit| matches!(&hit.row, Some(ui::search::SearchRow::Command(row)) if row.echoes_query);
            let rows = WebSearch::default().query("youtube cats");
            assert_eq!(rows.len(), 2, "the service search, then the web: {rows:?}");
            for hit in &rows {
                assert!(echoes(hit), "{} restates the query", hit.title);
            }
            let service = WebSearch::default().query("youtube");
            let named = service
                .iter()
                .find(|hit| hit.title == "YouTube")
                .expect("the service named alone");
            assert!(!echoes(named), "a service found by name is a result");
        }

        phase an_address_opens_and_answers_are_not_remembered;
        {
            let hits = Answers::default().query("example.com");
            assert_eq!(hits.len(), 1);
            assert_eq!(hits[0].title, "Open example.com");
            assert_eq!(
                hits[0].target,
                Target::Open {
                    uri: "https://example.com".into(),
                    fallback: None,
                }
            );
            let mut recents = Recents::default();
            recents.record(&hits[0]);
            recents.record(&Answers::default().query("2+2").remove(0));
            assert!(
                recents.0.is_empty(),
                "what one query came to is not a recent"
            );
        }

        phase money_answers_from_the_kept_rates_and_says_when_they_are_old;
        {
            let rates = crate::answers::currency::Rates {
                rates: tilo_net_answers::Rates {
                    base: "EUR".into(),
                    date: String::new(),
                    rates: [("USD".to_owned(), 1.25)].into_iter().collect(),
                },
                fetched_at: 1_000_000,
            };
            let fresh = Answers {
                rates: Some(rates.clone()),
                now: 1_000_000,
            };
            let row = fresh.query("10 usd in eur").remove(0);
            assert_eq!(row.title, "8.00 EUR");
            assert_eq!(
                row.subtitle.as_deref(),
                Some("10.00 USD ="),
                "fresh rates say nothing"
            );
            let stale = Answers {
                rates: Some(rates),
                now: 1_000_000 + 3 * 24 * 60 * 60,
            };
            let row = stale.query("10 usd in eur").remove(0);
            assert!(
                row.subtitle
                    .as_deref()
                    .is_some_and(|line| line.contains("3 days ago")),
                "{:?}",
                row.subtitle
            );
            assert!(
                Answers::default().query("10 usd in eur").is_empty(),
                "no rates, no money"
            );
        }

        phase an_installed_app_serves_its_service_and_says_so;
        {
            let web = WebSearch {
                app_for_scheme: |scheme| (scheme == "tube").then(|| "Tube".into()),
            };
            let row = web.query("youtube cats").remove(0);
            assert_eq!(row.subtitle.as_deref(), Some("Tube"));
            assert_eq!(
                row.target,
                Target::Open {
                    uri: "tube:search?q=cats".into(),
                    fallback: Some("https://www.youtube.com/results?search_query=cats".into()),
                }
            );
            let row = WebSearch::default().query("youtube cats").remove(0);
            assert_eq!(
                row.subtitle.as_deref(),
                Some("youtube.com"),
                "no Tube: the web serves"
            );
        }

        phase a_service_named_alone_yields_to_its_app_and_a_search_leads;
        {
            let web = WebSearch::default();
            let youtube = web.query("youtube").remove(0);
            assert_eq!(youtube.title, "YouTube");
            assert!(web.intent(&youtube) < 0.0);
            let reddit = web.query("reddit").remove(0);
            assert!(
                web.intent(&reddit).abs() < f32::EPSILON,
                "no app serves Reddit"
            );
            let search = web.query("youtube cats").remove(0);
            assert!(web.intent(&search) > 0.0);
            assert!(WebSearch::is_every_query_row(
                &web.query("weather").remove(0)
            ));
        }
    }

    tilo_test_env::scenario! {
        fn a_row_says_each_thing_once;

        phase a_row_never_says_the_same_thing_twice;
        {
            let resources = [typed(
                "inbox",
                "Inbox",
                ("mailbox", "mailboxes"),
                ("Mail", "mails"),
                true,
                &[],
            )];
            let published = Published(vec![PublishedActions::of("session", "", &resources)]);
            let rows: Vec<Hit> = search("inbox", &[&published], 0, &|_| 0.0)
                .into_iter()
                .flat_map(|group| group.results)
                .collect();
            let row = rows
                .iter()
                .find(|hit| match &hit.target {
                    Target::Invoke(invoke) => invoke.address.resource.as_str() == "inbox",
                    _ => false,
                })
                .expect("the inbox's row");
            assert_eq!(
                row.subtitle, None,
                "a description that only repeats the name is dropped"
            );
        }

        phase a_capture_is_offered_and_answers_what_the_person_typed;
        // The ways to write something down from here are on the card before anything is typed,
        // and one answers the sentence a person wrote: the words they typed are its line, not a
        // step to type them into again.
        {
            let empty = captures("");
            assert!(
                empty.iter().any(|hit| hit.title == "New task"),
                "the capture leads the empty card: {:?}",
                empty.iter().map(|hit| &hit.title).collect::<Vec<_>>()
            );

            let line = "Call the landlord fri 10am";
            let rows = captures(line);
            let capture = rows
                .iter()
                .find(|hit| hit.title == "New task")
                .unwrap_or_else(|| {
                    panic!(
                        "a sentence still has somewhere to go: {:?}",
                        rows.iter().map(|hit| &hit.title).collect::<Vec<_>>()
                    )
                });
            let Target::Invoke(invoke) = &capture.target else {
                panic!("a capture runs the app's own action: {:?}", capture.target);
            };
            assert_eq!(
                invoke.address.action.as_str(),
                "new_task",
                "the action that takes an entry"
            );
            assert_eq!(
                invoke.arguments.get("title"),
                Some(&serde_json::Value::String(line.to_owned())),
                "what the person typed is the line it runs with"
            );
            assert_eq!(
                invoke.descriptor.as_ref().and_then(|d| d.entry_param()),
                Some("title"),
                "the row says which parameter the line fills"
            );
        }
    }

    /// A resource of `app`'s type `noun` (plural `nouns`) labelled `label`, opened by its
    /// `open`, the app's `root` or not, with the actions `more` on it.
    fn typed(
        id: &str,
        label: &str,
        (noun, nouns): (&str, &str),
        (app, apps): (&str, &str),
        root: bool,
        more: &[(&str, &str)],
    ) -> ResourceSpec {
        let action = |id: &str, label: &str| {
            tilo_actions::ActionSpec::immediate_encoded(
                id,
                label,
                tilo_actions::ExecutionLocus::ClientLocal,
                tilo_actions::EncodedAction {
                    type_id: "test.action".into(),
                    payload: Vec::new(),
                },
            )
        };
        let mut resource = ResourceSpec::new(id, format!("tl.{app}.{noun}"), label)
            .with_action(action(crate::model::OPEN_ACTION, "Open"))
            .with_type(tilo_actions::ResourceType {
                noun: tilo_actions::Noun::new(noun, nouns),
                app: tilo_actions::Noun::new(app, apps),
                root,
            });
        for (id, label) in more {
            resource = resource.with_action(action(id, label));
        }
        resource
    }

    /// The workspace's document, as the search a served workspace answers with names it.
    struct Issue;

    impl Source for Issue {
        fn id(&self) -> &'static str {
            "documents"
        }

        fn name(&self) -> String {
            "Documents".into()
        }

        fn query(&self, needle: &str) -> Vec<Hit> {
            let typed = tilo_ui_base::text_match::fold_search_text(needle.trim());
            let title = "Write a launch checklist note in Notes with five short items";
            if typed.is_empty()
                || !tilo_ui_base::text_match::fold_search_text(title).contains(&typed)
            {
                return Vec::new();
            }
            vec![Hit {
                row: None,
                preview: None,
                faces: Vec::new(),
                outcome: None,
                kind: ResourceKind::Record,
                provider: "documents".into(),
                id: "documents\u{1f}issue-1".into(),
                title: title.into(),
                subtitle: Some("Tasks".into()),
                facts: Vec::new(),
                score: ui::search::system::MAX_PROVIDER_SCORE,
                icon: None,
                target: Target::Invoke(Box::new(crate::model::InvokeTarget::open(
                    "so.tilo.tasks",
                    "",
                    "issue-1",
                    "issue-1",
                ))),
            }]
        }
    }

    /// A document is named by the words of its title; an action of that document is not, by
    /// one letter of the query or by the document's title as its own line: the document leads.
    #[test]
    fn a_query_names_a_document_before_the_actions_on_it() {
        let resources = [typed(
            "issue-1",
            "Write a launch checklist note in Notes with five short items",
            ("issue", "issues"),
            ("so.tilo.tasks", "Tasks"),
            true,
            &[
                ("move", "Move issue to a project"),
                ("remove", "Remove an attachment"),
                ("notes", "Notes: new note"),
            ],
        )];
        let published = Published(vec![PublishedActions::of("so.tilo.tasks", "", &resources)]);
        let rows = |query: &str| -> Vec<Hit> {
            search(query, &[&Issue, &published], 0, &|_| 0.0)
                .into_iter()
                .flat_map(|group| group.results)
                .collect()
        };
        let titles = |rows: &[Hit]| rows.iter().map(|row| row.title.clone()).collect::<Vec<_>>();

        let found = rows("Write a launch");
        assert!(
            found
                .iter()
                .any(|row| row.title.starts_with("Write a launch")),
            "the document is found by its title: {:?}",
            titles(&found)
        );
        assert!(
            !found.iter().any(|row| [
                "Move issue to a project",
                "Remove an attachment",
                "Notes: new note",
            ]
            .contains(&row.title.as_str())),
            "no action is found by a letter of the query or by the document's own title: {:?}",
            titles(&found)
        );

        let found = rows("Notes");
        let document = found
            .iter()
            .position(|row| row.title.starts_with("Write a launch"))
            .expect("the document is found by its title");
        if let Some(action) = found.iter().position(|row| row.title == "Notes: new note") {
            assert!(
                document < action,
                "the document leads the actions on it: {:?}",
                titles(&found)
            );
        }
    }

    /// A word people use for what a quick action does finds that action, as the device
    /// publishes it: "loudness" is the volume, offered to set right there, not a Settings page
    /// that only shows it.
    #[test]
    fn the_words_people_use_find_the_quick_action_that_does_it() {
        let sound = tilo_audio_service::sound::Sound {
            output: Some(1),
            volume: Some(0.5),
            ..tilo_audio_service::sound::Sound::default()
        };
        let published = Published(vec![PublishedActions::of(
            "session",
            "",
            &[tilo_audio_service::sound::resource(&sound)],
        )]);
        for query in ["loudness", "volume", "sound"] {
            let found: Vec<_> = search(query, &[&published], 10, &|_| 0.0)
                .into_iter()
                .flat_map(|group| group.results)
                .take(3)
                .filter_map(|hit| match hit.target {
                    Target::Invoke(invoke) => Some(invoke.address.action.clone()),
                    _ => None,
                })
                .collect();
            assert!(
                found.iter().any(|action| action == "set-volume"),
                "`{query}` should offer the volume, found {found:?}"
            );
        }
    }

    /// The resources the hits for `needle` open, in the search's order, as text typed on the
    /// canvas reads them: what each `open` hit names.
    fn opened(needle: &str, resources: &[ResourceSpec]) -> Vec<String> {
        let published = Published(vec![PublishedActions::of("session", "", resources)]);
        search(needle, &[&published], 0, &|_| 0.0)
            .into_iter()
            .flat_map(|group| group.results)
            .filter_map(|hit| match hit.target {
                Target::Invoke(invoke) if invoke.address.action == crate::model::OPEN_ACTION => {
                    Some(invoke.address.resource.as_str().to_owned())
                }
                _ => None,
            })
            .collect()
    }

    /// Mail as a workspace holds it: the app's root (which Mail draws as the inbox), its
    /// mailboxes and conversations, each conversation offering to move it to the inbox.
    fn mail() -> Vec<ResourceSpec> {
        let app = ("Mail", "mails");
        let mailbox =
            |id: &str, label: &str| typed(id, label, ("mailbox", "mailboxes"), app, false, &[]);
        let thread = |id: &str, label: &str| {
            typed(
                id,
                label,
                ("thread", "threads"),
                app,
                false,
                &[("to_inbox", "Move to inbox")],
            )
        };
        vec![
            typed("mail", "Mail", ("mail", "mails"), app, true, &[])
                .with_child(mailbox("mail/archive", "Archive"))
                .with_child(mailbox("mail/inbox", "Inbox"))
                .with_child(mailbox("mail/sent", "Sent"))
                .with_child(thread("mail/launch", "Launch plan for the autumn release"))
                .with_child(thread("mail/lease", "Your lease renewal")),
        ]
    }

    /// Notes as a workspace holds it: the app's root, the notebook its person renamed, and
    /// its notes.
    fn notes() -> Vec<ResourceSpec> {
        let app = ("Notes", "notes");
        let note = |id: &str, label: &str| typed(id, label, ("note", "notes"), app, false, &[]);
        vec![
            typed("notebook", "Journal", ("notes", "noteses"), app, true, &[])
                .with_child(note("notebook/groceries", "Groceries"))
                .with_child(note("notebook/trip", "Trip plan")),
        ]
    }

    /// Tasks as it publishes its capture: the app's root, with the action that takes the one
    /// line a person types (`title` is the entry parameter).
    fn tasks() -> Vec<ResourceSpec> {
        let capture = tilo_actions::ActionSpec::prompted_param(
            "new_task",
            "New task",
            tilo_actions::ActionParam::required(
                "title",
                tilo_actions::ParamType::Text,
                "What to do",
            )
            .taking_entry(),
            "Call the landlord fri 10am",
            tilo_actions::ExecutionLocus::ClientLocal,
            |text| tilo_actions::EncodedAction {
                type_id: "test.action".into(),
                payload: text.as_bytes().to_vec(),
            },
        );
        vec![
            typed(
                "tasks",
                "Tasks",
                ("task", "tasks"),
                ("Tasks", "tasks"),
                true,
                &[],
            )
            .with_action(capture),
        ]
    }

    fn captures(needle: &str) -> Vec<Hit> {
        let published = Captures(vec![PublishedActions::of("Tasks", "", &tasks())]);
        search(needle, &[&published], 0, &|_| 0.0)
            .into_iter()
            .flat_map(|group| group.results)
            .collect()
    }

    /// A button that links `OpenRouter` invokes "Link a model provider" with it chosen: the
    /// palette finds it by the provider's name, as one row per named choice, and the row invokes
    /// it with that choice made.
    #[test]
    fn an_action_choosing_among_named_values_is_found_by_each_name() {
        let mut models = ResourceSpec::new("models", "settings.models", "Agent models");
        models
            .actions
            .push(tilo_actions::ActionSpec::typed_operation(
                "link-provider",
                "Link a model provider",
                "",
                tilo_actions::OperationKind::Effect,
                "test.link",
                vec![
                    tilo_actions::ActionParam::required(
                        "preset",
                        tilo_actions::ParamType::Text,
                        "",
                    )
                    .with_labelled_choices([
                        ("gemini", "Google Gemini"),
                        ("openrouter", "OpenRouter"),
                    ]),
                ],
                |_| tilo_actions::EncodedAction {
                    type_id: "test.link".into(),
                    payload: Vec::new(),
                },
            ));
        let hits = Actions(vec![models]).query("openrouter");
        let titles: Vec<&str> = hits.iter().map(|hit| hit.title.as_str()).collect();
        assert_eq!(titles, ["Link a model provider: OpenRouter"]);
        let Target::Action(action) = &hits[0].target else {
            panic!("an app's action: {:?}", hits[0].target);
        };
        assert_eq!(
            action.preset,
            Some(("preset".to_owned(), "openrouter".to_owned()))
        );
    }
    /// A setting's setter takes its value or an edit inside it, and the palette's row asked for
    /// neither: pressing "Light or dark" ran it with nothing and was refused. Each row of an
    /// action choosing among named values carries the value it sets: a switch between two
    /// is left to the row that flips it in place, among more each value not held now is a row.
    #[test]
    fn a_row_of_an_action_choosing_a_value_sets_one() {
        fn setter(
            name: &str,
            values: &[(&'static str, &'static str)],
            now: &str,
        ) -> PublishedActions {
            let mut section =
                ResourceSpec::new("settings/appearance", "settings.section", "Appearance");
            let mut spec = tilo_actions::ActionSpec::typed_operation(
                "set_mode",
                name,
                "",
                tilo_actions::OperationKind::Effect,
                "test.set",
                vec![
                    tilo_actions::ActionParam::optional("value", tilo_actions::ParamType::Text, "")
                        .with_labelled_choices(values.iter().copied()),
                    tilo_actions::ActionParam::optional(
                        "edit",
                        tilo_actions::ParamType::Object,
                        "An edit inside the field",
                    ),
                ],
                |_| tilo_actions::EncodedAction {
                    type_id: "test.set".into(),
                    payload: Vec::new(),
                },
            );
            spec.type_mut().state = tilo_actions::ActionState::badge(now);
            section.actions.push(spec);
            PublishedActions::of("so.tilo.settings", "ws", &[section])
        }
        let rows =
            |published: PublishedActions, needle: &str| -> Vec<(String, serde_json::Value)> {
                Published(vec![published])
                    .query(needle)
                    .into_iter()
                    .map(|hit| {
                        let Target::Invoke(target) = hit.target else {
                            panic!("a published action runs by address");
                        };
                        (hit.title, serde_json::Value::Object(target.arguments))
                    })
                    .collect()
            };

        let style = setter(
            "Light or dark",
            &[
                ("light", "Light"),
                ("dark", "Dark"),
                ("automatic", "Automatic"),
            ],
            "Dark",
        );
        assert_eq!(
            rows(style, "light or dark"),
            [
                (
                    "Light or dark: Light".to_owned(),
                    serde_json::json!({"value": "light"})
                ),
                (
                    "Light or dark: Automatic".to_owned(),
                    serde_json::json!({"value": "automatic"})
                ),
            ],
            "pressing the first switches from dark to light"
        );

        let banners = setter(
            "Notification banners",
            &[("true", "On"), ("false", "Off")],
            "On",
        );
        assert_eq!(
            rows(banners, "banners"),
            [("Notification banners".to_owned(), serde_json::json!({}))],
            "an on-off setting is left to the row that flips it in place"
        );
    }
}
