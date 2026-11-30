//! Each source's rows show as soon as that source has them: a source that is slow, or one that
//! fails, holds back and hides nothing of the others. While a typed query has no row yet, the card
//! keeps the rows of the query before it, dimmed as stale, rather than collapsing between keys;
//! it says "Searching…" only when there were no rows to keep.
//!
//! On the page, a search over a hosted workspace said "Searching…" for 56 s and then "No results"
//! for text a file held: the rows that switch sources off were asked on the frame, a frame after
//! the rest, and the page drew that frame only when its clock turned the minute. The frame that
//! typed now asks the one source that holds the frame's state, and every other source answers on a
//! worker, whose answer wakes the shell.
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};

use super::*;
use crate::model::{Held, Hit, Source, Target};
use tilo_actions::ResourceSpec;
use tilo_process_services::time::Duration;
use ui::search::{SearchCursor, SearchPage, SearchProvider, SearchQuery, SearchResult};

/// A workspace's content that answers only once the test lets it: a records index reading a
/// slow store, a model asked a question.
struct Slow {
    release: Mutex<Receiver<()>>,
}

impl Source for Slow {
    fn id(&self) -> &'static str {
        "records"
    }

    fn name(&self) -> String {
        "Records".into()
    }

    fn query(&self, needle: &str) -> Vec<Hit> {
        if needle.trim().is_empty() {
            return Vec::new();
        }
        // Held until released: the worker asking it waits, the frames never do. A test that
        // drops the sender lets it answer nothing.
        let released = self
            .release
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .recv();
        if released.is_err() {
            return Vec::new();
        }
        vec![row("records", "contract", "Contract with Acme, net 30")]
    }
}

/// A source whose query fails: its worker answers nothing for it.
struct Failing;

impl Source for Failing {
    fn id(&self) -> &'static str {
        "workspace-files"
    }

    fn name(&self) -> String {
        "Files".into()
    }

    fn query(&self, needle: &str) -> Vec<Hit> {
        assert!(
            needle.trim().is_empty(),
            "the files index could not be read"
        );
        Vec::new()
    }
}

/// Where the host's answer to one query is completed.
type Answer = tilo_actions::remote::Completer<
    Result<Vec<tilo_workspace_records::search::Found>, tilo_actions::remote::ActionCallError>,
>;

/// A workspace host whose answer the test hands over, as the session brings it.
#[derive(Default)]
struct Host {
    asked: Mutex<Vec<(String, Answer)>>,
}

impl tilo_workspace_records::search::Answers for Host {
    fn find(
        &self,
        _: &tilo_actions::remote::Caller,
        needle: &str,
    ) -> tilo_actions::remote::Pending<
        Result<Vec<tilo_workspace_records::search::Found>, tilo_actions::remote::ActionCallError>,
    > {
        let (done, answer) = tilo_actions::remote::pending();
        self.asked
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push((needle.to_owned(), done));
        answer
    }
}

impl Host {
    /// Answer `needle` with the note that says it.
    fn answer(&self, needle: &str) {
        let done = {
            let mut asked = self
                .asked
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let at = asked
                .iter()
                .position(|(asked, _)| asked == needle)
                .expect("the host was asked");
            asked.remove(at).1
        };
        done.complete(Ok(vec![tilo_workspace_records::search::Found {
            resource: "notebook/pages/1".into(),
            kind: "notes.page".into(),
            label: "Supplier contract".into(),
            open: Some("open".into()),
            arguments: serde_json::Map::new(),
            app: Some("so.tilo.notes".into()),
            ..tilo_workspace_records::search::Found::default()
        }]));
    }
}

fn row(provider: &str, id: &str, title: &str) -> Hit {
    Hit {
        row: None,
        preview: None,
        faces: Vec::new(),
        outcome: None,
        kind: ResourceKind::Record,
        provider: provider.into(),
        id: id.into(),
        title: title.into(),
        subtitle: None,
        facts: Vec::new(),
        score: ui::search::system::MAX_PROVIDER_SCORE,
        icon: None,
        target: Target::Copy { text: id.into() },
    }
}

/// A shell with Mail and Notes, a window, a command, a records source held until the returned
/// sender says so, and a files source that fails.
fn shell() -> (DesktopSearch, Sender<()>) {
    let (release, held) = channel();
    let mut data = super::tests::data();
    data.applications.push(AppEntry {
        id: "so.tilo.mail".into(),
        title: "Mail".into(),
        category: Some("Office".into()),
    });
    data.commands.push(crate::providers::CommandSpec {
        id: "mail-settings".into(),
        title: "Mail accounts".into(),
        subtitle: None,
        icon: None,
        unasked: false,
    });
    data.sources.push(Held::new(Slow {
        release: Mutex::new(held),
    }));
    data.sources.push(Held::new(Failing));
    let mut search = DesktopSearch::new();
    search.open(data);
    // The card's room, as a host gives it: the rows are cut to it.
    search.set_room(600.0, 400.0);
    (search, release)
}

fn titles(search: &DesktopSearch) -> Vec<String> {
    search
        .results()
        .iter()
        .map(|hit| hit.title.clone())
        .collect()
}

/// Draw frames, as the shell's wakes ask for them, until `done` holds; how many it took.
fn frames_until(search: &mut DesktopSearch, done: impl Fn(&DesktopSearch) -> bool) -> usize {
    let now = tilo_process_services::time::now();
    let deadline = now.checked_add(Duration::from_secs(10)).unwrap_or(now);
    let mut frames = 0_usize;
    while !done(search) {
        assert!(
            tilo_process_services::time::now() < deadline,
            "never came: {:?}",
            titles(search)
        );
        search.refresh();
        frames = frames.saturating_add(1);
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    frames
}

tilo_test_env::scenario! {
    fn each_source_shows_its_rows_when_it_has_them;

    phase apps_windows_and_commands_show_while_a_slow_source_is_out;
    {
        let (mut search, release) = shell();
        frames_until(&mut search, |search| !search.results().is_empty());
        search.set_query("mail");
        search.refresh();
        // The frame the workers' answers wake: the app and the command are in, while the records
        // source has not answered and the files source failed.
        let frames = frames_until(&mut search, |search| {
            let shown = titles(search);
            !search.palette().is_stale()
                && shown.iter().any(|title| title == "Mail")
                && shown.iter().any(|title| title == "Mail accounts")
        });
        assert!(
            search.answering(),
            "the records source is still out: the rows shown did not wait for it"
        );
        assert!(
            !search.palette().is_searching(),
            "rows are in, so the card does not say it is searching: {:?}",
            titles(&search)
        );
        assert!(
            frames < 1000,
            "the rows came with the workers' answers, not after a slow source ({frames} frames)"
        );
        // The person opens Mail while the records source is still out.
        let mail = search
            .results()
            .iter()
            .position(|hit| hit.title == "Mail")
            .expect("Mail is a row");
        assert!(search.choose(mail, None), "Mail is chosen");
        assert!(
            matches!(
                search.take_choice(),
                Some(Target::Launch { app, .. }) if app == "so.tilo.mail"
            ),
            "choosing Mail opens Mail"
        );
        drop(release);
    }

    phase a_slow_sources_rows_join_the_ones_shown;
    {
        let (mut search, release) = shell();
        frames_until(&mut search, |search| !search.results().is_empty());
        let before = titles(&search);
        search.set_query("net 30");
        search.refresh();
        // Every source but the slow one answered with nothing it shows: the card still waits for
        // a row, and keeps the rows it showed, dimmed, rather than collapsing to "Searching…".
        for _ in 0..50 {
            search.refresh();
            assert!(
                search.palette().is_stale() && search.palette().is_searching(),
                "the rows shown are the query before, kept while the typed one is answered"
            );
            assert_eq!(titles(&search), before, "the card never collapses between keys");
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        assert!(!search.settled(), "rows of another query are no answer to it");
        release.send(()).expect("the records source waits");
        frames_until(&mut search, |search| {
            titles(search).iter().any(|title| title.contains("net 30"))
        });
        assert!(!search.palette().is_stale(), "the typed query's rows replace them");
        frames_until(&mut search, |search| !search.answering());
        assert!(!search.palette().is_searching(), "the search is over");
    }

    phase a_failing_source_ends_in_no_results_not_searching;
    // Nothing matches, the files source failed and the records source answered nothing: the card
    // says nothing matched once every source is done, rather than searching for ever or showing
    // the failure.
    {
        let (mut search, release) = shell();
        drop(release);
        frames_until(&mut search, |search| !search.results().is_empty());
        search.set_query("xqzvwk");
        search.refresh();
        frames_until(&mut search, |search| !search.answering());
        frames_until(&mut search, |search| !search.palette().is_searching());
        assert!(
            search.results().is_empty() && !search.palette().is_stale(),
            "nothing matched: {:?}",
            titles(&search)
        );
        assert!(
            search.palette().empty_text().contains("xqzvwk"),
            "the card says nothing matched: {:?}",
            search.palette().empty_text()
        );
    }

    phase the_hosts_answer_shows_when_it_comes_and_the_card_waits_for_it;
    // A note this device never opened is found by the workspace's host: the card says it is
    // searching while only that answer is coming, and lists it when it comes.
    {
        let host = Arc::new(Host::default());
        let mut data = super::tests::data();
        data.sources.push(Held::new(crate::providers::hosted::HostSearch::new(
            Arc::clone(&host) as Arc<dyn tilo_workspace_records::search::Answers>,
            tilo_actions::remote::Caller::local_person("ana"),
            "w",
            Arc::new(|| {}),
        )));
        let mut search = DesktopSearch::new();
        search.open(data);
        search.set_room(600.0, 400.0);
        frames_until(&mut search, |search| !search.results().is_empty());
        let before = titles(&search);
        search.set_query("net 30");
        search.refresh();
        frames_until(&mut search, |search| !search.answering());
        assert!(
            search.palette().is_searching()
                && search.palette().is_stale()
                && titles(&search) == before,
            "only the host's answer is coming, and the rows before it stay: {:?}",
            titles(&search)
        );
        host.answer("net 30");
        frames_until(&mut search, |search| {
            titles(search).iter().any(|title| title == "Supplier contract")
        });
        assert!(!search.palette().is_stale(), "the host's row replaced them");
        assert!(!search.palette().is_searching(), "the search is over");
    }

    phase a_host_that_never_answers_ends_in_nothing_matched_not_searching;
    // The workspace's host is asked and never answers. The search waits for it only so long
    // ([`hosted::PATIENCE`]), and once that ends nothing is left to come: a card still saying
    // "Searching…" would go on saying it for as long as it stood, since no answer would arrive to
    // draw it again. The person reads that nothing matched, and what to try instead.
    {
        let host = Arc::new(Host::default());
        let mut data = super::tests::data();
        data.sources.push(Held::new(crate::providers::hosted::HostSearch::new(
            Arc::clone(&host) as Arc<dyn tilo_workspace_records::search::Answers>,
            tilo_actions::remote::Caller::local_person("ana"),
            "w",
            Arc::new(|| {}),
        )));
        let mut search = DesktopSearch::new();
        search.open(data);
        search.set_room(600.0, 400.0);
        frames_until(&mut search, |search| !search.results().is_empty());
        search.set_query("xqzvwk");
        search.refresh();
        // Nothing matched and the host is still being waited for: the card says it is searching,
        // over the rows of the query before.
        frames_until(&mut search, |search| {
            search.palette().is_searching() && search.palette().is_stale()
        });
        // The wait ends, and the frames after it draw a card that says nothing matched.
        frames_until(&mut search, |search| !search.waiting());
        frames_until(&mut search, |search| !search.palette().is_searching());
        assert!(
            search.results().is_empty() && !search.palette().is_stale(),
            "the kept rows go once nothing is left to come: {:?}",
            titles(&search)
        );
        assert!(
            search.palette().empty_text().contains("xqzvwk"),
            "the card says nothing matched: {:?}",
            search.palette().empty_text()
        );
        // What the shell publishes as the search still searching follows the card: a host that
        // reads it for its own frames is not told to keep looking for an answer that is not coming.
        assert!(
            !search.expecting(),
            "nothing is coming, so the host is not asked to look again"
        );
    }
}

/// A source that says what it was asked: one query per ask, in the order the search made them.
struct Records {
    asked: Arc<Mutex<Vec<String>>>,
}

impl Source for Records {
    fn id(&self) -> &'static str {
        "records"
    }

    fn query(&self, needle: &str) -> Vec<Hit> {
        self.asked
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(needle.to_owned());
        Vec::new()
    }
}

tilo_test_env::scenario! {
    fn a_search_opened_on_a_query_asks_its_sources_that_query_alone;

    phase the_words_typed_are_asked_once;
    // A search opens on words already asked for: the sources are asked those words, not the empty
    // query first and then asked again, where the second ask waits for the first's answer on every
    // source and the rows a person asked for come behind a query nobody read.
    {
        let asked = Arc::new(Mutex::new(Vec::new()));
        let mut data = super::tests::data();
        data.sources.push(Held::new(Records {
            asked: Arc::clone(&asked),
        }));
        data.query = Some("acme".into());
        let mut search = DesktopSearch::new();
        search.open(data);
        search.set_room(600.0, 400.0);
        frames_until(&mut search, |search| !search.answering());
        assert_eq!(search.query(), "acme", "the field holds what was asked");
        let asked = asked
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        assert_eq!(asked.as_slice(), ["acme"], "the source is asked it once");
    }
}

/// An app's content whose answer is ready on the frame, as an index that is already built.
struct Ready;

impl SearchProvider for Ready {
    fn name(&self) -> &'static str {
        "Acme"
    }

    fn search(&self, _: &str) -> Vec<SearchResult> {
        Vec::new()
    }

    fn search_page(
        &self,
        query: &SearchQuery,
        _: Option<&SearchCursor>,
        _: usize,
        _: usize,
    ) -> SearchPage {
        if !query.text().contains("acme") {
            return SearchPage::empty();
        }
        SearchPage::of(
            vec![SearchResult::for_action(
                "Acme",
                "acme this week",
                tilo_actions::ActionAddress::new("acme", "open"),
            )],
            None,
        )
    }
}

/// A source that puts `Acme contract` on the card before anything is typed, and whose answer to
/// the typed query comes only once the test lets it: the row is the one a later source's answer
/// must not take away while this one still owes its own.
struct Contract {
    release: Mutex<Receiver<()>>,
}

impl Source for Contract {
    fn id(&self) -> &'static str {
        "contract"
    }

    fn name(&self) -> String {
        "Contracts".into()
    }

    fn query(&self, needle: &str) -> Vec<Hit> {
        if !needle.trim().is_empty() {
            let _ = self
                .release
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .recv();
        }
        vec![row("contract", "contract", "Acme contract")]
    }
}

fn a_row_that_stays() -> (DesktopSearch, Sender<()>) {
    let (release, held) = channel();
    let mut data = super::tests::data();
    // The content provider's resource and action, so its row resolves as an app's content does.
    let mut spec = ResourceSpec::new("acme", "acme.item", "Acme");
    spec.actions
        .push(tilo_actions::ActionSpec::immediate_encoded(
            "open",
            "Open",
            tilo_actions::ExecutionLocus::ClientLocal,
            tilo_actions::EncodedAction {
                type_id: "test.open".into(),
                payload: Vec::new(),
            },
        ));
    data.resources.push(spec);
    data.providers.push(Box::new(Ready));
    data.sources.push(Held::new(Contract {
        release: Mutex::new(held),
    }));
    let mut search = DesktopSearch::new();
    search.open(data);
    search.set_room(600.0, 400.0);
    (search, release)
}

tilo_test_env::scenario! {
    fn a_row_that_still_matches_stays_while_the_search_fills_in;

    phase a_later_source_answering_first_does_not_take_the_row_away;
    // A person types ahead of the sources. The row already on the card that still matches what
    // they typed stays until the source that holds it answers; otherwise the press they make on
    // the row they see would miss it in the frame between.
    {
        let (mut search, release) = a_row_that_stays();
        // The contract's row is on the card while nothing is typed.
        frames_until(&mut search, |search| {
            titles(search).iter().any(|title| title == "Acme contract")
        });
        // The person types "acme": the app's content answers on the frame, and the source that
        // holds the contract has not answered the typed query yet.
        search.set_query("acme");
        let typed = titles(&search);
        assert!(
            typed.iter().any(|title| title == "acme this week"),
            "the typed query's first row is shown at once: {typed:?}"
        );
        assert!(
            typed.iter().any(|title| title == "Acme contract"),
            "the row that still matches what was typed stays: {typed:?}"
        );
        // It stays when its own source answers too, rather than being listed twice.
        release.send(()).expect("the contract source still waits");
        frames_until(&mut search, |search| !search.answering());
        let answered = titles(&search);
        assert_eq!(
            answered.iter().filter(|title| *title == "Acme contract").count(),
            1,
            "the row is there once, not once per source: {answered:?}"
        );
    }
}
