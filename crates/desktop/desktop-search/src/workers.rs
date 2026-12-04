//! The threads a search asks its sources on: a frame hands each source that
//! can be moved here, and its answers come back to the search that asked,
//! so a source reading a disk index, a mail server or a service never runs
//! on the frame thread and no frame waits for one.
//!
//! One query per source is in flight at a time. A newer query for a source
//! whose answer is still coming replaces any older one still waiting, and
//! waits for the one running; the answer of a search that was replaced
//! while its query ran goes to that search's own channel, which nobody
//! reads any more, rather than into another search's rows. A query a newer
//! one replaces is answered empty: every ask a search counted is answered.

use std::collections::{HashMap, HashSet};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex, PoisonError};

use crate::model::Hit;

/// How long a source may take, from being asked to answering, before it is named in the log.
const SLOW_SOURCE: tilo_process_services::time::Duration =
    tilo_process_services::time::Duration::from_millis(500);

/// What a worker sends back: one source's answer to one search.
#[derive(Debug)]
pub(crate) struct Answer {
    /// The source's place in the search that asked it.
    pub(crate) source: usize,
    pub(crate) hits: Vec<Hit>,
}

/// A source's query as a worker runs it: everything it reads is moved with
/// it ([`crate::model::Source::shared`]), so this needs nothing of the
/// frame.
pub(crate) type Query = Box<dyn FnOnce() -> Vec<Hit> + Send + 'static>;

/// One query, as the worker that runs it reads it.
struct Job {
    /// The search that asked: a job of a search since replaced is not
    /// started.
    generation: u64,
    source: usize,
    /// The query, moved off the frame with everything it reads.
    query: Query,
    /// Where the answer goes: the asking search's own channel.
    answer: Sender<Answer>,
    /// What wakes the shell that asked when the answer is in: the shell draws
    /// no frame for a search while a source works, so the answer is what asks
    /// for the frame that shows it.
    wake: tilo_process_services::wake::WakeHandle,
}

/// What wakes a host's own loop when an answer is in: the loop that asked
/// from off the toolkit's frames (the session's, which owns its search), where
/// no frame's [`tilo_process_services::wake::WakeHandle`] reaches. `None` where the frame's wake
/// is the host's.
pub type LoopWake = Arc<dyn Fn() + Send + Sync>;

#[derive(Default)]
struct State {
    /// The sources whose query is running now.
    running: HashSet<String>,
    /// One query waiting for its source, by source: a newer query replaces
    /// the one still waiting.
    waiting: HashMap<String, Job>,
    /// The search that is showing: a job of an older one is never started.
    generation: u64,
}

/// The threads a palette asks its sources on, kept across the searches of
/// one open palette so a query running for a source is not started again
/// for it while it runs.
#[derive(Clone)]
pub struct SearchWorkers {
    state: Arc<Mutex<State>>,
    /// How the host runs work: a thread of its own for each query natively, the
    /// page's own queue in a browser.
    background: tilo_process_services::background::Background,
    /// What asks the host's own loop for its next pass as a search off the frames
    /// answers, where the frames' wake reaches nothing.
    loop_wake: Option<LoopWake>,
}

impl Default for SearchWorkers {
    fn default() -> Self {
        Self::new()
    }
}

impl std::fmt::Debug for SearchWorkers {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        f.debug_struct("SearchWorkers")
            .field("running", &state.running)
            .field("waiting", &state.waiting.len())
            .finish_non_exhaustive()
    }
}

impl SearchWorkers {
    /// A palette's work, each source's query on a thread of its own (a source may wait on an
    /// app, a server or an index that never answers, and must hold no thread a quicker source
    /// waits for), its answers waking the shell's own frames.
    #[must_use]
    pub fn new() -> Self {
        Self {
            state: Arc::new(Mutex::new(State::default())),
            background: tilo_process_services::background::Background::for_waiting(),
            loop_wake: None,
        }
    }

    /// A host's search that no frame answers: its answers wake the host's loop
    /// through `wake` (the session's own, whose search runs on the loop's thread
    /// but never holds it), and never a frame's wake, which reaches nothing there.
    #[must_use]
    pub fn waking(wake: LoopWake) -> Self {
        Self {
            state: Arc::new(Mutex::new(State::default())),
            background: tilo_process_services::background::Background::for_waiting(),
            loop_wake: Some(wake),
        }
    }

    /// A pool of the same host with its own searches: a host that asks several
    /// finds at once gives each this, so a newer one never retires an older one's
    /// sources — what `begin` does inside one palette, where a newer query does
    /// replace the older.
    #[must_use]
    pub fn fork(&self) -> Self {
        Self {
            state: Arc::new(Mutex::new(State::default())),
            background: self.background.clone(),
            loop_wake: self.loop_wake.clone(),
        }
    }

    /// A new search replaces the one showing. What still waited for a
    /// source belonged to a search nobody shows, and is not run.
    #[must_use]
    pub fn begin(&self) -> u64 {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        state.generation = state.generation.wrapping_add(1);
        let generation = state.generation;
        state.waiting.retain(|_, job| job.generation >= generation);
        generation
    }

    /// Whether the search `generation` has been replaced by a newer one: a
    /// stream of it that is asked again has nothing left to show.
    #[must_use]
    pub(crate) fn retired(&self, generation: u64) -> bool {
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .generation
            > generation
    }

    /// Ask source `index`, under its `key`, on a worker, unless a query of
    /// that source is already in flight: then this one waits for it.
    ///
    /// Called from the frame that asks its sources, which is the frame of the
    /// shell that shows the answer: its wake is what asks for the frame that
    /// collects and shows it, and it stays with the job while the job waits
    /// for an older query of the same source.
    pub(crate) fn ask(
        &self,
        generation: u64,
        source: usize,
        key: &str,
        query: Query,
        answer: Sender<Answer>,
    ) {
        let job = Job {
            generation,
            source,
            query,
            answer,
            wake: tilo_process_services::wake::WakeHandle::new(),
        };
        {
            let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
            if generation < state.generation {
                // A search this one replaced: nobody reads its answer, and the search that
                // counted this ask still hears it, so its count comes down.
                drop(state);
                self.give_up(job);
                return;
            }
            if state.running.contains(key) {
                // The source is still answering an older query: the newer
                // one runs as soon as that answer is in. The one it pushes
                // out answers empty, so the search that counted it stops
                // expecting a row it will never hear of.
                if let Some(replaced) = state.waiting.insert(key.to_owned(), job) {
                    drop(state);
                    self.give_up(replaced);
                }
                return;
            }
            state.running.insert(key.to_owned());
        }
        self.start(job, key, self.loop_wake.as_ref());
    }

    /// Answer `job` with nothing, as a source that never ran does: the search that asked it
    /// counted one source out, and is told the source has nothing to add.
    fn give_up(&self, job: Job) {
        let Job {
            source,
            answer,
            wake,
            ..
        } = job;
        let _ = answer.send(Answer {
            source,
            hits: Vec::new(),
        });
        wake.wake();
        if let Some(loop_wake) = &self.loop_wake {
            loop_wake();
        }
    }

    /// Run `job` away from the frame, and once it is done let the query that
    /// waited for its source run. The answer wakes the shell: no frame is
    /// drawn for the search while its sources work. `loop_wake` is the host's
    /// own wake, where it asks the search from off the frames.
    fn start(&self, job: Job, key: &str, loop_wake: Option<&LoopWake>) {
        let workers = self.clone();
        let key = key.to_owned();
        let done = key.clone();
        let Job {
            source,
            query,
            answer,
            wake,
            ..
        } = job;
        let asked_at = tilo_process_services::time::now();
        let named = key.clone();
        let unanswered = answer.clone();
        let asker = wake.clone();
        let asked_loop = loop_wake.cloned();
        let spawned = self.background.spawn("tilo-search", move || {
            let began = tilo_process_services::time::now();
            // A source that panics answers nothing rather than taking the
            // worker down with it: a panic boundary, since a release build
            // aborts on a panic outside one.
            let hits = tilo_rt::panic_boundary::isolate(query).unwrap_or_default();
            let ended = tilo_process_services::time::now();
            let waited = began.saturating_duration_since(asked_at);
            let took = ended.saturating_duration_since(began);
            // A source slow to start or to answer is what keeps a search saying it is
            // searching: named, so the one that held it is known.
            if waited.saturating_add(took) >= SLOW_SOURCE {
                tracing::warn!(
                    source = %named,
                    waited_ms = waited.as_millis(),
                    took_ms = took.as_millis(),
                    rows = hits.len(),
                    "a search source was slow to answer"
                );
            }
            // The search that asked may be gone: nobody reads its channel,
            // and the wake finds no search waiting.
            let _ = answer.send(Answer { source, hits });
            wake.wake();
            if let Some(loop_wake) = &asked_loop {
                // The asking host has no frame to wake: its loop is asked for
                // the pass that takes this answer up.
                loop_wake();
            }
            workers.finished(&done);
        });
        if spawned.is_err() {
            // A host with no threads of its own: the source answers nothing
            // rather than the frame blocking on it, and the search ends with
            // the rows the sources that could answer brought, instead of
            // waiting on one that never will.
            let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
            state.running.remove(&key);
            drop(state);
            let _ = unanswered.send(Answer {
                source,
                hits: Vec::new(),
            });
            asker.wake();
            if let Some(loop_wake) = loop_wake {
                loop_wake();
            }
        }
    }

    /// `key`'s query is done: start the newest query that waited for it,
    /// when the search that asked it still shows.
    fn finished(&self, key: &str) {
        let next = {
            let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
            state.running.remove(key);
            // What waited for this source belonged to a search that no
            // longer shows: only the showing search's query is still worth
            // running, whether this one was its own or an older one's.
            let showing = state.generation;
            state.waiting.retain(|_, job| job.generation >= showing);
            let next = state.waiting.remove(key);
            if next.is_some() {
                state.running.insert(key.to_owned());
            }
            next
        };
        if let Some(job) = next {
            self.start(job, key, self.loop_wake.as_ref());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::channel;

    /// Three sources of one kind, the first still answering when a newer query arrives for all of
    /// them: one query per source is in flight at a time, so the newer ones wait, and the one a
    /// newer query pushes out is answered empty. Every ask the search counted is answered, so the
    /// search that made them stops expecting a row that will never come.
    #[test]
    fn a_query_a_newer_one_replaces_answers_the_search_that_asked_it() {
        let workers = SearchWorkers::new();
        let generation = workers.begin();
        let (answer, answers) = channel();
        let (released, release) = channel::<()>();
        let release = std::sync::Mutex::new(release);
        let answering = move || {
            let _ = release.lock().map(|release| release.recv());
            Vec::new()
        };
        workers.ask(
            generation,
            0,
            "records",
            Box::new(answering),
            answer.clone(),
        );
        workers.ask(generation, 1, "records", Box::new(Vec::new), answer.clone());
        workers.ask(generation, 2, "records", Box::new(Vec::new), answer);
        released.send(()).expect("the answering source is let go");
        let mut sources = Vec::new();
        while sources.len() < 3 {
            let answer = answers
                .recv_timeout(std::time::Duration::from_secs(5))
                .expect("every query the search counted is answered");
            sources.push(answer.source);
        }
        sources.sort_unstable();
        assert_eq!(sources, [0, 1, 2]);
    }
}
