//! The rows a listing was built of, kept for the pages that continue it.
//!
//! A listing decides every row it offers as its caller's, which on a device with a thousand rows
//! takes hundreds of milliseconds, and a caller reads it 64 rows at a time: building every row
//! again for each page made reading the whole catalogue cost as many builds as it has pages. A
//! page that continues a listing at the revision it was built at reads the rows its first page
//! built instead. A listing is kept only briefly, and a revision that moved still starts it over.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tilo_actions::remote::{Caller, CatalogueProvider, CatalogueQuery, CatalogueRow};
use tilo_lock::MutexRecover as _;

/// How long ago `at` was, on the clock a test holds.
fn since(at: Instant) -> Duration {
    tilo_clock::now().saturating_duration_since(at)
}

/// How many listings are kept at once: one per caller reading through a catalogue.
const KEPT: usize = 8;

/// How long a listing's rows serve the pages that continue it: long enough for a caller paging
/// through, short enough that a grant taken away since is not listed for long. Each page a caller
/// continues moves the keep on, so the whole read of a long catalogue is one snapshot; a listing
/// nobody continues expires this long after the page that built it.
const KEPT_FOR: Duration = Duration::from_secs(20);

/// The rows of one listing, its revision and what it is a listing of.
struct Kept {
    caller: Caller,
    /// The query with what moves between its pages left out ([`listed`]).
    query: CatalogueQuery,
    /// Where it was built: [`super::AppBrokerState::query_here`]'s `registered` and
    /// `on_this_device`.
    scope: (bool, bool),
    revision: String,
    rows: Arc<Vec<CatalogueRow>>,
    providers: Arc<Vec<CatalogueProvider>>,
    built: Instant,
}

/// The listings read lately, newest last.
#[derive(Default)]
pub(super) struct KeptListings(Mutex<VecDeque<Kept>>);

/// `query` as each page of its listing asks it: without the cursor, revision and bounds that
/// differ between its pages.
fn listed(query: &CatalogueQuery) -> CatalogueQuery {
    CatalogueQuery {
        cursor: Vec::new(),
        revision: None,
        max_results: 0,
        limits: None,
        max_resources: None,
        ..query.clone()
    }
}

impl KeptListings {
    /// The rows and providers `query`, a page after the first, continues at `revision`, where its
    /// first page was built at that revision for `caller` lately.
    pub(super) fn continued(
        &self,
        caller: &Caller,
        query: &CatalogueQuery,
        scope: (bool, bool),
        revision: &str,
    ) -> Option<(Vec<CatalogueRow>, Vec<CatalogueProvider>)> {
        if query.cursor.is_empty() || query.revision.as_deref() != Some(revision) {
            return None;
        }
        let asked = listed(query);
        let mut kept = self.0.lock_recover();
        let found = kept.iter().rposition(|kept| {
            kept.revision == revision
                && kept.scope == scope
                && since(kept.built) < KEPT_FOR
                && kept.caller == *caller
                && kept.query == asked
        })?;
        let listing = kept.get_mut(found)?;
        // A caller reading page after page is still reading this listing: each page it takes
        // moves the keep on, so a catalogue read longer than the window is not rebuilt from its
        // second page on. A listing nobody continues still expires, a grant taken away since
        // included.
        listing.built = tilo_clock::now();
        let (rows, providers) = (Arc::clone(&listing.rows), Arc::clone(&listing.providers));
        drop(kept);
        Some((rows.as_ref().clone(), providers.as_ref().clone()))
    }

    /// Keep the `rows` and `providers` built for `caller`'s `query` at `revision`, for the pages
    /// that continue it.
    pub(super) fn keep(
        &self,
        caller: &Caller,
        query: &CatalogueQuery,
        scope: (bool, bool),
        revision: String,
        (rows, providers): (&[CatalogueRow], &[CatalogueProvider]),
    ) {
        let query = listed(query);
        let kept = Kept {
            caller: caller.clone(),
            scope,
            revision,
            rows: Arc::new(rows.to_vec()),
            providers: Arc::new(providers.to_vec()),
            built: tilo_clock::now(),
            query,
        };
        let mut listings = self.0.lock_recover();
        listings.retain(|old| {
            since(old.built) < KEPT_FOR
                && !(old.caller == kept.caller
                    && old.scope == kept.scope
                    && old.query == kept.query)
        });
        if listings.len() >= KEPT {
            listings.pop_front();
        }
        listings.push_back(kept);
    }
}

#[cfg(test)]
mod tests {
    use tilo_actions::remote::{Caller, CatalogueQuery};

    use super::KeptListings;

    /// A page after the first, at `revision`, reading `needle`.
    fn next_page(needle: &str, revision: &str) -> CatalogueQuery {
        CatalogueQuery {
            needle: needle.to_owned(),
            cursor: vec![1],
            revision: Some(revision.to_owned()),
            ..CatalogueQuery::default()
        }
    }

    #[test]
    fn only_the_listing_its_first_page_built_continues_from_its_rows() {
        let kept = KeptListings::default();
        let (ada, bo) = (Caller::local_person("ada"), Caller::local_person("bo"));
        let first = CatalogueQuery {
            needle: "invite".to_owned(),
            ..CatalogueQuery::default()
        };
        kept.keep(&ada, &first, (true, true), "7.1".to_owned(), (&[], &[]));

        let continued = |caller: &Caller, query: &CatalogueQuery, scope, revision: &str| {
            kept.continued(caller, query, scope, revision).is_some()
        };
        assert!(continued(
            &ada,
            &next_page("invite", "7.1"),
            (true, true),
            "7.1"
        ));
        // Another caller, another listing, another scope or a revision that moved builds again.
        assert!(!continued(
            &bo,
            &next_page("invite", "7.1"),
            (true, true),
            "7.1"
        ));
        assert!(!continued(
            &ada,
            &next_page("chat", "7.1"),
            (true, true),
            "7.1"
        ));
        assert!(!continued(
            &ada,
            &next_page("invite", "7.1"),
            (true, false),
            "7.1"
        ));
        assert!(!continued(
            &ada,
            &next_page("invite", "7.1"),
            (true, true),
            "7.2"
        ));
        // A first page always builds.
        assert!(!continued(&ada, &first, (true, true), "7.1"));
    }

    #[test]
    fn a_catalogue_read_page_by_page_keeps_one_snapshot_past_the_window() {
        // A catalogue longer than the keep window is read a page at a time for longer than the
        // window: every page a caller takes keeps the listing alive, so only the first page
        // builds and the rest read the snapshot they continue.
        let mut clock = tilo_clock::testing::MonotonicHold::hold(tilo_clock::now());
        let kept = KeptListings::default();
        let ada = Caller::local_person("ada");
        let first = CatalogueQuery::default();
        kept.keep(&ada, &first, (true, true), "7.1".to_owned(), (&[], &[]));
        let page = next_page("", "7.1");
        for _ in 0..4 {
            clock.advance(tilo_clock::time::Duration::from_secs(15));
            assert!(
                kept.continued(&ada, &page, (true, true), "7.1").is_some(),
                "a page read every 15 s continues the listing it was built for"
            );
        }
        // A listing nobody continues still expires, so a grant taken away since is listed again.
        clock.advance(tilo_clock::time::Duration::from_secs(25));
        assert!(kept.continued(&ada, &page, (true, true), "7.1").is_none());
    }
}
